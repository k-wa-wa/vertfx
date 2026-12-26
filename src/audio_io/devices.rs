//! オーディオインターフェースの列挙。
//!
//! ALSA は 1 台の機器を hw・plughw・sysdefault などの PCM 名で何度も並べ、どれも同じ表示名にする。
//! 選ぶ側には 1 台 1 つに見せ、残りの PCM 名は `DeviceInfo::aliases` に持つ。
//!
//! cpal は hw・plughw をカードの番号（`hw:CARD=2,DEV=0`）で並べることがある。番号は起動のたびに変わりうるので、
//! 一覧でも開くときも、名前（`hw:CARD=XTONE,DEV=0`）に直した id で扱う。

use cpal::traits::{DeviceTrait, HostTrait};
use serde::Serialize;
use vertfx_dsp::core::BASE_RATE;

use super::{fake, input};
use crate::realtime::rig::MAX_CHANNELS;

pub(crate) const DEVICE_PREFIX: &str = "device:";
const ALSA_PREFIX: &str = "alsa:";
/// 音を捨てる・無音を返すだけの PCM。機器ではないので並べない
const ALSA_NULL: &str = "alsa:null";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeviceInfo {
    pub id: String,
    pub label: String,
    /// 入力・出力のチャンネル数
    pub inputs: usize,
    pub outputs: usize,
    /// 同じ機器を指す別の id（一覧に出さない）
    #[serde(skip)]
    pub aliases: Vec<String>,
}

/// まとめる前の、ホストが返した 1 件
pub(super) struct RawDevice {
    /// cpal の id（例: `alsa:hw:CARD=Stomp,DEV=0`）
    pub id: String,
    pub label: String,
    pub inputs: usize,
    pub outputs: usize,
    /// vertfx が開ける形式と 48kHz に対応しているか
    pub usable: bool,
}

/// `/proc/asound` のカード・PCM の構成を表す文字列を返す（PCM を開かないためエラーログが出ない）。
/// `/proc/asound` が無い環境（macOS など）や擬似モードでは `None` を返す。
pub fn alsa_topology_signature() -> Option<String> {
    if matches!(fake::enabled(), Ok(true)) {
        return None;
    }
    alsa_topology_signature_from(std::path::Path::new("/proc/asound"))
}

fn alsa_topology_signature_from(dir: &std::path::Path) -> Option<String> {
    let cards = std::fs::read_to_string(dir.join("cards")).ok();
    let pcm = std::fs::read_to_string(dir.join("pcm")).ok();
    if cards.is_none() && pcm.is_none() {
        return None;
    }
    Some(format!(
        "cards:\n{}\npcm:\n{}",
        cards.unwrap_or_default(),
        pcm.unwrap_or_default()
    ))
}

/// 使えるオーディオインターフェースの一覧（サーバーの出力デバイス。入力のチャンネル数は同じ id の入力デバイスから取る）。
/// `in_use` は配線が使っているデバイスの id（`merge` を見る）
pub fn list_devices(in_use: Option<&str>) -> Vec<DeviceInfo> {
    // 値の誤りは serve の起動時に確かめている
    if matches!(fake::enabled(), Ok(true)) {
        return fake::devices(in_use);
    }
    let mut raw: Vec<RawDevice> = Vec::new();
    match cpal::default_host().output_devices() {
        Ok(devices) => {
            for d in devices {
                let Some(id) = device_id(&d) else { continue };
                if id == ALSA_NULL || raw.iter().any(|r| r.id == id) {
                    continue;
                }
                let label = d
                    .description()
                    .map(|desc| desc.to_string())
                    .unwrap_or_else(|_| id.clone());
                let (outputs, out_ok) = d.default_output_config().map_or((0, false), |c| {
                    (
                        c.channels() as usize,
                        openable(&c, d.supported_output_configs()),
                    )
                });
                let (inputs, in_ok) = input::find_input_exact(&id)
                    .and_then(|i| {
                        let c = i.default_input_config().ok()?;
                        Some((
                            c.channels() as usize,
                            openable(&c, i.supported_input_configs()),
                        ))
                    })
                    .unwrap_or((0, true));
                raw.push(RawDevice {
                    id,
                    label,
                    inputs: inputs.min(MAX_CHANNELS),
                    outputs: outputs.min(MAX_CHANNELS),
                    usable: out_ok && in_ok,
                });
            }
        }
        Err(e) => tracing::warn!("出力デバイスを列挙できない: {e}"),
    }
    merge(raw, in_use, card_name)
}

