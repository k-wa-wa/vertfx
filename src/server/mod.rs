//! HTTP / WebSocket サーバー。
//! - GET /            Web UI（バイナリに埋め込んだ web/dist）
//! - GET /api/state   全状態（JSON）
//! - GET /ws          WebSocket。サーバーからは音（バイナリ）と状態（JSON テキスト）を送り、
//!   ブラウザからは操作（JSON テキスト）を受ける

pub mod commands;
mod foot;
pub mod protocol;
mod tuner;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant};

use anyhow::Result;
use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{delete, get, post};
use futures_util::{SinkExt, StreamExt};
use rust_embed::RustEmbed;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast;

use self::commands::apply_command;
use self::protocol::{Command, state_json};
use crate::assets::nampack;
use crate::audio_io::{
    AudioManager, AudioPacket, DeviceInfo, FailureRx, alsa_topology_signature, list_devices,
};
use crate::control::NO_INTERFACE;
use crate::control::engine::Shared;
use crate::midi;
use crate::realtime::{AudioRtSnapshot, CpuSet, RtState};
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
    /// MIDI 入力の状態
    pub midi: Arc<midi::Status>,
    /// 足元のスイッチの信号を、`foot` のスレッドへ渡す
    pub foot_tx: midi::Sink,
    /// 状態を読んで配るまでを 1 つずつ行う（古い状態が後から届かないようにする）
    pub publishing: Mutex<()>,
    /// 追加用 NAM・パックの保存先ディレクトリ
    pub nams_dir: PathBuf,
    /// ZIP アップロードの同時実行による ID 衝突を防ぐロック
    pub nam_upload_lock: tokio::sync::Mutex<()>,
}

/// 今の状態を作って全クライアントへ配る
fn publish(app: &App, make: impl FnOnce() -> Value) {
    let _order = app.publishing.lock().unwrap();
    let _ = app.events_tx.send(make().to_string());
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
    foot_rx: mpsc::Receiver<midi::Input>,
    initial_topology: Option<String>,
) -> Result<()> {
    register_system_listener(&app);
    let waiting = is_waiting_for_unlisted_device(&app);
    let poll = DevicePollState::after_initial_listing(initial_topology, waiting);
    let foot_app = app.clone();
    std::thread::Builder::new()
        .name("foot".into())
        .spawn(move || foot::run(&foot_app, &foot_rx))?;
    let tuner_app = Arc::downgrade(&app);
    std::thread::Builder::new()
        .name("tuner".into())
        .spawn(move || tuner::run(&tuner_app))?;
    midi::spawn(app.midi.clone(), app.foot_tx.clone())?;
    tokio::spawn(status_loop(app.clone()));
    tokio::spawn(device_watch_loop(app.clone(), fail_rx, poll));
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
        .route(
            "/api/nam-packs",
            post(api_upload_nam_pack)
                .layer(DefaultBodyLimit::disable())
                .layer(axum::middleware::from_fn(check_nam_pack_content_length)),
        )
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
        .route("/api/system/hostname", post(api_system_hostname))
        .route("/api/system/update/check", post(api_system_update_check))
        .route("/api/system/update/apply", post(api_system_update_apply))
        .route(
            "/api/system/rollback/dismiss",
            post(api_system_rollback_dismiss),
        )
        .route(
            "/api/system/settings-error/dismiss",
            post(api_system_settings_error_dismiss),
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

fn is_captive_redirect(
    ap_active: bool,
    listen_port: u16,
    host: Option<&str>,
    path: &str,
    active_hostname: impl FnOnce() -> String,
) -> bool {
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
    let lower = hostname.to_ascii_lowercase();
    let active_lower = active_hostname().to_ascii_lowercase();
    let active_local = format!("{active_lower}.local");
    !(lower == active_lower
        || lower == active_local
        || matches!(
            lower.as_str(),
            "192.168.4.1" | "vertfx.local" | "vertfx" | "localhost" | "127.0.0.1"
        ))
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
    if is_captive_redirect(
        wifi::is_ap_active(&app.wifi),
        listen_port,
        host,
        uri.path(),
        || app.system.active_hostname(),
    ) {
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

#[derive(Deserialize)]
struct UploadNamPackQuery {
    #[serde(default)]
    filename: Option<String>,
}

async fn check_nam_pack_content_length(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if let Some(raw) = req.headers().get(header::CONTENT_LENGTH)
        && let Ok(s) = raw.to_str()
        && let Ok(len) = s.trim().parse::<u64>()
        && len > nampack::MAX_ZIP_BYTES as u64
    {
        return wifi_error_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "ZIP ファイルが大きすぎます（上限 {} MB）",
                nampack::MAX_ZIP_BYTES / (1024 * 1024)
            ),
        );
    }
    next.run(req).await
}

fn is_zip_content_type(headers: &HeaderMap) -> bool {
    let Some(raw) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let mime = raw.split(';').next().unwrap_or("").trim();
    mime.eq_ignore_ascii_case("application/zip")
        || mime.eq_ignore_ascii_case("application/x-zip-compressed")
}

async fn api_upload_nam_pack(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Query(query): Query<UploadNamPackQuery>,
    body: axum::body::Body,
) -> Response {
    // 単純リクエスト（text/plain 等）によるクロスオリジン書き込みを防ぐ（本文を読む前に検査する）
    if !is_zip_content_type(&headers) {
        return wifi_error_response(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Content-Type に application/zip を指定してください",
        );
    }
    // 同時アップロードで 64 MiB の本文を複数抱え込まないよう、本文を読む前にロックを取る
    let Ok(_upload_guard) = app.nam_upload_lock.try_lock() else {
        return wifi_error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "別の ZIP ファイルを追加中です。完了してから再度お試しください",
        );
    };
    let Ok(body) = axum::body::to_bytes(body, nampack::MAX_ZIP_BYTES).await else {
        return wifi_error_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "ZIP ファイルが大きすぎます（上限 {} MB）",
                nampack::MAX_ZIP_BYTES / (1024 * 1024)
            ),
        );
    };
    let existing_ids = app
        .shared
        .graph
        .resources()
        .nam_packs
        .iter()
        .map(|p| p.id.clone())
        .collect();
    let nams_dir = app.nams_dir.clone();
    let filename = query.filename;
    let res = tokio::task::spawn_blocking(move || {
        nampack::import_nam_pack_zip(
            &nams_dir,
            filename.as_deref(),
            &body,
            crate::realtime::MAX_BLOCK,
            &existing_ids,
        )
    })
    .await;
    match res {
        Ok(Ok(imported)) => {
            let summary = json!({
                "id": imported.pack.id,
                "kind": imported.pack.kind(),
                "name": imported.pack.name,
                "variant_count": imported.pack.variants.len(),
            });
            let skipped = imported.skipped;
            app.shared.graph.add_nam_pack(imported.pack);
            publish(&app, || state_json(&app));
            (
                StatusCode::CREATED,
                Json(json!({ "ok": true, "pack": summary, "skipped": skipped })),
            )
                .into_response()
        }
        Ok(Err(e)) => wifi_error_response(StatusCode::BAD_REQUEST, format!("{e:#}")),
        Err(e) => task_error_response(&e),
    }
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

async fn api_system_settings_error_dismiss(State(app): State<Arc<App>>) -> Response {
    let state = app.system.dismiss_settings_error();
    broadcast_system(&app, &state);
    Json(json!({ "ok": true, "system": state })).into_response()
}

#[derive(Deserialize)]
struct HostnameRequest {
    hostname: String,
}

