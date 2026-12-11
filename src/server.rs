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
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use rust_embed::RustEmbed;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::dsp::bd2::BASE_RATE;
use crate::engine::Shared;
use crate::output::{self, FRAME_SAMPLES, OutputManager};
use crate::params::{self, PARAMS};

#[derive(RustEmbed)]
#[folder = "web/dist"]
struct Assets;

pub struct App {
    pub shared: Arc<Shared>,
    pub outputs: OutputManager,
    pub audio_tx: broadcast::Sender<Bytes>,
    /// 全クライアントへ配る JSON（状態の変化と、定期的な計測値）
    pub events_tx: broadcast::Sender<String>,
    /// 起動時に列挙した出し先（ALSA の列挙は遅く、ログも出すので毎回はしない）
    pub output_list: Vec<output::OutputInfo>,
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
    let params: Vec<Value> = PARAMS
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut v = serde_json::to_value(p).unwrap();
            v["value"] = json!(sh.params.get(i));
            v
        })
        .collect();
    let samples: Vec<Value> = sh
        .samples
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
    let cur = sh.current.load(Ordering::Relaxed);
    let len = sh.samples.get(cur).map(|s| s.frames.len()).unwrap_or(0);
    let (ls, le) = sh.loop_range(len);
    let rate = BASE_RATE as f64;
    json!({
        "t": "state",
        "params": params,
        "samples": samples,
        // cab_type の番号に対応する名前（0 は簡易 EQ）
        "cab_types": std::iter::once("簡易 EQ").chain(sh.irs.iter().map(|ir| ir.name.as_str())).collect::<Vec<_>>(),
        // amp_type の番号に対応する名前と種類（0 は OFF、最後は回路モデル）
        "amp_types": std::iter::once(json!({"name": "OFF", "kind": "off"}))
            .chain(sh.nams.iter().map(|m| json!({"name": m.name, "kind": "nam"})))
            .chain(std::iter::once(json!({"name": "回路モデル Deluxe（実験的）", "kind": "circuit"})))
            .collect::<Vec<_>>(),
        "transport": {
            "sample": cur,
            "playing": sh.playing.load(Ordering::Relaxed),
            "loop_start": ls as f64 / rate,
            "loop_end": le as f64 / rate,
        },
        "outputs": app.output_list,
        "output": app.outputs.current(),
        "audio": { "sample_rate": BASE_RATE, "channels": 1, "frame_samples": FRAME_SAMPLES, "format": "s16le", "header_bytes": 4 },
    })
}

/// 元の WAV ファイルをそのまま返す（ブラウザの標準プレーヤーで聴き比べるため）
async fn api_sample_original(State(app): State<Arc<App>>, Path(id): Path<usize>) -> Response {
    let Some(sample) = app.shared.samples.get(id) else {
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
        let db = |v: f32| if v > 1e-6 { 20.0 * v.log10() } else { -120.0 };
        let msg = json!({
            "t": "status",
            "position": sh.position.load(Ordering::Relaxed) as f64 / BASE_RATE as f64,
            "playing": sh.playing.load(Ordering::Relaxed),
            "in_peak_db": db(m.in_peak.take(0.0)),
            "out_peak_db": db(m.out_peak.take(0.0)),
            "limiter_db": db(m.limiter_gain.take(1.0)),
            "dsp_load": m.dsp_load.take(0.0),
            "amp_failures": amp_failures,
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
    Param {
        id: String,
        v: f64,
    },
    Play {
        playing: bool,
    },
    Sample {
        id: usize,
    },
    Loop {
        start: f64,
        end: f64,
    },
    Seek {
        pos: f64,
    },
    Output {
        id: String,
    },
    /// 音を受け取るかどうか（出し先がブラウザでも、聴かない端末は受け取らない）
    Listen {
        on: bool,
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
            Command::Listen { on } => {
                if let Some(t) = audio_task.take() {
                    t.abort();
                }
                if on {
                    let mut rx = app.audio_tx.subscribe();
                    let tx = out_tx.clone();
                    audio_task = Some(tokio::spawn(async move {
                        loop {
                            match rx.recv().await {
                                Ok(b) => {
                                    // 送信が詰まっているときは捨てる（ブラウザ側でアンダーランとして数える）
                                    if let Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) =
                                        tx.try_send(Message::Binary(b))
                                    {
                                        break;
                                    }
                                }
                                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                                Err(_) => break,
                            }
                        }
                    }));
                }
            }
            other => {
                if let Err(e) = apply_command(&app, other) {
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

fn apply_command(app: &App, cmd: Command) -> Result<()> {
    let sh = &app.shared;
    let rate = BASE_RATE as f64;
    match cmd {
        Command::Param { id, v } => {
            let i = params::find(&id).ok_or_else(|| anyhow::anyhow!("知らないパラメータ: {id}"))?;
            let v = sh.params.set(i, v);
            let _ = app
                .events_tx
                .send(json!({"t": "param", "id": id, "v": v}).to_string());
            return Ok(());
        }
        Command::Play { playing } => sh.playing.store(playing, Ordering::Relaxed),
        Command::Sample { id } => {
            if id >= sh.samples.len() {
                anyhow::bail!("知らない音源: {id}");
            }
            sh.loop_start.store(0, Ordering::Relaxed);
            sh.loop_end.store(0, Ordering::Relaxed);
            sh.current.store(id, Ordering::Relaxed);
        }
        Command::Loop { start, end } => {
            let s = (start.max(0.0) * rate) as u64;
            let e = (end.max(0.0) * rate) as u64;
            if e != 0 && e <= s {
                anyhow::bail!("ループの終わりが始まりより前にある");
            }
            sh.loop_start.store(s, Ordering::Relaxed);
            sh.loop_end.store(e, Ordering::Relaxed);
        }
        Command::Seek { pos } => sh
            .seek
            .store((pos.max(0.0) * rate) as i64, Ordering::Relaxed),
        Command::Output { id } => {
            let r = app.outputs.select(&id);
            let _ = app.events_tx.send(state_json(app).to_string());
            return r;
        }
        Command::Listen { .. } => unreachable!(),
    }
    let _ = app.events_tx.send(state_json(app).to_string());
    Ok(())
}
