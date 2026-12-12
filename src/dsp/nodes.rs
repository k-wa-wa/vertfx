//! 配線で置けるエフェクトの部品（ノード）と、その製品の一覧（カタログ）。
//!
//! 製品は `kind` の文字列で指す: `bd2`・`nam:<モデル名>`・`deluxe`・`ir:<IR 名>`・`cab_eq`。
//! 入力（`input`）と出力（`output`）もカタログに載せるが、音の処理はエンジン（`crate::rig`）が受け持つ。
//! 信号は f64 のモノラルで、単位はボルト（1V = デジタルのフルスケール 1.0）とする。

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;

use super::bd2::{BASE_RATE, Bd2, Bd2Param};
use super::convolver::{Convolver, Ir};
use super::deluxe::{Deluxe, DeluxeKnobs};
use super::dm2::{Dm2, Dm2Knobs};
use super::dumbloid::{Dumbloid, DumbloidKnobs};
use super::janray::{JanRay, JanRayKnobs};
use super::monica::{Monica, MonicaKnobs};
use super::nam::NamModel;
use super::octavia::{Octavia, OctaviaKnobs};
use super::spring::{Spring, SpringKnobs};
use super::stella::{Stella, StellaKnobs};
use super::ts808::{Ts808, Ts808Knobs};
use super::xotic::{XoticKnobs, XoticPedal, XoticVariant};
use super::zendrive::{Zendrive, ZendriveKnobs};
use crate::faust::cab::Cab;
use crate::faust::delay::Delay;
use crate::faust::reverb::Reverb;
use crate::faust::{ParamIndex, ParamMap, boxed_zeroed};

/// 回路モデルのアンプのスピーカー端子の電圧を、デジタルに戻すときの換算（このボルトがフルスケール 1.0）
pub const AMP_VOLTS_PER_FS: f64 = 100.0;
/// 回路モデルのアンプを作ったとき、動作点を落ち着かせる時間
const AMP_PREROLL_SEC: f64 = 0.3;

