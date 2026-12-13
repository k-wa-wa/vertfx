//! HTTP / WebSocket サーバー。
//! - GET /            Web UI（バイナリに埋め込んだ web/dist）
//! - GET /api/state   全状態（JSON）
//! - GET /ws          WebSocket。サーバーからは音（バイナリ）と状態（JSON テキスト）を送り、
//!   ブラウザからは操作（JSON テキスト）を受ける

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::Result;
use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use rust_embed::RustEmbed;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::dsp::bd2::BASE_RATE;
use crate::dsp::nodes::GENRES;
use crate::engine::Shared;
use crate::graph::{CableSpec, INPUT, NO_INTERFACE, NodeLink, parse_channel};
use crate::output::{AudioManager, AudioPacket, DeviceInfo, FRAME_SAMPLES};

#[derive(RustEmbed)]
#[folder = "web/dist"]
struct Assets;

pub struct App {
    pub shared: Arc<Shared>,
    pub audio: AudioManager,
    pub audio_tx: broadcast::Sender<Arc<AudioPacket>>,
    /// 全クライアントへ配る JSON（状態の変化と、定期的な計測値）
    pub events_tx: broadcast::Sender<String>,
    /// 起動時に列挙したインターフェース（ALSA の列挙は遅く、ログも出すので毎回はしない）
    pub devices: Vec<DeviceInfo>,
}

pub async fn serve(app: Arc<App>, addr: SocketAddr) -> Result<()> {
    tokio::spawn(status_loop(app.clone()));
    let router = Router::new()
        .route("/api/state", get(api_state))
        .route("/api/samples/{id}/original", get(api_sample_original))
        .route("/ws", get(ws_handler))
        .fallback(static_handler)
        .with_state(app);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("http://{addr}/ で待ち受ける");
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("終了する");
}