/// カードの番号から名前を引く
fn card_name(index: &str) -> Option<String> {
    std::fs::read_to_string(format!("/proc/asound/card{index}/id"))
        .ok()
        .map(|s| s.trim().to_string())
}

/// cpal のデバイスの id（カードの番号は名前に直す）
pub(super) fn device_id(d: &cpal::Device) -> Option<String> {
    Some(named_id(&d.id().ok()?.to_string(), card_name))
}

/// `CARD=` の番号を名前に直した id。名前が分からなければそのまま返す
fn named_id(id: &str, card_id: impl Fn(&str) -> Option<String>) -> String {
    let named = alsa_card(id).filter(|c| is_number(c)).and_then(|c| {
        let name = card_id(c)?;
        Some(id.replacen(&format!("CARD={c}"), &format!("CARD={name}"), 1))
    });
    named.unwrap_or_else(|| id.to_string())
}

/// カードを指す `default`・`sysdefault` に対して、同じ機器へ直接つなぐ PCM の id。
/// この 2 つは共有ミキサー（dmix・dsnoop）を通り、周期が 1024 などに固定されるので、低遅延では開けない
pub(super) fn direct_id(id: &str) -> Option<String> {
    let (pcm, _) = id.strip_prefix(ALSA_PREFIX)?.split_once(':')?;
    if !matches!(pcm, "default" | "sysdefault") {
        return None;
    }
    Some(format!("{ALSA_PREFIX}hw:CARD={},DEV=0", alsa_card(id)?))
}

/// 既定の設定のまま、48kHz で開けるか（`input`・`output` の `open_*` が扱う形式に合わせる）
pub(super) fn openable<I, E>(default: &cpal::SupportedStreamConfig, configs: Result<I, E>) -> bool
where
    I: Iterator<Item = cpal::SupportedStreamConfigRange>,
{
    let format = default.sample_format();
    matches!(
        format,
        cpal::SampleFormat::F32 | cpal::SampleFormat::I16 | cpal::SampleFormat::I32
    ) && configs.is_ok_and(|mut it| {
        it.any(|c| {
            c.channels() == default.channels()
                && c.sample_format() == format
                && (c.min_sample_rate()..=c.max_sample_rate()).contains(&BASE_RATE)
        })
    })
}