/// 音声スレッドで動く部品。どのメソッドもヒープを確保しない
pub trait NodeDsp: Send {
    /// idx は製品の params の番号。v は範囲に丸め済み
    fn set_param(&mut self, idx: usize, v: f64);
    /// input と output は同じ長さで max_block 以下
    fn process(&mut self, input: &[f64], output: &mut [f64]);
    /// 回路の解が収束しなかった回数の累計（回路モデルだけ）
    fn failures(&self) -> u64 {
        0
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scale {
    Linear,
    Log,
}

/// UI での見せ方
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Display {
    /// 0〜10 の目盛り
    Dial,
    /// ±dB
    Db,
    /// 値と単位
    Value,
    /// ON / OFF の切り替え（0 か 1。0.5 以上を ON とみなす）
    Switch,
}

#[derive(Copy, Clone, Debug, Serialize)]
pub struct ParamSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub scale: Scale,
    pub display: Display,
    /// 普段は畳んでおく項目（改造など）
    pub advanced: bool,
}

impl ParamSpec {
    pub fn clamp(&self, v: f64) -> f64 {
        if v.is_finite() {
            v.clamp(self.min, self.max)
        } else {
            self.default
        }
    }
}

const fn spec(
    id: &'static str,
    label: &'static str,
    unit: &'static str,
    range: (f64, f64, f64),
    scale: Scale,
    display: Display,
    advanced: bool,
) -> ParamSpec {
    ParamSpec {
        id,
        label,
        unit,
        min: range.0,
        max: range.1,
        default: range.2,
        scale,
        display,
        advanced,
    }
}

const fn dial(id: &'static str, label: &'static str, default: f64) -> ParamSpec {
    spec(
        id,
        label,
        "",
        (0.0, 1.0, default),
        Scale::Linear,
        Display::Dial,
        false,
    )
}

const fn switch(id: &'static str, label: &'static str) -> ParamSpec {
    spec(
        id,
        label,
        "",
        (0.0, 1.0, 0.0),
        Scale::Linear,
        Display::Switch,
        false,
    )
}

const fn db(id: &'static str, label: &'static str, min: f64, max: f64) -> ParamSpec {
    spec(
        id,
        label,
        "dB",
        (min, max, 0.0),
        Scale::Linear,
        Display::Db,
        false,
    )
}

pub const INPUT_PARAMS: &[ParamSpec] = &[db("input_db", "入力レベル", -24.0, 18.0)];
pub const OUTPUT_PARAMS: &[ParamSpec] = &[db("master_db", "マスター", -40.0, 6.0)];
/// ループスイッチャーの各ループの ON / OFF（順番はループの番号。rig のスイッチャーがこの順で読む）
pub const SWITCHER_PARAMS: &[ParamSpec] = &[
    switch("loop1", "LOOP 1"),
    switch("loop2", "LOOP 2"),
    switch("loop3", "LOOP 3"),
    switch("loop4", "LOOP 4"),
];

/// BD-2 のつまみと改造。並びは Bd2Node::set_param の番号と合わせる
pub const BD2_PARAMS: &[ParamSpec] = &[
    dial("gain", "GAIN", 0.5),
    dial("tone", "TONE", 0.5),
    dial("level", "LEVEL", 0.5),
    spec(
        "tone_cap_nf",
        "トーン C15",
        "nF",
        (10.0, 150.0, 18.0),
        Scale::Linear,
        Display::Value,
        true,
    ),
    spec(
        "diode_is",
        "ダイオード Is",
        "A",
        (1e-20, 1e-4, 2.52e-9),
        Scale::Log,
        Display::Value,
        true,
    ),
    spec(
        "diode_n",
        "ダイオード n",
        "",
        (1.0, 4.0, 1.752),
        Scale::Linear,
        Display::Value,
        true,
    ),
    spec(
        "jfet_idss",
        "JFET IDSS",
        "mA",
        (0.1, 10.0, 0.6),
        Scale::Log,
        Display::Value,
        true,
    ),
    spec(
        "jfet_vp",
        "JFET |Vp|",
        "V",
        (0.2, 3.0, 0.8),
        Scale::Linear,
        Display::Value,
        true,
    ),
];

pub const NAM_PARAMS: &[ParamSpec] = &[
    db("input_db", "INPUT", -24.0, 24.0),
    db("output_db", "OUTPUT", -24.0, 24.0),
];

pub const DELUXE_PARAMS: &[ParamSpec] = &[
    dial("volume", "VOLUME", 0.4),
    dial("treble", "TREBLE", 0.6),
    dial("bass", "BASS", 0.4),
];

/// TS808 のつまみ。並びは Ts808Node::set_param の番号と合わせる
pub const TS808_PARAMS: &[ParamSpec] = &[
    dial("drive", "OVERDRIVE", 0.5),
    dial("tone", "TONE", 0.5),
    dial("level", "LEVEL", 0.7),
];

/// Jan Ray のつまみ。並びは JanRayNode::set_param の番号と合わせる
pub const JANRAY_PARAMS: &[ParamSpec] = &[
    dial("volume", "VOLUME", 0.1),
    dial("treble", "TREBLE", 0.5),
    dial("bass", "BASS", 0.5),
    dial("gain", "GAIN", 0.5),
];

const fn xotic_params(vol_default: f64) -> [ParamSpec; 4] {
    [
        dial("gain", "GAIN", 0.5),
        dial("treble", "TREBLE", 0.5),
        dial("volume", "VOLUME", vol_default),
        dial("bass", "BASS", 0.5),
    ]
}

/// Xotic 3 兄弟のつまみ。並びは XoticNode::set_param の番号と合わせる
pub const ACBOOSTER_PARAMS: &[ParamSpec] = &xotic_params(0.15);
pub const RCBOOSTER_PARAMS: &[ParamSpec] = &xotic_params(0.15);
pub const BBPREAMP_PARAMS: &[ParamSpec] = &xotic_params(0.5);

/// Virtues Stella（推定）のつまみ。並びは StellaNode::set_param の番号と合わせる（実機表記・左上から時計/行順）
pub const STELLA_PARAMS: &[ParamSpec] = &[
    dial("volume", "Volume", 0.35),
    dial("gain", "Gain", 0.5),
    dial("treble", "Treble", 0.5),
    dial("bass", "Bass", 0.5),
];

/// スプリングリバーブのつまみ。並びは SpringNode::set_param の番号と合わせる（Fender 6G15 の並び）
pub const SPRING_PARAMS: &[ParamSpec] = &[
    dial("dwell", "DWELL", 0.5),
    dial("mix", "MIX", 0.35),
    dial("tone", "TONE", 0.6),
];

/// Virtues monica（推定）のつまみと上面トリム。並びは MonicaNode::set_param の番号と合わせる
pub const MONICA_PARAMS: &[ParamSpec] = &[
    dial("volume", "Volume", 0.55),
    dial("tone", "Tone", 0.5),
    dial("gain", "Gain", 0.5),
    spec(
        "low_boost",
        "Low Boost",
        "",
        (0.0, 1.0, 0.5),
        Scale::Linear,
        Display::Dial,
        true,
    ),
];

/// Zendrive のつまみ。並びは ZendriveNode::set_param の番号と合わせる（実機表記）
pub const ZENDRIVE_PARAMS: &[ParamSpec] = &[
    dial("volume", "Volume", 0.1),
    dial("gain", "Gain", 0.5),
    dial("tone", "Tone", 0.5),
    dial("voice", "Voice", 0.5),
];

/// Dumbloid Special のつまみとスイッチ。並びは DumbloidNode::set_param の番号と合わせる
pub const DUMBLOID_PARAMS: &[ParamSpec] = &[
    dial("volume", "Volume", 0.025),
    dial("drive", "Drive", 0.5),
    dial("tone", "Tone", 0.5),
    dial("accent", "Accent", 0.5),
    switch("jazz", "JAZZ"),
];

/// Octavia のつまみ。並びは OctaviaNode::set_param の番号と合わせる（実機表記・左から BOOST・VOLUME）
pub const OCTAVIA_PARAMS: &[ParamSpec] =
    &[dial("boost", "BOOST", 0.5), dial("volume", "VOLUME", 0.5)];

/// リバーブのつまみ。並びは ReverbNode::set_param の番号と合わせる
pub const REVERB_PARAMS: &[ParamSpec] = &[
    spec(
        "decay",
        "長さ",
        "s",
        (0.3, 10.0, 2.5),
        Scale::Log,
        Display::Value,
        false,
    ),
    dial("tone", "明るさ", 0.5),
    dial("mix", "ミックス", 0.25),
];

/// ディレイのつまみ。並びは DelayNode::set_param の番号と合わせる
pub const DELAY_PARAMS: &[ParamSpec] = &[
    spec(
        "time",
        "時間",
        "ms",
        (20.0, 2000.0, 400.0),
        Scale::Log,
        Display::Value,
        false,
    ),
    dial("feedback", "繰り返し", 0.37),
    dial("tone", "トーン", 0.5),
    dial("mix", "ミックス", 0.3),
];

/// DM-2 のつまみ。並びは Dm2Node::set_param の番号と合わせる
pub const DM2_PARAMS: &[ParamSpec] = &[
    dial("repeat_rate", "REPEAT RATE", 0.35),
    dial("echo", "ECHO", 0.5),
    dial("intensity", "INTENSITY", 0.35),
];

#[derive(Clone, Debug, Serialize)]
pub struct Preset {
    pub label: String,
    pub values: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Genre {
    pub id: &'static str,
    pub name: &'static str,
}

/// 追加の一覧に出すジャンル（並び順）
pub const GENRES: &[Genre] = &[
    Genre {
        id: "io",
        name: "入出力",
    },
    Genre {
        id: "drive",
        name: "歪み",
    },
    Genre {
        id: "amp",
        name: "アンプ",
    },
    Genre {
        id: "cab",
        name: "キャビネット",
    },
    Genre {
        id: "space",
        name: "空間系",
    },
    Genre {
        id: "routing",
        name: "ルーティング",
    },
];

#[derive(Clone, Debug, Serialize)]
pub struct Product {
    pub id: String,
    pub genre: &'static str,
    pub name: String,
    pub subtitle: String,
    pub params: &'static [ParamSpec],
    pub presets: Vec<Preset>,
}

/// ノードの部品を作るのに要る、起動時に読み込んだもの
pub struct Resources {
    pub nams: Vec<NamModel>,
    pub irs: Vec<Arc<Ir>>,
}

fn preset(label: &str, values: &[(&str, f64)]) -> Preset {
    Preset {
        label: label.to_string(),
        values: values.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
    }
}

impl Resources {
    fn create_xotic(variant: XoticVariant, max_block: usize) -> Box<dyn NodeDsp> {
        let mut pedal = Box::new(XoticPedal::new(variant, BASE_RATE as f64, max_block));
        let knobs = variant.default_knobs();
        pedal.set_knobs(knobs);
        pedal.jump_to_target();
        Box::new(XoticNode { pedal, knobs })
    }

