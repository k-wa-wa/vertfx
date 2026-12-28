//! システム管理で共有する既定値・パス設定（`SystemConfig`）。

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_STATE_DIR: &str = "/var/lib/vertfx";
pub const DEFAULT_VERSION_FILE: &str = "/etc/vertfx-version.json";
pub const DEFAULT_SYSTEM_RUN_DIR: &str = "/run/vertfx-system";
pub const DEFAULT_OTA_PRIV_DIR: &str = "/var/lib/vertfx-ota";
pub const DEFAULT_FIRMWARE_PATH: &str = "/boot/firmware";
pub const DEFAULT_HEALTH_URL: &str = "http://127.0.0.1:8787/api/state";
pub const DEFAULT_BOOT_TIMEOUT_SECS: u64 = 180;
pub const DEFAULT_HOSTNAME: &str = "vertfx";
pub const DEFAULT_RELEASE_API_URL: &str =
    "https://api.github.com/repos/k-wa-wa/vertfx/releases/tags/cache";
pub const DEFAULT_SUBSTITUTER: &str = "https://github.com/k-wa-wa/vertfx/releases/download/cache";

const SSH_STATE_DIR: &str = "ssh-state";
const SSH_ENABLED_FILE: &str = "enabled";
const HOSTNAME_STATE_DIR: &str = "hostname-state";
const HOSTNAME_FILE: &str = "hostname";
const HOSTNAME_REQUEST_DIR: &str = "hostname-request";
const HOSTNAME_REQUEST_FILE: &str = "request";
const UPDATE_REQUEST_DIR: &str = "update-request";
const UPDATE_REQUEST_FILE: &str = "request.json";
const POWEROFF_REQUEST_DIR: &str = "poweroff-request";
const POWEROFF_REQUEST_FILE: &str = "request.json";
const OTA_DIR: &str = "ota";
const ROLLBACK_FILE: &str = "rollback.json";
const UPDATE_STATUS_FILE: &str = "update-status.json";
const POWEROFF_STATUS_FILE: &str = "poweroff-status.json";
const HOSTNAME_STATUS_FILE: &str = "hostname-status.json";
const AVAHI_HOSTNAME_FILE: &str = "avahi-hostname";
const PENDING_FILE: &str = "pending.json";
pub(super) const UPDATE_REQUEST_TIMEOUT_SECS: u64 = 30;
pub(super) const POWEROFF_REQUEST_TIMEOUT_SECS: u64 = 15;
pub(super) const HOSTNAME_SYNC_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug)]
pub struct SystemConfig {
    pub state_dir: PathBuf,
    pub version_file: PathBuf,
    pub run_dir: PathBuf,
    pub ota_priv_dir: PathBuf,
    pub firmware_path: PathBuf,
    pub health_url: String,
    pub boot_timeout_secs: u64,
    pub release_api_url: String,
    pub substituter: Option<String>,
    pub ota_public_key: Option<String>,
    pub ota_enabled: bool,
    pub ssh_control_enabled: bool,
    pub poweroff_enabled: bool,
    pub hostname_control_enabled: bool,
    pub fake: bool,
}

impl SystemConfig {
    /// 環境変数から設定を組み立てる（systemd の特権コマンド用）。
    pub fn from_env() -> Self {
        let state_dir =
            env_path("VERTFX_STATE_DIR").unwrap_or_else(|| PathBuf::from(DEFAULT_STATE_DIR));
        Self::from_state_dir(&state_dir)
    }