async fn api_system_hostname(
    State(app): State<Arc<App>>,
    Json(req): Json<HostnameRequest>,
) -> Response {
    let sys = app.system.clone();
    let res = tokio::task::spawn_blocking(move || sys.set_hostname(&req.hostname)).await;
    match res {
        Ok(Ok(state)) => {
            broadcast_system(&app, &state);
            Json(json!({ "ok": true, "system": state })).into_response()
        }
        Ok(Err((code, msg))) => {
            let status = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            if status == StatusCode::INTERNAL_SERVER_ERROR {
                broadcast_system(&app, &app.system.snapshot());
            }
            wifi_error_response(status, msg)
        }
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

/// 使うデバイスを開いていないか。配線がどのデバイスも使っていないときも、挿した機器を選べるよう一覧を追う
fn needs_device_poll(app: &App) -> bool {
    let want = app
        .shared
        .graph
        .required_device()
        .unwrap_or_else(|| NO_INTERFACE.to_string());
    let current = app.audio.current();
    current == NO_INTERFACE || (want != NO_INTERFACE && current != want)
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

/// 構成変化（および起動・切断直後）に目当ての機器がまだ一覧に出てこないとき、
/// udev の権限付与などの遅れに追従するため再列挙を続ける回数（2 秒 × 5 回 = 10 秒）。
const RELIST_RETRIES_AFTER_CHANGE: u8 = 5;

#[derive(Default)]
struct DevicePollState {
    last_topology: Option<String>,
    initialized: bool,
    relist_retries_left: u8,
}

impl DevicePollState {
    fn after_initial_listing(topology: Option<String>, waiting_unlisted: bool) -> Self {
        Self {
            last_topology: topology,
            initialized: true,
            relist_retries_left: if waiting_unlisted {
                RELIST_RETRIES_AFTER_CHANGE
            } else {
                0
            },
        }
    }
}

fn is_waiting_for_unlisted_device(app: &App) -> bool {
    if !needs_device_poll(app) {
        return false;
    }
    let Some(want) = app.shared.graph.required_device() else {
        // どの機器が現れるか分からないので、遅れて使えるようになる機器を待つ
        return true;
    };
    !app.devices.read().unwrap().iter().any(|d| d.id == want)
}

fn select_required_device<S>(app: &App, want: &str, select_fn: S) -> bool
where
    S: FnOnce(&str) -> Result<()>,
{
    let prev_err = app.audio.last_error();
    let res = select_fn(want);
    match res {
        Ok(()) => {
            // 列挙時に使用中で 0ch のまま載っていた機器も、開けた時点の実測チャンネル数へ更新する
            let (ch_in, ch_out) = app.audio.channels();
            if ch_out > 0 {
                let mut devices = app.devices.write().unwrap();
                if let Some(d) = devices.iter_mut().find(|d| d.id == want) {
                    d.inputs = ch_in;
                    d.outputs = ch_out;
                }
            }
            tracing::info!("待機していたインターフェース {want} を開いた");
            true
        }
        Err(e) => {
            let msg = format!("{e:#}");
            if prev_err.as_deref() != Some(msg.as_str()) {
                tracing::warn!("インターフェース {want} を開けなかった: {msg}");
                let _ = app
                    .events_tx
                    .send(json!({"t": "error", "message": e.to_string()}).to_string());
                true
            } else {
                false
            }
        }
    }
}

async fn reconcile_devices_with<F>(app: &App, force_broadcast: bool, list_fn: F)
where
    F: FnOnce() -> Vec<DeviceInfo> + Send + 'static,
{
    // デバイスを開いている間は ALSA を再列挙しない（使用中の PCM を開いて一覧がちらついたりログが出たりするのを防ぐ）
    if app.audio.current() != NO_INTERFACE {
        if force_broadcast {
            publish(app, || state_json(app));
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
            changed |= select_required_device(app, &want, |id| {
                tokio::task::block_in_place(|| app.audio.select(id))
            });
        }
    }
    if force_broadcast || changed {
        publish(app, || state_json(app));
    }
}

async fn poll_devices_with<T, L, S>(
    app: &App,
    poll: &mut DevicePollState,
    topology_fn: T,
    list_fn: L,
    select_fn: S,
) where
    T: FnOnce() -> Option<String>,
    L: FnOnce() -> Vec<DeviceInfo> + Send + 'static,
    S: FnOnce(&str) -> Result<()>,
{
    if !needs_device_poll(app) {
        poll.relist_retries_left = 0;
        return;
    }
    // 列挙前に構成を読むことで、列挙中に機器が挿さっても次の拍で変化として拾える
    let topology = topology_fn();
    let want = app
        .shared
        .graph
        .required_device()
        .unwrap_or_else(|| NO_INTERFACE.to_string());
    let waiting = want != NO_INTERFACE;
    let topology_changed = match (&topology, poll.initialized) {
        // 構成を読めない環境で、待つ機器も無いのに列挙し続けない
        (None, true) if !waiting => false,
        (None, _) | (Some(_), false) => true,
        (Some(cur), true) => poll.last_topology.as_ref() != Some(cur),
    };
    poll.last_topology = topology;
    poll.initialized = true;

    let should_relist = topology_changed || poll.relist_retries_left > 0;
    if should_relist {
        let mut changed = refresh_devices_with(app, list_fn).await;
        let present = app.devices.read().unwrap().iter().any(|d| d.id == want);
        if present && app.audio.current() != want {
            changed |= select_required_device(app, &want, select_fn);
        }
        if waiting && (app.audio.current() == want || present) {
            poll.relist_retries_left = 0;
        } else if topology_changed {
            poll.relist_retries_left = RELIST_RETRIES_AFTER_CHANGE;
        } else {
            poll.relist_retries_left = poll.relist_retries_left.saturating_sub(1);
        }
        if changed {
            let _ = app.events_tx.send(state_json(app).to_string());
        }
        return;
    }

    // 構成が変わらなくても、既に一覧にある機器（使用中などで開けなかった機器）は列挙せずに開き直す
    let present = app.devices.read().unwrap().iter().any(|d| d.id == want);
    if present && select_required_device(app, &want, select_fn) {
        let _ = app.events_tx.send(state_json(app).to_string());
    }
}

/// デバイスの抜き差しや遅れて見えた USB オーディオに追従する
async fn device_watch_loop(app: Arc<App>, mut fail_rx: FailureRx, mut poll: DevicePollState) {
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
                    let before = alsa_topology_signature();
                    reconcile_devices(&app, true).await;
                    poll = DevicePollState::after_initial_listing(
                        before,
                        is_waiting_for_unlisted_device(&app),
                    );
                }
            }
            _ = tick.tick() => {
                let in_use = app.shared.graph.required_device();
                poll_devices_with(
                    &app,
                    &mut poll,
                    alsa_topology_signature,
                    move || list_devices(in_use.as_deref()),
                    |id| tokio::task::block_in_place(|| app.audio.select(id)),
                )
                .await;
            }
        }
    }
}

fn log_audio_rt_change(snap: &AudioRtSnapshot) {
    let cpus = snap.cpus.as_deref().unwrap_or("指定なし");
    let thread = snap.thread.as_str();
    match snap.state {
        RtState::Pending => {}
        RtState::Active => {
            let prio = snap.priority.unwrap_or(0);
            tracing::info!(
                "音声スレッド（{thread}）を SCHED_FIFO（優先度 {prio}）に設定した（コア: {cpus}）"
            );
        }
        RtState::Failed => {
            let policy = if snap.policy_ok {
                format!("SCHED_FIFO {} 成功", snap.priority.unwrap_or(0))
            } else {
                format!(
                    "SCHED_FIFO 失敗: {}",
                    snap.policy_error.as_deref().unwrap_or("不明なエラー")
                )
            };
            let affinity = if !snap.affinity_configured {
                "コア固定なし".to_string()
            } else if snap.affinity_ok {
                format!("コア {cpus} 固定成功")
            } else {
                format!(
                    "コア {cpus} 固定失敗: {}",
                    snap.affinity_error.as_deref().unwrap_or("不明なエラー")
                )
            };
            tracing::warn!(
                "音声スレッド（{thread}）のリアルタイム設定に失敗した: {policy} / {affinity}"
            );
        }
        RtState::Unsupported => {
            tracing::info!(
                "音声スレッド（{thread}）のリアルタイム設定はこの OS では OS 側に任せる"
            );
        }
    }
}

