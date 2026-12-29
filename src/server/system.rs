//! システム設定（開発者設定・ホスト名・更新・電源オフ）の HTTP API。

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use serde::Deserialize;
use serde_json::json;

use super::{App, task_error_response, wifi_error_response};
use crate::system::{ApplyUpdateRequest, DeveloperSettingsPatch};

pub(super) fn broadcast_system(app: &App, state: &crate::system::SystemState) {
    let _ = app
        .events_tx
        .send(json!({ "t": "system", "system": state }).to_string());
}

pub(super) async fn api_system_state(State(app): State<Arc<App>>) -> Response {
    let sys = app.system.clone();
    match tokio::task::spawn_blocking(move || sys.snapshot()).await {
        Ok(state) => Json(state).into_response(),
        Err(e) => task_error_response(&e),
    }
}

pub(super) async fn api_system_settings(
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

pub(super) async fn api_system_update_check(State(app): State<Arc<App>>) -> Response {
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

pub(super) async fn api_system_update_apply(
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

pub(super) async fn api_system_rollback_dismiss(State(app): State<Arc<App>>) -> Response {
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

pub(super) async fn api_system_settings_error_dismiss(State(app): State<Arc<App>>) -> Response {
    let state = app.system.dismiss_settings_error();
    broadcast_system(&app, &state);
    Json(json!({ "ok": true, "system": state })).into_response()
}

#[derive(Deserialize)]
pub(super) struct HostnameRequest {
    pub(super) hostname: String,
}

pub(super) async fn api_system_hostname(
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
pub(super) struct PoweroffRequest {}

pub(super) async fn api_system_poweroff(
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
