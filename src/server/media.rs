//! NAM パックのアップロードとサンプル音源の配信 API。

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use serde::Deserialize;
use serde_json::json;

use super::protocol::state_json;
use super::{App, publish, task_error_message, task_error_response, wifi_error_response};
use crate::assets::nampack;

/// 元の WAV ファイルをそのまま返す（ブラウザの標準プレーヤーで聴き比べるため）
pub(super) async fn api_sample_original(
    State(app): State<Arc<App>>,
    Path(id): Path<usize>,
) -> Response {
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

#[derive(Deserialize)]
pub(super) struct UploadNamPackQuery {
    #[serde(default)]
    pub(super) filename: Option<String>,
}

pub(super) async fn check_nam_pack_content_length(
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

pub(super) async fn api_upload_nam_pack(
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