    /// 製品の一覧
    pub fn catalog(&self) -> Vec<Product> {
        let mut list = vec![
            Product {
                id: "input".into(),
                genre: "io",
                name: "入力".into(),
                subtitle: "WAV の音源か、オーディオインターフェースの入力チャンネル".into(),
                params: INPUT_PARAMS,
                presets: vec![],
            },
            Product {
                id: "output".into(),
                genre: "io",
                name: "出力".into(),
                subtitle:
                    "ブラウザか、オーディオインターフェースの出力チャンネル · マスター・リミッター"
                        .into(),
                params: OUTPUT_PARAMS,
                presets: vec![],
            },
            Product {
                id: "bd2".into(),
                genre: "drive",
                name: "BD-2".into(),
                subtitle: "BOSS Blues Driver · WDF 回路モデル".into(),
                params: BD2_PARAMS,
                // 改造の候補。ダイオードは Vf(1mA) がそれらしくなる値（docs/bd2-model.md）
                presets: vec![
                    preset("C15 18nF（純正）", &[("tone_cap_nf", 18.0)]),
                    preset("C15 33nF", &[("tone_cap_nf", 33.0)]),
                    preset("C15 68nF", &[("tone_cap_nf", 68.0)]),
                    preset("C15 86nF（Phat）", &[("tone_cap_nf", 86.0)]),
                    preset("C15 100nF", &[("tone_cap_nf", 100.0)]),
                    preset(
                        "1SS133（純正）",
                        &[("diode_is", 2.52e-9), ("diode_n", 1.752)],
                    ),
                    preset("ゲルマ 1N34A", &[("diode_is", 1.4e-7), ("diode_n", 1.3)]),
                    preset("ショットキー", &[("diode_is", 4e-10), ("diode_n", 1.05)]),
                    preset("赤色 LED", &[("diode_is", 5e-18), ("diode_n", 2.0)]),
                    preset("J201（純正）", &[("jfet_idss", 0.6), ("jfet_vp", 0.8)]),
                    preset("2SK184-GR", &[("jfet_idss", 4.0), ("jfet_vp", 0.7)]),
                    preset("2N5457", &[("jfet_idss", 3.0), ("jfet_vp", 1.8)]),
                ],
            },
            Product {
                id: "ts808".into(),
                genre: "drive",
                name: "TS808".into(),
                subtitle: "Ibanez Tube Screamer · DK 法の回路モデル".into(),
                params: TS808_PARAMS,
                presets: vec![],
            },
            Product {
                id: "janray".into(),
                genre: "drive",
                name: "Jan Ray".into(),
                subtitle: "Vemuram · DK 法の回路モデル".into(),
                params: JANRAY_PARAMS,
                presets: vec![],
            },
            Product {
                id: "acbooster".into(),
                genre: "drive",
                name: "AC Booster".into(),
                subtitle: "Xotic · DK 法の回路モデル".into(),
                params: ACBOOSTER_PARAMS,
                presets: vec![],
            },
            Product {
                id: "rcbooster".into(),
                genre: "drive",
                name: "RC Booster".into(),
                subtitle: "Xotic · DK 法の回路モデル".into(),
                params: RCBOOSTER_PARAMS,
                presets: vec![],
            },
            Product {
                id: "bbpreamp".into(),
                genre: "drive",
                name: "BB Preamp".into(),
                subtitle: "Xotic · DK 法の回路モデル".into(),
                params: BBPREAMP_PARAMS,
                presets: vec![],
            },
            Product {
                id: "stella".into(),
                genre: "drive",
                name: "Stella（推定）".into(),
                subtitle: "Virtues Stella を想定した推定回路・RAT 系".into(),
                params: STELLA_PARAMS,
                presets: vec![],
            },
            Product {
                id: "monica".into(),
                genre: "drive",
                name: "monica（推定）".into(),
                subtitle: "Virtues monica を想定した推定回路".into(),
                params: MONICA_PARAMS,
                presets: vec![],
            },
            Product {
                id: "zendrive".into(),
                genre: "drive",
                name: "Zendrive".into(),
                subtitle: "Hermida Audio · DK 法の回路モデル".into(),
                params: ZENDRIVE_PARAMS,
                presets: vec![],
            },
            Product {
                id: "dumbloid".into(),
                genre: "drive",
                name: "Dumbloid Special".into(),
                subtitle: "Shin's Music · 互換基板の回路モデル".into(),
                params: DUMBLOID_PARAMS,
                presets: vec![],
            },
            Product {
                id: "octavia".into(),
                genre: "drive",
                name: "Octavia".into(),
                subtitle: "Tycobrahe 系 · オクターブファズの回路モデル".into(),
                params: OCTAVIA_PARAMS,
                presets: vec![],
            },
        ];
        for m in &self.nams {
            list.push(Product {
                id: format!("nam:{}", m.name),
                genre: "amp",
                name: m.name.clone(),
                subtitle: format!("NAM（{}）", m.info.architecture),
                params: NAM_PARAMS,
                presets: vec![],
            });
        }
        list.push(Product {
            id: "deluxe".into(),
            genre: "amp",
            name: "Deluxe Reverb（実験的）".into(),
            subtitle: "AB763 Normal ch · 真空管回路モデル".into(),
            params: DELUXE_PARAMS,
            presets: vec![],
        });
        for ir in &self.irs {
            list.push(Product {
                id: format!("ir:{}", ir.name),
                genre: "cab",
                name: ir.name.clone(),
                subtitle: "IR".into(),
                params: &[],
                presets: vec![],
            });
        }
        list.push(Product {
            id: "cab_eq".into(),
            genre: "cab",
            name: "簡易キャビ".into(),
            subtitle: "EQ で近似した 1x12".into(),
            params: &[],
            presets: vec![],
        });
        list.push(Product {
            id: "reverb".into(),
            genre: "space",
            name: "リバーブ".into(),
            subtitle: "zita-rev1 · 8 本の遅延線の FDN".into(),
            params: REVERB_PARAMS,
            presets: vec![],
        });
        list.push(Product {
            id: "spring".into(),
            genre: "space",
            name: "スプリングリバーブ".into(),
            subtitle: "Fender タンク風 · ばねの物理モデル".into(),
            params: SPRING_PARAMS,
            presets: vec![],
        });
        list.push(Product {
            id: "delay".into(),
            genre: "space",
            name: "ディレイ".into(),
            subtitle: "最大 2 秒 · 繰り返すたびに高域が落ちる".into(),
            params: DELAY_PARAMS,
            presets: vec![],
        });
        list.push(Product {
            id: "dm2".into(),
            genre: "space",
            name: "DM-2".into(),
            subtitle: "BOSS Delay · BBD アナログディレイの回路モデル".into(),
            params: DM2_PARAMS,
            presets: vec![],
        });
        list.push(Product {
            id: "switcher".into(),
            genre: "routing",
            name: "ループスイッチャー".into(),
            subtitle: "4 ループ · SEND と RETURN の間にペダルを挟み、踏んだループだけ通す".into(),
            params: SWITCHER_PARAMS,
            presets: vec![],
        });
        list
    }

