//! UI に出すパラメータの定義と、制御スレッドから音声スレッドへ値を渡す原子変数。

use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;

use vertfx_dsp::circuits::bd2::Bd2Param;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scale {
    Linear,
    Log,
    Toggle,
    /// 一覧から選ぶ（値は 0 始まりの番号。一覧は状態 API で別に渡す）
    Select,
}

/// アンプのつまみ
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AmpKnob {
    Volume,
    Treble,
    Bass,
}

/// パラメータの行き先
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Faust の BD-2 へ。値に `to_dsp` を掛けて渡す
    Bd2(Bd2Param),
    InputDb,
    Bypass,
    /// アンプの種類（0 = OFF、1..=N = 読み込んだ NAM、N + 1 = 回路モデル）
    AmpType,
    /// 回路モデルのつまみ
    Amp(AmpKnob),
    /// NAM の入力・出力のゲイン（dB）
    NamInputDb,
    NamOutputDb,
    Cab,
    /// キャビの種類（0 = 簡易 EQ、1 以降 = 読み込んだ IR）
    CabType,
    MasterDb,
}

#[derive(Copy, Clone, Debug, Serialize)]
pub struct ParamSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub unit: &'static str,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub scale: Scale,
    #[serde(skip)]
    pub to_dsp: f64,
    #[serde(skip)]
    pub target: Target,
}

#[allow(clippy::too_many_arguments)]
const fn p(
    id: &'static str,
    label: &'static str,
    group: &'static str,
    unit: &'static str,
    min: f64,
    max: f64,
    default: f64,
    scale: Scale,
    to_dsp: f64,
    target: Target,
) -> ParamSpec {
    ParamSpec {
        id,
        label,
        group,
        unit,
        min,
        max,
        default,
        scale,
        to_dsp,
        target,
    }
}

use Scale::*;
use Target::*;

pub const PARAMS: &[ParamSpec] = &[
    p(
        "gain",
        "GAIN",
        "bd2",
        "",
        0.0,
        1.0,
        0.5,
        Linear,
        1.0,
        Bd2(Bd2Param::Gain),
    ),
    p(
        "tone",
        "TONE",
        "bd2",
        "",
        0.0,
        1.0,
        0.5,
        Linear,
        1.0,
        Bd2(Bd2Param::Tone),
    ),
    p(
        "level",
        "LEVEL",
        "bd2",
        "",
        0.0,
        1.0,
        0.5,
        Linear,
        1.0,
        Bd2(Bd2Param::Level),
    ),
    p(
        "tone_cap_nf",
        "トーン C15",
        "mod",
        "nF",
        10.0,
        150.0,
        18.0,
        Linear,
        1.0,
        Bd2(Bd2Param::ToneCapNf),
    ),
    p(
        "diode_is",
        "ダイオード Is",
        "mod",
        "A",
        1e-20,
        1e-4,
        2.52e-9,
        Log,
        1.0,
        Bd2(Bd2Param::DiodeIs),
    ),
    p(
        "diode_n",
        "ダイオード n",
        "mod",
        "",
        1.0,
        4.0,
        1.752,
        Linear,
        1.0,
        Bd2(Bd2Param::DiodeN),
    ),
    p(
        "jfet_idss",
        "JFET IDSS",
        "mod",
        "mA",
        0.1,
        10.0,
        0.6,
        Log,
        1e-3,
        Bd2(Bd2Param::JfetIdss),
    ),
    p(
        "jfet_vp",
        "JFET |Vp|",
        "mod",
        "V",
        0.2,
        3.0,
        0.8,
        Linear,
        1.0,
        Bd2(Bd2Param::JfetVp),
    ),
    p(
        "input_db",
        "入力レベル",
        "io",
        "dB",
        -24.0,
        18.0,
        0.0,
        Linear,
        1.0,
        InputDb,
    ),
    p(
        "bypass",
        "バイパス",
        "io",
        "",
        0.0,
        1.0,
        0.0,
        Toggle,
        1.0,
        Bypass,
    ),
    p(
        "amp_type",
        "アンプの種類",
        "io",
        "",
        0.0,
        AMP_TYPE_MAX,
        0.0,
        Select,
        1.0,
        AmpType,
    ),
    p(
        "nam_input_db",
        "INPUT",
        "nam",
        "dB",
        -24.0,
        24.0,
        0.0,
        Linear,
        1.0,
        NamInputDb,
    ),
    p(
        "nam_output_db",
        "OUTPUT",
        "nam",
        "dB",
        -24.0,
        24.0,
        0.0,
        Linear,
        1.0,
        NamOutputDb,
    ),
    p(
        "amp_volume",
        "VOLUME",
        "amp",
        "",
        0.0,
        1.0,
        0.4,
        Linear,
        1.0,
        Amp(AmpKnob::Volume),
    ),
    p(
        "amp_treble",
        "TREBLE",
        "amp",
        "",
        0.0,
        1.0,
        0.6,
        Linear,
        1.0,
        Amp(AmpKnob::Treble),
    ),
    p(
        "amp_bass",
        "BASS",
        "amp",
        "",
        0.0,
        1.0,
        0.4,
        Linear,
        1.0,
        Amp(AmpKnob::Bass),
    ),
    p("cab", "キャビ", "io", "", 0.0, 1.0, 1.0, Toggle, 1.0, Cab),
    p(
        "cab_type",
        "キャビの種類",
        "io",
        "",
        0.0,
        CAB_TYPE_MAX,
        1.0,
        Select,
        1.0,
        CabType,
    ),
    p(
        "master_db",
        "マスター",
        "io",
        "dB",
        -40.0,
        6.0,
        0.0,
        Linear,
        1.0,
        MasterDb,
    ),
];

/// amp_type の上限（読み込める NAM の数の上限 + 1）
pub const AMP_TYPE_MAX: f64 = 64.0;

/// cab_type の上限（読み込める IR の数の上限 + 1）
pub const CAB_TYPE_MAX: f64 = 64.0;

pub fn find(id: &str) -> Option<usize> {
    PARAMS.iter().position(|p| p.id == id)
}

/// パラメータの現在値（f64 のビット列）。UI のスレッドが書き、音声スレッドがブロックごとに読む
pub struct SharedParams {
    values: Vec<AtomicU64>,
}

impl SharedParams {
    pub fn new() -> Self {
        Self {
            values: PARAMS
                .iter()
                .map(|p| AtomicU64::new(p.default.to_bits()))
                .collect(),
        }
    }

    pub fn get(&self, i: usize) -> f64 {
        f64::from_bits(self.values[i].load(Ordering::Relaxed))
    }

    /// 範囲外の値は丸める。丸めた後の値を返す
    pub fn set(&self, i: usize, v: f64) -> f64 {
        let spec = &PARAMS[i];
        let v = if v.is_finite() {
            v.clamp(spec.min, spec.max)
        } else {
            spec.default
        };
        let v = if spec.scale == Scale::Toggle {
            if v >= 0.5 { 1.0 } else { 0.0 }
        } else {
            v
        };
        self.values[i].store(v.to_bits(), Ordering::Relaxed);
        v
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

impl Default for SharedParams {
    fn default() -> Self {
        Self::new()
    }
}