/// 同じカードの同じ表示名の PCM を 1 つにまとめる。`card_id` はカードの番号を名前に直す。
/// 配線が使っている id（`in_use`）があれば、それを代表にする（音が出ている PCM を勝手に替えない）。
/// 無ければ、開けるもの・チャンネルが多いもの・直接つなぐもの（hw）の順に選ぶ
pub(super) fn merge(
    raw: Vec<RawDevice>,
    in_use: Option<&str>,
    card_id: impl Fn(&str) -> Option<String>,
) -> Vec<DeviceInfo> {
    let mut groups: Vec<(Option<String>, Vec<RawDevice>)> = Vec::new();
    for d in raw {
        let card = alsa_card(&d.id).map(|c| {
            let named = is_number(c).then(|| card_id(c)).flatten();
            named.unwrap_or_else(|| c.to_string())
        });
        let same = groups
            .iter_mut()
            .find(|(c, g)| card.is_some() && *c == card && g[0].label == d.label);
        match same {
            Some((_, g)) => g.push(d),
            None => groups.push((card, vec![d])),
        }
    }
    // 「カード名, デバイス名」のカード名だけで区別できるなら、短く出す
    let short: Vec<String> = groups
        .iter()
        .map(|(card, g)| {
            let label = &g[0].label;
            match (card, label.split_once(", ")) {
                (Some(_), Some((name, _))) => name.to_string(),
                _ => label.clone(),
            }
        })
        .collect();
    groups
        .into_iter()
        .zip(&short)
        .map(|((_, mut g), name)| {
            let in_use = in_use.and_then(|id| id.strip_prefix(DEVICE_PREFIX));
            g.sort_by_key(|d| {
                std::cmp::Reverse((
                    in_use == Some(d.id.as_str()),
                    d.usable,
                    d.inputs + d.outputs,
                    pcm_rank(&d.id),
                ))
            });
            let mut ids = g.iter().map(|d| format!("{DEVICE_PREFIX}{}", d.id));
            let id = ids.next().expect("空の組は作らない");
            let unique = short.iter().filter(|s| *s == name).count() == 1;
            DeviceInfo {
                id,
                label: if unique { name } else { &g[0].label }.clone(),
                inputs: g[0].inputs,
                outputs: g[0].outputs,
                aliases: ids.collect(),
            }
        })
        .collect()
}

/// PCM 名の `CARD=` の値
fn alsa_card(id: &str) -> Option<&str> {
    let rest = id.strip_prefix(ALSA_PREFIX)?.split_once("CARD=")?.1;
    Some(rest.split(',').next().unwrap_or(rest))
}