    /// 製品の ParamSpec（知らない製品なら None）
    pub fn params_of(&self, kind: &str) -> Option<&'static [ParamSpec]> {
        Some(match kind {
            "input" => INPUT_PARAMS,
            "output" => OUTPUT_PARAMS,
            "bd2" => BD2_PARAMS,
            "deluxe" => DELUXE_PARAMS,
            "ts808" => TS808_PARAMS,
            "janray" => JANRAY_PARAMS,
            "acbooster" => ACBOOSTER_PARAMS,
            "rcbooster" => RCBOOSTER_PARAMS,
            "bbpreamp" => BBPREAMP_PARAMS,
            "stella" => STELLA_PARAMS,
            "monica" => MONICA_PARAMS,
            "zendrive" => ZENDRIVE_PARAMS,
            "dumbloid" => DUMBLOID_PARAMS,
            "octavia" => OCTAVIA_PARAMS,
            "cab_eq" => &[],
            "reverb" => REVERB_PARAMS,
            "spring" => SPRING_PARAMS,
            "delay" => DELAY_PARAMS,
            "dm2" => DM2_PARAMS,
            "switcher" => SWITCHER_PARAMS,
            k => {
                if let Some(name) = k.strip_prefix("nam:") {
                    self.nams.iter().find(|m| m.name == name)?;
                    NAM_PARAMS
                } else {
                    let name = k.strip_prefix("ir:")?;
                    self.irs.iter().find(|ir| ir.name == name)?;
                    &[]
                }
            }
        })
    }

