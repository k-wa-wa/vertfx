//! UI との取り決め（`Command` と `state_json`）。docs/graph.md と web/src/api.ts に対応する。

use serde::Deserialize;
use serde_json::{Value, json};
use vertfx_dsp::core::BASE_RATE;

use super::App;
use crate::audio_io::FRAME_SAMPLES;
use crate::control::{CableSpec, LiveOp, NodeLink};
use crate::midi;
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
    /// パッチ・シーン・セットリスト・スイッチの操作
    Live {
        op: LiveOp,
    },
    /// 試すための擬似スイッチ（`VERTFX_LIVE_DEMO=1` のときだけ）。bytes は MIDI のメッセージそのもの
    MidiSim {
        bytes: Vec<u8>,
    },
    /// オーディオインターフェースのバッファサイズを変える（サンプル数。0 でデバイスの既定値）
    SetBufferSize {
        size: u32,
    },
}

/// パッチ・シーン・セットリスト・位置と、MIDI の受け口の状態
pub(super) fn live_json(app: &App) -> Value {
    let mut v = app.shared.graph.live_view();
    v["midi"] = json!({
        "unavailable_reason": midi::unavailable_reason(),
        "devices": app.midi.devices(),
    });
    v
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
    json!({
        "t": "state",
        "catalog": {
            "genres": GENRES,
            "products": sh.graph.resources().catalog(),
        },
        "graph": sh.graph.view(),
        "live": live_json(app),
        "samples": samples,
        "devices": devices,
        "interface": app.audio.current(),
        "interface_error": app.audio.last_error(),
        "buffer_size": app.audio.buffer_size(),
        "save_error": sh.graph.save_error(),
        "audio": { "sample_rate": BASE_RATE, "channels": 1, "frame_samples": FRAME_SAMPLES, "format": "s16le", "header_bytes": 4 },
    })
}
