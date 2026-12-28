//! 静的ファイル配信とキャプティブポータルのリダイレクト。

use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

use super::App;
use crate::wifi;

#[derive(RustEmbed)]
#[folder = "web/dist"]
struct Assets;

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

pub(super) fn is_captive_redirect(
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

pub(super) async fn static_handler(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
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