    /// 部品を作る（重いものもあるので制御スレッドで呼ぶ）。知らない製品なら None
    pub fn create(&self, kind: &str, max_block: usize) -> Option<Box<dyn NodeDsp>> {
        Some(match kind {
            "bd2" => Box::new(Bd2Node {
                bd2: Bd2::new(max_block),
            }),
            "deluxe" => {
                let fs = BASE_RATE as f64;
                let mut amp = Box::new(Deluxe::new(fs, max_block));
                let knobs = DeluxeKnobs {
                    volume: DELUXE_PARAMS[0].default,
                    treble: DELUXE_PARAMS[1].default,
                    bass: DELUXE_PARAMS[2].default,
                };
                amp.set_knobs(knobs);
                amp.preroll(AMP_PREROLL_SEC, fs);
                Box::new(DeluxeNode { amp, knobs })
            }
            "ts808" => {
                let mut ts = Box::new(Ts808::new(BASE_RATE as f64, max_block));
                let knobs = Ts808Knobs {
                    drive: TS808_PARAMS[0].default,
                    tone: TS808_PARAMS[1].default,
                    level: TS808_PARAMS[2].default,
                };
                ts.set_knobs(knobs);
                ts.jump_to_target();
                Box::new(Ts808Node { ts, knobs })
            }
            "janray" => {
                let mut jr = Box::new(JanRay::new(BASE_RATE as f64, max_block));
                let knobs = JanRayKnobs {
                    volume: JANRAY_PARAMS[0].default,
                    treble: JANRAY_PARAMS[1].default,
                    bass: JANRAY_PARAMS[2].default,
                    gain: JANRAY_PARAMS[3].default,
                };
                jr.set_knobs(knobs);
                jr.jump_to_target();
                Box::new(JanRayNode { jr, knobs })
            }
            "acbooster" => Self::create_xotic(XoticVariant::AcBooster, max_block),
            "rcbooster" => Self::create_xotic(XoticVariant::RcBooster, max_block),
            "bbpreamp" => Self::create_xotic(XoticVariant::BbPreamp, max_block),
            "stella" => {
                let mut st = Box::new(Stella::new(BASE_RATE as f64, max_block));
                let knobs = StellaKnobs {
                    volume: STELLA_PARAMS[0].default,
                    gain: STELLA_PARAMS[1].default,
                    treble: STELLA_PARAMS[2].default,
                    bass: STELLA_PARAMS[3].default,
                };
                st.set_knobs(knobs);
                st.jump_to_target();
                Box::new(StellaNode { st, knobs })
            }
            "monica" => {
                let mut mn = Box::new(Monica::new(BASE_RATE as f64, max_block));
                let knobs = MonicaKnobs {
                    volume: MONICA_PARAMS[0].default,
                    tone: MONICA_PARAMS[1].default,
                    gain: MONICA_PARAMS[2].default,
                    low_boost: MONICA_PARAMS[3].default,
                };
                mn.set_knobs(knobs);
                mn.jump_to_target();
                Box::new(MonicaNode { mn, knobs })
            }
            "zendrive" => {
                let mut zd = Box::new(Zendrive::new(BASE_RATE as f64, max_block));
                let knobs = ZendriveKnobs {
                    volume: ZENDRIVE_PARAMS[0].default,
                    gain: ZENDRIVE_PARAMS[1].default,
                    tone: ZENDRIVE_PARAMS[2].default,
                    voice: ZENDRIVE_PARAMS[3].default,
                };
                zd.set_knobs(knobs);
                zd.jump_to_target();
                Box::new(ZendriveNode { zd, knobs })
            }
            "dumbloid" => {
                let mut dm = Box::new(Dumbloid::new(BASE_RATE as f64, max_block));
                let knobs = DumbloidKnobs {
                    volume: DUMBLOID_PARAMS[0].default,
                    drive: DUMBLOID_PARAMS[1].default,
                    tone: DUMBLOID_PARAMS[2].default,
                    accent: DUMBLOID_PARAMS[3].default,
                    jazz: DUMBLOID_PARAMS[4].default >= 0.5,
                };
                dm.set_knobs(knobs);
                dm.jump_to_target();
                Box::new(DumbloidNode { dm, knobs })
            }
            "octavia" => {
                let mut oct = Box::new(Octavia::new(BASE_RATE as f64, max_block));
                let knobs = OctaviaKnobs {
                    boost: OCTAVIA_PARAMS[0].default,
                    volume: OCTAVIA_PARAMS[1].default,
                };
                oct.set_knobs(knobs);
                oct.jump_to_target();
                Box::new(OctaviaNode { oct, knobs })
            }
            "cab_eq" => {
                let mut cab = Box::new(Cab::new());
                cab.init(BASE_RATE as i32);
                Box::new(CabEqNode { cab })
            }
            "reverb" => {
                // SAFETY: Reverb は Faust が生成した数値だけの構造体。init で全部の欄を設定する
                let mut dsp: Box<Reverb> = unsafe { boxed_zeroed() };
                dsp.init(BASE_RATE as i32);
                let mut map = ParamMap::default();
                Reverb::build_user_interface_static(&mut map);
                Box::new(ReverbNode {
                    idx: ["decay", "tone", "mix"].map(|n| map.index(n)),
                    dsp,
                })
            }
            "spring" => {
                let mut dsp = Box::new(Spring::new(BASE_RATE as f64));
                let knobs = SpringKnobs {
                    dwell: SPRING_PARAMS[0].default,
                    mix: SPRING_PARAMS[1].default,
                    tone: SPRING_PARAMS[2].default,
                };
                dsp.set_knobs(knobs);
                dsp.jump_to_target();
                Box::new(SpringNode { dsp, knobs })
            }
            "delay" => {
                // SAFETY: Delay は Faust が生成した数値だけの構造体。init で全部の欄を設定する
                let mut dsp: Box<Delay> = unsafe { boxed_zeroed() };
                dsp.init(BASE_RATE as i32);
                let mut map = ParamMap::default();
                Delay::build_user_interface_static(&mut map);
                Box::new(DelayNode {
                    idx: ["time", "feedback", "tone", "mix"].map(|n| map.index(n)),
                    dsp,
                })
            }
            "dm2" => {
                let mut dm2 = Box::new(Dm2::new(BASE_RATE as f64, max_block));
                let knobs = Dm2Knobs {
                    repeat_rate: DM2_PARAMS[0].default,
                    echo: DM2_PARAMS[1].default,
                    intensity: DM2_PARAMS[2].default,
                };
                dm2.set_knobs(knobs);
                dm2.jump_to_target();
                Box::new(Dm2Node { dm2, knobs })
            }
            k => {
                if let Some(name) = k.strip_prefix("nam:") {
                    let m = self.nams.iter().find(|m| m.name == name)?;
                    Box::new(NamNode {
                        model: m.clone(),
                        in_gain: 1.0,
                        out_gain: 1.0,
                        x: vec![0.0; max_block],
                        y: vec![0.0; max_block],
                    })
                } else {
                    let name = k.strip_prefix("ir:")?;
                    let ir = self.irs.iter().find(|ir| ir.name == name)?;
                    let conv = Convolver::new(vec![ir.clone()]).ok()?;
                    Box::new(IrNode { conv })
                }
            }
        })
    }
}

fn db_to_lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// 製品が見つからないノード。無音を出す（気づけるように）
pub struct Missing;

impl NodeDsp for Missing {
    fn set_param(&mut self, _: usize, _: f64) {}
    fn process(&mut self, _: &[f64], output: &mut [f64]) {
        output.fill(0.0);
    }
}

struct Bd2Node {
    bd2: Bd2,
}

impl NodeDsp for Bd2Node {
    fn set_param(&mut self, idx: usize, v: f64) {
        let (p, scale) = match idx {
            0 => (Bd2Param::Gain, 1.0),
            1 => (Bd2Param::Tone, 1.0),
            2 => (Bd2Param::Level, 1.0),
            3 => (Bd2Param::ToneCapNf, 1.0),
            4 => (Bd2Param::DiodeIs, 1.0),
            5 => (Bd2Param::DiodeN, 1.0),
            6 => (Bd2Param::JfetIdss, 1e-3),
            7 => (Bd2Param::JfetVp, 1.0),
            _ => return,
        };
        self.bd2.set(p, v * scale);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.bd2.process(input, output);
    }
}

struct NamNode {
    model: NamModel,
    in_gain: f64,
    out_gain: f64,
    x: Vec<f32>,
    y: Vec<f32>,
}

impl NodeDsp for NamNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.in_gain = db_to_lin(v),
            1 => self.out_gain = db_to_lin(v),
            _ => {}
        }
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        let n = input.len();
        let g = self.in_gain / self.model.volts_per_fs();
        for (a, b) in self.x[..n].iter_mut().zip(input) {
            *a = (b * g) as f32;
        }
        self.model.process(&self.x[..n], &mut self.y[..n]);
        let g = self.out_gain * self.model.loudness_gain();
        for (a, b) in output.iter_mut().zip(&self.y[..n]) {
            *a = *b as f64 * g;
        }
    }
}

