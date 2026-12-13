//! 配線で置けるエフェクトの部品（ノード）と、その製品の一覧（カタログ）。
//!
//! 製品は `kind` の文字列で指す: `bd2`・`nam:<モデル名>`・`deluxe`・`ir:<IR 名>`・`cab_eq`。
//! 入力（`input`）と出力（`output`）もカタログに載せるが、音の処理はエンジン（`crate::realtime`）が受け持つ。
//! 信号は f64 のモノラルで、単位はボルト（1V = デジタルのフルスケール 1.0）とする。

pub mod catalog;
pub mod impls;
pub mod params;
pub mod presets;

pub use catalog::{Product, Resources};
pub use params::*;
pub use presets::{GENRES, Genre, Preset};

use serde::Serialize;

/// 回路モデルのアンプのスピーカー端子の電圧を、デジタルに戻すときの換算（このボルトがフルスケール 1.0）
pub const AMP_VOLTS_PER_FS: f64 = 100.0;
/// 回路モデルのアンプを作ったとき、動作点を落ち着かせる時間
pub const AMP_PREROLL_SEC: f64 = 0.3;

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

/// 製品が見つからないノード。無音を出す（気づけるように）
pub struct Missing;

impl NodeDsp for Missing {
    fn set_param(&mut self, _: usize, _: f64) {}
    fn process(&mut self, _: &[f64], output: &mut [f64]) {
        output.fill(0.0);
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

pub(crate) const fn spec(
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

pub(crate) const fn dial(id: &'static str, label: &'static str, default: f64) -> ParamSpec {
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

pub(crate) const fn switch(id: &'static str, label: &'static str) -> ParamSpec {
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

pub(crate) const fn db(id: &'static str, label: &'static str, min: f64, max: f64) -> ParamSpec {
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
