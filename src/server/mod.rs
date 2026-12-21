//! HTTP / WebSocket サーバー。
//! - GET /            Web UI（バイナリに埋め込んだ web/dist）
//! - GET /api/state   全状態（JSON）
//! - GET /ws          WebSocket。サーバーからは音（バイナリ）と状態（JSON テキスト）を送り、
//!   ブラウザからは操作（JSON テキスト）を受ける

pub mod commands;
pub mod protocol;

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::Result;
use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{delete, get, post};
use futures_util::{SinkExt, StreamExt};
use rust_embed::RustEmbed;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc};

use self::commands::{apply_command, broadcast_change_effect, send_live, send_midi};
use self::protocol::{Command, state_json};
use crate::audio_io::{AudioManager, AudioPacket, DeviceInfo, FailureRx, list_devices};
use crate::control::NO_INTERFACE;
use crate::control::engine::Shared;
use crate::midi::{MidiInputEvent, MidiRouter};
use crate::system::{ApplyUpdateRequest, DeveloperSettingsPatch, SystemManager};
use crate::wifi::{self, ConnectRequest, UseSavedRequest, WifiConfig};

#[derive(RustEmbed)]
#[folder = "web/dist"]
struct Assets;

pub struct App {
    pub shared: Arc<Shared>,
    pub audio: AudioManager,
    pub audio_tx: broadcast::Sender<Arc<AudioPacket>>,
    /// 全クライアントへ配る JSON（状態の変化と、定期的な計測値）
    pub events_tx: broadcast::Sender<String>,
    /// 使えるインターフェースの一覧（接続状況に応じて更新する）
    pub devices: RwLock<Vec<DeviceInfo>>,
    pub wifi: WifiConfig,
    pub system: Arc<SystemManager>,
    pub listen_port: AtomicU16,
    pub midi_router: Mutex<MidiRouter>,
    pub midi_tx: mpsc::Sender<MidiInputEvent>,
}

impl App {
    pub fn listen_port(&self) -> u16 {
        self.listen_port.load(Ordering::Relaxed)
    }
}

pub fn register_system_listener(app: &Arc<App>) {
    let weak = Arc::downgrade(app);
    app.system.set_change_listener(move |state| {
        if let Some(app) = weak.upgrade() {
            broadcast_system(&app, &state);
        }
    });
}

pub async fn serve(
    app: Arc<App>,
    addr: SocketAddr,
    fail_rx: FailureRx,
    midi_rx: mpsc::Receiver<MidiInputEvent>,
) -> Result<()> {
    register_system_listener(&app);
    tokio::spawn(status_loop(app.clone()));
    tokio::spawn(device_watch_loop(app.clone(), fail_rx));
    tokio::spawn(midi_loop(app.clone(), midi_rx));
    let router = build_router(app.clone());
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let local_addr = listener.local_addr()?;
    app.listen_port.store(local_addr.port(), Ordering::Relaxed);
    tracing::info!("http://{local_addr}/ で待ち受ける");
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

fn build_router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/state", get(api_state))
        .route("/api/samples/{id}/original", get(api_sample_original))
        .route("/api/wifi", get(api_wifi_state))
        .route("/api/wifi/ap", post(api_wifi_ap).delete(api_wifi_cancel_ap))
        .route("/api/wifi/scan", post(api_wifi_scan))
        .route("/api/wifi/connect", post(api_wifi_connect))
        .route("/api/wifi/use", post(api_wifi_use))
        .route("/api/wifi/connections/{uuid}", delete(api_wifi_delete))
        .route("/api/wifi/error/dismiss", post(api_wifi_dismiss_error))
        .route("/api/system", get(api_system_state))
        .route("/api/system/settings", post(api_system_settings))
        .route("/api/system/update/check", post(api_system_update_check))
        .route("/api/system/update/apply", post(api_system_update_apply))
        .route(
            "/api/system/rollback/dismiss",
            post(api_system_rollback_dismiss),
        )
        .route("/api/system/poweroff", post(api_system_poweroff))
        .route("/ws", get(ws_handler))
        .fallback(static_handler)
        .with_state(app)
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("終了する");
}

const CAPTIVE_PROBE_PATHS: &[&str] = &[
    "/hotspot-detect.html",
    "/library/test/success.html",
    "/generate_204",
    "/gen_204",
    "/connecttest.txt",
    "/ncsi.txt",
    "/canonical.html",
    "/success.txt",
    "/redirect",
];

fn split_host_port(host: &str) -> (&str, u16) {
    let trimmed = host.trim();
    if let Some(rest) = trimmed.strip_prefix('[')
        && let Some((addr, after)) = rest.split_once(']')
    {
        let port = after
            .strip_prefix(':')
            .and_then(|p| p.parse().ok())
            .unwrap_or(80);
        return (addr, port);
    }
    if let Some((addr, port_str)) = trimmed.rsplit_once(':')
        && let Ok(port) = port_str.parse()
    {
        return (addr, port);
    }
    (trimmed, 80)
}