struct DeluxeNode {
    amp: Box<Deluxe>,
    knobs: DeluxeKnobs,
}

impl NodeDsp for DeluxeNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.volume = v,
            1 => self.knobs.treble = v,
            2 => self.knobs.bass = v,
            _ => return,
        }
        self.amp.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.amp.process(input, output);
        for v in output.iter_mut() {
            *v /= AMP_VOLTS_PER_FS;
        }
    }

    fn failures(&self) -> u64 {
        self.amp.newton_failures()
    }
}

struct Ts808Node {
    ts: Box<Ts808>,
    knobs: Ts808Knobs,
}

impl NodeDsp for Ts808Node {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.drive = v,
            1 => self.knobs.tone = v,
            2 => self.knobs.level = v,
            _ => return,
        }
        self.ts.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.ts.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.ts.newton_failures()
    }
}

struct JanRayNode {
    jr: Box<JanRay>,
    knobs: JanRayKnobs,
}

impl NodeDsp for JanRayNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.volume = v,
            1 => self.knobs.treble = v,
            2 => self.knobs.bass = v,
            3 => self.knobs.gain = v,
            _ => return,
        }
        self.jr.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.jr.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.jr.newton_failures()
    }
}

struct XoticNode {
    pedal: Box<XoticPedal>,
    knobs: XoticKnobs,
}

