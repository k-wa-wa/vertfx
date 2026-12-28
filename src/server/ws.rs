//! WebSocket 接続の受け付け、状態配信、操作の受付、音声ストリーム中継。

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::sync::broadcast;

use super::App;
use super::commands::apply_command;
use super::devices::reconcile_devices;
use super::protocol::{Command, state_json};
use crate::midi;

pub(super) async fn ws_handler(ws: WebSocketUpgrade, State(app): State<Arc<App>>) -> Response {
    ws.on_upgrade(move |socket| handle_socket(socket, app))
}

/// 擬似スイッチの送り手の番号（端末ごと）。MIDI の機器の番号と重ならないようにする
static NEXT_SIM_SOURCE: AtomicU64 = AtomicU64::new(1 << 32);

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

    reconcile_devices(&app, false).await;

    // 最初の状態を作ってから受け取り始めるまでの変化を、取りこぼさないようにする
    let (first, initial_waves, mut events_rx) = {
        let _order = app.publishing.lock().unwrap();
        let waves = app.shared.graph.looper_waves().map(|(node, waves)| {
            json!({ "t": "looper_waves", "node": node, "waves": waves }).to_string()
        });
        (
            state_json(&app).to_string(),
            waves,
            app.events_tx.subscribe(),
        )
    };
    let _ = out_tx.send(Message::Text(first.into())).await;
    if let Some(w) = initial_waves {
        let _ = out_tx.send(Message::Text(w.into())).await;
    }

    // 状態の配信
    let ev_app = app.clone();
    let ev_tx = out_tx.clone();
    let events_task = tokio::spawn(async move {
        loop {
            match events_rx.recv().await {
                Ok(s) => {
                    if ev_tx.send(Message::Text(s.into())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    // 落とした分に位置や配線の変化が入っていたかもしれないので、全部送り直す
                    let (all, waves) = {
                        let _order = ev_app.publishing.lock().unwrap();
                        events_rx = events_rx.resubscribe();
                        let waves = ev_app.shared.graph.looper_waves().map(|(node, waves)| {
                            json!({ "t": "looper_waves", "node": node, "waves": waves }).to_string()
                        });
                        (state_json(&ev_app).to_string(), waves)
                    };
                    if ev_tx.send(Message::Text(all.into())).await.is_err() {
                        break;
                    }
                    if let Some(w) = waves
                        && ev_tx.send(Message::Text(w.into())).await.is_err()
                    {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    let sim_source = NEXT_SIM_SOURCE.fetch_add(1, Ordering::Relaxed);
    let mut sim = midi::Parser::default();
    let mut audio_task: Option<tokio::task::JoinHandle<()>> = None;

    while let Some(Ok(msg)) = stream.next().await {
        let Message::Text(text) = msg else { continue };
        let cmd: Command = match serde_json::from_str(&text) {
            Ok(c) => c,
            Err(e) => {
                let _ = out_tx
                    .send(Message::Text(
                        json!({"t": "error", "message": format!("操作を解釈できませんでした: {e}")})
                            .to_string()
                            .into(),
                    ))
                    .await;
                continue;
            }
        };
        match cmd {
            Command::MidiSim { bytes } => {
                // 画面から踏む擬似スイッチは、開発者設定の「足元スイッチ（試用）」のときだけ受ける
                if app.system.foot_demo() {
                    let at = Instant::now();
                    for msg in bytes.into_iter().filter_map(|b| sim.push(b)) {
                        let _ = app.foot_tx.send(midi::Input::Message {
                            source: sim_source,
                            msg,
                            at,
                        });
                    }
                }
            }
            Command::Debug { msg } => tracing::info!("タップ: {msg}"),
            Command::Listen { on, out } => {
                if let Some(t) = audio_task.take() {
                    t.abort();
                }
                let out = out.or_else(|| app.shared.graph.browser_outputs().into_iter().next());
                if on && let Some(mut out) = out {
                    let mut rx = app.audio_tx.subscribe();
                    let app = app.clone();
                    let mut epoch = 0;
                    let tx = out_tx.clone();
                    audio_task = Some(tokio::spawn(async move {
                        loop {
                            let p = rx.recv().await;
                            // パッチが替わったら、替えた先の最初のブラウザ出力を続けて聴く
                            if let Ok(p) = &p
                                && p.epoch > epoch
                            {
                                epoch = p.epoch;
                                let outs = app.shared.graph.browser_outputs();
                                if !outs.contains(&out)
                                    && let Some(first) = outs.into_iter().next()
                                {
                                    out = first;
                                }
                            }
                            match p {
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

    let _ = app.foot_tx.send(midi::Input::Gone { source: sim_source });
    if let Some(t) = audio_task {
        t.abort();
    }
    events_task.abort();
    drop(out_tx);
    let _ = send_task.await;
}
