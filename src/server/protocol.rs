//! UI との取り決め（`Command` と `state_json`）。docs/graph.md と web/src/api.ts に対応する。

use serde::Deserialize;
use serde_json::{Value, json};
use vertfx_dsp::core::BASE_RATE;

use super::App;
use crate::audio_io::FRAME_SAMPLES;
use crate::control::{CableSpec, MidiAction, MidiTrigger, NodeLink};
use crate::midi::MidiMessage;
use crate::nodes::GENRES;

#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub(super) enum Command {
    AddNode {
        kind: String,
        x: f64,
        y: f64,
        #[serde(default)]
        link: Option<NodeLink>,
    },
    RemoveNode {
        id: String,
    },
    MoveNode {
        id: String,
        x: f64,
        y: f64,
    },
    Connect {
        from: String,
        to: String,
        /// 端子（空は普通の出力・入力。スイッチャーは send<n>・ret<n>）
        #[serde(default)]
        from_port: String,
        #[serde(default)]
        to_port: String,
    },
    Disconnect {
        id: String,
    },
    Rewire {
        #[serde(default)]
        remove: Vec<String>,
        #[serde(default)]
        add: Vec<CableSpec>,
    },
    NodeParam {
        id: String,
        param: String,
        v: f64,
    },
    NodeBypass {
        id: String,
        on: bool,
    },
    NodePort {
        id: String,
        port: String,
    },
    NodeSample {
        id: String,
        sample: usize,
    },
    Seek {
        id: String,
        pos: f64,
    },
    /// UI のタップの記録（?debug のときだけ届く）。ログに書くだけ
    Debug {
        msg: String,
    },
    /// 音を受け取るかどうかと、どのブラウザ出力を聴くか（省くと最初のブラウザ出力）
    Listen {
        on: bool,
        out: Option<String>,
    },
    /// オーディオインターフェースのバッファサイズを変える（サンプル数。0 でデバイスの既定値）
    SetBufferSize {
        size: u32,
    },
    /// パッチ単体を開く
    SelectPatch {
        patch_id: String,
    },
    /// 同じパッチ内のシーンを切り替える
    SelectScene {
        scene_id: String,
    },
    /// 曲を開き、流れの指定位置（省略時は先頭）へ移る
    SelectSong {
        song_id: String,
        #[serde(default)]
        flow_index: Option<usize>,
    },
    /// 開いている曲の流れの指定位置へ移る
    SelectFlowIndex {
        flow_index: usize,
    },
    /// シーンを前後に進める（delta: -1 / +1）
    StepScene {
        delta: isize,
    },
    /// 曲を前後に進める（delta: -1 / +1）
    StepSong {
        delta: isize,
    },
    CreatePatch {
        name: String,
    },
    DuplicatePatch {
        patch_id: String,
        #[serde(default)]
        name: Option<String>,
    },
    RenamePatch {
        patch_id: String,
        name: String,
    },
    DeletePatch {
        patch_id: String,
        #[serde(default)]
        force: bool,
    },
    AddScene {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        color: Option<String>,
    },
    RenameScene {
        scene_id: String,
        name: String,
    },
    SetSceneColor {
        scene_id: String,
        color: String,
    },
    ReorderScenes {
        scene_ids: Vec<String>,
    },
    DeleteScene {
        scene_id: String,
    },
    ApplySceneToAll,
    CreateSong {
        name: String,
        patch_id: String,
    },
    UpdateSong {
        song_id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        patch_id: Option<String>,
    },
    ReorderSongs {
        song_ids: Vec<String>,
    },
    DeleteSong {
        song_id: String,
    },
    SetSongFlow {
        song_id: String,
        flow: Vec<String>,
    },
    MidiLearn {
        on: bool,
        #[serde(default)]
        target_switch_id: Option<String>,
    },
    AddMidiSwitch {
        #[serde(default)]
        label: Option<String>,
        trigger: MidiTrigger,
        #[serde(default)]
        short: MidiAction,
        #[serde(default)]
        long: MidiAction,
        #[serde(default = "default_true")]
        momentary: bool,
    },
    UpdateMidiSwitch {
        id: String,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        trigger: Option<MidiTrigger>,
        #[serde(default)]
        short: Option<MidiAction>,
        #[serde(default)]
        long: Option<MidiAction>,
        #[serde(default)]
        momentary: Option<bool>,
    },
    RemoveMidiSwitch {
        id: String,
    },
    SetPatchMidiOverride {
        patch_id: String,
        switch_id: String,
        #[serde(default)]
        short: Option<MidiAction>,
        #[serde(default)]
        long: Option<MidiAction>,
    },
    /// 擬似 MIDI スイッチからの入力（ALSA MIDI と同じ経路を通す）
    MidiSim {
        message: MidiMessage,
    },
    ToggleBoost,
}

pub(super) fn state_json(app: &App) -> Value {
    let sh = &app.shared;
    let samples: Vec<Value> = sh
        .graph
        .samples()
        .iter()
        .enumerate()
        .map(|(i, s)| {
            json!({
                "id": i,
                "name": s.name,
                "duration": s.duration_sec(),
                "source_rate": s.source_rate,
                "source_channels": s.source_channels,
            })
        })
        .collect();
    let devices = app.devices.read().unwrap().clone();
    let midi = app.midi_router.lock().unwrap().status();
    let (graph, live) = sh.graph.state_views();
    json!({
        "t": "state",
        "catalog": {
            "genres": GENRES,
            "products": sh.graph.resources().catalog(),
        },
        "graph": graph,
        "live": live,
        "midi": midi,
        "samples": samples,
        "devices": devices,
        "interface": app.audio.current(),
        "interface_error": app.audio.last_error(),
        "buffer_size": app.audio.buffer_size(),
        "audio": { "sample_rate": BASE_RATE, "channels": 1, "frame_samples": FRAME_SAMPLES, "format": "s16le", "header_bytes": 4 },
    })
}

fn default_true() -> bool {
    true
}