/// 前回の計測からの増分と累計は同じ読み取り値から求める。
fn sample_xruns(side: &str, counter: &AtomicU64, previous: &mut u64) -> (u64, u64) {
    let total = counter.load(Ordering::Relaxed);
    let count = total.wrapping_sub(*previous);
    *previous = total;
    if count > 0 {
        tracing::warn!(
            "{side}ストリームのアンダーラン/オーバーラン: {count} 回（累計 {total} 回）"
        );
    }
    (count, total)
}

/// 計測値を 10Hz で全クライアントに配る
async fn status_loop(app: Arc<App>) {
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut last_amp_failures = 0u64;
    let mut last_underruns = 0u64;
    let mut last_input_xruns = 0;
    let mut last_output_xruns = 0;
    let mut last_rt_gen = 0u64;
    let mut last_input_rt_gen = 0u64;
    let mut last_thermal_read: Option<std::time::Instant> = None;
    let mut cached_thermal: Option<crate::system::thermal::ThermalReading> = None;
    let mut tick_count = 0u64;
    loop {
        tick.tick().await;
        let sh = &app.shared;
        // 画面を開いていなくても、足元のスイッチで動いた位置を保存する
        tick_count += 1;
        if tick_count.is_multiple_of(10) {
            sh.graph.save_if_dirty();
        }
        let audio_cpus = sh.rt_config.audio_cpus().map(CpuSet::as_str);
        let rt_gen = sh.audio_rt.generation();
        if rt_gen != last_rt_gen {
            last_rt_gen = rt_gen;
            log_audio_rt_change(&sh.audio_rt.snapshot(audio_cpus));
        }
        let input_rt_gen = sh.audio_input_rt.generation();
        if input_rt_gen != last_input_rt_gen {
            last_input_rt_gen = input_rt_gen;
            log_audio_rt_change(&sh.audio_input_rt.snapshot(audio_cpus));
        }
        let m = &sh.meters;
        // 計測画面を開いていないときもストリームの警告を残す。
        let (input_xruns, input_xruns_total) =
            sample_xruns("入力", &m.input_xruns, &mut last_input_xruns);
        let (output_xruns, output_xruns_total) =
            sample_xruns("出力", &m.output_xruns, &mut last_output_xruns);
        let (mem_full, max_len) = sh.graph.maintain_looper();
        // 画面が接続していなくても（MIDI のみ・キオスク再起動中など）実測重みを更新する
        sh.graph.poll_weights();
        let stalled = m.helper_stalled.load(Ordering::Acquire);
        if !stalled && app.events_tx.receiver_count() == 0 {
            continue;
        }
        // `build_rig` で NAM パックの読み込み失敗状態が変わったら、接続中の画面へ知らせる
        if sh.graph.take_dsp_errors_changed() {
            publish(&app, || json!({"t": "graph", "graph": sh.graph.view()}));
        }
        if let Some(save_error) = sh.graph.take_save_error_changed() {
            publish(&app, || json!({"t": "save_error", "error": save_error}));
        }
        if mem_full {
            let _ = app.events_tx.send(
                json!({"t": "error", "message": "ルーパーのメモリ枠を使い切りました。鳴っているループはそのまま再生されます"})
                    .to_string(),
            );
        }
        if max_len {
            let _ = app.events_tx.send(
                json!({"t": "error", "message": "ループの最長（5 分）に達したため録音を終えて再生へ移りました"})
                    .to_string(),
            );
        }
        // 前回の配信からの増分（エンジンが作り直されて累計が減ったときは今の値）
        let fails = m.amp_failures.load(Ordering::Relaxed);
        let amp_failures = fails.checked_sub(last_amp_failures).unwrap_or(fails);
        last_amp_failures = fails;
        let underruns = m.input_underruns.load(Ordering::Relaxed);
        let input_underruns = underruns.saturating_sub(last_underruns);
        last_underruns = underruns;
        let node_loads = sh.graph.take_loads();
        let node_meters = sh.graph.take_meters();
        let audio_rt = sh.audio_rt.snapshot(audio_cpus);
        let audio_input_rt = sh.audio_input_rt.snapshot(audio_cpus);
        if last_thermal_read.is_none_or(|t| t.elapsed() >= Duration::from_secs(2)) {
            last_thermal_read = Some(std::time::Instant::now());
            cached_thermal = crate::system::thermal::read_thermal();
        }
        let msg = json!({
            "t": "status",
            "dsp_load": m.dsp_load.take(0.0),
            "pipeline": sh.rt_config.helper_cpu().map(|cpu| json!({
                "cpu": cpu,
                "main_load": m.main_load.take(0.0),
                "helper_load": m.helper_load.take(0.0),
                "wait_misses": m.wait_misses.load(Ordering::Relaxed),
                "error": sh.helper_error.lock().unwrap().clone(),
                "stalled": stalled,
            })),
            "amp_failures": amp_failures,
            "input_underruns": input_underruns,
            "input_xruns": input_xruns,
            "input_xruns_total": input_xruns_total,
            "output_xruns": output_xruns,
            "output_xruns_total": output_xruns_total,
            "node_loads": node_loads,
            "node_meters": node_meters,
            "clients": app.audio_tx.receiver_count(),
            "audio_rt": audio_rt,
            "audio_input_rt": audio_input_rt,
            "thermal": cached_thermal,
        });
        let _ = app.events_tx.send(msg.to_string());
        // 作り直しに時間がかかる場合も、先に停止理由を表示する。
        if stalled {
            tracing::error!("補助が応答しないため、同じ入出力で音声エンジンを作り直す");
            if let Err(e) = tokio::task::block_in_place(|| app.audio.recover_helper()) {
                tracing::error!("音声の再開に失敗した: {e:#}");
                let _ = app
                    .events_tx
                    .send(json!({"t":"error","message":e.to_string()}).to_string());
            }
            publish(&app, || state_json(&app));
        }
    }
}