fn is_number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// カードの番号は起動のたびに変わりうるので、名前で指すものを優先する
fn pcm_rank(id: &str) -> u8 {
    if alsa_card(id).is_some_and(is_number) {
        return 0;
    }
    match id.strip_prefix(ALSA_PREFIX).and_then(|p| p.split_once(':')) {
        Some(("hw", _)) => 3,
        Some(("plughw", _)) => 2,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::{RawDevice, alsa_topology_signature_from, direct_id, merge, named_id};

    fn raw(id: &str, label: &str, ch: usize, usable: bool) -> RawDevice {
        RawDevice {
            id: id.into(),
            label: label.into(),
            inputs: ch,
            outputs: ch,
            usable,
        }
    }

    fn card_id(index: &str) -> Option<String> {
        (index == "2").then(|| "Stomp".to_string())
    }

    #[test]
    fn same_card_becomes_one_entry_with_all_channels() {
        let label = "HX Stomp, USB Audio";
        let list = merge(
            vec![
                raw("alsa:hw:CARD=2,DEV=0", label, 8, true),
                raw("alsa:plughw:CARD=Stomp,DEV=0", label, 2, true),
                raw("alsa:hw:CARD=Stomp,DEV=0", label, 8, true),
                raw("alsa:default", "Default Audio Device", 2, true),
            ],
            None,
            card_id,
        );
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "device:alsa:hw:CARD=Stomp,DEV=0");
        assert_eq!((list[0].label.as_str(), list[0].inputs), ("HX Stomp", 8));
        assert_eq!(list[0].aliases.len(), 2);
        assert_eq!(list[1].label, "Default Audio Device");
    }

    #[test]
    fn pcm_in_use_is_kept_even_if_another_has_more_channels() {
        let label = "HX Stomp, USB Audio";
        let list = merge(
            vec![
                raw("alsa:hw:CARD=Stomp,DEV=0", label, 8, true),
                raw("alsa:sysdefault:CARD=Stomp", label, 2, true),
            ],
            Some("device:alsa:sysdefault:CARD=Stomp"),
            card_id,
        );
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "device:alsa:sysdefault:CARD=Stomp");
        assert_eq!(list[0].inputs, 2);
    }

    #[test]
    fn unopenable_hw_yields_to_converting_pcm() {
        let list = merge(
            vec![
                raw("alsa:hw:CARD=X,DEV=0", "X, USB Audio", 8, false),
                raw("alsa:plughw:CARD=X,DEV=0", "X, USB Audio", 2, true),
            ],
            None,
            card_id,
        );
        assert_eq!(list[0].id, "device:alsa:plughw:CARD=X,DEV=0");
    }

    /// Pi 5 の実機で、cpal が XTONE を並べる名前と順番（hw は番号でしか出ない）
    #[test]
    fn numbered_hw_is_chosen_over_shared_mixer() {
        let label = "XTONE, USB Audio";
        let name = |i: &str| (i == "2").then(|| "XTONE".to_string());
        let list = merge(
            [
                "alsa:default:CARD=XTONE",
                "alsa:sysdefault:CARD=XTONE",
                "alsa:front:CARD=XTONE,DEV=0",
                "alsa:hw:CARD=2,DEV=0",
                "alsa:plughw:CARD=2,DEV=0",
            ]
            .map(|id| raw(&named_id(id, name), label, 2, true))
            .into(),
            None,
            name,
        );
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "device:alsa:hw:CARD=XTONE,DEV=0");
    }

    #[test]
    fn named_id_keeps_names_and_unknown_numbers() {
        for id in [
            "alsa:hw:CARD=Stomp,DEV=0",
            "alsa:hw:CARD=7,DEV=0",
            "alsa:default",
        ] {
            assert_eq!(named_id(id, card_id), id);
        }
    }

    #[test]
    fn only_shared_mixer_of_a_card_has_direct_id() {
        for id in ["alsa:default:CARD=XTONE", "alsa:sysdefault:CARD=XTONE"] {
            assert_eq!(direct_id(id).as_deref(), Some("alsa:hw:CARD=XTONE,DEV=0"));
        }
        for id in [
            "alsa:default",
            "alsa:hw:CARD=XTONE,DEV=0",
            "alsa:plughw:CARD=XTONE,DEV=0",
            "alsa:front:CARD=XTONE,DEV=0",
            "coreaudio:default",
        ] {
            assert_eq!(direct_id(id), None);
        }
    }

    #[test]
    fn different_pcms_and_twin_units_stay_separate() {
        let list = merge(
            vec![
                raw("alsa:hw:CARD=PCH,DEV=0", "HDA, Analog", 2, true),
                raw("alsa:hw:CARD=PCH,DEV=3", "HDA, HDMI 0", 2, true),
                raw("alsa:hw:CARD=Stomp,DEV=0", "HX Stomp, USB Audio", 8, true),
                raw("alsa:hw:CARD=Stomp_1,DEV=0", "HX Stomp, USB Audio", 8, true),
            ],
            None,
            card_id,
        );
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].label, "HDA, Analog");
        assert_eq!(list[1].label, "HDA, HDMI 0");
    }

    #[test]
    fn alsa_topology_signature_tracks_cards_and_pcm_and_returns_none_when_missing() {
        let dir = std::env::temp_dir().join(format!("vertfx-asound-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(alsa_topology_signature_from(&dir), None);

        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cards"), "0 [vc4hdmi0]\n").unwrap();
        let s1 = alsa_topology_signature_from(&dir).expect("cards があれば Some");

        std::fs::write(dir.join("pcm"), "00-00: MAI PCM : playback 1\n").unwrap();
        let s2 = alsa_topology_signature_from(&dir).expect("pcm が足された");
        assert_ne!(s1, s2);

        let s2_again = alsa_topology_signature_from(&dir).expect("同じなら一致");
        assert_eq!(s2, s2_again);

        std::fs::write(dir.join("cards"), "0 [vc4hdmi0]\n1 [XL] : USB-Audio - XL\n").unwrap();
        let s3 = alsa_topology_signature_from(&dir).expect("cards が増えた");
        assert_ne!(s2, s3);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