async fn static_handler(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    match Assets::get(path) {
        Some(file) => {
            let mime = mime_guess::from_path(path).first_or_octet_stream();
            let cache = if path == "index.html" {
                "no-cache"
            } else {
                "public, max-age=31536000, immutable"
            };
            (
                [
                    (header::CONTENT_TYPE, mime.as_ref().to_string()),
                    (header::CACHE_CONTROL, cache.to_string()),
                ],
                file.data,
            )
                .into_response()
        }
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

fn state_json(app: &App) -> Value {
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
    json!({
        "t": "state",
        "catalog": {
            "genres": GENRES,
            "products": sh.graph.resources().catalog(),
        },
        "graph": sh.graph.view(),
        "samples": samples,
        "devices": app.devices,
        "interface": app.audio.current(),
        "buffer_size": app.audio.buffer_size(),
        "audio": { "sample_rate": BASE_RATE, "channels": 1, "frame_samples": FRAME_SAMPLES, "format": "s16le", "header_bytes": 4 },
    })
}

/// 元の WAV ファイルをそのまま返す（ブラウザの標準プレーヤーで聴き比べるため）
async fn api_sample_original(State(app): State<Arc<App>>, Path(id): Path<usize>) -> Response {
    let Some(sample) = app.shared.graph.samples().get(id) else {
        return (StatusCode::NOT_FOUND, "no such sample").into_response();
    };
    let path = sample.path.clone();
    match tokio::task::spawn_blocking(move || std::fs::read(path)).await {
        Ok(Ok(bytes)) => ([(header::CONTENT_TYPE, "audio/wav")], bytes).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, format!("読めない: {e}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_state(State(app): State<Arc<App>>) -> Json<Value> {
    Json(state_json(&app))
}

/// 計測値を 10Hz で全クライアントに配る
async fn status_loop(app: Arc<App>) {
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut last_amp_failures = 0u64;
    let mut last_underruns = 0u64;
    let mut tick_count = 0u64;
    loop {
        tick.tick().await;
        if app.events_tx.receiver_count() == 0 {
            continue;
        }
        let sh = &app.shared;
        let m = &sh.meters;
        // 前回の配信からの増分（エンジンが作り直されて累計が減ったときは今の値）
        let fails = m.amp_failures.load(Ordering::Relaxed);
        let amp_failures = fails.checked_sub(last_amp_failures).unwrap_or(fails);
        last_amp_failures = fails;
        let underruns = m.input_underruns.load(Ordering::Relaxed);
        let input_underruns = underruns.saturating_sub(last_underruns);
        last_underruns = underruns;
        let node_loads = sh.graph.take_loads();
        let node_meters = sh.graph.take_meters();
        tick_count += 1;
        if tick_count.is_multiple_of(10) {
            sh.graph.save_if_dirty();
        }
        let msg = json!({
            "t": "status",
            "dsp_load": m.dsp_load.take(0.0),
            "amp_failures": amp_failures,
            "input_underruns": input_underruns,
            "node_loads": node_loads,
            "node_meters": node_meters,
            "clients": app.audio_tx.receiver_count(),
        });
        let _ = app.events_tx.send(msg.to_string());
    }
}

async fn ws_handler(ws: WebSocketUpgrade, State(app): State<Arc<App>>) -> Response {
    ws.on_upgrade(move |socket| handle_socket(socket, app))
}

#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum Command {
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
    Play {
        id: Option<String>,
        playing: bool,
    },
    Loop {
        id: String,
        start: f64,
        end: f64,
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
}

async fn handle_socket(socket: WebSocket, app: Arc<App>) {
    let (mut sink, mut stream) = socket.split();
    let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<Message>(256);

    // 送信: 1本のタスクにまとめる
    let send_task = tokio::spawn(async move {
        while let Some(m) = out_rx.recv().await {
            if sink.send(m).await.is_err() {
                break;
            }
        }
    });

    let _ = out_tx
        .send(Message::Text(state_json(&app).to_string().into()))
        .await;

    // 状態の配信
    let mut events_rx = app.events_tx.subscribe();
    let ev_tx = out_tx.clone();
    let events_task = tokio::spawn(async move {
        loop {
            match events_rx.recv().await {
                Ok(s) => {
                    if ev_tx.send(Message::Text(s.into())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    });

    let mut audio_task: Option<tokio::task::JoinHandle<()>> = None;

    while let Some(Ok(msg)) = stream.next().await {
        let Message::Text(text) = msg else { continue };
        let cmd: Command = match serde_json::from_str(&text) {
            Ok(c) => c,
            Err(e) => {
                let _ = out_tx
                    .send(Message::Text(
                        json!({"t": "error", "message": format!("操作を解釈できない: {e}")})
                            .to_string()
                            .into(),
                    ))
                    .await;
                continue;
            }
        };
        match cmd {
            Command::Debug { msg } => tracing::info!("タップ: {msg}"),
            Command::Listen { on, out } => {
                if let Some(t) = audio_task.take() {
                    t.abort();
                }
                let out = out.or_else(|| app.shared.graph.browser_outputs().into_iter().next());
                if on && let Some(out) = out {
                    let mut rx = app.audio_tx.subscribe();
                    let tx = out_tx.clone();
                    audio_task = Some(tokio::spawn(async move {
                        loop {
                            match rx.recv().await {
                                Ok(p) if p.out == out => {
                                    // 送信が詰まっているときは捨てる（ブラウザ側でアンダーランとして数える）
                                    if let Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) =
                                        tx.try_send(Message::Binary(p.bytes.clone()))
                                    {
                                        break;
                                    }
                                }
                                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                                Err(_) => break,
                            }
                        }
                    }));
                }
            }
            other => {
                // ノードを作るのは重いことがある（回路モデルの空回し）ので、非同期の実行を止めないようにする
                if let Err(e) = tokio::task::block_in_place(|| apply_command(&app, other)) {
                    let _ = out_tx
                        .send(Message::Text(
                            json!({"t": "error", "message": e.to_string()})
                                .to_string()
                                .into(),
                        ))
                        .await;
                }
            }
        }
    }

    if let Some(t) = audio_task {
        t.abort();
    }
    events_task.abort();
    drop(out_tx);
    let _ = send_task.await;
}

fn send_graph(app: &App) {
    let _ = app
        .events_tx
        .send(json!({"t": "graph", "graph": app.shared.graph.view()}).to_string());
}

fn apply_command(app: &App, cmd: Command) -> Result<()> {
    let sh = &app.shared;
    match cmd {
        Command::AddNode { kind, x, y, link } => {
            let r = sh.graph.add_node_with_link(&kind, x, y, link.as_ref());
            send_graph(app);
            r?;
        }
        Command::RemoveNode { id } => {
            let r = sh.graph.remove_node(&id);
            send_graph(app);
            r?;
            sync_interface(app)?;
        }
        Command::MoveNode { id, x, y } => {
            sh.graph.move_node(&id, x, y)?;
            send_graph(app);
        }
        Command::Connect {
            from,
            to,
            from_port,
            to_port,
        } => {
            let r = sh.graph.connect_ports(&from, &from_port, &to, &to_port);
            send_graph(app);
            r?;
        }
        Command::Disconnect { id } => {
            let r = sh.graph.disconnect(&id);
            send_graph(app);
            r?;
        }
        Command::Rewire { remove, add } => {
            let r = sh.graph.rewire(&remove, &add);
            send_graph(app);
            r?;
        }
        Command::NodeParam { id, param, v } => {
            let v = sh.graph.set_param(&id, &param, v)?;
            let _ = app
                .events_tx
                .send(json!({"t": "node_param", "id": id, "param": param, "v": v}).to_string());
        }
        Command::NodeBypass { id, on } => {
            sh.graph.set_bypass(&id, on)?;
            send_graph(app);
        }
        Command::NodePort { id, port } => {
            check_port(app, &id, &port)?;
            sh.graph.set_port(&id, &port)?;
            send_graph(app);
            sync_interface(app)?;
        }
        Command::NodeSample { id, sample } => {
            sh.graph.set_sample(&id, sample)?;
            send_graph(app);
        }
        Command::Play { id, playing } => sh.graph.play(id.as_deref(), playing)?,
        Command::Loop { id, start, end } => sh.graph.set_loop(&id, start, end)?,
        Command::Seek { id, pos } => sh.graph.seek(&id, pos)?,
        Command::SetBufferSize { size } => {
            if size > crate::output::MAX_BUFFER_SIZE {
                anyhow::bail!(
                    "バッファサイズは 0〜{}（{size} を選んだ）",
                    crate::output::MAX_BUFFER_SIZE
                );
            }
            let size = sh.graph.set_buffer_size(size);
            let r = app.audio.set_buffer_size(size);
            let _ = app.events_tx.send(state_json(app).to_string());
            r?;
        }
        Command::Listen { .. } | Command::Debug { .. } => unreachable!(),
    }
    Ok(())
}

/// デバイスのチャンネルなら、そのデバイスがあり、チャンネルが範囲内かを確かめる
fn check_port(app: &App, id: &str, port: &str) -> Result<()> {
    let Some((ch, dev)) = parse_channel(port) else {
        return Ok(());
    };
    let d = app
        .devices
        .iter()
        .find(|d| d.id == dev)
        .ok_or_else(|| anyhow::anyhow!("知らないインターフェース: {dev}"))?;
    let is_input = app.shared.graph.kind_of(id).as_deref() == Some(INPUT);
    let max = if is_input { d.inputs } else { d.outputs };
    if ch == 0 || ch > max {
        anyhow::bail!("{} のチャンネルは 1〜{max}（{ch} を選んだ）", d.label);
    }
    Ok(())
}

/// 入出力の箱が使っているデバイスに合わせて、インターフェースを開き直す（変わったときだけ。エンジンを作り直すので一瞬途切れる）
fn sync_interface(app: &App) -> Result<()> {
    let want = app
        .shared
        .graph
        .required_device()
        .unwrap_or_else(|| NO_INTERFACE.to_string());
    if want == app.audio.current() {
        return Ok(());
    }
    let r = app.audio.select(&want);
    let _ = app.events_tx.send(state_json(app).to_string());
    r
}
