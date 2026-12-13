//! 各製品のつまみ・パラメータ定義（`*_PARAMS`）。

use super::{Display, ParamSpec, Scale, db, dial, spec, switch};

pub const INPUT_PARAMS: &[ParamSpec] = &[db("input_db", "入力レベル", -24.0, 18.0)];
pub const OUTPUT_PARAMS: &[ParamSpec] = &[db("master_db", "マスター", -40.0, 6.0)];
/// ループスイッチャーの各ループの ON / OFF（順番はループの番号。realtime のスイッチャーがこの順で読む）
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
