//! Wi-Fi 設定の HTTP API。

use std::sync::Arc;

use anyhow::Result;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use serde_json::json;

use super::{App, task_error_response, wifi_error_response};
use crate::wifi::{self, ConnectRequest, UseSavedRequest, WifiConfig};

pub(super) async fn api_wifi_state(State(app): State<Arc<App>>) -> Response {
    let cfg = app.wifi.clone();
    match tokio::task::spawn_blocking(move || wifi::get_state(&cfg, false)).await {
        Ok(state) => Json(state).into_response(),
        Err(e) => task_error_response(&e),
    }
}

pub(super) async fn api_wifi_scan(State(app): State<Arc<App>>) -> Response {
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

pub(super) async fn api_wifi_ap(State(app): State<Arc<App>>) -> Response {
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

pub(super) async fn api_wifi_cancel_ap(State(app): State<Arc<App>>) -> Response {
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

pub(super) async fn api_wifi_connect(
    State(app): State<Arc<App>>,
    Json(req): Json<ConnectRequest>,
) -> Response {
    api_wifi_switch(app.wifi.clone(), move |cfg| {
        wifi::save_wifi_profile(cfg, &req)
    })
    .await
}

pub(super) async fn api_wifi_use(
    State(app): State<Arc<App>>,
    Json(req): Json<UseSavedRequest>,
) -> Response {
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

pub(super) async fn api_wifi_delete(
    State(app): State<Arc<App>>,
    Path(uuid): Path<String>,
) -> Response {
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

pub(super) async fn api_wifi_dismiss_error(State(app): State<Arc<App>>) -> Response {
    let cfg = app.wifi.clone();
    let _ = tokio::task::spawn_blocking(move || wifi::clear_error_info_for(&cfg)).await;
    Json(json!({ "ok": true })).into_response()
}
