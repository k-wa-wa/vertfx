//! HTTP / WebSocket サーバー。
//! - GET /            Web UI（バイナリに埋め込んだ web/dist）
//! - GET /api/state   全状態（JSON）
//! - GET /ws          WebSocket。サーバーからは音（バイナリ）と状態（JSON テキスト）を送り、
//!   ブラウザからは操作（JSON テキスト）を受ける

pub mod commands;
mod devices;
mod foot;
mod media;
pub mod protocol;
mod static_files;
mod status;
mod system;
mod tuner;
mod wifi;
mod ws;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};

use anyhow::Result;
use axum::Router;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{delete, get, post};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use self::devices::{
    DevicePollState, device_watch_loop, is_waiting_for_unlisted_device, reconcile_devices,
};
use self::media::{api_sample_original, api_upload_nam_pack, check_nam_pack_content_length};
use self::protocol::state_json;
use self::static_files::static_handler;
use self::status::status_loop;
use self::system::{
    api_system_hostname, api_system_poweroff, api_system_rollback_dismiss, api_system_settings,
    api_system_settings_error_dismiss, api_system_state, api_system_update_apply,
    api_system_update_check, broadcast_system,
};
use self::wifi::{
    api_wifi_ap, api_wifi_cancel_ap, api_wifi_connect, api_wifi_delete, api_wifi_dismiss_error,
    api_wifi_scan, api_wifi_state, api_wifi_use,
};
use self::ws::ws_handler;
use crate::audio_io::FailureRx;
use crate::audio_io::{AudioManager, AudioPacket, DeviceInfo};
use crate::control::engine::Shared;
use crate::midi;
use crate::system::SystemManager;
use crate::wifi::WifiConfig;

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

async fn api_state(State(app): State<Arc<App>>) -> Json<Value> {
    reconcile_devices(&app, false).await;
    Json(state_json(&app))
}

pub(super) fn wifi_error_response(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

pub(super) fn task_error_message(e: &tokio::task::JoinError) -> String {
    format!("処理中に問題が発生しました: {e}")
}

pub(super) fn task_error_response(e: &tokio::task::JoinError) -> Response {
    wifi_error_response(StatusCode::INTERNAL_SERVER_ERROR, task_error_message(e))
}

#[cfg(test)]
mod tests;
