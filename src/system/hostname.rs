//! ホスト名（mDNS `.local` 用 RFC 1123 ラベル）の検証・保存・状態確認。

use std::fs;
use std::process::Command;
use std::time::Duration;

use anyhow::{Result, bail};

use super::config::{DEFAULT_HOSTNAME, SystemConfig, unix_now};
use super::settings::write_atomic_bytes;
use super::types::{HostnameState, HostnameStatusFile};

/// RFC 1123 に準じた DNS ホスト名ラベル（mDNS `.local` 用）を検証して返す。
///
/// 画面へそのまま出せる日本語のエラーメッセージを返す。
pub fn validate_hostname(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("ホスト名を入力してください".to_string());
    }
    if trimmed.contains('.') {
        return Err(".local などのドット（.）は付けず、名前だけを入力してください".to_string());
    }
    if trimmed.len() > 63 {
        return Err("ホスト名は 63 文字以内で入力してください".to_string());
    }
    if trimmed.starts_with('-') || trimmed.ends_with('-') {
        return Err("先頭と末尾にハイフン（-）は使えません".to_string());
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err("英小文字（a-z）・数字（0-9）・ハイフン（-）のみ使えます".to_string());
    }
    if trimmed == "localhost" {
        return Err("localhost はホスト名として指定できません".to_string());
    }
    Ok(trimmed.to_string())
}

pub(super) fn write_hostname_desired_state(config: &SystemConfig, hostname: &str) -> Result<()> {
    let body = format!("{hostname}\n");
    write_atomic_bytes(
        &config.state_dir,
        &config.hostname_path(),
        body.as_bytes(),
        0o644,
    )
}

pub(super) fn write_hostname_sync_request(config: &SystemConfig) -> Result<()> {
    let body = format!("{}\n", unix_now());
    write_atomic_bytes(
        &config.state_dir,
        &config.hostname_request_path(),
        body.as_bytes(),
        0o644,
    )
}

pub(crate) fn write_hostname_status(
    config: &SystemConfig,
    configured: &str,
    active: &str,
    error: Option<&str>,
    avahi_failed: bool,
) -> Result<()> {
    let body = serde_json::to_vec_pretty(&HostnameStatusFile {
        configured: configured.to_string(),
        active: active.to_string(),
        error: error.map(str::to_string),
        avahi_failed,
        updated_at: unix_now(),
    })?;
    write_atomic_bytes(
        &config.run_dir,
        &config.hostname_status_path(),
        &body,
        0o644,
    )
}

pub(super) fn read_hostname_status_file(config: &SystemConfig) -> Option<HostnameStatusFile> {
    let bytes = fs::read(config.hostname_status_path()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn read_kernel_hostname() -> String {
    fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_HOSTNAME.to_string())
}

pub(super) fn read_configured_hostname_raw(config: &SystemConfig) -> Option<String> {
    match fs::read_to_string(config.hostname_path()) {
        Ok(raw) => {
            let trimmed = raw.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        }
        Err(_) => None,
    }
}

pub(crate) fn is_avahi_active() -> bool {
    Command::new("systemctl")
        .args(["is-active", "--quiet", "avahi-daemon.service"])
        .status()
        .is_ok_and(|s| s.success())
}

pub(super) fn read_hostname_state(config: &SystemConfig) -> HostnameState {
    read_hostname_state_with(config, read_kernel_hostname, is_avahi_active)
}

pub(crate) fn read_hostname_state_with<G, A>(
    config: &SystemConfig,
    get_kernel_hostname: G,
    is_avahi_up: A,
) -> HostnameState
where
    G: FnOnce() -> String,
    A: FnOnce() -> bool,
{
    let configured_file = read_configured_hostname_raw(config);
    let status = read_hostname_status_file(config);

    if !config.hostname_control_enabled {
        let active = configured_file
            .clone()
            .filter(|s| validate_hostname(s).is_ok())
            .unwrap_or_else(|| DEFAULT_HOSTNAME.to_string());
        return HostnameState {
            available: false,
            unavailable_reason: Some(
                "Raspberry Pi 5 実機環境でのみホスト名を変更できます".to_string(),
            ),
            configured: configured_file.unwrap_or_else(|| DEFAULT_HOSTNAME.to_string()),
            active,
            error: None,
        };
    }

    let configured = configured_file
        .or_else(|| status.as_ref().map(|s| s.configured.clone()))
        .unwrap_or_else(|| DEFAULT_HOSTNAME.to_string());
    // 状態ファイルの active を盲信せず、常に実カーネルのホスト名と照合する
    let kernel_active = get_kernel_hostname();

    let error = if let Some(st) = status {
        match st.error {
            // avahi-daemon の再起動失敗後にサービスが復旧していればエラー表示を解除する
            Some(_)
                if st.avahi_failed
                    && st.configured == configured
                    && kernel_active == configured
                    && is_avahi_up() =>
            {
                None
            }
            Some(err) => Some(err),
            None => {
                if st.configured != configured {
                    Some(format!(
                        "設定されたホスト名「{configured}」がまだ反映されていません（現在: {kernel_active}）。もう一度「変更」を押してください。直らなければ本体を再起動してください"
                    ))
                } else if kernel_active != configured {
                    Some(format!(
                        "設定されたホスト名「{configured}」が現在のホスト名「{kernel_active}」と一致していません。もう一度「変更」を押してください。直らなければ本体を再起動してください"
                    ))
                } else {
                    None
                }
            }
        }
    } else if configured != kernel_active {
        Some(format!(
            "設定されたホスト名「{configured}」がまだ反映されていません（現在: {kernel_active}）。もう一度「変更」を押してください。直らなければ本体を再起動してください"
        ))
    } else {
        None
    };

    HostnameState {
        available: true,
        unavailable_reason: None,
        configured,
        active: kernel_active,
        error,
    }
}

pub(super) fn wait_for_hostname_sync(
    config: &SystemConfig,
    want: &str,
    prev: Option<&HostnameStatusFile>,
    timeout: Duration,
) -> Result<()> {
    let start = std::time::Instant::now();
    loop {
        if let Some(st) = read_hostname_status_file(config) {
            let changed = prev.is_none_or(|p| p != &st);
            if st.configured == want && changed {
                if let Some(err) = st.error {
                    bail!("ホスト名「{want}」を適用できませんでした: {err}");
                }
                if st.active == want {
                    return Ok(());
                }
            }
        }
        if start.elapsed() >= timeout {
            if let Some(st) = read_hostname_status_file(config)
                && st.configured == want
            {
                if let Some(err) = st.error {
                    bail!("ホスト名「{want}」を適用できませんでした: {err}");
                }
                if st.active == want {
                    return Ok(());
                }
            }
            bail!(
                "{} 秒以内にホスト名「{want}」の反映を確認できませんでした。少し待ってからもう一度「変更」を押してください。直らなければ本体を再起動してください",
                timeout.as_secs()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
