//! 開発者モード設定・SSH 制御・OTA 更新・自動ロールバック管理。
//!
//! 音声スレッドには一切関わらない。一般ユーザー（`vertfx`）で動くサーバーは
//! 設定ファイルの保存と状態確認、GitHub Release API からのチャンネル一覧取得を行い、
//! 特権操作（`sshd` 起動停止・`/boot/firmware` 検証・`nix-store` 取得・
//! `switch-to-configuration boot`・再起動）は systemd の path ユニット等で起動される
//! 専用の root サービス（`system-ssh-sync` / `ota-apply` / `ota-boot-guard`）へ委ねる。

pub mod fake;
pub mod ops;
pub mod thermal;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::realtime::MAX_BUFFER_SIZE;
use crate::storage::{SETTINGS_FILE, settings_path};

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
const UPDATE_REQUEST_TIMEOUT_SECS: u64 = 30;
const POWEROFF_REQUEST_TIMEOUT_SECS: u64 = 15;
const HOSTNAME_SYNC_TIMEOUT: Duration = Duration::from_secs(10);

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

fn parse_fake_flag(raw: &str) -> bool {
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

/// `settings.json` に保存する永続設定（SSH の希望値は `ssh-state/enabled` にのみ置く）。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SettingsFile {
    /// オーディオインターフェースのバッファサイズ（サンプル数。0 でデバイスの既定値）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer_size: Option<u32>,
    #[serde(default)]
    pub metrics: bool,
    #[serde(default = "default_channel")]
    pub channel: String,
    /// 画面に足元スイッチ（試用）を出し、画面から踏めるようにする
    #[serde(default)]
    pub foot_demo: bool,
}

impl Default for SettingsFile {
    fn default() -> Self {
        Self {
            buffer_size: None,
            metrics: false,
            channel: default_channel(),
            foot_demo: false,
        }
    }
}

/// API で UI に返す開発者設定（`ssh_enabled` は `ssh-state/enabled` から読み出す）。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct DeveloperSettings {
    #[serde(default)]
    pub metrics: bool,
    #[serde(default)]
    pub ssh_enabled: bool,
    #[serde(default = "default_channel")]
    pub channel: String,
    /// 画面に足元スイッチ（試用）を出し、画面から踏めるようにする
    #[serde(default)]
    pub foot_demo: bool,
}

fn default_channel() -> String {
    "master".to_string()
}

impl Default for DeveloperSettings {
    fn default() -> Self {
        Self {
            metrics: false,
            ssh_enabled: false,
            channel: default_channel(),
            foot_demo: false,
        }
    }
}