fn is_captive_redirect(ap_active: bool, listen_port: u16, host: Option<&str>, path: &str) -> bool {
    if CAPTIVE_PROBE_PATHS.contains(&path) {
        return true;
    }
    if !ap_active {
        return false;
    }
    let Some(host_val) = host else {
        return false;
    };
    let (hostname, port) = split_host_port(host_val);
    if port != listen_port {
        return true;
    }
    !matches!(
        hostname.to_ascii_lowercase().as_str(),
        "192.168.4.1" | "vertfx.local" | "vertfx" | "localhost" | "127.0.0.1"
    )
}

fn captive_redirect_response(listen_port: u16) -> Response {
    let location = if listen_port == 80 {
        format!("http://{}/?wifi=1", wifi::AP_IP)
    } else {
        format!("http://{}:{listen_port}/?wifi=1", wifi::AP_IP)
    };
    (
        StatusCode::FOUND,
        [
            (header::LOCATION, location),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
    )
        .into_response()
}

async fn static_handler(State(app): State<Arc<App>>, headers: HeaderMap, uri: Uri) -> Response {
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    let listen_port = app.listen_port();
    if is_captive_redirect(wifi::is_ap_active(&app.wifi), listen_port, host, uri.path()) {
        return captive_redirect_response(listen_port);
    }

    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    match Assets::get(path) {
        Some(file) => {
            let content_type = if path == "manifest.webmanifest" {
                "application/manifest+json".to_string()
            } else {
                mime_guess::from_path(path)
                    .first_or_octet_stream()
                    .as_ref()
                    .to_string()
            };
            // ハッシュが付く assets/ 配下だけを長期キャッシュにし、それ以外は毎回確認させる
            let cache = if path.starts_with("assets/") {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache"
            };
            (
                [
                    (header::CONTENT_TYPE, content_type),
                    (header::CACHE_CONTROL, cache.to_string()),
                ],
                file.data,
            )
                .into_response()
        }
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

/// 元の WAV ファイルをそのまま返す（ブラウザの標準プレーヤーで聴き比べるため）
async fn api_sample_original(State(app): State<Arc<App>>, Path(id): Path<usize>) -> Response {
    let Some(sample) = app.shared.graph.samples().get(id) else {
        return (StatusCode::NOT_FOUND, "no such sample").into_response();
    };
    let path = sample.path.clone();
    match tokio::task::spawn_blocking(move || std::fs::read(path)).await {
        Ok(Ok(bytes)) => ([(header::CONTENT_TYPE, "audio/wav")], bytes).into_response(),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("音源を読み込めませんでした: {e}"),
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, task_error_message(&e)).into_response(),
    }
}

async fn api_state(State(app): State<Arc<App>>) -> Json<Value> {
    reconcile_devices(&app, false).await;
    Json(state_json(&app))
}

fn wifi_error_response(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

fn task_error_message(e: &tokio::task::JoinError) -> String {
    format!("処理中に問題が発生しました: {e}")
}

fn task_error_response(e: &tokio::task::JoinError) -> Response {
    wifi_error_response(StatusCode::INTERNAL_SERVER_ERROR, task_error_message(e))
}

async fn api_wifi_state(State(app): State<Arc<App>>) -> Response {
    let cfg = app.wifi.clone();
    match tokio::task::spawn_blocking(move || wifi::get_state(&cfg, false)).await {
        Ok(state) => Json(state).into_response(),
        Err(e) => task_error_response(&e),
    }
}

async fn api_wifi_scan(State(app): State<Arc<App>>) -> Response {
    let cfg = app.wifi.clone();
    let res = tokio::task::spawn_blocking(move || {
        wifi::check_available(&cfg)?;
        Ok::<_, String>(wifi::get_state(&cfg, true))
    })
    .await;
    match res {
        Ok(Ok(state)) => Json(state).into_response(),
        Ok(Err(reason)) => wifi_error_response(StatusCode::NOT_IMPLEMENTED, reason),
        Err(e) => task_error_response(&e),
    }
}

fn wifi_busy() -> Response {
    wifi_error_response(StatusCode::CONFLICT, "Wi-Fi を切り替え中です")
}

async fn api_wifi_ap(State(app): State<Arc<App>>) -> Response {
    let cfg = app.wifi.clone();
    tokio::task::spawn_blocking(move || {
        let Some(_guard) = cfg.try_switch_lock() else {
            return wifi_busy();
        };
        let result = wifi::check_available(&cfg)
            .map_err(anyhow::Error::msg)
            .and_then(|()| wifi::request_manual_ap(&cfg));
        match result {
            Ok(()) => Json(json!({ "ok": true, "switching": true })).into_response(),
            Err(e) => wifi_error_response(StatusCode::SERVICE_UNAVAILABLE, format!("{e:#}")),
        }
    })
    .await
    .unwrap_or_else(|e| task_error_response(&e))
}

async fn api_wifi_cancel_ap(State(app): State<Arc<App>>) -> Response {
    let cfg = app.wifi.clone();
    tokio::task::spawn_blocking(move || {
        let Some(_guard) = cfg.try_switch_lock() else {
            return wifi_busy();
        };
        match wifi::cancel_manual_ap(&cfg) {
            Ok(()) => Json(json!({ "ok": true })).into_response(),
            Err(e) => wifi_error_response(StatusCode::SERVICE_UNAVAILABLE, format!("{e:#}")),
        }
    })
    .await
    .unwrap_or_else(|e| task_error_response(&e))
}

async fn api_wifi_connect(
    State(app): State<Arc<App>>,
    Json(req): Json<ConnectRequest>,
) -> Response {
    api_wifi_switch(app.wifi.clone(), move |cfg| {
        wifi::save_wifi_profile(cfg, &req)
    })
    .await
}

async fn api_wifi_use(State(app): State<Arc<App>>, Json(req): Json<UseSavedRequest>) -> Response {
    api_wifi_switch(app.wifi.clone(), move |cfg| {
        wifi::lookup_saved_wifi(cfg, &req.uuid)
    })
    .await
}

async fn api_wifi_switch(
    cfg: WifiConfig,
    prepare: impl FnOnce(&WifiConfig) -> Result<(String, String)> + Send + 'static,
) -> Response {
    tokio::task::spawn_blocking(move || {
        let Some(guard) = cfg.try_switch_lock() else {
            return wifi_busy();
        };
        if let Err(reason) = wifi::check_available(&cfg) {
            return wifi_error_response(StatusCode::NOT_IMPLEMENTED, reason);
        }
        let (uuid, ssid) = match prepare(&cfg) {
            Ok(profile) => profile,
            Err(e) => return wifi_error_response(StatusCode::BAD_REQUEST, format!("{e:#}")),
        };
        if let Err(e) = wifi::begin_switch(&cfg, &ssid) {
            return wifi_error_response(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"));
        }
        tokio::spawn(wifi::switch_to_profile_after_reply(
            cfg,
            uuid,
            ssid.clone(),
            guard,
        ));
        Json(json!({ "ok": true, "ssid": ssid, "switching": true })).into_response()
    })
    .await
    .unwrap_or_else(|e| task_error_response(&e))
}

async fn api_wifi_delete(State(app): State<Arc<App>>, Path(uuid): Path<String>) -> Response {
    let cfg = app.wifi.clone();
    match tokio::task::spawn_blocking({
        let cfg = cfg.clone();
        move || wifi::check_available(&cfg)
    })
    .await
    {
        Ok(Ok(())) => {}
        Ok(Err(reason)) => return wifi_error_response(StatusCode::NOT_IMPLEMENTED, reason),
        Err(e) => return task_error_response(&e),
    }

    match tokio::task::spawn_blocking(move || wifi::delete_saved_wifi(&cfg, &uuid)).await {
        Ok(Ok(())) => Json(json!({ "ok": true })).into_response(),
        Ok(Err(e)) => wifi_error_response(StatusCode::BAD_REQUEST, format!("{e:#}")),
        Err(e) => task_error_response(&e),
    }
}

async fn api_wifi_dismiss_error(State(app): State<Arc<App>>) -> Response {
    let cfg = app.wifi.clone();
    let _ = tokio::task::spawn_blocking(move || wifi::clear_error_info_for(&cfg)).await;
    Json(json!({ "ok": true })).into_response()
}

fn broadcast_system(app: &App, state: &crate::system::SystemState) {
    let _ = app
        .events_tx
        .send(json!({ "t": "system", "system": state }).to_string());
}

async fn api_system_state(State(app): State<Arc<App>>) -> Response {
    let sys = app.system.clone();
    match tokio::task::spawn_blocking(move || sys.snapshot()).await {
        Ok(state) => Json(state).into_response(),
        Err(e) => task_error_response(&e),
    }
}

async fn api_system_settings(
    State(app): State<Arc<App>>,
    Json(patch): Json<DeveloperSettingsPatch>,
) -> Response {
    let sys = app.system.clone();
    let res = tokio::task::spawn_blocking(move || sys.update_settings(patch)).await;
    match res {
        Ok(Ok(state)) => {
            broadcast_system(&app, &state);
            Json(state).into_response()
        }
        Ok(Err((code, msg))) => {
            let status = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            wifi_error_response(status, msg)
        }
        Err(e) => task_error_response(&e),
    }
}

async fn api_system_update_check(State(app): State<Arc<App>>) -> Response {
    let sys = app.system.clone();
    let res = tokio::task::spawn_blocking(move || sys.check_updates()).await;
    match res {
        Ok(Ok(state)) => {
            broadcast_system(&app, &state);
            Json(state).into_response()
        }
        Ok(Err(msg)) => wifi_error_response(StatusCode::BAD_GATEWAY, msg),
        Err(e) => task_error_response(&e),
    }
}

async fn api_system_update_apply(
    State(app): State<Arc<App>>,
    Json(req): Json<ApplyUpdateRequest>,
) -> Response {
    let sys = app.system.clone();
    let res = tokio::task::spawn_blocking(move || sys.request_update(&req)).await;
    match res {
        Ok(Ok(state)) => {
            broadcast_system(&app, &state);
            Json(json!({ "ok": true, "system": state })).into_response()
        }
        Ok(Err((code, msg))) => {
            let status = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            wifi_error_response(status, msg)
        }
        Err(e) => task_error_response(&e),
    }
}

async fn api_system_rollback_dismiss(State(app): State<Arc<App>>) -> Response {
    let sys = app.system.clone();
    let res = tokio::task::spawn_blocking(move || sys.dismiss_rollback()).await;
    match res {
        Ok(Ok(state)) => {
            broadcast_system(&app, &state);
            Json(json!({ "ok": true, "system": state })).into_response()
        }
        Ok(Err(e)) => wifi_error_response(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
        Err(e) => task_error_response(&e),
    }
}

#[derive(Deserialize)]
struct PoweroffRequest {}

async fn api_system_poweroff(
    State(app): State<Arc<App>>,
    Json(_req): Json<PoweroffRequest>,
) -> Response {
    let sys = app.system.clone();
    let res = tokio::task::spawn_blocking(move || sys.request_poweroff()).await;
    match res {
        Ok(Ok(state)) => {
            broadcast_system(&app, &state);
            Json(json!({ "ok": true, "system": state })).into_response()
        }
        Ok(Err((code, msg))) => {
            let status = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            wifi_error_response(status, msg)
        }
        Err(e) => task_error_response(&e),
    }
}

fn needs_device_poll(app: &App) -> bool {
    let want = app
        .shared
        .graph
        .required_device()
        .unwrap_or_else(|| NO_INTERFACE.to_string());
    want != NO_INTERFACE && app.audio.current() != want
}

async fn refresh_devices_with<F>(app: &App, list_fn: F) -> bool
where
    F: FnOnce() -> Vec<DeviceInfo> + Send + 'static,
{
    let Ok(new_devices) = tokio::task::spawn_blocking(list_fn).await else {
        return false;
    };
    let mut cur = app.devices.write().unwrap();
    if *cur == new_devices {
        return false;
    }
    *cur = new_devices;
    true
}

async fn reconcile_devices(app: &App, force_broadcast: bool) {
    let in_use = app.shared.graph.required_device();
    reconcile_devices_with(app, force_broadcast, move || {
        list_devices(in_use.as_deref())
    })
    .await;
}

async fn reconcile_devices_with<F>(app: &App, force_broadcast: bool, list_fn: F)
where
    F: FnOnce() -> Vec<DeviceInfo> + Send + 'static,
{
    // デバイスを開いている間は ALSA を再列挙しない（使用中の PCM を開いて一覧がちらついたりログが出たりするのを防ぐ）
    if app.audio.current() != NO_INTERFACE {
        if force_broadcast {
            let _ = app.events_tx.send(state_json(app).to_string());
        }
        return;
    }
    let mut changed = refresh_devices_with(app, list_fn).await;
    let want = app
        .shared
        .graph
        .required_device()
        .unwrap_or_else(|| NO_INTERFACE.to_string());
    if want != NO_INTERFACE && app.audio.current() != want {
        let present = app.devices.read().unwrap().iter().any(|d| d.id == want);
        if present {
            let prev_err = app.audio.last_error();
            let res = tokio::task::block_in_place(|| app.audio.select(&want));
            match res {
                Ok(()) => {
                    tracing::info!("待機していたインターフェース {want} を開いた");
                    changed = true;
                }
                Err(e) => {
                    let msg = format!("{e:#}");
                    if prev_err.as_deref() != Some(msg.as_str()) {
                        tracing::warn!("インターフェース {want} を開けなかった: {msg}");
                        let _ = app
                            .events_tx
                            .send(json!({"t": "error", "message": e.to_string()}).to_string());
                        changed = true;
                    }
                }
            }
        }
    }
    if force_broadcast || changed {
        let _ = app.events_tx.send(state_json(app).to_string());
    }
}

/// デバイスの抜き差しや遅れて見えた USB オーディオに追従する
async fn device_watch_loop(app: Arc<App>, mut fail_rx: FailureRx) {
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // 起動直後は app::serve で列挙済みなので、最初の 1 拍目は飛ばす
    tick.tick().await;
    loop {
        tokio::select! {
            Some((epoch, msg)) = fail_rx.recv() => {
                let stopped = tokio::task::block_in_place(|| app.audio.handle_stream_failure(epoch, &msg));
                if stopped {
                    let _ = app
                        .events_tx
                        .send(json!({"t": "error", "message": msg}).to_string());
                    reconcile_devices(&app, true).await;
                }
            }
            _ = tick.tick() => {
                if needs_device_poll(&app) {
                    reconcile_devices(&app, false).await;
                }
            }
        }
    }
}

/// MIDI 入力（実機 ALSA と擬似スイッチ）と長押し 0.5 秒タイマーを処理する
async fn midi_loop(app: Arc<App>, mut midi_rx: mpsc::Receiver<MidiInputEvent>) {
    while let Some(ev) = midi_rx.recv().await {
        match ev {
            MidiInputEvent::BackendState {
                available,
                unavailable_reason,
                devices,
            } => {
                app.midi_router.lock().unwrap().set_backend_state(
                    available,
                    unavailable_reason,
                    devices,
                );
                send_midi(&app);
            }
            MidiInputEvent::Message(msg) => {
                let outcome = tokio::task::block_in_place(|| {
                    let mut router = app.midi_router.lock().unwrap();
                    router.on_message(&app.shared.graph, &msg, Instant::now())
                });
                match outcome {
                    Ok(out) => {
                        if out.status_changed {
                            send_midi(&app);
                        }
                        if out.learned {
                            send_live(&app);
                        }
                        if let Err(e) = tokio::task::block_in_place(|| {
                            broadcast_change_effect(&app, out.effect)
                        }) {
                            let _ = app
                                .events_tx
                                .send(json!({"t": "error", "message": e.to_string()}).to_string());
                        }
                        for sched in out.schedules {
                            let app2 = app.clone();
                            tokio::spawn(async move {
                                tokio::time::sleep_until(tokio::time::Instant::from_std(sched.due))
                                    .await;
                                let res = tokio::task::block_in_place(|| {
                                    let mut router = app2.midi_router.lock().unwrap();
                                    router.on_hold_timeout(
                                        &app2.shared.graph,
                                        &sched.switch_id,
                                        sched.token,
                                        Instant::now(),
                                    )
                                });
                                match res {
                                    Ok(Some(eff)) => {
                                        if let Err(e) = tokio::task::block_in_place(|| {
                                            broadcast_change_effect(&app2, eff)
                                        }) {
                                            let _ = app2.events_tx.send(
                                                json!({"t": "error", "message": e.to_string()})
                                                    .to_string(),
                                            );
                                        }
                                    }
                                    Ok(None) => {}
                                    Err(e) => {
                                        let _ = app2.events_tx.send(
                                            json!({"t": "error", "message": e.to_string()})
                                                .to_string(),
                                        );
                                    }
                                }
                            });
                        }
                    }
                    Err(e) => {
                        let _ = app
                            .events_tx
                            .send(json!({"t": "error", "message": e.to_string()}).to_string());
                    }
                }
            }
        }
    }
}

/// 計測値を 10Hz で全クライアントに配る
async fn status_loop(app: Arc<App>) {
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut last_amp_failures = 0u64;
    let mut last_underruns = 0u64;
    let mut tick_count = 0u64;
    loop {
        tick.tick().await;
        tick_count += 1;
        if tick_count.is_multiple_of(10) {
            app.shared.graph.save_if_dirty();
        }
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

    // 初期スナップショットより先に購読し、直後の変更を取りこぼさないようにする
    let mut events_rx = app.events_tx.subscribe();
    let _ = out_tx
        .send(Message::Text(state_json(&app).to_string().into()))
        .await;

    // 状態の配信
    let ev_tx = out_tx.clone();
    let app_ev = app.clone();
    let events_task = tokio::spawn(async move {
        loop {
            match events_rx.recv().await {
                Ok(s) => {
                    if ev_tx.send(Message::Text(s.into())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!("イベント配信が {skipped} 件遅れたため最新状態を再送する");
                    let snapshot = tokio::task::block_in_place(|| state_json(&app_ev).to_string());
                    if ev_tx.send(Message::Text(snapshot.into())).await.is_err() {
                        break;
                    }
                }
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
                        json!({"t": "error", "message": format!("操作を解釈できませんでした: {e}")})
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
                if on && let Some(initial_out) = out {
                    let mut rx = app.audio_tx.subscribe();
                    let tx = out_tx.clone();
                    let shared = app.shared.clone();
                    audio_task = Some(tokio::spawn(async move {
                        let mut current_out = initial_out;
                        let mut active_patch = shared.graph.active_patch_id();
                        loop {
                            match rx.recv().await {
                                Ok(p) => {
                                    let now_patch = shared.graph.active_patch_id();
                                    if now_patch != active_patch {
                                        active_patch = now_patch;
                                        let outs = shared.graph.browser_outputs();
                                        if !outs.contains(&current_out)
                                            && let Some(first) = outs.into_iter().next()
                                        {
                                            current_out = first;
                                        }
                                    }
                                    if p.out == current_out
                                        && let Err(tokio::sync::mpsc::error::TrySendError::Closed(
                                            _,
                                        )) = tx.try_send(Message::Binary(p.bytes.clone()))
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
    use std::sync::{Arc, Mutex, RwLock};

    use tokio::sync::{broadcast, mpsc};

    use super::{App, is_captive_redirect, needs_device_poll, reconcile_devices_with};
    use crate::assets::wav::Sample;
    use crate::audio_io::{AudioManager, DeviceInfo};
    use crate::control::{GraphStore, Shared};
    use crate::midi::MidiRouter;
    use crate::nodes::Resources;
    use crate::realtime::MAX_BLOCK;
    use crate::system::SystemManager;
    use crate::wifi::WifiConfig;

    fn test_app() -> App {
        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
        });
        let samples = Arc::new(vec![Arc::new(Sample {
            name: "s".into(),
            path: PathBuf::from("s"),
            frames: vec![0.0; 128],
            source_rate: 48000,
            source_channels: 1,
        })]);
        let graph = GraphStore::load(None, res, samples, MAX_BLOCK).unwrap();
        let shared = Arc::new(Shared::new(graph));
        let (audio_tx, _) = broadcast::channel(4);
        let (events_tx, _) = broadcast::channel(4);
        let (midi_tx, _midi_rx) = mpsc::channel(32);
        let (audio, _fail_rx) = AudioManager::new(shared.clone(), audio_tx.clone(), 128);
        let test_dir = std::env::temp_dir().join(format!("vertfx-srv-test-{}", std::process::id()));
        App {
            shared,
            audio,
            audio_tx,
            events_tx,
            devices: RwLock::new(Vec::new()),
            wifi: WifiConfig::default(),
            system: SystemManager::for_test(&test_dir),
            listen_port: AtomicU16::new(8787),
            midi_router: Mutex::new(MidiRouter::new()),
            midi_tx,
        }
    }

    #[tokio::test]
    async fn concurrent_wifi_requests_are_rejected_before_saving() {
        use super::{
            Json, State, StatusCode, api_wifi_ap, api_wifi_cancel_ap, api_wifi_connect,
            api_wifi_use,
        };
        use crate::wifi::{
            ConnectRequest, UseSavedRequest,
            fake::{FakeWifiMode, FakeWifiState},
        };
        let mut app = test_app();
        let fake = Arc::new(std::sync::Mutex::new(FakeWifiState::new(FakeWifiMode::Ap)));
        app.wifi.fake = Some(fake.clone());
        let app = Arc::new(app);
        let saved = fake.lock().unwrap().get_state(false).saved;
        let use_saved = || {
            api_wifi_use(
                State(app.clone()),
                Json(UseSavedRequest {
                    uuid: saved[0].uuid.clone(),
                }),
            )
        };
        assert_eq!(use_saved().await.status(), StatusCode::OK);
        assert_eq!(use_saved().await.status(), StatusCode::CONFLICT);
        let req = ConnectRequest {
            ssid: "Other".into(),
            password: String::new(),
            hidden: false,
        };
        assert_eq!(
            api_wifi_connect(State(app.clone()), Json(req))
                .await
                .status(),
            StatusCode::CONFLICT
        );
        assert_eq!(
            api_wifi_cancel_ap(State(app.clone())).await.status(),
            StatusCode::CONFLICT
        );
        assert_eq!(api_wifi_ap(State(app)).await.status(), StatusCode::CONFLICT);
        let state = fake.lock().unwrap().get_state(false);
        assert_eq!(state.switching_to.as_ref(), Some(&saved[0].ssid));
        assert_eq!(state.saved, saved);
    }

    #[tokio::test]
    async fn reconcile_skips_enumeration_when_device_is_open() {
        let app = test_app();
        app.audio.set_open_device_for_test("device:hx");

        let called = Arc::new(AtomicBool::new(false));
        let called2 = called.clone();
        reconcile_devices_with(&app, false, move || {
            called2.store(true, Ordering::Relaxed);
            vec![DeviceInfo {
                id: "device:other".into(),
                label: "Other".into(),
                inputs: 2,
                outputs: 2,
                aliases: vec![],
            }]
        })
        .await;

        assert!(!called.load(Ordering::Relaxed));
        assert!(app.devices.read().unwrap().is_empty());
    }

    #[tokio::test]
    async fn reconcile_enumerates_when_no_device_is_open() {
        let app = test_app();
        let called = Arc::new(AtomicBool::new(false));
        let called2 = called.clone();
        reconcile_devices_with(&app, false, move || {
            called2.store(true, Ordering::Relaxed);
            vec![DeviceInfo {
                id: "device:hx".into(),
                label: "HX Stomp".into(),
                inputs: 2,
                outputs: 2,
                aliases: vec![],
            }]
        })
        .await;

        assert!(called.load(Ordering::Relaxed));
        assert_eq!(app.devices.read().unwrap().len(), 1);
    }

    #[test]
    fn needs_device_poll_only_when_waiting_for_required_device() {
        let app = test_app();
        assert!(!needs_device_poll(&app));

        app.shared
            .graph
            .set_port("n1", "ch:1@device:hx")
            .expect("n1 is input");
        assert!(needs_device_poll(&app));

        app.audio.set_open_device_for_test("device:hx");
        assert!(!needs_device_poll(&app));
    }

    #[test]
    fn captive_redirect_triggers_on_probes_and_ap_foreign_hosts() {
        assert!(is_captive_redirect(
            false,
            8787,
            Some("captive.apple.com"),
            "/hotspot-detect.html"
        ));
        assert!(is_captive_redirect(
            true,
            8787,
            Some("connectivitycheck.gstatic.com"),
            "/generate_204"
        ));
        assert!(is_captive_redirect(true, 8787, Some("192.168.4.1"), "/"));
        assert!(!is_captive_redirect(
            true,
            8787,
            Some("192.168.4.1:8787"),
            "/"
        ));
        assert!(!is_captive_redirect(
            false,
            8787,
            Some("atelier.local:8787"),
            "/"
        ));
    }

    #[tokio::test]
    async fn poweroff_api_returns_501_when_unavailable() {
        use super::{Json, PoweroffRequest, State, StatusCode, api_system_poweroff};
        let app = Arc::new(test_app());
        let resp = api_system_poweroff(State(app), Json(PoweroffRequest {})).await;
        assert_eq!(resp.status(), StatusCode::NOT_IMPLEMENTED);
    }

    #[tokio::test]
    async fn poweroff_api_requires_json_content_type() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let dir = std::env::temp_dir().join(format!("vertfx-srv-pwr-json-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut app = test_app();
        app.system = SystemManager::for_poweroff_test(&dir);
        let router = super::build_router(Arc::new(app));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        async fn send_raw(addr: std::net::SocketAddr, req: &str) -> String {
            let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
            stream.write_all(req.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            stream.read_to_end(&mut buf).await.unwrap();
            String::from_utf8_lossy(&buf).into_owned()
        }

        // 単純リクエスト（Content-Type なし・form 等）は 415 で拒否される
        let plain = send_raw(
            addr,
            "POST /api/system/poweroff HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(plain.starts_with("HTTP/1.1 415"), "{plain}");

        // application/json + {} は 200 で受理される
        let json = send_raw(
            addr,
            "POST /api/system/poweroff HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
        )
        .await;
        assert!(json.starts_with("HTTP/1.1 200"), "{json}");

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn poweroff_api_broadcasts_and_recovers_in_fake_mode() {
        use super::{
            Json, PoweroffRequest, State, StatusCode, api_system_poweroff, register_system_listener,
        };
        use std::time::Duration;

        let dir = std::env::temp_dir().join(format!("vertfx-srv-pwr-fake-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut app = test_app();
        app.system = SystemManager::for_fake_poweroff_test(&dir, Duration::from_millis(200));
        let app = Arc::new(app);
        register_system_listener(&app);
        let mut rx = app.events_tx.subscribe();

        let resp = api_system_poweroff(State(app.clone()), Json(PoweroffRequest {})).await;
        assert_eq!(resp.status(), StatusCode::OK);

        // 重複呼び出しは 409 を返す
        let conflict = api_system_poweroff(State(app.clone()), Json(PoweroffRequest {})).await;
        assert_eq!(conflict.status(), StatusCode::CONFLICT);

        // 最初に shutting_down、その後に自動復帰で idle が WebSocket イベントとして配信される
        let first: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(first["t"], "system");
        assert_eq!(first["system"]["poweroff"]["state"], "shutting_down");

        let second_raw = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("自動復帰の WebSocket 配信が時間内に届かない")
            .unwrap();
        let second: serde_json::Value = serde_json::from_str(&second_raw).unwrap();
        assert_eq!(second["t"], "system");
        assert_eq!(second["system"]["poweroff"]["state"], "idle");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn poweroff_api_writes_request_and_broadcasts_when_enabled() {
        use super::{Json, PoweroffRequest, State, StatusCode, api_system_poweroff};

        let dir = std::env::temp_dir().join(format!("vertfx-srv-pwr-real-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut app = test_app();
        app.system = SystemManager::for_poweroff_test(&dir);
        let app = Arc::new(app);
        let mut rx = app.events_tx.subscribe();

        let resp = api_system_poweroff(State(app.clone()), Json(PoweroffRequest {})).await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(app.system.config.poweroff_request_path().is_file());

        let msg: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(msg["t"], "system");
        assert_eq!(msg["system"]["poweroff"]["available"], true);
        assert_eq!(msg["system"]["poweroff"]["state"], "shutting_down");

        let conflict = api_system_poweroff(State(app.clone()), Json(PoweroffRequest {})).await;
        assert_eq!(conflict.status(), StatusCode::CONFLICT);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn midi_loop_processes_sim_short_and_hold_and_broadcasts() {
        use super::{Command, apply_command, midi_loop};
        use crate::midi::MidiMessage;
        use std::time::Duration;

        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
        });
        let samples = Arc::new(vec![
            Arc::new(Sample {
                name: "riff1".into(),
                path: PathBuf::from("riff1"),
                frames: vec![0.0; 256],
                source_rate: 48000,
                source_channels: 1,
            }),
            Arc::new(Sample {
                name: "riff2".into(),
                path: PathBuf::from("riff2"),
                frames: vec![0.0; 256],
                source_rate: 48000,
                source_channels: 1,
            }),
        ]);
        let graph = GraphStore::load_with_options(None, res, samples, MAX_BLOCK, true).unwrap();
        let shared = Arc::new(Shared::new(graph));
        let (audio_tx, _) = broadcast::channel(4);
        let (events_tx, _) = broadcast::channel(16);
        let (midi_tx, midi_rx) = mpsc::channel(16);
        let (audio, _fail_rx) = AudioManager::new(shared.clone(), audio_tx.clone(), 128);
        let test_dir =
            std::env::temp_dir().join(format!("vertfx-srv-midi-test-{}", std::process::id()));
        let app = Arc::new(App {
            shared,
            audio,
            audio_tx,
            events_tx,
            devices: RwLock::new(Vec::new()),
            wifi: WifiConfig::default(),
            system: SystemManager::for_test(&test_dir),
            listen_port: AtomicU16::new(8787),
            midi_router: Mutex::new(MidiRouter::new()),
            midi_tx,
        });

        let mut rx = app.events_tx.subscribe();
        let loop_task = tokio::spawn(midi_loop(app.clone(), midi_rx));

        // 短押し CC 21（次のシーン）
        apply_command(
            &app,
            Command::MidiSim {
                message: MidiMessage::Cc {
                    channel: 0,
                    number: 21,
                    value: 127,
                },
            },
        )
        .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        apply_command(
            &app,
            Command::MidiSim {
                message: MidiMessage::Cc {
                    channel: 0,
                    number: 21,
                    value: 0,
                },
            },
        )
        .unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(app.shared.graph.live_view().position.flow_index, 1);

        // 長押し CC 21（0.5 秒で短押しを取り消して曲 2 へ進み、state が配信される）
        apply_command(
            &app,
            Command::MidiSim {
                message: MidiMessage::Cc {
                    channel: 0,
                    number: 21,
                    value: 127,
                },
            },
        )
        .unwrap();
        tokio::time::sleep(Duration::from_millis(550)).await;
        let saw_state = tokio::time::timeout(Duration::from_secs(2), async {
            while let Ok(raw) = rx.recv().await {
                let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
                if v["t"] == "state" && v["live"]["position"]["song_id"] == "song2" {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap_or(false);
        let pos = app.shared.graph.live_view().position;
        assert_eq!(pos.song_id.as_deref(), Some("song2"));
        assert_eq!(pos.flow_index, 0);
        assert!(saw_state, "パッチ変更を伴う曲移動で state が配信されるべき");

        loop_task.abort();
        let _ = std::fs::remove_dir_all(&test_dir);
    }

    #[test]
    fn midi_sim_requires_demo_mode_and_valid_ranges() {
        use crate::midi::MidiMessage;
        use crate::server::{Command, apply_command};
        let dir = std::env::temp_dir().join(format!("vertfx-srv-midival-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
        });
        let samples = Arc::new(vec![]);
        let graph = GraphStore::load_with_options(None, res, samples, MAX_BLOCK, false).unwrap();
        let shared = Arc::new(Shared::new(graph));
        let (audio_tx, _) = broadcast::channel(4);
        let (events_tx, _) = broadcast::channel(16);
        let (midi_tx, _midi_rx) = mpsc::channel(16);
        let (audio, _) = AudioManager::new(shared.clone(), audio_tx.clone(), 128);
        let app = Arc::new(App {
            shared,
            audio,
            audio_tx,
            events_tx,
            devices: RwLock::new(Vec::new()),
            wifi: WifiConfig::default(),
            system: SystemManager::for_test(&dir),
            listen_port: AtomicU16::new(8787),
            midi_router: Mutex::new(MidiRouter::new()),
            midi_tx,
        });

        // demo_mode=false では midi_sim を拒否する
        assert!(
            apply_command(
                &app,
                Command::MidiSim {
                    message: MidiMessage::Cc {
                        channel: 0,
                        number: 20,
                        value: 127,
                    },
                },
            )
            .is_err()
        );

        // 範囲外のチャンネル・値は demo_mode=true でも拒否する
        let demo_graph = GraphStore::load_with_options(
            None,
            app.shared.graph.resources().clone(),
            Arc::new(vec![]),
            MAX_BLOCK,
            true,
        )
        .unwrap();
        let demo_shared = Arc::new(Shared::new(demo_graph));
        let (audio2, _) = AudioManager::new(demo_shared.clone(), app.audio_tx.clone(), 128);
        let demo_app = App {
            shared: demo_shared,
            audio: audio2,
            audio_tx: app.audio_tx.clone(),
            events_tx: app.events_tx.clone(),
            devices: RwLock::new(Vec::new()),
            wifi: WifiConfig::default(),
            system: SystemManager::for_test(&dir),
            listen_port: AtomicU16::new(8787),
            midi_router: Mutex::new(MidiRouter::new()),
            midi_tx: app.midi_tx.clone(),
        };
        assert!(
            apply_command(
                &demo_app,
                Command::MidiSim {
                    message: MidiMessage::Cc {
                        channel: 20,
                        number: 20,
                        value: 127,
                    },
                },
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn task_error_response_includes_japanese_prefix() {
        use axum::body::to_bytes;

        let join_err = tokio::task::spawn_blocking(|| panic!("simulated panic"))
            .await
            .unwrap_err();
        let resp = super::task_error_response(&join_err);
        assert_eq!(resp.status(), super::StatusCode::INTERNAL_SERVER_ERROR);
        let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let err = json["error"].as_str().unwrap();
        assert!(err.starts_with("処理中に問題が発生しました:"), "{err}");
        assert!(err.contains("simulated panic"), "{err}");
    }
}