impl NodeDsp for XoticNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.gain = v,
            1 => self.knobs.treble = v,
            2 => self.knobs.volume = v,
            3 => self.knobs.bass = v,
            _ => return,
        }
        self.pedal.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.pedal.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.pedal.newton_failures()
    }
}

struct StellaNode {
    st: Box<Stella>,
    knobs: StellaKnobs,
}

impl NodeDsp for StellaNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.volume = v,
            1 => self.knobs.gain = v,
            2 => self.knobs.treble = v,
            3 => self.knobs.bass = v,
            _ => return,
        }
        self.st.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.st.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.st.newton_failures()
    }
}

struct MonicaNode {
    mn: Box<Monica>,
    knobs: MonicaKnobs,
}

impl NodeDsp for MonicaNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.volume = v,
            1 => self.knobs.tone = v,
            2 => self.knobs.gain = v,
            3 => self.knobs.low_boost = v,
            _ => return,
        }
        self.mn.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.mn.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.mn.newton_failures()
    }
}

struct ZendriveNode {
    zd: Box<Zendrive>,
    knobs: ZendriveKnobs,
}

impl NodeDsp for ZendriveNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.volume = v,
            1 => self.knobs.gain = v,
            2 => self.knobs.tone = v,
            3 => self.knobs.voice = v,
            _ => return,
        }
        self.zd.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.zd.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.zd.newton_failures()
    }
}

