//! 配線（グラフ）・パッチ・シーン・曲・セットリスト・MIDI 設定の保存形式と基本定数（serde の型）。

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
/// オーディオインターフェースを使っていないこと
pub const NO_INTERFACE: &str = "none";

/// 保存形式のバージョン（旧 graph.json はバージョン無し）
pub const LIVE_FILE_VERSION: u32 = 2;

pub const DEFAULT_SCENE_COLOR: &str = "blue";

fn default_scene_color() -> String {
    DEFAULT_SCENE_COLOR.to_string()
}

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

/// 配線 1 枚分の保存形式（旧 graph.json 互換・パッチ内の配線）
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GraphFile {
    pub nodes: Vec<NodeDesc>,
    pub cables: Vec<Cable>,
    #[serde(default)]
    pub next_id: u64,
    /// 旧 graph.json で保存されていたバッファサイズ（読み込み時に LiveFile へ移す）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer_size: Option<u32>,
}

/// シーンが持つノードごとの ON/OFF とつまみの値
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct SceneNodeState {
    #[serde(default)]
    pub bypass: bool,
    #[serde(default)]
    pub params: BTreeMap<String, f64>,
}

/// パッチ内の 1 場面
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Scene {
    pub id: String,
    pub name: String,
    #[serde(default = "default_scene_color")]
    pub color: String,
    /// ノード id -> そのシーンでの bypass / params
    #[serde(default)]
    pub nodes: BTreeMap<String, SceneNodeState>,
}

/// MIDI スイッチが反応するメッセージ種別
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum MidiTrigger {
    Cc {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channel: Option<u8>,
        number: u8,
    },
    Pc {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channel: Option<u8>,
        program: u8,
    },
    Note {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channel: Option<u8>,
        note: u8,
    },
}

/// スイッチ（短押し / 長押し）に割り当てる機能
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum MidiAction {
    #[default]
    None,
    PrevScene,
    NextScene,
    PrevSong,
    NextSong,
    /// パッチごとのみ設定可能
    SelectScene {
        scene_id: String,
    },
    /// パッチごとのみ設定可能
    ToggleBypass {
        node_id: String,
    },
    BoostToggle,
    TapTempo,
}

impl MidiAction {
    /// パッチに依存する機能（全パッチ共通では選べない）かどうか
    pub fn is_patch_specific(&self) -> bool {
        matches!(self, Self::SelectScene { .. } | Self::ToggleBypass { .. })
    }
}

/// パッチごとの MIDI 割り当て上書き（None は全パッチ共通の設定をそのまま使う）
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MidiOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short: Option<MidiAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long: Option<MidiAction>,
}

/// MIDI スイッチ 1 つ分の定義と全パッチ共通の割り当て
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MidiSwitch {
    pub id: String,
    pub label: String,
    pub trigger: MidiTrigger,
    #[serde(default)]
    pub short: MidiAction,
    #[serde(default)]
    pub long: MidiAction,
    /// 離した信号（CC < 64 / NoteOff）を送るスイッチなら true（長押しに対応）
    #[serde(default = "default_true")]
    pub momentary: bool,
}

fn default_true() -> bool {
    true
}

/// パッチ（ボード 1 枚とシーン一覧・パッチごとの MIDI 上書き）
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Patch {
    pub id: String,
    pub name: String,
    pub graph: GraphFile,
    pub scenes: Vec<Scene>,
    #[serde(default)]
    pub next_scene_id: u64,
    #[serde(default)]
    pub midi_overrides: BTreeMap<String, MidiOverride>,
}

/// 曲（使うパッチ 1 つとシーンの流れ）
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Song {
    pub id: String,
    pub name: String,
    pub patch_id: String,
    /// シーン id の並び（同じシーンを何度でも置ける）
    #[serde(default)]
    pub flow: Vec<String>,
}

/// セットリスト（曲の並び）
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Setlist {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub song_ids: Vec<String>,
}

/// ライブ中の現在位置（全クライアント・MIDI で共有する）
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LivePosition {
    pub setlist_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song_id: Option<String>,
    #[serde(default)]
    pub flow_index: usize,
    pub patch_id: String,
    pub scene_id: String,
}

/// 新しい保存形式（複数パッチ・シーン・曲・セットリスト・MIDI 設定）
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LiveFile {
    pub version: u32,
    pub patches: Vec<Patch>,
    #[serde(default)]
    pub songs: Vec<Song>,
    #[serde(default)]
    pub setlists: Vec<Setlist>,
    pub position: LivePosition,
    #[serde(default)]
    pub midi_switches: Vec<MidiSwitch>,
    /// オーディオインターフェースのバッファサイズ（サンプル数。0 でデバイスの既定値）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer_size: Option<u32>,
    #[serde(default)]
    pub next_patch_id: u64,
    #[serde(default)]
    pub next_song_id: u64,
    #[serde(default)]
    pub next_setlist_id: u64,
    #[serde(default)]
    pub next_switch_id: u64,
}

/// UI へ送る配線（現在のパッチのグラフ）
#[derive(Serialize)]
pub struct GraphView<'a> {
    pub nodes: &'a [NodeDesc],
    pub cables: &'a [Cable],
}

/// UI へ送る各パッチの要約情報
#[derive(Clone, Debug, Serialize)]
pub struct SceneSummaryView {
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct PatchNodeSummaryView {
    pub id: String,
    pub kind: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct PatchSummaryView {
    pub id: String,
    pub name: String,
    pub scenes: Vec<SceneSummaryView>,
    pub nodes: Vec<PatchNodeSummaryView>,
    pub midi_overrides: BTreeMap<String, MidiOverride>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LiveView {
    pub patches: Vec<PatchSummaryView>,
    pub songs: Vec<Song>,
    pub setlists: Vec<Setlist>,
    pub position: LivePosition,
    pub midi_switches: Vec<MidiSwitch>,
    pub boost: bool,
    pub demo_mode: bool,
}

/// ブラウザ出力から配る音の受け口
pub struct Tap {
    pub id: String,
    pub ring: rtrb::Consumer<f32>,
    pub seq: u32,
    pub replaced_at: Option<std::time::Instant>,
}
