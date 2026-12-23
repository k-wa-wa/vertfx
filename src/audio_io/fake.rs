//! 開発・画面確認用のオーディオインターフェース擬似モード（`VERTFX_AUDIO_FAKE=hxstomp`）。
//!
//! cpal に一切触れず、Raspberry Pi に HX Stomp をつないだときに ALSA が並べる一覧をまねる。
//! 同じ機器が別の PCM 名で何度も並ぶ生の一覧を作り、本物と同じ処理（`devices::merge`）で 1 台にまとめる
//! （生の一覧の PCM 名とチャンネル数は、cpal 0.18 の ALSA の列挙からの推定である）。
//! 選ぶと、1・2 チャンネルに撥弦に似せた音が入り続け、出力した音は捨てる。

use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use vertfx_dsp::core::BASE_RATE;

use super::buffer::DEFAULT_BUFFER_SIZE;
use super::devices::{DEVICE_PREFIX, DeviceInfo, RawDevice, merge};
use crate::control::engine::{Engine, Shared};
use crate::realtime::rig::Capture;
use crate::realtime::{RtThreadKind, apply_audio_thread_rt};

const ENV: &str = "VERTFX_AUDIO_FAKE";

/// （PCM 名, 表示名, 入力, 出力）
const HX_STOMP: &[(&str, &str, usize, usize)] = &[
    ("hw:CARD=Stomp,DEV=0", "HX Stomp, USB Audio", 8, 8),
    ("plughw:CARD=Stomp,DEV=0", "HX Stomp, USB Audio", 2, 2),
    ("sysdefault:CARD=Stomp", "HX Stomp, USB Audio", 2, 2),
    ("front:CARD=Stomp,DEV=0", "HX Stomp, USB Audio", 8, 8),
    (
        "hdmi:CARD=vc4hdmi0,DEV=0",
        "vc4-hdmi-0, MAI PCM i2s-hifi-0",
        0,
        2,
    ),
    ("hw:CARD=2,DEV=0", "HX Stomp, USB Audio", 8, 8),
    ("plughw:CARD=2,DEV=0", "HX Stomp, USB Audio", 2, 2),
];

/// 擬似モードかどうか。知らない値はエラーにする
pub fn enabled() -> Result<bool> {
    match std::env::var(ENV) {
        Ok(raw) => parse(&raw),
        Err(std::env::VarError::NotPresent) => Ok(false),
        Err(e) => bail!("{ENV} を読めない: {e}"),
    }
}

fn parse(raw: &str) -> Result<bool> {
    match raw.trim() {
        "" => Ok(false),
        "hxstomp" => Ok(true),
        other => bail!("{ENV} の値が不正: {other}（hxstomp を指定する）"),
    }
}

pub(super) fn devices(in_use: Option<&str>) -> Vec<DeviceInfo> {
    let raw = HX_STOMP
        .iter()
        .map(|&(pcm, label, inputs, outputs)| RawDevice {
            id: format!("alsa:{pcm}"),
            label: label.into(),
            inputs,
            outputs,
            usable: true,
        })
        .collect();
    merge(raw, in_use, |index| {
        (index == "2").then(|| "Stomp".to_string())
    })
}

pub(super) struct FakeStream {
    pub stop: mpsc::Sender<()>,
    pub join: JoinHandle<()>,
    pub inputs: usize,
    pub outputs: usize,
}

/// 擬似デバイスの時計でエンジンを回し始める。`dev_id` は `DEVICE_PREFIX` を除いた id
pub(super) fn start(shared: Arc<Shared>, dev_id: &str, buffer_size: u32) -> Result<FakeStream> {
    let id = format!("{DEVICE_PREFIX}{dev_id}");
    let dev = devices(Some(&id))
        .into_iter()
        .find(|d| d.id == id)
        .ok_or_else(|| anyhow!("擬似デバイスに無い: {dev_id}"))?;
    let (inputs, outputs) = (dev.inputs, dev.outputs);
    let frames = match buffer_size {
        0 => DEFAULT_BUFFER_SIZE,
        n => n,
    } as usize;
    let (stop, stop_rx) = mpsc::channel();
    let join = std::thread::Builder::new()
        .name("audio-fake".into())
        .spawn(move || run(&shared, inputs, outputs, frames, &stop_rx))?;
    Ok(FakeStream {
        stop,
        join,
        inputs,
        outputs,
    })
}

fn run(
    shared: &Arc<Shared>,
    inputs: usize,
    outputs: usize,
    frames: usize,
    stop: &mpsc::Receiver<()>,
) {
    let (mut prod, capture) = if inputs > 0 {
        let (p, ring) = rtrb::RingBuffer::new(BASE_RATE as usize * inputs);
        let cap = Capture {
            ring,
            channels: inputs,
        };
        (Some(p), Some(cap))
    } else {
        (None, None)
    };
    let mut engine = Engine::new(shared.clone(), capture);
    let mut out = vec![0f32; frames * outputs];
    let period = Duration::from_secs_f64(frames as f64 / f64::from(BASE_RATE));
    let mut deadline = Instant::now();
    let mut t = 0usize;
    apply_audio_thread_rt(&shared.rt_config, &shared.audio_rt, RtThreadKind::Fake);
    loop {
        if let Some(p) = prod.as_mut() {
            for _ in 0..frames {
                let s = pluck(t);
                t += 1;
                for ch in 0..inputs {
                    let _ = p.push(if ch < 2 { s } else { 0.0 });
                }
            }
        }
        let t0 = Instant::now();
        out.fill(0.0);
        engine.render(frames, Some((&mut out, outputs)));
        let load = t0.elapsed().as_secs_f32() / period.as_secs_f32();
        shared.meters.dsp_load.fetch_max(load);

        deadline += period;
        let now = Instant::now();
        if now.saturating_duration_since(deadline) > Duration::from_millis(200) {
            // 大きく遅れたら追いつこうとせず、今を基準にし直す
            deadline = now;
        }
        match stop.recv_timeout(deadline.saturating_duration_since(now)) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

/// 1 秒ごとに弾き直す、減衰する 110Hz の音
fn pluck(t: usize) -> f32 {
    let sec = (t % BASE_RATE as usize) as f32 / BASE_RATE as f32;
    0.25 * (-3.0 * sec).exp() * (std::f32::consts::TAU * 110.0 * sec).sin()
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn unknown_value_is_an_error_instead_of_real_devices() {
        assert!(parse("hxstomp").unwrap());
        assert!(!parse("").unwrap());
        assert!(parse("hx").is_err());
    }
}