struct DumbloidNode {
    dm: Box<Dumbloid>,
    knobs: DumbloidKnobs,
}

impl NodeDsp for DumbloidNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.volume = v,
            1 => self.knobs.drive = v,
            2 => self.knobs.tone = v,
            3 => self.knobs.accent = v,
            4 => self.knobs.jazz = v >= 0.5,
            _ => return,
        }
        self.dm.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.dm.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.dm.newton_failures()
    }
}

struct OctaviaNode {
    oct: Box<Octavia>,
    knobs: OctaviaKnobs,
}

impl NodeDsp for OctaviaNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.boost = v,
            1 => self.knobs.volume = v,
            _ => return,
        }
        self.oct.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.oct.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.oct.newton_failures()
    }
}

struct IrNode {
    conv: Convolver,
}

impl NodeDsp for IrNode {
    fn set_param(&mut self, _: usize, _: f64) {}
    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.conv.process(input, output);
    }
}

struct CabEqNode {
    cab: Box<Cab>,
}

impl NodeDsp for CabEqNode {
    fn set_param(&mut self, _: usize, _: f64) {}
    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.cab.compute(input.len(), &[input], &mut [output]);
    }
}

struct ReverbNode {
    dsp: Box<Reverb>,
    /// REVERB_PARAMS の並びに対応する Faust のつまみ
    idx: [ParamIndex; 3],
}

impl NodeDsp for ReverbNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        if let Some(p) = self.idx.get(idx) {
            self.dsp.set_param(*p, v);
        }
    }
    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.dsp.compute(input.len(), &[input], &mut [output]);
    }
}

struct SpringNode {
    dsp: Box<Spring>,
    knobs: SpringKnobs,
}

impl NodeDsp for SpringNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.dwell = v,
            1 => self.knobs.mix = v,
            2 => self.knobs.tone = v,
            _ => return,
        }
        self.dsp.set_knobs(self.knobs);
    }
    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.dsp.process(input, output);
    }
}

struct DelayNode {
    dsp: Box<Delay>,
    /// DELAY_PARAMS の並びに対応する Faust のつまみ
    idx: [ParamIndex; 4],
}

impl NodeDsp for DelayNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        let Some(p) = self.idx.get(idx) else { return };
        // 繰り返しは 0〜1 のつまみを 0〜0.95 にする（1 にすると止まらなくなる）
        let v = if idx == 1 { v * 0.95 } else { v };
        self.dsp.set_param(*p, v);
    }
    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.dsp.compute(input.len(), &[input], &mut [output]);
    }
}

struct Dm2Node {
    dm2: Box<Dm2>,
    knobs: Dm2Knobs,
}

impl NodeDsp for Dm2Node {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.repeat_rate = v,
            1 => self.knobs.echo = v,
            2 => self.knobs.intensity = v,
            _ => return,
        }
        self.dm2.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.dm2.process(input, output);
    }
}