/// 開発者モード設定の変更要求（指定された項目だけ更新する）。
#[derive(Deserialize, Clone, Debug, Default)]
pub struct DeveloperSettingsPatch {
    pub metrics: Option<bool>,
    pub ssh_enabled: Option<bool>,
    pub channel: Option<String>,
    pub foot_demo: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SshState {
    pub available: bool,
    pub unavailable_reason: Option<String>,
    pub active: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ChannelInfo {
    pub id: String,
    pub label: String,
    pub pr_number: Option<u64>,
    pub pr_title: Option<String>,
    pub commit: String,
    pub toplevel: String,
    pub created_at: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePhaseState {
    Idle,
    Running,
    Rebooting,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UpdateStatus {
    pub state: UpdatePhaseState,
    pub stage: Option<String>,
    pub message: Option<String>,
    pub error: Option<String>,
    pub target_commit: Option<String>,
    pub target_channel: Option<String>,
}

impl Default for UpdateStatus {
    fn default() -> Self {
        Self {
            state: UpdatePhaseState::Idle,
            stage: None,
            message: None,
            error: None,
            target_commit: None,
            target_channel: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RollbackInfo {
    pub from_commit: String,
    pub from_channel: String,
    pub to_commit: String,
    pub reason: String,
    pub at: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UpdateState {
    pub available: bool,
    pub unavailable_reason: Option<String>,
    pub checking: bool,
    pub last_checked_at: Option<u64>,
    pub check_error: Option<String>,
    pub channels: Vec<ChannelInfo>,
    pub status: UpdateStatus,
    pub rollback: Option<RollbackInfo>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PoweroffPhaseState {
    Idle,
    ShuttingDown,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PoweroffState {
    pub available: bool,
    pub unavailable_reason: Option<String>,
    pub state: PoweroffPhaseState,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct HostnameState {
    pub available: bool,
    pub unavailable_reason: Option<String>,
    pub configured: String,
    pub active: String,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SystemState {
    pub current_commit: String,
    pub current_toplevel: Option<String>,
    pub developer: DeveloperSettings,
    pub ssh: SshState,
    pub update: UpdateState,
    pub poweroff: PoweroffState,
    pub hostname: HostnameState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_error: Option<String>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct ApplyUpdateRequest {
    pub channel: String,
    pub commit: String,
    pub toplevel: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PendingUpdate {
    pub target_system: String,
    pub target_commit: String,
    pub target_channel: String,
    pub previous_system: String,
    pub previous_gen: Option<u64>,
    pub previous_commit: String,
    pub started_at: u64,
}

#[derive(Default)]
struct CheckCache {
    checking: bool,
    last_checked_at: Option<u64>,
    check_error: Option<String>,
    channels: Vec<ChannelInfo>,
}

type SystemChangeListener = Arc<dyn Fn(SystemState) + Send + Sync>;

pub struct SystemManager {
    pub config: SystemConfig,
    settings: RwLock<SettingsFile>,
    settings_error: RwLock<Option<String>>,
    check_cache: RwLock<CheckCache>,
    fake: Option<fake::FakeSystemState>,
    on_change: RwLock<Option<SystemChangeListener>>,
    action_lock: Mutex<()>,
}

impl SystemManager {
    pub fn load(config: SystemConfig) -> Arc<Self> {
        Self::load_with_fake_durations(
            config,
            fake::DEFAULT_FAKE_STEP_DURATION,
            fake::DEFAULT_FAKE_POWEROFF_DURATION,
        )
    }

    fn load_with_fake_durations(
        config: SystemConfig,
        fake_step_duration: Duration,
        fake_poweroff_duration: Duration,
    ) -> Arc<Self> {
        let (settings, settings_error) = load_settings_from_disk(&config.state_dir);
        if let Some(msg) = &settings_error {
            tracing::warn!("{msg}");
        }
        let fake = if config.fake {
            tracing::info!("システム設定の擬似モード（VERTFX_SYSTEM_FAKE）で起動する");
            Some(fake::FakeSystemState::new(
                read_current_commit(&config.version_file),
                read_current_toplevel(),
                fake_step_duration,
                fake_poweroff_duration,
            ))
        } else {
            None
        };
        let mgr = Arc::new(Self {
            config,
            settings: RwLock::new(settings),
            settings_error: RwLock::new(settings_error),
            check_cache: RwLock::new(CheckCache::default()),
            fake,
            on_change: RwLock::new(None),
            action_lock: Mutex::new(()),
        });
        if let Some(fake_state) = &mgr.fake {
            let weak = Arc::downgrade(&mgr);
            fake_state.set_notifier(Arc::new(move || {
                if let Some(m) = weak.upgrade() {
                    m.notify_change();
                }
            }));
        }
        mgr
    }

    pub fn set_change_listener<F>(&self, listener: F)
    where
        F: Fn(SystemState) + Send + Sync + 'static,
    {
        *self.on_change.write().unwrap() = Some(Arc::new(listener));
    }

    fn notify_change(&self) {
        let listener = self.on_change.read().unwrap().clone();
        if let Some(cb) = listener {
            cb(self.snapshot());
        }
    }

    pub fn for_test(dir: &Path) -> Arc<Self> {
        let cfg = Self::test_config(dir, false);
        Self::load(cfg)
    }

    #[cfg(test)]
    pub fn for_poweroff_test(dir: &Path) -> Arc<Self> {
        let mut cfg = Self::test_config(dir, false);
        cfg.poweroff_enabled = true;
        Self::load(cfg)
    }

    #[cfg(test)]
    pub fn for_hostname_test(dir: &Path) -> Arc<Self> {
        let mut cfg = Self::test_config(dir, false);
        cfg.hostname_control_enabled = true;
        Self::load(cfg)
    }

    #[cfg(test)]
    pub fn for_fake_hostname_test(dir: &Path) -> Arc<Self> {
        let cfg = Self::test_config(dir, true);
        Self::load(cfg)
    }

    #[cfg(test)]
    pub fn for_fake_test(dir: &Path, step_duration: Duration) -> Arc<Self> {
        let cfg = Self::test_config(dir, true);
        Self::load_with_fake_durations(cfg, step_duration, Duration::from_millis(80))
    }

    #[cfg(test)]
    pub fn for_fake_poweroff_test(dir: &Path, poweroff_duration: Duration) -> Arc<Self> {
        let cfg = Self::test_config(dir, true);
        Self::load_with_fake_durations(cfg, Duration::from_millis(20), poweroff_duration)
    }

    #[cfg(test)]
    fn fake_history(&self) -> Vec<(UpdatePhaseState, Option<String>)> {
        self.fake
            .as_ref()
            .map(fake::FakeSystemState::history)
            .unwrap_or_default()
    }

    #[cfg(test)]
    fn fake_poweroff_history(&self) -> Vec<PoweroffPhaseState> {
        self.fake
            .as_ref()
            .map(fake::FakeSystemState::poweroff_history)
            .unwrap_or_default()
    }

    fn test_config(dir: &Path, fake: bool) -> SystemConfig {
        SystemConfig {
            state_dir: dir.to_path_buf(),
            version_file: dir.join("version.json"),
            run_dir: dir.join("run"),
            ota_priv_dir: dir.join("priv"),
            firmware_path: dir.join("firmware"),
            health_url: DEFAULT_HEALTH_URL.to_string(),
            boot_timeout_secs: 10,
            release_api_url: DEFAULT_RELEASE_API_URL.to_string(),
            substituter: None,
            ota_public_key: None,
            ota_enabled: false,
            ssh_control_enabled: false,
            poweroff_enabled: false,
            hostname_control_enabled: false,
            fake,
        }
    }

    /// 現在有効なホスト名（`<名前>.local` の `<名前>` 部分）を返す。
    /// 静的ファイル配信などの高頻度経路から呼ばれるため、`systemctl` は起動しない。
    pub fn active_hostname(&self) -> String {
        if let Some(fake) = &self.fake {
            return fake.snapshot().4;
        }
        if !self.config.hostname_control_enabled {
            return read_configured_hostname_raw(&self.config)
                .filter(|s| validate_hostname(s).is_ok())
                .unwrap_or_else(|| DEFAULT_HOSTNAME.to_string());
        }
        read_kernel_hostname()
    }

    /// 現在の設定・SSH 状態・更新状態・ロールバック通知・電源オフ状態・ホスト名を組み立てる。
    pub fn snapshot(&self) -> SystemState {
        let saved = self.settings.read().unwrap().clone();
        let ssh_enabled = read_ssh_enabled(&self.config);
        let developer = DeveloperSettings {
            metrics: saved.metrics,
            ssh_enabled,
            channel: saved.channel,
            foot_demo: saved.foot_demo,
        };
        let settings_error = self.settings_error.read().unwrap().clone();
        let cache = self.check_cache.read().unwrap();

        if let Some(fake) = &self.fake {
            let (current_commit, current_toplevel, status, poweroff_state, hostname) =
                fake.snapshot();
            return SystemState {
                current_commit,
                current_toplevel,
                ssh: SshState {
                    available: true,
                    unavailable_reason: None,
                    active: developer.ssh_enabled,
                },
                developer,
                update: UpdateState {
                    available: true,
                    unavailable_reason: None,
                    checking: cache.checking,
                    last_checked_at: cache.last_checked_at,
                    check_error: cache.check_error.clone(),
                    channels: cache.channels.clone(),
                    status,
                    rollback: None,
                },
                poweroff: PoweroffState {
                    available: true,
                    unavailable_reason: None,
                    state: poweroff_state,
                },
                hostname: HostnameState {
                    available: true,
                    unavailable_reason: None,
                    configured: hostname.clone(),
                    active: hostname,
                    error: None,
                },
                settings_error,
            };
        }

        let current_commit = read_current_commit(&self.config.version_file);
        let current_toplevel = read_current_toplevel();
        let ssh = read_ssh_state(&self.config);
        let status = read_update_status(&self.config);
        let rollback = read_rollback_info(&self.config);
        let poweroff = read_poweroff_state(&self.config);
        let hostname = read_hostname_state(&self.config);

        let (ota_available, ota_reason) = if self.config.ota_enabled {
            (true, None)
        } else {
            (
                false,
                Some("Raspberry Pi 5 実機環境でのみソフトウェアを更新できます".to_string()),
            )
        };

        SystemState {
            current_commit,
            current_toplevel,
            developer,
            ssh,
            update: UpdateState {
                available: ota_available,
                unavailable_reason: ota_reason,
                checking: cache.checking,
                last_checked_at: cache.last_checked_at,
                check_error: cache.check_error.clone(),
                channels: cache.channels.clone(),
                status,
                rollback,
            },
            poweroff,
            hostname,
            settings_error,
        }
    }

    /// 保存されているバッファサイズ（サンプル数）
    pub fn buffer_size(&self) -> Option<u32> {
        self.settings.read().unwrap().buffer_size
    }

    /// バッファサイズを保存する（0..=MAX_BUFFER_SIZE に収める）
    pub fn set_buffer_size(&self, size: u32) -> Result<u32> {
        let size = size.min(MAX_BUFFER_SIZE);
        let _guard = self.action_lock.lock().unwrap();
        let mut next = self.settings.read().unwrap().clone();
        next.buffer_size = Some(size);
        save_settings_to_disk(&self.config.state_dir, &next)
            .with_context(|| "バッファサイズを保存できませんでした")?;
        *self.settings.write().unwrap() = next;
        Ok(size)
    }

    /// 起動時の `settings.json` 読み込み失敗通知を閉じる
    pub fn dismiss_settings_error(&self) -> SystemState {
        *self.settings_error.write().unwrap() = None;
        self.snapshot()
    }

    /// 足元スイッチ（試用）を開発者設定で出しているか
    pub fn foot_demo(&self) -> bool {
        self.settings.read().unwrap().foot_demo
    }

    /// 足元スイッチ（試用）をまだ選んだことがなければオンにして保存する（`VERTFX_LIVE_DEMO=1` の起動）。
    /// 一度選んだ後は、オフにしたことも含めて選んだ方に従う
    pub fn default_foot_demo_on(&self) -> Result<()> {
        let path = self.config.state_dir.join(SETTINGS_FILE);
        let chosen = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .is_some_and(|v| v.get("foot_demo").is_some());
        if chosen {
            return Ok(());
        }
        let patch = DeveloperSettingsPatch {
            foot_demo: Some(true),
            ..DeveloperSettingsPatch::default()
        };
        match self.update_settings(patch) {
            Ok(_) => Ok(()),
            Err((_, e)) => bail!("{e}"),
        }
    }

    /// 開発者モード設定を更新して永続化し、必要なら SSH 状態を同期する。
    pub fn update_settings(
        &self,
        patch: DeveloperSettingsPatch,
    ) -> Result<SystemState, (u16, String)> {
        let _guard = self.action_lock.lock().unwrap();
        let mut next = self.settings.read().unwrap().clone();
        let mut settings_dirty = false;

        if let Some(metrics) = patch.metrics {
            next.metrics = metrics;
            settings_dirty = true;
        }
        if let Some(foot_demo) = patch.foot_demo {
            next.foot_demo = foot_demo;
            settings_dirty = true;
        }
        if let Some(ch) = patch.channel {
            let trimmed = ch.trim();
            if !is_valid_channel_id(trimmed) {
                return Err((
                    400,
                    format!("更新チャンネルの指定が正しくありません: {trimmed}"),
                ));
            }
            next.channel = trimmed.to_string();
            settings_dirty = true;
        }
        let mut ssh_changed_to: Option<bool> = None;
        if let Some(ssh) = patch.ssh_enabled {
            let current_ssh = read_ssh_enabled(&self.config);
            if ssh != current_ssh && !self.config.ssh_control_enabled && !self.config.fake {
                return Err((501, "この環境では SSH を切り替えられません".to_string()));
            }
            if self.config.ssh_control_enabled || self.config.fake {
                ssh_changed_to = Some(ssh);
            }
        }

        if settings_dirty {
            save_settings_to_disk(&self.config.state_dir, &next)
                .map_err(|e| (500, format!("設定を保存できませんでした: {e:#}")))?;
            *self.settings.write().unwrap() = next;
        }

        if let Some(want_ssh) = ssh_changed_to {
            write_ssh_desired_state(&self.config, want_ssh)
                .map_err(|e| (500, format!("SSH 設定を反映できませんでした: {e:#}")))?;
            if self.config.ssh_control_enabled && !self.config.fake {
                wait_for_ssh_state(want_ssh, Duration::from_secs(5))
                    .map_err(|e| (500, format!("SSH の切り替えを確認できませんでした: {e:#}")))?;
            }
        }

        Ok(self.snapshot())
    }

    /// 明示的に「更新を確認」が押されたときだけ Release API からチャンネル一覧を取得する。
    pub fn check_updates(&self) -> Result<SystemState, String> {
        {
            let mut cache = self.check_cache.write().unwrap();
            cache.checking = true;
            cache.check_error = None;
        }

        let res = fetch_channels_from_release(&self.config.release_api_url);
        let mut cache = self.check_cache.write().unwrap();
        cache.checking = false;
        cache.last_checked_at = Some(unix_now());
        match res {
            Ok(channels) => {
                cache.channels = channels;
                cache.check_error = None;
                drop(cache);
                Ok(self.snapshot())
            }
            Err(e) => {
                let msg = format!("更新情報を取得できませんでした: {e:#}");
                cache.check_error = Some(msg.clone());
                drop(cache);
                Err(msg)
            }
        }
    }

    /// root の `vertfx-update.service` へ更新要求ファイルを書き出す（擬似モード時はメモリ上で段階遷移する）。
    pub fn request_update(&self, req: &ApplyUpdateRequest) -> Result<SystemState, (u16, String)> {
        if !self.config.ota_enabled && !self.config.fake {
            return Err((
                501,
                "この環境ではソフトウェアを更新できません（Raspberry Pi 5 実機専用）".to_string(),
            ));
        }
        if !is_valid_channel_id(&req.channel) {
            return Err((
                400,
                format!("チャンネル名が正しくありません: {}", req.channel),
            ));
        }
        if !is_valid_commit(&req.commit) {
            return Err((
                400,
                format!("commit の形式が正しくありません: {}", req.commit),
            ));
        }
        if !is_valid_system_store_path(&req.toplevel) {
            return Err((
                400,
                format!("更新先のパスが正しくありません: {}", req.toplevel),
            ));
        }

        if let Some(fake) = &self.fake {
            fake.start_update(req)?;
            return Ok(self.snapshot());
        }

        let _guard = self.action_lock.lock().unwrap();
        if read_poweroff_phase(&self.config) == PoweroffPhaseState::ShuttingDown {
            return Err((409, "電源を切っているため更新できません".to_string()));
        }
        let cur_status = read_update_status(&self.config);
        if matches!(
            cur_status.state,
            UpdatePhaseState::Running | UpdatePhaseState::Rebooting
        ) {
            return Err((409, "すでに更新を実行しています".to_string()));
        }

        write_update_request(&self.config, req)
            .map_err(|e| (500, format!("更新を開始できませんでした: {e:#}")))?;

        Ok(self.snapshot())
    }

    /// root の `vertfx-poweroff.service` へ電源オフ要求ファイルを書き出す（擬似モード時はメモリ上で状態遷移する）。
    pub fn request_poweroff(&self) -> Result<SystemState, (u16, String)> {
        if !self.config.poweroff_enabled && !self.config.fake {
            return Err((
                501,
                "この環境では電源を切れません（Raspberry Pi 5 実機専用）".to_string(),
            ));
        }

        if let Some(fake) = &self.fake {
            fake.start_poweroff()?;
            return Ok(self.snapshot());
        }

        let _guard = self.action_lock.lock().unwrap();
        let cur_status = read_update_status(&self.config);
        if matches!(
            cur_status.state,
            UpdatePhaseState::Running | UpdatePhaseState::Rebooting
        ) {
            return Err((
                409,
                "ソフトウェアを更新中のため電源を切れません".to_string(),
            ));
        }
        if read_poweroff_phase(&self.config) == PoweroffPhaseState::ShuttingDown {
            return Err((409, "すでに電源を切っています".to_string()));
        }

        write_poweroff_request(&self.config)
            .map_err(|e| (500, format!("電源を切る準備ができませんでした: {e:#}")))?;

        Ok(self.snapshot())
    }

    pub fn dismiss_rollback(&self) -> Result<SystemState> {
        if self.fake.is_none() {
            let path = self.config.rollback_path();
            if path.exists() {
                fs::remove_file(&path)
                    .with_context(|| format!("通知を閉じられませんでした（{}）", path.display()))?;
            }
        }
        Ok(self.snapshot())
    }

    /// ホスト名を検証して保存し、実機では root の `vertfx-hostname-sync.service` による反映を待つ。
    pub fn set_hostname(&self, raw: &str) -> Result<SystemState, (u16, String)> {
        self.set_hostname_with_timeout(raw, HOSTNAME_SYNC_TIMEOUT)
    }

    pub(crate) fn set_hostname_with_timeout(
        &self,
        raw: &str,
        timeout: Duration,
    ) -> Result<SystemState, (u16, String)> {
        if !self.config.hostname_control_enabled && !self.config.fake {
            return Err((
                501,
                "この環境ではホスト名を変更できません（Raspberry Pi 5 実機専用）".to_string(),
            ));
        }

        let validated = validate_hostname(raw).map_err(|msg| (400, msg))?;

        if let Some(fake) = &self.fake {
            fake.set_hostname(validated);
            return Ok(self.snapshot());
        }

        let _guard = self.action_lock.lock().unwrap();
        let prev_status = read_hostname_status_file(&self.config);
        write_hostname_desired_state(&self.config, &validated)
            .map_err(|e| (500, format!("ホスト名の設定を保存できませんでした: {e:#}")))?;
        write_hostname_sync_request(&self.config)
            .map_err(|e| (500, format!("ホスト名の反映を要求できませんでした: {e:#}")))?;

        wait_for_hostname_sync(&self.config, &validated, prev_status.as_ref(), timeout)
            .map_err(|e| (500, format!("{e:#}")))?;

        Ok(self.snapshot())
    }
}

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

pub fn is_valid_channel_id(id: &str) -> bool {
    if id == "master" {
        return true;
    }
    let Some(num) = id.strip_prefix("pr-") else {
        return false;
    };
    !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit())
}

pub fn is_valid_commit(commit: &str) -> bool {
    (7..=64).contains(&commit.len()) && commit.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn is_valid_nix_hash(h: &str) -> bool {
    h.len() == 32
        && h.bytes().all(
            |b| matches!(b, b'0'..=b'9' | b'a'..=b'd' | b'f'..=b'n' | b'p'..=b's' | b'v'..=b'z'),
        )
}

fn is_valid_store_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'_' | b'-' | b'?'))
}

pub fn is_valid_system_store_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/nix/store/") else {
        return false;
    };
    if rest.contains('/') || rest.contains("..") {
        return false;
    }
    let Some((hash, name)) = rest.split_once('-') else {
        return false;
    };
    is_valid_nix_hash(hash) && name.starts_with("nixos-system-") && is_valid_store_name(name)
}

pub fn is_valid_store_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/nix/store/") else {
        return false;
    };
    if rest.contains('/') || rest.contains("..") {
        return false;
    }
    let Some((hash, name)) = rest.split_once('-') else {
        return false;
    };
    is_valid_nix_hash(hash) && is_valid_store_name(name)
}

fn backup_corrupt_settings(path: &Path) -> Result<String, String> {
    let ts = unix_now();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut candidate_name = format!("{SETTINGS_FILE}.corrupt-{ts}");
    let mut candidate = parent.join(&candidate_name);
    let mut seq = 1u32;
    while candidate.exists() {
        candidate_name = format!("{SETTINGS_FILE}.corrupt-{ts}-{seq}");
        candidate = parent.join(&candidate_name);
        seq += 1;
    }
    fs::rename(path, &candidate).map_err(|e| e.to_string())?;
    let _ = crate::storage::sync_dir(parent);
    Ok(candidate_name)
}

fn load_settings_from_disk(state_dir: &Path) -> (SettingsFile, Option<String>) {
    let path = settings_path(state_dir);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (SettingsFile::default(), None);
        }
        Err(e) => {
            let msg = match backup_corrupt_settings(&path) {
                Ok(backup) => format!(
                    "設定ファイル（{SETTINGS_FILE}）を読み込めなかったため（{e}）、別名（{backup}）で保存して既定値で起動しました。"
                ),
                Err(backup_err) => format!(
                    "設定ファイル（{SETTINGS_FILE}）を読み込めず（{e}）、退避もできませんでした（{backup_err}）。既定値で起動しました。"
                ),
            };
            return (SettingsFile::default(), Some(msg));
        }
    };
    match serde_json::from_slice::<SettingsFile>(&bytes) {
        Ok(mut settings) => {
            settings.buffer_size = settings.buffer_size.map(|v| v.min(MAX_BUFFER_SIZE));
            (settings, None)
        }
        Err(e) => {
            let msg = match backup_corrupt_settings(&path) {
                Ok(backup) => format!(
                    "設定ファイル（{SETTINGS_FILE}）が破損していたため（{e}）、別名（{backup}）で保存して既定値で起動しました。"
                ),
                Err(backup_err) => format!(
                    "設定ファイル（{SETTINGS_FILE}）が破損しており（{e}）、退避もできませんでした（{backup_err}）。既定値で起動しました。"
                ),
            };
            (SettingsFile::default(), Some(msg))
        }
    }
}

fn save_settings_to_disk(state_dir: &Path, settings: &SettingsFile) -> Result<()> {
    write_atomic_bytes(
        state_dir,
        &settings_path(state_dir),
        &serde_json::to_vec_pretty(settings)?,
        0o644,
    )
}

fn read_ssh_enabled(config: &SystemConfig) -> bool {
    match fs::read_to_string(config.ssh_enabled_path()) {
        Ok(raw) => raw.trim() == "1",
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => {
            tracing::warn!("ssh-state/enabled を読めない: {e}");
            false
        }
    }
}

fn write_ssh_desired_state(config: &SystemConfig, enabled: bool) -> Result<()> {
    let val = if enabled { b"1\n" } else { b"0\n" };
    // tmp ファイルを別ディレクトリに作って rename し、path ユニットの重複発火を防ぐ
    write_atomic_bytes(&config.state_dir, &config.ssh_enabled_path(), val, 0o644)
}

fn write_hostname_desired_state(config: &SystemConfig, hostname: &str) -> Result<()> {
    let body = format!("{hostname}\n");
    write_atomic_bytes(
        &config.state_dir,
        &config.hostname_path(),
        body.as_bytes(),
        0o644,
    )
}

fn write_hostname_sync_request(config: &SystemConfig) -> Result<()> {
    let body = format!("{}\n", unix_now());
    write_atomic_bytes(
        &config.state_dir,
        &config.hostname_request_path(),
        body.as_bytes(),
        0o644,
    )
}

fn write_update_request(config: &SystemConfig, req: &ApplyUpdateRequest) -> Result<()> {
    let body = serde_json::to_vec_pretty(&serde_json::json!({
        "channel": req.channel,
        "commit": req.commit,
        "toplevel": req.toplevel,
        "requested_at": unix_now(),
    }))?;
    write_atomic_bytes(
        &config.state_dir,
        &config.update_request_path(),
        &body,
        0o644,
    )
}

fn write_poweroff_request(config: &SystemConfig) -> Result<()> {
    let body = serde_json::to_vec_pretty(&serde_json::json!({
        "requested_at": unix_now(),
    }))?;
    write_atomic_bytes(
        &config.state_dir,
        &config.poweroff_request_path(),
        &body,
        0o644,
    )
}

pub fn write_update_status(config: &SystemConfig, status: &UpdateStatus) -> Result<()> {
    write_atomic_bytes(
        &config.run_dir,
        &config.update_status_path(),
        &serde_json::to_vec_pretty(status)?,
        0o644,
    )
}

#[derive(Serialize, Deserialize)]
pub(crate) struct UpdateRequestFile {
    pub channel: String,
    pub commit: String,
    pub toplevel: String,
    #[serde(default)]
    pub requested_at: u64,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct PoweroffRequestFile {
    pub requested_at: u64,
}

#[derive(Serialize, Deserialize)]
struct PoweroffStatusFile {
    state: PoweroffPhaseState,
    updated_at: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct HostnameStatusFile {
    pub configured: String,
    pub active: String,
    pub error: Option<String>,
    #[serde(default)]
    pub avahi_failed: bool,
    pub updated_at: u64,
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

fn read_hostname_status_file(config: &SystemConfig) -> Option<HostnameStatusFile> {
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

fn read_configured_hostname_raw(config: &SystemConfig) -> Option<String> {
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

fn read_hostname_state(config: &SystemConfig) -> HostnameState {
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

fn wait_for_hostname_sync(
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

pub fn write_poweroff_status(config: &SystemConfig, state: PoweroffPhaseState) -> Result<()> {
    let body = serde_json::to_vec_pretty(&PoweroffStatusFile {
        state,
        updated_at: unix_now(),
    })?;
    write_atomic_bytes(
        &config.run_dir,
        &config.poweroff_status_path(),
        &body,
        0o644,
    )
}

pub fn write_atomic_bytes(tmp_dir: &Path, target: &Path, body: &[u8], mode: u32) -> Result<()> {
    crate::storage::write_atomic_with(tmp_dir, target, body, mode)?;
    Ok(())
}

fn read_current_commit(version_file: &Path) -> String {
    #[derive(Deserialize)]
    struct VersionFile {
        commit: Option<String>,
    }
    if let Ok(bytes) = fs::read(version_file)
        && let Ok(v) = serde_json::from_slice::<VersionFile>(&bytes)
        && let Some(c) = v.commit.filter(|s| !s.trim().is_empty())
    {
        return c;
    }
    option_env!("VERTFX_GIT_COMMIT")
        .filter(|s| !s.is_empty())
        .unwrap_or("dev")
        .to_string()
}

fn read_current_toplevel() -> Option<String> {
    fs::canonicalize("/run/current-system")
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

fn read_ssh_state(config: &SystemConfig) -> SshState {
    if !config.ssh_control_enabled {
        return SshState {
            available: false,
            unavailable_reason: Some(
                "Raspberry Pi 5 実機環境でのみ SSH 切り替えを利用できます".to_string(),
            ),
            active: false,
        };
    }
    SshState {
        available: true,
        unavailable_reason: None,
        active: is_sshd_active(),
    }
}

pub fn is_sshd_active() -> bool {
    Command::new("systemctl")
        .args(["is-active", "--quiet", "sshd.service"])
        .status()
        .is_ok_and(|s| s.success())
}

fn wait_for_ssh_state(want_active: bool, timeout: Duration) -> Result<()> {
    let start = std::time::Instant::now();
    loop {
        if is_sshd_active() == want_active {
            return Ok(());
        }
        if start.elapsed() >= timeout {
            bail!(
                "{} 秒以内に SSH が{}状態になりませんでした（sshd.service）",
                timeout.as_secs(),
                if want_active { "有効な" } else { "停止" }
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn read_update_status(config: &SystemConfig) -> UpdateStatus {
    read_update_status_at(config, unix_now())
}

fn read_update_status_at(config: &SystemConfig, now_secs: u64) -> UpdateStatus {
    let req_path = config.update_request_path();
    if let Ok(raw) = fs::read(&req_path) {
        match serde_json::from_slice::<UpdateRequestFile>(&raw) {
            Ok(req)
                if req.requested_at == 0
                    || now_secs.saturating_sub(req.requested_at) < UPDATE_REQUEST_TIMEOUT_SECS =>
            {
                return UpdateStatus {
                    state: UpdatePhaseState::Running,
                    stage: Some("queued".to_string()),
                    message: Some("更新の準備をしています…".to_string()),
                    error: None,
                    target_commit: Some(req.commit),
                    target_channel: Some(req.channel),
                };
            }
            Ok(req) => {
                tracing::error!(
                    "更新要求（{}）が {} 秒経過しても処理されなかったため破棄する",
                    req.commit,
                    now_secs.saturating_sub(req.requested_at)
                );
                let _ = fs::remove_file(&req_path);
            }
            Err(e) => {
                tracing::error!("更新要求ファイルが破損しているため破棄する: {e:#}");
                let _ = fs::remove_file(&req_path);
            }
        }
    }
    let Ok(bytes) = fs::read(config.update_status_path()) else {
        return UpdateStatus::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn read_poweroff_phase(config: &SystemConfig) -> PoweroffPhaseState {
    read_poweroff_phase_at(config, unix_now())
}

fn read_poweroff_phase_at(config: &SystemConfig, now_secs: u64) -> PoweroffPhaseState {
    let req_path = config.poweroff_request_path();
    if let Ok(raw) = fs::read(&req_path) {
        match serde_json::from_slice::<PoweroffRequestFile>(&raw) {
            Ok(req)
                if req.requested_at > 0
                    && now_secs.saturating_sub(req.requested_at)
                        < POWEROFF_REQUEST_TIMEOUT_SECS =>
            {
                return PoweroffPhaseState::ShuttingDown;
            }
            Ok(req) => {
                tracing::error!(
                    "電源オフ要求がタイムアウト（requested_at={}, 経過={}秒）または不正なため破棄する",
                    req.requested_at,
                    now_secs.saturating_sub(req.requested_at)
                );
                let _ = fs::remove_file(&req_path);
            }
            Err(e) => {
                tracing::error!("電源オフ要求ファイルが破損しているため破棄する: {e:#}");
                let _ = fs::remove_file(&req_path);
            }
        }
    }
    let Ok(bytes) = fs::read(config.poweroff_status_path()) else {
        return PoweroffPhaseState::Idle;
    };
    serde_json::from_slice::<PoweroffStatusFile>(&bytes)
        .map(|s| s.state)
        .unwrap_or(PoweroffPhaseState::Idle)
}

fn read_poweroff_state(config: &SystemConfig) -> PoweroffState {
    if !config.poweroff_enabled {
        return PoweroffState {
            available: false,
            unavailable_reason: Some("Raspberry Pi 5 実機環境でのみ電源を切れます".to_string()),
            state: PoweroffPhaseState::Idle,
        };
    }
    PoweroffState {
        available: true,
        unavailable_reason: None,
        state: read_poweroff_phase(config),
    }
}

fn read_rollback_info(config: &SystemConfig) -> Option<RollbackInfo> {
    let bytes = fs::read(config.rollback_path()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[derive(Deserialize)]
struct ReleasePayload {
    assets: Option<Vec<ReleaseAsset>>,
    assets_url: Option<String>,
}

#[derive(Deserialize, Clone)]
struct ReleaseAsset {
    #[serde(default)]
    id: u64,
    name: String,
    browser_download_url: String,
    #[serde(default)]
    updated_at: String,
    #[serde(default)]
    created_at: String,
}

#[derive(Deserialize)]
struct ChannelAssetBody {
    channel: String,
    #[serde(default)]
    pr_number: Option<u64>,
    #[serde(default)]
    pr_title: Option<String>,
    commit: String,
    toplevel: String,
    created_at: String,
}

fn curl_get_text(url: &str) -> Result<String> {
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "10",
            "--max-time",
            "20",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: vertfx-ota",
            url,
        ])
        .output()
        .context("curl を起動できませんでした")?;
    interpret_curl_output(url, out)
}

fn interpret_curl_output(url: &str, out: std::process::Output) -> Result<String> {
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            out.status.to_string()
        };
        match out.status.code() {
            Some(22) => bail!("サーバーがエラーを返しました ({url}): {detail}"),
            Some(5..=7) => bail!("サーバーに接続できませんでした ({url}): {detail}"),
            _ => bail!("サーバーから取得できませんでした ({url}): {detail}"),
        }
    }
    String::from_utf8(out.stdout).context("サーバーからの応答を解釈できませんでした")
}

/// 資産名 `channel-master-<commit>.json` または `channel-pr-<番号>-<commit>.json` からチャンネル ID を取り出す。
pub fn parse_channel_asset_name(name: &str) -> Option<String> {
    let stem = name.strip_prefix("channel-")?.strip_suffix(".json")?;
    if let Some(commit) = stem.strip_prefix("master-") {
        if is_valid_commit(commit) {
            return Some("master".to_string());
        }
        return None;
    }
    if let Some(rest) = stem.strip_prefix("pr-")
        && let Some((num, commit)) = rest.split_once('-')
        && !num.is_empty()
        && num.bytes().all(|b| b.is_ascii_digit())
        && is_valid_commit(commit)
    {
        return Some(format!("pr-{num}"));
    }
    None
}

fn fetch_channels_from_release(release_api_url: &str) -> Result<Vec<ChannelInfo>> {
    let raw = curl_get_text(release_api_url)?;
    let release: ReleasePayload =
        serde_json::from_str(&raw).context("更新一覧の JSON 解析に失敗しました")?;
    let mut assets = release.assets.unwrap_or_default();

    // GitHub API の /releases/tags/{tag} が 100 件で切られた場合のみ /assets をページング取得する
    if assets.len() >= 100
        && let Some(assets_url) = release.assets_url.as_deref()
    {
        let mut all = Vec::new();
        for page in 1..=10 {
            let sep = if assets_url.contains('?') { '&' } else { '?' };
            let url = format!("{assets_url}{sep}per_page=100&page={page}");
            let page_raw = curl_get_text(&url)?;
            let page_assets: Vec<ReleaseAsset> = serde_json::from_str(&page_raw)
                .context("更新一覧ページの JSON 解析に失敗しました")?;
            let count = page_assets.len();
            all.extend(page_assets);
            if count < 100 {
                break;
            }
        }
        if !all.is_empty() {
            assets = all;
        }
    }

    select_channels_from_assets(&assets, curl_get_text)
}

fn select_channels_from_assets<F>(assets: &[ReleaseAsset], mut fetch: F) -> Result<Vec<ChannelInfo>>
where
    F: FnMut(&str) -> Result<String>,
{
    let mut newest_by_channel: BTreeMap<String, &ReleaseAsset> = BTreeMap::new();
    for asset in assets {
        let Some(channel_id) = parse_channel_asset_name(&asset.name) else {
            continue;
        };
        let key_ts = if asset.updated_at.is_empty() {
            &asset.created_at
        } else {
            &asset.updated_at
        };
        match newest_by_channel.get(&channel_id) {
            Some(prev) => {
                let prev_ts = if prev.updated_at.is_empty() {
                    &prev.created_at
                } else {
                    &prev.updated_at
                };
                if (key_ts, asset.id) > (prev_ts, prev.id) {
                    newest_by_channel.insert(channel_id, asset);
                }
            }
            None => {
                newest_by_channel.insert(channel_id, asset);
            }
        }
    }

    let mut channels = Vec::with_capacity(newest_by_channel.len());
    for (channel_id, asset) in newest_by_channel {
        let body_raw = fetch(&asset.browser_download_url)?;
        let body: ChannelAssetBody = serde_json::from_str(&body_raw)
            .with_context(|| format!("{} の JSON 解析に失敗しました", asset.name))?;
        if body.channel != channel_id {
            bail!(
                "{} のチャンネル ({}) がファイル名 ({channel_id}) と一致しません",
                asset.name,
                body.channel
            );
        }
        if !is_valid_commit(&body.commit) || !is_valid_system_store_path(&body.toplevel) {
            bail!("{} の更新データの形式が正しくありません", asset.name);
        }
        let label = match (body.pr_number, body.pr_title.as_deref()) {
            (Some(num), Some(title)) if !title.trim().is_empty() => format!("PR #{num}: {title}"),
            (Some(num), _) => format!("PR #{num}"),
            _ => channel_id.clone(),
        };
        channels.push(ChannelInfo {
            id: channel_id,
            label,
            pr_number: body.pr_number,
            pr_title: body.pr_title,
            commit: body.commit,
            toplevel: body.toplevel,
            created_at: body.created_at,
        });
    }

    channels.sort_by(|a, b| {
        let rank_a = if a.id == "master" {
            (0, 0)
        } else {
            (1, a.pr_number.unwrap_or(u64::MAX))
        };
        let rank_b = if b.id == "master" {
            (0, 0)
        } else {
            (1, b.pr_number.unwrap_or(u64::MAX))
        };
        rank_a.cmp(&rank_b)
    });

    Ok(channels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_asset_name_parsing_validates_strictly() {
        assert_eq!(
            parse_channel_asset_name("channel-master-abcdef1234567.json"),
            Some("master".to_string())
        );
        assert_eq!(
            parse_channel_asset_name("channel-pr-18-0123456789abcdef.json"),
            Some("pr-18".to_string())
        );
        assert_eq!(parse_channel_asset_name("channel-master-short.json"), None);
        assert_eq!(
            parse_channel_asset_name("channel-pr-abc-0123456.json"),
            None
        );
        assert_eq!(parse_channel_asset_name("abc.narinfo"), None);
    }

    #[test]
    fn system_store_path_validation_rejects_traversal_and_non_system_paths() {
        assert!(is_valid_system_store_path(
            "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-vertfx-26.05"
        ));
        assert!(!is_valid_system_store_path(
            "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-hello-2.12"
        ));
        assert!(!is_valid_system_store_path(
            "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-vertfx/bin/sh"
        ));
        assert!(!is_valid_system_store_path("/tmp/nixos-system-vertfx"));
    }

    #[test]
    fn select_channels_picks_newest_per_channel() {
        let assets = vec![
            ReleaseAsset {
                id: 1,
                name: "channel-master-1111111.json".into(),
                browser_download_url: "http://example/m1".into(),
                updated_at: "2026-12-14T01:00:00Z".into(),
                created_at: "2026-12-14T01:00:00Z".into(),
            },
            ReleaseAsset {
                id: 2,
                name: "channel-master-2222222.json".into(),
                browser_download_url: "http://example/m2".into(),
                updated_at: "2026-12-14T02:00:00Z".into(),
                created_at: "2026-12-14T02:00:00Z".into(),
            },
            ReleaseAsset {
                id: 3,
                name: "channel-pr-18-3333333.json".into(),
                browser_download_url: "http://example/pr18".into(),
                updated_at: "2026-12-14T03:00:00Z".into(),
                created_at: "2026-12-14T03:00:00Z".into(),
            },
            ReleaseAsset {
                id: 4,
                name: "0123456789abcdfghijklmnpqrsvwxyz.narinfo".into(),
                browser_download_url: "http://example/nar".into(),
                updated_at: "2026-12-14T04:00:00Z".into(),
                created_at: "2026-12-14T04:00:00Z".into(),
            },
        ];

        let channels = select_channels_from_assets(&assets, |url| match url {
            "http://example/m2" => Ok(serde_json::json!({
                "channel": "master",
                "pr_number": null,
                "pr_title": null,
                "commit": "2222222",
                "toplevel": "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-vertfx-2",
                "created_at": "2026-12-14T02:00:00Z"
            })
            .to_string()),
            "http://example/pr18" => Ok(serde_json::json!({
                "channel": "pr-18",
                "pr_number": 18,
                "pr_title": "Pi 更新対応",
                "commit": "3333333",
                "toplevel": "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-vertfx-3",
                "created_at": "2026-12-14T03:00:00Z"
            })
            .to_string()),
            other => bail!("unexpected fetch: {other}"),
        })
        .unwrap();

        assert_eq!(channels.len(), 2);
        assert_eq!(channels[0].id, "master");
        assert_eq!(channels[0].commit, "2222222");
        assert_eq!(channels[1].id, "pr-18");
        assert_eq!(channels[1].label, "PR #18: Pi 更新対応");
    }

    #[test]
    fn live_demo_turns_the_foot_demo_on_only_until_it_is_chosen() {
        let dir = std::env::temp_dir().join(format!("vertfx-sys-foot-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // 選んだことが無ければ、試用モードの起動でオンにして残す
        let mgr = SystemManager::for_test(&dir);
        assert!(!mgr.foot_demo());
        mgr.default_foot_demo_on().unwrap();
        assert!(mgr.foot_demo());
        assert!(SystemManager::for_test(&dir).foot_demo());

        // 開発者設定でオフにしたら、次の試用モードの起動でもオフのまま
        mgr.update_settings(DeveloperSettingsPatch {
            foot_demo: Some(false),
            ..DeveloperSettingsPatch::default()
        })
        .unwrap();
        let mgr = SystemManager::for_test(&dir);
        mgr.default_foot_demo_on().unwrap();
        assert!(!mgr.foot_demo());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_persist_and_reject_unavailable_ssh_toggle() {
        let dir = std::env::temp_dir().join(format!("vertfx-sys-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mgr = SystemManager::for_test(&dir);
        let st = mgr
            .update_settings(DeveloperSettingsPatch {
                metrics: Some(true),
                ssh_enabled: None,
                channel: Some("pr-18".to_string()),
                foot_demo: Some(true),
            })
            .unwrap();
        assert!(st.developer.metrics);
        assert_eq!(st.developer.channel, "pr-18");

        // 再読み込みしても残る
        let mgr2 = SystemManager::for_test(&dir);
        let st2 = mgr2.snapshot();
        assert!(st2.developer.metrics);
        assert_eq!(st2.developer.channel, "pr-18");
        assert!(st2.developer.foot_demo);
        assert!(mgr2.foot_demo());

        // SSH 制御非対応環境では 501 を返す
        let err = mgr2
            .update_settings(DeveloperSettingsPatch {
                metrics: None,
                ssh_enabled: Some(true),
                channel: None,
                foot_demo: None,
            })
            .unwrap_err();
        assert_eq!(err.0, 501);

        // 既定モードでは OS 更新適用も 501 を返す
        let st_default = mgr2.snapshot();
        assert!(!st_default.ssh.available);
        assert!(!st_default.update.available);
        let apply_err = mgr2
            .request_update(&ApplyUpdateRequest {
                channel: "master".to_string(),
                commit: "0123456789abcdef".to_string(),
                toplevel: "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-vertfx-1"
                    .to_string(),
            })
            .unwrap_err();
        assert_eq!(apply_err.0, 501);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fake_mode_toggles_ssh_and_persists_without_systemctl() {
        let dir = std::env::temp_dir().join(format!("vertfx-sys-fake-ssh-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mgr = SystemManager::for_fake_test(&dir, Duration::from_millis(20));
        let initial = mgr.snapshot();
        assert!(initial.ssh.available);
        assert!(!initial.ssh.active);
        assert!(!initial.developer.ssh_enabled);
        assert!(initial.update.available);
        assert!(initial.update.rollback.is_none());

        let enabled = mgr
            .update_settings(DeveloperSettingsPatch {
                metrics: None,
                ssh_enabled: Some(true),
                channel: None,
                foot_demo: None,
            })
            .unwrap();
        assert!(enabled.ssh.available);
        assert!(enabled.ssh.active);
        assert!(enabled.developer.ssh_enabled);
        assert_eq!(
            fs::read_to_string(mgr.config.ssh_enabled_path()).unwrap(),
            "1\n"
        );
        // settings.json には ssh_enabled を持たない（正本は ssh-state/enabled のみ）
        if settings_path(&dir).exists() {
            let raw = fs::read_to_string(settings_path(&dir)).unwrap();
            assert!(
                !raw.contains("ssh_enabled"),
                "settings.json に ssh_enabled が含まれている: {raw}"
            );
        }

        // 再読み込みしても ssh-state/enabled から復元され、ssh.active と連動する
        let mgr_reloaded = SystemManager::for_fake_test(&dir, Duration::from_millis(20));
        let reloaded = mgr_reloaded.snapshot();
        assert!(reloaded.ssh.available);
        assert!(reloaded.ssh.active);
        assert!(reloaded.developer.ssh_enabled);

        let disabled = mgr_reloaded
            .update_settings(DeveloperSettingsPatch {
                metrics: None,
                ssh_enabled: Some(false),
                channel: None,
                foot_demo: None,
            })
            .unwrap();
        assert!(!disabled.ssh.active);
        assert!(!disabled.developer.ssh_enabled);
        assert_eq!(
            fs::read_to_string(mgr.config.ssh_enabled_path()).unwrap(),
            "0\n"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_settings_is_backed_up_and_reported() {
        let dir = std::env::temp_dir().join(format!("vertfx-sys-corrupt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let path = settings_path(&dir);
        fs::write(&path, "{broken json").unwrap();

        let mgr = SystemManager::for_test(&dir);
        let st = mgr.snapshot();
        assert_eq!(st.developer, DeveloperSettings::default());
        assert_eq!(mgr.buffer_size(), None);
        let err = st.settings_error.expect("破損時は settings_error が必要");
        assert!(err.contains("settings.json.corrupt-"), "msg={err}");
        assert!(!path.exists(), "壊れたファイルは退避されるべき");
        let backups: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("settings.json.corrupt-")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            fs::read_to_string(backups[0].path()).unwrap(),
            "{broken json"
        );

        let dismissed = mgr.dismiss_settings_error();
        assert!(dismissed.settings_error.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn buffer_size_persists_in_settings_json_without_ssh_enabled() {
        let dir = std::env::temp_dir().join(format!("vertfx-sys-buf-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mgr = SystemManager::for_test(&dir);
        assert!(mgr.snapshot().settings_error.is_none());
        assert_eq!(mgr.set_buffer_size(256).unwrap(), 256);
        assert_eq!(mgr.set_buffer_size(99999).unwrap(), MAX_BUFFER_SIZE);

        let raw = fs::read_to_string(settings_path(&dir)).unwrap();
        assert!(!raw.contains("ssh_enabled"));

        let reloaded = SystemManager::for_test(&dir);
        assert_eq!(reloaded.buffer_size(), Some(MAX_BUFFER_SIZE));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ssh_state_file_is_single_source_and_unreadable_defaults_false() {
        let dir = std::env::temp_dir().join(format!("vertfx-sys-ssh-real-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mut cfg = SystemManager::test_config(&dir, false);
        cfg.ssh_control_enabled = true;

        // 実機経路の書き込み関数で ssh-state/enabled に書かれ、settings.json は作られない
        write_ssh_desired_state(&cfg, true).unwrap();
        assert!(read_ssh_enabled(&cfg));
        assert_eq!(fs::read_to_string(cfg.ssh_enabled_path()).unwrap(), "1\n");
        assert!(!settings_path(&dir).exists());

        write_ssh_desired_state(&cfg, false).unwrap();
        assert!(!read_ssh_enabled(&cfg));
        assert_eq!(fs::read_to_string(cfg.ssh_enabled_path()).unwrap(), "0\n");
        assert!(!settings_path(&dir).exists());

        // ssh-state/enabled が読めない（ディレクトリ化）ときはパニックせず false 扱いになる
        fs::remove_file(cfg.ssh_enabled_path()).unwrap();
        fs::create_dir_all(cfg.ssh_enabled_path()).unwrap();
        assert!(!read_ssh_enabled(&cfg));

        // settings.json に旧 ssh_enabled が混入していても無視され、ssh-state/enabled が正本になる
        fs::write(
            settings_path(&dir),
            r#"{"metrics":false,"ssh_enabled":true,"channel":"master","foot_demo":false}"#,
        )
        .unwrap();
        let mgr = SystemManager::load(cfg.clone());
        assert!(!mgr.snapshot().developer.ssh_enabled);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fake_mode_validates_update_request() {
        let dir = std::env::temp_dir().join(format!("vertfx-sys-fake-val-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mgr = SystemManager::for_fake_test(&dir, Duration::from_millis(20));
        let valid_toplevel =
            "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-vertfx-1".to_string();

        let bad_channel = mgr
            .request_update(&ApplyUpdateRequest {
                channel: "../bad".to_string(),
                commit: "0123456789abcdef".to_string(),
                toplevel: valid_toplevel.clone(),
            })
            .unwrap_err();
        assert_eq!(bad_channel.0, 400);

        let bad_commit = mgr
            .request_update(&ApplyUpdateRequest {
                channel: "master".to_string(),
                commit: "not-hex".to_string(),
                toplevel: valid_toplevel,
            })
            .unwrap_err();
        assert_eq!(bad_commit.0, 400);

        let bad_toplevel = mgr
            .request_update(&ApplyUpdateRequest {
                channel: "master".to_string(),
                commit: "0123456789abcdef".to_string(),
                toplevel: "/tmp/not-nix-store".to_string(),
            })
            .unwrap_err();
        assert_eq!(bad_toplevel.0, 400);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fake_mode_transitions_stages_rejects_concurrent_and_updates_commit() {
        let dir = std::env::temp_dir().join(format!("vertfx-sys-fake-ota-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mgr = SystemManager::for_fake_test(&dir, Duration::from_millis(80));
        let req = ApplyUpdateRequest {
            channel: "master".to_string(),
            commit: "abcdef0123456789".to_string(),
            toplevel: "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-vertfx-42"
                .to_string(),
        };

        let started = mgr.request_update(&req).unwrap();
        assert_eq!(started.update.status.state, UpdatePhaseState::Running);
        assert_eq!(
            started.update.status.stage.as_deref(),
            Some("checking_boot")
        );

        // 実行中の二重 apply は 409 を返す
        let conflict = mgr.request_update(&req).unwrap_err();
        assert_eq!(conflict.0, 409);

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let final_state = loop {
            let st = mgr.snapshot();
            if st.update.status.state == UpdatePhaseState::Idle {
                break st;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "擬似更新が期限内に idle へ戻らなかった: history={:?}",
                mgr.fake_history()
            );
            std::thread::sleep(Duration::from_millis(20));
        };

        assert_eq!(
            mgr.fake_history(),
            vec![
                (UpdatePhaseState::Running, Some("checking_boot".to_string())),
                (UpdatePhaseState::Running, Some("downloading".to_string())),
                (UpdatePhaseState::Running, Some("switching".to_string())),
                (UpdatePhaseState::Rebooting, Some("rebooting".to_string())),
                (UpdatePhaseState::Idle, None),
            ]
        );
        assert_eq!(final_state.current_commit, req.commit);
        assert_eq!(
            final_state.current_toplevel.as_deref(),
            Some(req.toplevel.as_str())
        );
        assert!(final_state.update.status.stage.is_none());
        assert!(!mgr.config.update_request_path().exists());
        assert!(!mgr.config.update_status_path().exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fake_flag_parses_expected_values() {
        for truthy in ["1", "true", "TRUE", "True", "yes", "YES", " yes "] {
            assert!(parse_fake_flag(truthy), "{truthy:?} は true になるべき");
        }
        for falsy in ["", "0", "false", "no", "off", "invalid"] {
            assert!(!parse_fake_flag(falsy), "{falsy:?} は false になるべき");
        }
    }

    #[test]
    fn poweroff_rejects_unavailable_and_handles_real_request_conflict() {
        let dir = std::env::temp_dir().join(format!("vertfx-sys-pwr-real-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let unavail = SystemManager::for_test(&dir);
        let snap = unavail.snapshot();
        assert!(!snap.poweroff.available);
        assert!(snap.poweroff.unavailable_reason.is_some());
        assert_eq!(snap.poweroff.state, PoweroffPhaseState::Idle);
        let err = unavail.request_poweroff().unwrap_err();
        assert_eq!(err.0, 501);

        let mgr = SystemManager::for_poweroff_test(&dir);
        let snap2 = mgr.snapshot();
        assert!(snap2.poweroff.available);
        assert!(snap2.poweroff.unavailable_reason.is_none());
        assert_eq!(snap2.poweroff.state, PoweroffPhaseState::Idle);

        let started = mgr.request_poweroff().unwrap();
        assert_eq!(started.poweroff.state, PoweroffPhaseState::ShuttingDown);
        assert!(mgr.config.poweroff_request_path().is_file());

        // 二重実行は 409 を返す
        let conflict = mgr.request_poweroff().unwrap_err();
        assert_eq!(conflict.0, 409);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fake_mode_poweroff_transitions_and_recovers_to_idle() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = std::env::temp_dir().join(format!("vertfx-sys-pwr-fake-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mgr = SystemManager::for_fake_poweroff_test(&dir, Duration::from_millis(60));
        let notified = Arc::new(AtomicUsize::new(0));
        let notified_cb = notified.clone();
        mgr.set_change_listener(move |st| {
            if st.poweroff.state == PoweroffPhaseState::Idle {
                notified_cb.fetch_add(1, Ordering::SeqCst);
            }
        });

        let started = mgr.request_poweroff().unwrap();
        assert!(started.poweroff.available);
        assert_eq!(started.poweroff.state, PoweroffPhaseState::ShuttingDown);
        assert!(!mgr.config.poweroff_request_path().exists());

        let conflict = mgr.request_poweroff().unwrap_err();
        assert_eq!(conflict.0, 409);

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            if mgr.snapshot().poweroff.state == PoweroffPhaseState::Idle {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "擬似電源オフが期限内に idle へ戻らなかった"
            );
            std::thread::sleep(Duration::from_millis(15));
        }

        assert_eq!(
            mgr.fake_poweroff_history(),
            vec![PoweroffPhaseState::ShuttingDown, PoweroffPhaseState::Idle]
        );
        assert_eq!(notified.load(Ordering::SeqCst), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_and_poweroff_are_mutually_exclusive_and_apply_reports_running() {
        let dir = std::env::temp_dir().join(format!("vertfx-sys-mutex-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mut cfg = SystemManager::test_config(&dir, false);
        cfg.ota_enabled = true;
        cfg.poweroff_enabled = true;
        let mgr = SystemManager::load(cfg);

        // 古い failed 状態があっても、update_request 書き出し直後は queued/running を返す
        write_update_status(
            &mgr.config,
            &UpdateStatus {
                state: UpdatePhaseState::Failed,
                stage: Some("checking_boot".into()),
                message: None,
                error: Some("old failure".into()),
                target_commit: None,
                target_channel: None,
            },
        )
        .unwrap();

        let req = ApplyUpdateRequest {
            channel: "master".to_string(),
            commit: "0123456789abcdef".to_string(),
            toplevel: "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-vertfx-1"
                .to_string(),
        };
        let started = mgr.request_update(&req).unwrap();
        assert_eq!(started.update.status.state, UpdatePhaseState::Running);
        assert_eq!(started.update.status.stage.as_deref(), Some("queued"));

        // 更新中に電源オフは 409 で拒否される
        let pwr_err = mgr.request_poweroff().unwrap_err();
        assert_eq!(pwr_err.0, 409);

        // 要求ファイルを消してアイドルに戻したあと、電源オフ中は更新を 409 で拒否する
        fs::remove_file(mgr.config.update_request_path()).unwrap();
        write_update_status(&mgr.config, &UpdateStatus::default()).unwrap();
        mgr.request_poweroff().unwrap();
        let upd_err = mgr.request_update(&req).unwrap_err();
        assert_eq!(upd_err.0, 409);

        // 擬似モードでも相互排他される
        let fake = SystemManager::for_fake_test(&dir.join("fake"), Duration::from_millis(80));
        fake.request_update(&req).unwrap();
        assert_eq!(fake.request_poweroff().unwrap_err().0, 409);

        let fake2 =
            SystemManager::for_fake_poweroff_test(&dir.join("fake2"), Duration::from_millis(80));
        fake2.request_poweroff().unwrap();
        assert_eq!(fake2.request_update(&req).unwrap_err().0, 409);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn expired_poweroff_request_is_discarded_and_allows_retry() {
        let dir = std::env::temp_dir().join(format!("vertfx-sys-pwr-exp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mgr = SystemManager::for_poweroff_test(&dir);
        let old_ts = unix_now().saturating_sub(POWEROFF_REQUEST_TIMEOUT_SECS + 5);
        write_atomic_bytes(
            &mgr.config.state_dir,
            &mgr.config.poweroff_request_path(),
            serde_json::to_string(&serde_json::json!({ "requested_at": old_ts }))
                .unwrap()
                .as_bytes(),
            0o644,
        )
        .unwrap();

        let snap = mgr.snapshot();
        assert_eq!(snap.poweroff.state, PoweroffPhaseState::Idle);
        assert!(!mgr.config.poweroff_request_path().exists());

        // 破棄後は再要求が通る
        let retried = mgr.request_poweroff().unwrap();
        assert_eq!(retried.poweroff.state, PoweroffPhaseState::ShuttingDown);

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn curl_error_distinguishes_http_error_from_connection_failure() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::{ExitStatus, Output};

        let url = "https://api.github.com/repos/example/releases/tags/cache";

        let http_err = interpret_curl_output(
            url,
            Output {
                status: ExitStatus::from_raw(22 << 8),
                stdout: Vec::new(),
                stderr: b"curl: (22) The requested URL returned error: 403\n".to_vec(),
            },
        )
        .unwrap_err();
        let http_msg = format!("{http_err:#}");
        assert!(
            http_msg.starts_with("サーバーがエラーを返しました"),
            "{http_msg}"
        );
        assert!(!http_msg.contains("接続できませんでした"), "{http_msg}");
        assert!(http_msg.contains("403"), "{http_msg}");

        let conn_err = interpret_curl_output(
            url,
            Output {
                status: ExitStatus::from_raw(6 << 8),
                stdout: Vec::new(),
                stderr: b"curl: (6) Could not resolve host: api.github.com\n".to_vec(),
            },
        )
        .unwrap_err();
        let conn_msg = format!("{conn_err:#}");
        assert!(
            conn_msg.starts_with("サーバーに接続できませんでした"),
            "{conn_msg}"
        );
        assert!(conn_msg.contains("Could not resolve host"), "{conn_msg}");

        for (code, stderr_bytes, expected_detail) in [
            (
                28,
                b"curl: (28) Operation timed out after 20001 milliseconds\n".as_slice(),
                "Operation timed out",
            ),
            (
                56,
                b"curl: (56) Recv failure: Connection reset by peer\n".as_slice(),
                "Connection reset by peer",
            ),
        ] {
            let err = interpret_curl_output(
                url,
                Output {
                    status: ExitStatus::from_raw(code << 8),
                    stdout: Vec::new(),
                    stderr: stderr_bytes.to_vec(),
                },
            )
            .unwrap_err();
            let msg = format!("{err:#}");
            assert!(msg.starts_with("サーバーから取得できませんでした"), "{msg}");
            assert!(!msg.contains("接続できませんでした"), "{msg}");
            assert!(!msg.contains("エラーを返しました"), "{msg}");
            assert!(msg.contains(expected_detail), "{msg}");
        }
    }

    #[test]
    fn dismiss_rollback_failure_includes_japanese_context() {
        let dir =
            std::env::temp_dir().join(format!("vertfx-sys-dismiss-err-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mgr = SystemManager::for_test(&dir);
        // 削除対象にディレクトリを置いて remove_file を確実に失敗させる
        fs::create_dir_all(mgr.config.rollback_path()).unwrap();

        let err = mgr.dismiss_rollback().unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.starts_with("通知を閉じられませんでした（"), "{msg}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_hostname_accepts_valid_labels_and_explains_invalid_ones() {
        assert_eq!(validate_hostname("vertfx").unwrap(), "vertfx");
        assert_eq!(validate_hostname("vertfx-1").unwrap(), "vertfx-1");
        assert_eq!(
            validate_hostname("  studio-pi-02  ").unwrap(),
            "studio-pi-02"
        );
        assert_eq!(validate_hostname(&"a".repeat(63)).unwrap().len(), 63);

        assert!(validate_hostname("").unwrap_err().contains("入力"));
        assert!(validate_hostname("   ").unwrap_err().contains("入力"));
        assert!(
            validate_hostname("vertfx.local")
                .unwrap_err()
                .contains(".local")
        );
        assert!(
            validate_hostname(&"a".repeat(64))
                .unwrap_err()
                .contains("63")
        );
        assert!(
            validate_hostname("-vertfx")
                .unwrap_err()
                .contains("ハイフン")
        );
        assert!(
            validate_hostname("vertfx-")
                .unwrap_err()
                .contains("ハイフン")
        );
        assert!(
            validate_hostname("Vertfx")
                .unwrap_err()
                .contains("英小文字")
        );
        assert!(
            validate_hostname("vertfx_1")
                .unwrap_err()
                .contains("英小文字")
        );
        assert!(
            validate_hostname("vertfx 1")
                .unwrap_err()
                .contains("英小文字")
        );
        assert!(
            validate_hostname("localhost")
                .unwrap_err()
                .contains("localhost")
        );
    }

    #[test]
    fn set_hostname_fake_mode_and_validation() {
        let dir = std::env::temp_dir().join(format!("vertfx-sys-host-fake-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mgr = SystemManager::for_fake_hostname_test(&dir);
        assert_eq!(mgr.snapshot().hostname.configured, "vertfx");
        assert_eq!(mgr.snapshot().hostname.active, "vertfx");
        assert!(mgr.snapshot().hostname.available);

        let (code, msg) = mgr.set_hostname("Bad_Name").unwrap_err();
        assert_eq!(code, 400);
        assert!(msg.contains("英小文字"));
        assert_eq!(mgr.snapshot().hostname.active, "vertfx");

        let updated = mgr.set_hostname("vertfx-2").unwrap();
        assert_eq!(updated.hostname.configured, "vertfx-2");
        assert_eq!(updated.hostname.active, "vertfx-2");
        assert!(updated.hostname.error.is_none());
        assert_eq!(mgr.active_hostname(), "vertfx-2");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_hostname_real_mode_rejects_unavailable_invalid_and_surfaces_sync_error() {
        let dir = std::env::temp_dir().join(format!("vertfx-sys-host-real-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // 非対応環境は 501
        let unavailable = SystemManager::for_test(&dir);
        let (code, _) = unavailable.set_hostname("vertfx-1").unwrap_err();
        assert_eq!(code, 501);

        let mgr = SystemManager::for_hostname_test(&dir);
        // 不正値はファイルを保存せず 400
        let (code, _) = mgr.set_hostname("vertfx.local").unwrap_err();
        assert_eq!(code, 400);
        assert!(!mgr.config.hostname_path().exists());

        // root 側のエラーをそのまま 500 で返し、既定値へ黙って戻さない
        write_hostname_status(
            &mgr.config,
            "vertfx-3",
            "vertfx",
            Some("新しい名前で接続できるようにする処理に失敗しました"),
            true,
        )
        .unwrap();
        let (code, msg) = mgr
            .set_hostname_with_timeout("vertfx-3", Duration::from_millis(250))
            .unwrap_err();
        assert_eq!(code, 500);
        assert!(msg.contains("接続できるようにする処理"));
        assert!(mgr.config.hostname_request_path().is_file());
        let snap = mgr.snapshot();
        assert_eq!(snap.hostname.configured, "vertfx-3");
        assert_eq!(
            snap.hostname.error.as_deref(),
            Some("新しい名前で接続できるようにする処理に失敗しました")
        );

        // avahi 失敗後、カーネル名が一致していても avahi が停止中ならエラーを残す
        write_hostname_status(
            &mgr.config,
            "vertfx-3",
            "vertfx-3",
            Some("新しい名前で接続できるようにする処理に失敗しました"),
            true,
        )
        .unwrap();
        let still_down = read_hostname_state_with(&mgr.config, || "vertfx-3".to_string(), || false);
        assert!(still_down.error.is_some());
        // avahi が復旧しカーネル名も一致すればエラー表示を自動で解除する
        let recovered = read_hostname_state_with(&mgr.config, || "vertfx-3".to_string(), || true);
        assert_eq!(recovered.configured, "vertfx-3");
        assert_eq!(recovered.active, "vertfx-3");
        assert!(recovered.error.is_none());
        // avahi が稼働中でもカーネル名が一致していなければ解除しない
        let kernel_mismatch =
            read_hostname_state_with(&mgr.config, || "vertfx".to_string(), || true);
        assert!(kernel_mismatch.error.is_some());
        // avahi 由来でないエラーは avahi が稼働中でも消さない
        write_hostname_status(
            &mgr.config,
            "vertfx-3",
            "vertfx-3",
            Some("ホスト名を変更できませんでした"),
            false,
        )
        .unwrap();
        let non_avahi = read_hostname_state_with(&mgr.config, || "vertfx-3".to_string(), || true);
        assert!(non_avahi.error.is_some());

        // 状態ファイルが成功（vertfx-1）でも、実カーネル名が vertfx に戻っていれば食い違いを報告する
        write_atomic_bytes(
            &mgr.config.state_dir,
            &mgr.config.hostname_path(),
            b"vertfx-1\n",
            0o644,
        )
        .unwrap();
        write_hostname_status(&mgr.config, "vertfx-1", "vertfx-1", None, false).unwrap();
        let mismatch = read_hostname_state_with(&mgr.config, || "vertfx".to_string(), || true);
        assert_eq!(mismatch.configured, "vertfx-1");
        assert_eq!(mismatch.active, "vertfx");
        assert!(
            mismatch
                .error
                .as_deref()
                .is_some_and(|e| e.contains("一致していません") && e.contains("変更")),
            "{mismatch:?}"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