    /// 明示した状態保存ディレクトリと環境変数から設定を組み立てる（`serve` 用）。
    pub fn from_state_dir(state_dir: &Path) -> Self {
        let state_dir = state_dir.to_path_buf();
        let version_file =
            env_path("VERTFX_VERSION_FILE").unwrap_or_else(|| PathBuf::from(DEFAULT_VERSION_FILE));
        let run_dir = env_path("VERTFX_SYSTEM_RUN_DIR")
            .unwrap_or_else(|| PathBuf::from(DEFAULT_SYSTEM_RUN_DIR));
        let ota_priv_dir =
            env_path("VERTFX_OTA_PRIV_DIR").unwrap_or_else(|| PathBuf::from(DEFAULT_OTA_PRIV_DIR));
        let firmware_path = env_path("VERTFX_FIRMWARE_PATH")
            .unwrap_or_else(|| PathBuf::from(DEFAULT_FIRMWARE_PATH));
        let health_url =
            env_str("VERTFX_HEALTH_URL").unwrap_or_else(|| DEFAULT_HEALTH_URL.to_string());
        let boot_timeout_secs = env_str("VERTFX_BOOT_TIMEOUT_SECS")
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&n| n > 0)
            .unwrap_or(DEFAULT_BOOT_TIMEOUT_SECS);
        let release_api_url = env_str("VERTFX_RELEASE_API_URL")
            .unwrap_or_else(|| DEFAULT_RELEASE_API_URL.to_string());
        let substituter = env_str("VERTFX_SUBSTITUTER");
        let ota_public_key = env_str("VERTFX_OTA_PUBLIC_KEY");
        let ota_enabled = env_bool("VERTFX_OTA_ENABLED");
        let ssh_control_enabled = env_bool("VERTFX_SSH_CONTROL_ENABLED");
        let poweroff_enabled = env_bool("VERTFX_POWEROFF_ENABLED");
        let hostname_control_enabled = env_bool("VERTFX_HOSTNAME_CONTROL_ENABLED");
        let fake = env_str("VERTFX_SYSTEM_FAKE").is_some_and(|raw| parse_fake_flag(&raw));

        Self {
            state_dir,
            version_file,
            run_dir,
            ota_priv_dir,
            firmware_path,
            health_url,
            boot_timeout_secs,
            release_api_url,
            substituter,
            ota_public_key,
            ota_enabled,
            ssh_control_enabled,
            poweroff_enabled,
            hostname_control_enabled,
            fake,
        }
    }

    pub fn ssh_enabled_path(&self) -> PathBuf {
        self.state_dir.join(SSH_STATE_DIR).join(SSH_ENABLED_FILE)
    }

    pub fn hostname_path(&self) -> PathBuf {
        self.state_dir.join(HOSTNAME_STATE_DIR).join(HOSTNAME_FILE)
    }

    pub fn hostname_request_path(&self) -> PathBuf {
        self.state_dir
            .join(HOSTNAME_REQUEST_DIR)
            .join(HOSTNAME_REQUEST_FILE)
    }

    pub fn hostname_status_path(&self) -> PathBuf {
        self.run_dir.join(HOSTNAME_STATUS_FILE)
    }

    pub fn avahi_hostname_path(&self) -> PathBuf {
        self.run_dir.join(AVAHI_HOSTNAME_FILE)
    }

    pub fn update_request_path(&self) -> PathBuf {
        self.state_dir
            .join(UPDATE_REQUEST_DIR)
            .join(UPDATE_REQUEST_FILE)
    }

    pub fn poweroff_request_path(&self) -> PathBuf {
        self.state_dir
            .join(POWEROFF_REQUEST_DIR)
            .join(POWEROFF_REQUEST_FILE)
    }

    pub fn rollback_path(&self) -> PathBuf {
        self.state_dir.join(OTA_DIR).join(ROLLBACK_FILE)
    }

    pub fn update_status_path(&self) -> PathBuf {
        self.run_dir.join(UPDATE_STATUS_FILE)
    }

    pub fn poweroff_status_path(&self) -> PathBuf {
        self.run_dir.join(POWEROFF_STATUS_FILE)
    }

    pub fn pending_path(&self) -> PathBuf {
        self.ota_priv_dir.join(PENDING_FILE)
    }
}

fn env_str(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|s| !s.trim().is_empty())
}

fn env_path(name: &str) -> Option<PathBuf> {
    env_str(name).map(PathBuf::from)
}

fn env_bool(name: &str) -> bool {
    matches!(
        env_str(name).as_deref(),
        Some("1" | "true" | "TRUE" | "yes" | "YES")
    )
}

pub(super) fn parse_fake_flag(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes"
    )
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
