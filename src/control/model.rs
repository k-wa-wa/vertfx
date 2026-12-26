//! 配線（グラフ）の保存形式と基本定数（serde の型）。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const INPUT: &str = "input";
pub const OUTPUT: &str = "output";
/// 入力の port のうち、サーバーの音源を鳴らすもの
pub const WAV: &str = "wav";
/// 出力の port のうち、ブラウザへ配るもの（ON / OFF は端末ごとに持ち、サーバーは持たない）
pub const BROWSER: &str = "browser";
/// ループスイッチャー（端子は IN・OUT と、ループごとの send<n>・ret<n>）
pub const SWITCHER: &str = "switcher";
/// ルーパー（1 パッチに 1 台まで。OFF は無く、素通しにループの音を足す）
pub const LOOPER: &str = "looper";
/// オーディオインターフェースを使っていないこと
pub const NO_INTERFACE: &str = "none";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NodeDesc {
    pub id: String,
    pub kind: String,
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub bypass: bool,
    #[serde(default)]
    pub params: BTreeMap<String, f64>,
    /// 入出力の port（入力: wav / ch:<n>@<デバイスの id>、出力: browser / ch:<n>@<デバイスの id>）。エフェクトは空
    #[serde(default)]
    pub port: String,
    /// WAV の入力の音源名。それ以外は空
    #[serde(default)]
    pub sample: String,
    /// 製品が見つからない（保存はしない）
    #[serde(default, skip_serializing_if = "is_false", skip_deserializing)]
    pub missing: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Clone, Debug, Deserialize)]
pub struct CableSpec {
    pub from: String,
    pub to: String,
    /// from の出力端子。空は普通の出力（OUT）。スイッチャーのループの SEND は send1..send4
    #[serde(default)]
    pub from_port: String,
    /// to の入力端子。空は普通の入力（IN）。スイッチャーのループの RETURN は ret1..ret4
    #[serde(default)]
    pub to_port: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct NodeLink {
    pub from: Option<String>,
    #[serde(default)]
    pub from_port: String,
    pub to: Option<String>,
    #[serde(default)]
    pub to_port: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cable {
    pub id: String,
    pub from: String,
    pub to: String,
    /// from の出力端子。空は普通の出力（OUT）。スイッチャーのループの SEND は send1..send4
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub from_port: String,
    /// to の入力端子。空は普通の入力（IN）。スイッチャーのループの RETURN は ret1..ret4
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub to_port: String,
}

/// パッチを持つ前の保存の形（`graph.json`）。1 つのパッチ・1 つのシーンとして読み込む
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GraphFile {
    pub nodes: Vec<NodeDesc>,
    pub cables: Vec<Cable>,
    #[serde(default)]
    pub next_id: u64,
    /// オーディオインターフェースのバッファサイズ（サンプル数。0 でデバイスの既定値）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer_size: Option<u32>,
}

/// UI へ送る形
#[derive(Serialize)]
pub struct GraphView<'a> {
    pub nodes: &'a [NodeDesc],
    pub cables: &'a [Cable],
}

/// ブラウザ出力から配る音の受け口
pub struct Tap {
    pub id: String,
    pub ring: rtrb::Consumer<f32>,
    pub seq: u32,
    /// 作ったときのパッチの世代
    pub epoch: u64,
    /// パッチを切り替えて使わなくなった時刻
    pub retired: Option<std::time::Instant>,
}