async fn ws_handler(ws: WebSocketUpgrade, State(app): State<Arc<App>>) -> Response {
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
    use std::sync::{Arc, RwLock};

    use tokio::sync::broadcast;

    use super::{
        App, DevicePollState, is_captive_redirect, needs_device_poll, poll_devices_with,
        reconcile_devices_with,
    };
    use crate::assets::wav::Sample;
    use crate::audio_io::{AudioManager, DeviceInfo};
    use crate::control::{GraphStore, Shared};
    use crate::nodes::Resources;
    use crate::realtime::MAX_BLOCK;
    use crate::system::SystemManager;
    use crate::wifi::WifiConfig;

    fn test_graph() -> GraphStore {
        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
            nam_packs: vec![],
        });
        let samples = Arc::new(vec![Arc::new(Sample {
            name: "s".into(),
            path: PathBuf::from("s"),
            frames: vec![0.0; 128],
            source_rate: 48000,
            source_channels: 1,
        })]);
        GraphStore::load(None, res, samples, MAX_BLOCK).unwrap()
    }

    fn test_app() -> App {
        test_app_with(test_graph())
    }

    /// 配線を渡して作る（保存はしない）
    pub(super) fn test_app_with(graph: GraphStore) -> App {
        test_app_with_shared(Arc::new(Shared::new(graph)))
    }

    fn test_app_with_shared(shared: Arc<Shared>) -> App {
        let (audio_tx, _) = broadcast::channel(4);
        let (events_tx, _) = broadcast::channel(4);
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
            midi: Arc::default(),
            foot_tx: std::sync::mpsc::channel().0,
            publishing: std::sync::Mutex::new(()),
            nams_dir: test_dir.join("nams"),
            nam_upload_lock: tokio::sync::Mutex::new(()),
        }
    }

    fn capture_warnings() -> (
        tracing::subscriber::DefaultGuard,
        tokio::sync::mpsc::UnboundedReceiver<String>,
    ) {
        use tokio::sync::mpsc;

        struct Log(mpsc::UnboundedSender<String>);
        impl std::io::Write for Log {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0
                    .send(String::from_utf8_lossy(buf).into_owned())
                    .unwrap();
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let (tx, logs) = mpsc::unbounded_channel();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::WARN)
            .with_writer(move || Log(tx.clone()))
            .finish();
        (tracing::subscriber::set_default(subscriber), logs)
    }

    #[tokio::test]
    async fn status_counts_stream_xruns_separately_and_keeps_totals() {
        use crate::audio_io::{input, output};
        use cpal::ErrorKind;
        use std::time::Duration;
        use tokio::time::timeout;

        let app = Arc::new(test_app());
        let (_guard, mut logs) = capture_warnings();
        assert_eq!(app.events_tx.receiver_count(), 0);
        let (fail_tx, mut failures) = tokio::sync::mpsc::channel(4);
        let record = input::error_callback(app.shared.clone(), 1, fail_tx.clone());
        let play = output::error_callback(app.shared.clone(), 1, fail_tx);
        record(ErrorKind::Xrun.into());
        play(ErrorKind::Xrun.into());
        play(ErrorKind::DeviceChanged.into());
        play(ErrorKind::Xrun.into());
        assert!(matches!(
            failures.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ));

        assert_eq!(app.shared.meters.input_xruns.load(Ordering::Relaxed), 1);
        assert_eq!(app.shared.meters.output_xruns.load(Ordering::Relaxed), 2);

        // 画面を閉じている間も入出力の警告を記録する。両方の出力を待ってから購読する。
        let task = tokio::spawn(super::status_loop(app.clone()));
        let limit = Duration::from_secs(2);
        let first = timeout(limit, logs.recv()).await.unwrap().unwrap();
        let second = timeout(limit, logs.recv()).await.unwrap().unwrap();
        let warnings = first + &second;
        assert!(warnings.contains("入力ストリームのアンダーラン/オーバーラン: 1 回"));
        assert!(warnings.contains("出力ストリームのアンダーラン/オーバーラン: 2 回"));

        // 購読前の通知は累計だけに残り、購読後の通知は次の配信で一度だけ増分に現れる。
        let mut events = app.events_tx.subscribe();
        let mut check_status =
            async |input: u64, output: u64, input_total: u64, output_total: u64| {
                let msg = timeout(limit, events.recv()).await.unwrap().unwrap();
                let status: serde_json::Value = serde_json::from_str(&msg).unwrap();
                assert_eq!(status["t"], "status");
                assert_eq!(status["input_xruns"], input);
                assert_eq!(status["output_xruns"], output);
                assert_eq!(status["input_xruns_total"], input_total);
                assert_eq!(status["output_xruns_total"], output_total);
                assert_eq!(status["input_underruns"], 0);
            };
        check_status(0, 0, 1, 2).await;
        record(ErrorKind::Xrun.into());
        play(ErrorKind::Xrun.into());
        play(ErrorKind::Xrun.into());
        check_status(1, 2, 2, 4).await;
        check_status(0, 0, 2, 4).await;
        task.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn helper_timeout_recovers_without_status_subscribers() {
        use crate::control::Engine;
        use crate::realtime::AudioRtConfig;
        use std::time::Duration;

        let config = AudioRtConfig::new(None, None, Some("3".into())).unwrap();
        let shared = Arc::new(Shared::with_rt(test_graph(), config));
        let app = Arc::new(test_app_with_shared(shared.clone()));
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let mut engine = Engine::with_helper_probe(shared.clone(), move || {
            let _ = gate.recv();
        });
        assert!(engine.render_timed(32, None).stalled);
        assert!(shared.meters.helper_stalled.load(Ordering::Acquire));
        drop(release);
        drop(engine);

        assert_eq!(app.events_tx.receiver_count(), 0);
        let task = tokio::spawn(super::status_loop(app.clone()));
        tokio::time::timeout(Duration::from_secs(5), async {
            while shared.audio_rt.generation() == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        task.abort();
        let _ = task.await;
        app.audio.stop_for_test();
        assert!(!shared.meters.helper_stalled.load(Ordering::Acquire));
        assert!(
            shared
                .helper_error
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .contains("応答")
        );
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
    fn needs_device_poll_until_a_device_is_open() {
        let app = test_app();
        assert!(needs_device_poll(&app));

        app.shared
            .graph
            .set_port("n1", "ch:1@device:hx")
            .expect("n1 is input");
        assert!(needs_device_poll(&app));

        app.audio.set_open_device_for_test("device:hx");
        assert!(!needs_device_poll(&app));
    }

    /// どのパッチも機器を使っていないとき（初期状態など）も、後から挿した機器が画面の一覧に出る
    #[tokio::test]
    async fn poll_devices_lists_plugged_device_even_when_no_patch_uses_one() {
        let app = test_app();
        let mut events = app.events_tx.subscribe();
        let before = "cards:\n0 [hdmi]\npcm:\n";
        let after = "cards:\n0 [hdmi]\n1 [hx]\npcm:\n";
        let mut poll = DevicePollState {
            last_topology: Some(before.into()),
            initialized: true,
            relist_retries_left: 0,
        };
        let list_calls = Arc::new(AtomicU16::new(0));
        // 挿す前 → 挿した直後（まだ開く権限が無く 0ch）→ 使える
        for (topology, inputs, want_calls) in [(before, 0, 0), (after, 0, 1), (after, 2, 2)] {
            let c = list_calls.clone();
            poll_devices_with(
                &app,
                &mut poll,
                || Some(topology.into()),
                move || {
                    c.fetch_add(1, Ordering::Relaxed);
                    vec![DeviceInfo {
                        id: "device:hx".into(),
                        label: "HX Stomp".into(),
                        inputs,
                        outputs: inputs,
                        aliases: vec![],
                    }]
                },
                |_| panic!("選んでいない機器を開かない"),
            )
            .await;
            assert_eq!(list_calls.load(Ordering::Relaxed), want_calls);
        }
        assert_eq!(app.devices.read().unwrap()[0].inputs, 2);
        for _ in 0..2 {
            assert!(events.try_recv().unwrap().contains("device:hx"));
        }

        // 構成が落ち着けば列挙をやめる
        for _ in 0..10 {
            let c = list_calls.clone();
            poll_devices_with(
                &app,
                &mut poll,
                || Some(after.into()),
                move || {
                    c.fetch_add(1, Ordering::Relaxed);
                    vec![]
                },
                |_| panic!("選んでいない機器を開かない"),
            )
            .await;
        }
        assert_eq!(
            list_calls.load(Ordering::Relaxed),
            1 + u16::from(super::RELIST_RETRIES_AFTER_CHANGE)
        );
    }

    #[tokio::test]
    async fn poll_devices_skips_enumeration_without_topology_change_and_opens_on_change() {
        let app = test_app();
        app.shared
            .graph
            .set_port("n1", "ch:1@device:hx")
            .expect("n1 is input");

        let mut poll = DevicePollState {
            last_topology: Some("cards:\n0 [hdmi]\npcm:\n".into()),
            initialized: true,
            relist_retries_left: 0,
        };
        let list_calls = Arc::new(AtomicU16::new(0));
        let select_calls = Arc::new(AtomicU16::new(0));

        // 変化が無ければ列挙も選択もしない
        poll_devices_with(
            &app,
            &mut poll,
            || Some("cards:\n0 [hdmi]\npcm:\n".into()),
            {
                let c = list_calls.clone();
                move || {
                    c.fetch_add(1, Ordering::Relaxed);
                    vec![]
                }
            },
            |_| {
                select_calls.fetch_add(1, Ordering::Relaxed);
                Ok(())
            },
        )
        .await;
        assert_eq!(list_calls.load(Ordering::Relaxed), 0);
        assert_eq!(select_calls.load(Ordering::Relaxed), 0);

        // 構成が変わったら列挙して開く
        poll_devices_with(
            &app,
            &mut poll,
            || Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
            {
                let c = list_calls.clone();
                move || {
                    c.fetch_add(1, Ordering::Relaxed);
                    vec![DeviceInfo {
                        id: "device:hx".into(),
                        label: "HX Stomp".into(),
                        inputs: 2,
                        outputs: 2,
                        aliases: vec![],
                    }]
                }
            },
            |id| {
                select_calls.fetch_add(1, Ordering::Relaxed);
                app.audio.set_open_device_for_test(id);
                Ok(())
            },
        )
        .await;
        assert_eq!(list_calls.load(Ordering::Relaxed), 1);
        assert_eq!(select_calls.load(Ordering::Relaxed), 1);
        assert_eq!(app.audio.current(), "device:hx");
    }

    #[tokio::test]
    async fn poll_devices_retries_open_without_relisting_when_device_already_present() {
        let app = test_app();
        app.shared
            .graph
            .set_port("n1", "ch:1@device:hx")
            .expect("n1 is input");
        *app.devices.write().unwrap() = vec![DeviceInfo {
            id: "device:hx".into(),
            label: "HX Stomp".into(),
            inputs: 2,
            outputs: 2,
            aliases: vec![],
        }];

        let mut poll = DevicePollState {
            last_topology: Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
            initialized: true,
            relist_retries_left: 0,
        };
        let list_calls = Arc::new(AtomicU16::new(0));
        let select_calls = Arc::new(AtomicU16::new(0));

        // 最初は使用中で開くのに失敗するが、列挙はしない
        poll_devices_with(
            &app,
            &mut poll,
            || Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
            {
                let c = list_calls.clone();
                move || {
                    c.fetch_add(1, Ordering::Relaxed);
                    vec![]
                }
            },
            |_| {
                select_calls.fetch_add(1, Ordering::Relaxed);
                anyhow::bail!("device busy")
            },
        )
        .await;
        assert_eq!(list_calls.load(Ordering::Relaxed), 0);
        assert_eq!(select_calls.load(Ordering::Relaxed), 1);
        assert_eq!(app.audio.current(), "none");

        // 次の拍でも変化なしのまま開き直しを試み、解放されていれば開く
        poll_devices_with(
            &app,
            &mut poll,
            || Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
            {
                let c = list_calls.clone();
                move || {
                    c.fetch_add(1, Ordering::Relaxed);
                    vec![]
                }
            },
            |id| {
                select_calls.fetch_add(1, Ordering::Relaxed);
                app.audio.set_open_device_for_test(id);
                Ok(())
            },
        )
        .await;
        assert_eq!(list_calls.load(Ordering::Relaxed), 0);
        assert_eq!(select_calls.load(Ordering::Relaxed), 2);
        assert_eq!(app.audio.current(), "device:hx");
    }

    #[tokio::test]
    async fn poll_devices_enumerates_when_topology_unavailable() {
        let app = test_app();
        app.shared
            .graph
            .set_port("n1", "ch:1@device:hx")
            .expect("n1 is input");

        let mut poll = DevicePollState {
            last_topology: None,
            initialized: true,
            relist_retries_left: 0,
        };
        let list_calls = Arc::new(AtomicU16::new(0));
        poll_devices_with(
            &app,
            &mut poll,
            || None,
            {
                let c = list_calls.clone();
                move || {
                    c.fetch_add(1, Ordering::Relaxed);
                    vec![]
                }
            },
            |_| Ok(()),
        )
        .await;
        assert_eq!(list_calls.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn poll_devices_keeps_relisting_briefly_when_changed_device_appears_late() {
        let app = test_app();
        app.shared
            .graph
            .set_port("n1", "ch:1@device:hx")
            .expect("n1 is input");

        let mut poll = DevicePollState {
            last_topology: Some("cards:\n0 [hdmi]\npcm:\n".into()),
            initialized: true,
            relist_retries_left: 0,
        };
        let list_calls = Arc::new(AtomicU16::new(0));

        // 1 拍目: 構成は変わったが、udev 権限待ち等でまだ一覧に出てこない
        poll_devices_with(
            &app,
            &mut poll,
            || Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
            {
                let c = list_calls.clone();
                move || {
                    c.fetch_add(1, Ordering::Relaxed);
                    vec![]
                }
            },
            |_| Ok(()),
        )
        .await;
        assert_eq!(list_calls.load(Ordering::Relaxed), 1);
        assert!(poll.relist_retries_left > 0);

        // 2 拍目: 構成は同じだが再列挙を続け、権限が付いた機器を見つけて開く
        poll_devices_with(
            &app,
            &mut poll,
            || Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
            {
                let c = list_calls.clone();
                move || {
                    c.fetch_add(1, Ordering::Relaxed);
                    vec![DeviceInfo {
                        id: "device:hx".into(),
                        label: "HX Stomp".into(),
                        inputs: 2,
                        outputs: 2,
                        aliases: vec![],
                    }]
                }
            },
            |id| {
                app.audio.set_open_device_with_channels_for_test(id, 2, 2);
                Ok(())
            },
        )
        .await;
        assert_eq!(list_calls.load(Ordering::Relaxed), 2);
        assert_eq!(app.audio.current(), "device:hx");
        assert_eq!(poll.relist_retries_left, 0);
    }

    #[tokio::test]
    async fn poll_devices_updates_zero_channels_after_opening_busy_device() {
        let app = test_app();
        app.shared
            .graph
            .set_port("n1", "ch:1@device:hx")
            .expect("n1 is input");
        *app.devices.write().unwrap() = vec![DeviceInfo {
            id: "device:hx".into(),
            label: "HX Stomp".into(),
            inputs: 0,
            outputs: 0,
            aliases: vec![],
        }];

        let mut poll = DevicePollState {
            last_topology: Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
            initialized: true,
            relist_retries_left: 0,
        };
        let list_calls = Arc::new(AtomicU16::new(0));
        poll_devices_with(
            &app,
            &mut poll,
            || Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
            {
                let c = list_calls.clone();
                move || {
                    c.fetch_add(1, Ordering::Relaxed);
                    vec![]
                }
            },
            |id| {
                app.audio.set_open_device_with_channels_for_test(id, 8, 8);
                Ok(())
            },
        )
        .await;
        assert_eq!(list_calls.load(Ordering::Relaxed), 0);
        assert_eq!(app.audio.current(), "device:hx");
        let dev = app.devices.read().unwrap()[0].clone();
        assert_eq!((dev.inputs, dev.outputs), (8, 8));
    }

    #[tokio::test]
    async fn poll_devices_catches_topology_change_occurring_during_listing() {
        let app = test_app();
        app.shared
            .graph
            .set_port("n1", "ch:1@device:hx")
            .expect("n1 is input");

        // 起動時や切断直後の列挙前に読んだ構成（まだ挿さっていない）
        let mut poll =
            DevicePollState::after_initial_listing(Some("cards:\n0 [hdmi]\npcm:\n".into()), false);
        let list_calls = Arc::new(AtomicU16::new(0));

        // 次の拍では、前の列挙中に挿さった変化を確実に検知して列挙・オープンする
        poll_devices_with(
            &app,
            &mut poll,
            || Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
            {
                let c = list_calls.clone();
                move || {
                    c.fetch_add(1, Ordering::Relaxed);
                    vec![DeviceInfo {
                        id: "device:hx".into(),
                        label: "HX Stomp".into(),
                        inputs: 2,
                        outputs: 2,
                        aliases: vec![],
                    }]
                }
            },
            |id| {
                app.audio.set_open_device_with_channels_for_test(id, 2, 2);
                Ok(())
            },
        )
        .await;
        assert_eq!(list_calls.load(Ordering::Relaxed), 1);
        assert_eq!(app.audio.current(), "device:hx");
    }

    #[test]
    fn captive_redirect_triggers_on_probes_and_ap_foreign_hosts() {
        assert!(is_captive_redirect(
            false,
            8787,
            Some("captive.apple.com"),
            "/hotspot-detect.html",
            || panic!("判定パスでは active_hostname を呼ばない")
        ));
        assert!(is_captive_redirect(
            true,
            8787,
            Some("connectivitycheck.gstatic.com"),
            "/generate_204",
            || panic!("判定パスでは active_hostname を呼ばない")
        ));
        assert!(is_captive_redirect(
            true,
            8787,
            Some("192.168.4.1"),
            "/",
            || "vertfx".to_string()
        ));
        assert!(!is_captive_redirect(
            true,
            8787,
            Some("192.168.4.1:8787"),
            "/",
            || "vertfx".to_string()
        ));
        assert!(!is_captive_redirect(
            true,
            8787,
            Some("vertfx-1.local:8787"),
            "/",
            || "vertfx-1".to_string()
        ));
        assert!(is_captive_redirect(
            true,
            8787,
            Some("other.local:8787"),
            "/",
            || "vertfx-1".to_string()
        ));
        assert!(!is_captive_redirect(
            false,
            8787,
            Some("atelier.local:8787"),
            "/",
            || panic!("AP 停止中は active_hostname を呼ばない")
        ));
    }

    #[tokio::test]
    async fn static_handler_redirects_captive_probes_even_when_ap_inactive() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let app = test_app();
        assert!(!crate::wifi::is_ap_active(&app.wifi));
        let router = super::build_router(Arc::new(app));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        for (host, path) in [
            ("connectivitycheck.gstatic.com", "/generate_204"),
            ("captive.apple.com", "/hotspot-detect.html"),
        ] {
            let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
            let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
            stream.write_all(req.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            stream.read_to_end(&mut buf).await.unwrap();
            let resp = String::from_utf8_lossy(&buf);
            assert!(resp.starts_with("HTTP/1.1 302"), "{path}: {resp}");
            assert!(
                resp.contains("location: http://192.168.4.1:8787/?wifi=1")
                    || resp.contains("Location: http://192.168.4.1:8787/?wifi=1"),
                "{path}: {resp}"
            );
        }

        server.abort();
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

    #[tokio::test]
    async fn hostname_api_validates_updates_and_broadcasts_in_fake_mode() {
        use super::{HostnameRequest, Json, State, StatusCode, api_system_hostname};
        use axum::body::to_bytes;

        let dir = std::env::temp_dir().join(format!("vertfx-srv-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut app = test_app();
        app.system = SystemManager::for_fake_hostname_test(&dir);
        let app = Arc::new(app);
        let mut rx = app.events_tx.subscribe();

        // 不正値は 400 で弾く
        let bad = api_system_hostname(
            State(app.clone()),
            Json(HostnameRequest {
                hostname: "Bad.Host".to_string(),
            }),
        )
        .await;
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
        let bad_bytes = to_bytes(bad.into_body(), usize::MAX).await.unwrap();
        let bad_json: serde_json::Value = serde_json::from_slice(&bad_bytes).unwrap();
        assert!(bad_json["error"].as_str().is_some());

        // 正常値は 200 で反映し WebSocket 配信する
        let ok = api_system_hostname(
            State(app.clone()),
            Json(HostnameRequest {
                hostname: "vertfx-7".to_string(),
            }),
        )
        .await;
        assert_eq!(ok.status(), StatusCode::OK);
        let msg: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(msg["t"], "system");
        assert_eq!(msg["system"]["hostname"]["configured"], "vertfx-7");
        assert_eq!(msg["system"]["hostname"]["active"], "vertfx-7");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hostname_api_broadcasts_error_state_on_500() {
        use super::{HostnameRequest, Json, State, StatusCode, api_system_hostname};
        use crate::system::write_hostname_status;

        let dir = std::env::temp_dir().join(format!("vertfx-srv-host-500-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut app = test_app();
        app.system = SystemManager::for_hostname_test(&dir);
        // 保存先をディレクトリにして 500 失敗させ、配信される状態にエラーが入ることを確かめる
        std::fs::create_dir_all(app.system.config.hostname_path()).unwrap();
        write_hostname_status(
            &app.system.config,
            "vertfx-err",
            "vertfx",
            Some(
                "mDNS（avahi-daemon）を再起動できませんでした。もう一度「変更」を押してください。直らなければ本体を再起動してください",
            ),
            true,
        )
        .unwrap();

        let app = Arc::new(app);
        let mut rx = app.events_tx.subscribe();

        let res = api_system_hostname(
            State(app.clone()),
            Json(HostnameRequest {
                hostname: "vertfx-err".to_string(),
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);

        let expected_active = crate::system::read_kernel_hostname();
        let msg: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(msg["t"], "system");
        assert_eq!(msg["system"]["hostname"]["configured"], "vertfx-err");
        assert_eq!(msg["system"]["hostname"]["active"], expected_active);
        assert!(
            msg["system"]["hostname"]["error"]
                .as_str()
                .is_some_and(|s| s.contains("avahi-daemon")),
            "{msg}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn api_upload_nam_pack_registers_catalog_broadcasts_state_and_rejects_bad_zip() {
        use std::io::{Cursor, Write};
        use zip::write::SimpleFileOptions;

        use super::{
            HeaderMap, Query, State, StatusCode, UploadNamPackQuery, api_upload_nam_pack, header,
        };

        let dir =
            std::env::temp_dir().join(format!("vertfx-api-nampack-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut app = test_app();
        app.nams_dir = dir.clone();
        let app = Arc::new(app);
        let mut rx = app.events_tx.subscribe();

        let mut zip_headers = HeaderMap::new();
        zip_headers.insert(header::CONTENT_TYPE, "application/zip".parse().unwrap());

        // Content-Type が無い・text/plain は 415 で拒否する
        let no_ct = api_upload_nam_pack(
            State(app.clone()),
            HeaderMap::new(),
            Query(UploadNamPackQuery {
                filename: Some("a.zip".into()),
            }),
            axum::body::Body::empty(),
        )
        .await;
        assert_eq!(no_ct.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);

        let mut plain_headers = HeaderMap::new();
        plain_headers.insert(header::CONTENT_TYPE, "text/plain".parse().unwrap());
        let plain_ct = api_upload_nam_pack(
            State(app.clone()),
            plain_headers,
            Query(UploadNamPackQuery {
                filename: Some("a.zip".into()),
            }),
            axum::body::Body::empty(),
        )
        .await;
        assert_eq!(plain_ct.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);

        // 空ボディは 400
        let bad = api_upload_nam_pack(
            State(app.clone()),
            zip_headers.clone(),
            Query(UploadNamPackQuery {
                filename: Some("empty.zip".into()),
            }),
            axum::body::Body::empty(),
        )
        .await;
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

        // 正常 ZIP は 201 となり、カタログ更新が WebSocket イベントへ配信される
        let lstm = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/nam/lstm.nam"),
        )
        .unwrap();
        let wn = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/nam/wavenet.nam"),
        )
        .unwrap();
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            zw.start_file("clean.nam", opts).unwrap();
            zw.write_all(&lstm).unwrap();
            zw.start_file("lead.nam", opts).unwrap();
            zw.write_all(&wn).unwrap();
            zw.finish().unwrap();
        }
        let ok = api_upload_nam_pack(
            State(app.clone()),
            zip_headers,
            Query(UploadNamPackQuery {
                filename: Some("Tone3000 Amp.zip".into()),
            }),
            axum::body::Body::from(buf.into_inner()),
        )
        .await;
        assert_eq!(ok.status(), StatusCode::CREATED);

        let msg: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(msg["t"], "state");
        let products = msg["catalog"]["products"].as_array().unwrap();
        let pack = products
            .iter()
            .find(|p| p["id"] == "nampack:tone3000-amp")
            .expect("追加したパックがカタログに出る");
        assert_eq!(pack["name"], "Tone3000 Amp");
        assert_eq!(
            pack["variants"],
            serde_json::json!(["clean.nam", "lead.nam"])
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn api_upload_nam_pack_rejects_oversized_body_with_413() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let mut app = test_app();
        let dir =
            std::env::temp_dir().join(format!("vertfx-api-nampack-413-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        app.nams_dir = dir.clone();
        let router = super::build_router(Arc::new(app));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        // 本文を送らずに Content-Length 超過のヘッダだけを送る（大量書き込み中の TCP RST 競合を避けつつ即時拒否を検証する）
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let over_limit = super::nampack::MAX_ZIP_BYTES + 1;
        let req = format!(
            "POST /api/nam-packs?filename=big.zip HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/zip\r\nContent-Length: {over_limit}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        stream.read_to_end(&mut resp).await.unwrap();
        let head = String::from_utf8_lossy(&resp);
        assert!(head.starts_with("HTTP/1.1 413"), "got: {head}");
        let body = head.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
        let json: serde_json::Value = serde_json::from_str(body)
            .unwrap_or_else(|e| panic!("413 応答が JSON でない: {e}: {head}"));
        assert!(
            json["error"]
                .as_str()
                .is_some_and(|s| s.contains("ZIP ファイルが大きすぎます")),
            "got: {head}"
        );

        // Content-Length 無しで上限を超える本文も 413 JSON を返す
        use super::{UploadNamPackQuery, api_upload_nam_pack};
        use axum::extract::{Query, State};
        use axum::http::{HeaderMap, StatusCode, header};
        let mut zip_headers = HeaderMap::new();
        zip_headers.insert(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("application/zip"),
        );
        let oversized = vec![0u8; over_limit];
        let chunked_res = api_upload_nam_pack(
            State(Arc::new(test_app())),
            zip_headers,
            Query(UploadNamPackQuery {
                filename: Some("big.zip".into()),
            }),
            axum::body::Body::from(oversized),
        )
        .await;
        assert_eq!(chunked_res.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let chunked_bytes = axum::body::to_bytes(chunked_res.into_body(), 4096)
            .await
            .unwrap();
        let chunked_json: serde_json::Value = serde_json::from_slice(&chunked_bytes).unwrap();
        assert!(
            chunked_json["error"]
                .as_str()
                .is_some_and(|s| s.contains("ZIP ファイルが大きすぎます"))
        );

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn command_node_param_variant_failure_broadcasts_graph_rollback() {
        use super::commands::apply_command;
        use super::protocol::Command;
        use std::collections::HashSet;
        use std::io::{Cursor, Write};
        use zip::write::SimpleFileOptions;

        let dir =
            std::env::temp_dir().join(format!("vertfx-cmd-variant-err-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let lstm = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/nam/lstm.nam"),
        )
        .unwrap();
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            zw.start_file("01.nam", opts).unwrap();
            zw.write_all(&lstm).unwrap();
            zw.start_file("02.nam", opts).unwrap();
            zw.write_all(&lstm).unwrap();
            zw.finish().unwrap();
        }
        let imported = super::nampack::import_nam_pack_zip(
            &dir,
            Some("Rollback.zip"),
            &buf.into_inner(),
            MAX_BLOCK,
            &HashSet::new(),
        )
        .unwrap();
        let pack_dir = imported.pack.dir.clone();
        let kind = imported.pack.kind();
        let app = test_app();
        app.shared.graph.add_nam_pack(imported.pack);
        let node_id = app.shared.graph.add_node(&kind, 0.0, 0.0).unwrap();
        // 2 番目の実体ファイルを壊して切替を失敗させる
        std::fs::write(pack_dir.join("0001.nam"), "{broken").unwrap();

        let mut rx = app.events_tx.subscribe();
        let err = apply_command(
            &app,
            Command::NodeParam {
                id: node_id.clone(),
                param: "variant".into(),
                v: 1.0,
            },
        )
        .unwrap_err();
        assert!(!err.to_string().is_empty());

        let msg: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(msg["t"], "graph");
        let n = msg["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == node_id)
            .unwrap();
        assert_eq!(n["params"]["variant"], 0.0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn command_node_param_variant_recovery_broadcasts_graph_to_clear_dsp_error() {
        use super::commands::apply_command;
        use super::protocol::Command;
        use std::collections::HashSet;
        use std::io::{Cursor, Write};
        use zip::write::SimpleFileOptions;

        let dir =
            std::env::temp_dir().join(format!("vertfx-cmd-variant-recover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let lstm = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/nam/lstm.nam"),
        )
        .unwrap();
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            zw.start_file("01.nam", opts).unwrap();
            zw.write_all(&lstm).unwrap();
            zw.start_file("02.nam", opts).unwrap();
            zw.write_all(&lstm).unwrap();
            zw.finish().unwrap();
        }
        let imported = super::nampack::import_nam_pack_zip(
            &dir,
            Some("Recover.zip"),
            &buf.into_inner(),
            MAX_BLOCK,
            &HashSet::new(),
        )
        .unwrap();
        let pack_dir = imported.pack.dir.clone();
        let kind = imported.pack.kind();
        let base_app = test_app();
        let saved_samples = base_app.shared.graph.samples().clone();
        drop(base_app);

        // library.json に保存してから 0001.nam を壊して起動し、dsp_error が付いた状態にする
        let graph_file = dir.join("library.json");
        let saved_res = Arc::new(crate::nodes::Resources {
            nams: vec![],
            irs: vec![],
            nam_packs: vec![Arc::new(imported.pack)],
        });
        let store = crate::control::GraphStore::load(
            Some(&graph_file),
            saved_res,
            saved_samples.clone(),
            MAX_BLOCK,
        )
        .unwrap();
        let node_id = store.add_node(&kind, 0.0, 0.0).unwrap();
        store.set_param(&node_id, "variant", 1.0).unwrap();
        store
            .live_op(crate::control::LiveOp::PatchSave { patch: "p1".into() })
            .unwrap();
        drop(store);

        std::fs::write(pack_dir.join("0001.nam"), "{broken").unwrap();
        let reloaded_res = Arc::new(crate::nodes::Resources {
            nams: vec![],
            irs: vec![],
            nam_packs: super::nampack::load_nam_packs(&dir),
        });
        let store = crate::control::GraphStore::load(
            Some(&graph_file),
            reloaded_res,
            saved_samples,
            MAX_BLOCK,
        )
        .unwrap();
        let mut app = test_app();
        app.shared = Arc::new(crate::control::Shared::new(store));
        let _rig = app.shared.graph.build_rig(None);
        assert!(app.shared.graph.has_dsp_error(&node_id));
        // すでに下書きがある状態でも node_param ではなく graph を配って警告を消す
        app.shared
            .graph
            .set_param(&node_id, "input_db", 1.0)
            .unwrap();
        let _ = app.shared.graph.take_draft_started();

        std::fs::write(pack_dir.join("0001.nam"), &lstm).unwrap();
        let mut rx = app.events_tx.subscribe();
        apply_command(
            &app,
            Command::NodeParam {
                id: node_id.clone(),
                param: "variant".into(),
                v: 1.0,
            },
        )
        .unwrap();

        let msg: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(msg["t"], "graph", "dsp_error 解消時は graph を送るべき");
        let n = msg["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == node_id)
            .unwrap();
        assert!(n.get("dsp_error").is_none(), "dsp_error が消えているべき");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn api_upload_nam_pack_rejects_concurrent_upload_with_429() {
        use super::{UploadNamPackQuery, api_upload_nam_pack};
        use axum::extract::{Query, State};
        use axum::http::{HeaderMap, StatusCode, header};

        let app = Arc::new(test_app());
        let _guard = app.nam_upload_lock.lock().await;
        let mut zip_headers = HeaderMap::new();
        zip_headers.insert(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("application/zip"),
        );
        let res = api_upload_nam_pack(
            State(app.clone()),
            zip_headers,
            Query(UploadNamPackQuery {
                filename: Some("dup.zip".into()),
            }),
            axum::body::Body::from(b"not read".to_vec()),
        )
        .await;
        assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    }

    #[test]
    fn save_error_is_included_in_state_and_broadcast_on_change() {
        let dir = std::env::temp_dir().join(format!("vertfx-srv-saveerr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let lib_path = crate::storage::library_path(&dir);

        let base = test_app();
        let res = base.shared.graph.resources().clone();
        let samples = base.shared.graph.samples().clone();
        let graph =
            crate::control::GraphStore::load(Some(&lib_path), res, samples, MAX_BLOCK).unwrap();
        let shared = Arc::new(crate::control::Shared::new(graph));
        let (audio_tx, _) = broadcast::channel(8);
        let (events_tx, mut rx) = broadcast::channel(8);
        let (audio, _) = crate::audio_io::AudioManager::new(shared.clone(), audio_tx.clone(), 128);
        let (foot_tx, _) = std::sync::mpsc::channel();
        let app = Arc::new(super::App {
            shared,
            audio,
            audio_tx,
            events_tx,
            devices: std::sync::RwLock::new(vec![]),
            wifi: base.wifi.clone(),
            system: crate::system::SystemManager::for_test(&dir),
            listen_port: AtomicU16::new(8787),
            midi: Arc::default(),
            foot_tx,
            publishing: std::sync::Mutex::new(()),
            nams_dir: crate::storage::nams_dir(&dir),
            nam_upload_lock: tokio::sync::Mutex::new(()),
        });

        // 初期状態は save_error: null
        let st = super::protocol::state_json(&app);
        assert!(st["save_error"].is_null());

        // ディレクトリを置いて保存を失敗させる
        std::fs::create_dir_all(&lib_path).unwrap();
        let _ = app.shared.graph.add_node("ts808", 0.0, 0.0);
        assert!(app.shared.graph.save_error().is_some());
        if let Some(err) = app.shared.graph.take_save_error_changed() {
            super::publish(
                &app,
                || serde_json::json!({"t": "save_error", "error": err}),
            );
        }
        let msg: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(msg["t"], "save_error");
        assert!(msg["error"].as_str().is_some());

        let st_err = super::protocol::state_json(&app);
        assert!(st_err["save_error"].as_str().is_some());

        // 同じ失敗が続いても通知は繰り返さない
        app.shared.graph.save_if_dirty();
        assert!(app.shared.graph.take_save_error_changed().is_none());

        // 障害を取り除くと回復し、null が配信される
        std::fs::remove_dir(&lib_path).unwrap();
        app.shared.graph.save_if_dirty();
        let cleared = app
            .shared
            .graph
            .take_save_error_changed()
            .expect("回復通知が出るべき");
        super::publish(
            &app,
            || serde_json::json!({"t": "save_error", "error": cleared}),
        );
        let msg_ok: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(msg_ok["t"], "save_error");
        assert!(msg_ok["error"].is_null());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_buffer_size_updates_audio_even_if_settings_save_fails() {
        let dir = std::env::temp_dir().join(format!("vertfx-srv-buf-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let base = test_app();
        let shared = base.shared.clone();
        let (audio_tx, _) = broadcast::channel(8);
        let (events_tx, _) = broadcast::channel(8);
        let (audio, _) = crate::audio_io::AudioManager::new(shared.clone(), audio_tx.clone(), 128);
        let (foot_tx, _) = std::sync::mpsc::channel();
        let app = Arc::new(super::App {
            shared,
            audio,
            audio_tx,
            events_tx,
            devices: std::sync::RwLock::new(vec![]),
            wifi: base.wifi.clone(),
            system: crate::system::SystemManager::for_test(&dir),
            listen_port: AtomicU16::new(8787),
            midi: Arc::default(),
            foot_tx,
            publishing: std::sync::Mutex::new(()),
            nams_dir: crate::storage::nams_dir(&dir),
            nam_upload_lock: tokio::sync::Mutex::new(()),
        });

        // settings.json の場所にディレクトリを置いて保存を失敗させる
        std::fs::create_dir_all(crate::storage::settings_path(&dir)).unwrap();
        let res = super::commands::apply_command(
            &app,
            super::protocol::Command::SetBufferSize { size: 64 },
        );
        assert!(res.is_err(), "保存失敗時はエラーを返すべき");
        assert_eq!(app.audio.buffer_size(), 64, "音への反映は維持されるべき");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn status_loop_updates_weights_without_subscribers() {
        use crate::realtime::rig::weights::{CONFIRM_WINDOWS, MIN_SAMPLES};
        use std::time::Duration;

        let app = Arc::new(test_app());
        assert_eq!(
            app.events_tx.receiver_count(),
            0,
            "購読者 0 の状態を確かめる"
        );
        app.shared.graph.set_weight_block_size(32);
        let stats = app.shared.graph.stats_for("delay", 2);

        let task = tokio::spawn(super::status_loop(app.clone()));
        // 1 区間ずつ流して status_loop（100 ms 周期）に CONFIRM_WINDOWS 回吸い上げさせる
        for window in 1..=CONFIRM_WINDOWS {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.50, 32, 0.2);
            }
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            loop {
                let st = app.shared.graph.weight_status("delay");
                let done = if window < CONFIRM_WINDOWS {
                    st.is_some_and(|s| s.samples >= MIN_SAMPLES * window as u64)
                } else {
                    st.is_some_and(|s| s.overridden && s.effective == 50)
                };
                if done {
                    break;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "画面未接続のままでも status_loop が重みを更新するべき（区間 {window}）: {st:?}"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        task.abort();
    }
}
