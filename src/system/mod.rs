//! 開発者モード設定・SSH 制御・OTA 更新・自動ロールバック管理。
//!
//! 音声スレッドには一切関わらない。一般ユーザー（`vertfx`）で動くサーバーは
//! 設定ファイルの保存と状態確認、GitHub Release API からのチャンネル一覧取得を行い、
//! 特権操作（`sshd` 起動停止・`/boot/firmware` 検証・`nix-store` 取得・
//! `switch-to-configuration boot`・再起動）は systemd の path ユニット等で起動される
//! 専用の root サービス（`system-ssh-sync` / `ota-apply` / `ota-boot-guard`）へ委ねる。

pub mod config;
pub mod fake;
pub mod hostname;
pub mod ops;
pub mod power;
pub mod settings;
pub mod ssh;
pub mod thermal;
pub mod types;
pub mod update;

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::realtime::MAX_BUFFER_SIZE;
use crate::storage::SETTINGS_FILE;

use config::HOSTNAME_SYNC_TIMEOUT;
#[cfg(test)]
use config::parse_fake_flag;
pub use config::{
    DEFAULT_BOOT_TIMEOUT_SECS, DEFAULT_FIRMWARE_PATH, DEFAULT_HEALTH_URL, DEFAULT_HOSTNAME,
    DEFAULT_OTA_PRIV_DIR, DEFAULT_RELEASE_API_URL, DEFAULT_STATE_DIR, DEFAULT_SUBSTITUTER,
    DEFAULT_SYSTEM_RUN_DIR, DEFAULT_VERSION_FILE, SystemConfig, unix_now,
};
pub use hostname::validate_hostname;
use hostname::{
    read_configured_hostname_raw, read_hostname_state, read_hostname_status_file,
    wait_for_hostname_sync, write_hostname_desired_state, write_hostname_sync_request,
};
#[cfg(test)]
use hostname::read_hostname_state_with;
pub(crate) use hostname::{read_kernel_hostname, write_hostname_status};
pub use power::write_poweroff_status;
use power::{read_poweroff_phase, read_poweroff_state, write_poweroff_request};
pub use settings::{
    is_valid_channel_id, is_valid_commit, is_valid_nix_hash, is_valid_store_path,
    is_valid_system_store_path, write_atomic_bytes,
};
use settings::{
    load_settings_from_disk, read_current_commit, read_current_toplevel, save_settings_to_disk,
};
pub use ssh::is_sshd_active;
use ssh::{read_ssh_enabled, read_ssh_state, wait_for_ssh_state, write_ssh_desired_state};
use types::CheckCache;
pub use types::{
    ApplyUpdateRequest, ChannelInfo, DeveloperSettings, DeveloperSettingsPatch, HostnameState,
    PendingUpdate, PoweroffPhaseState, PoweroffState, RollbackInfo, SettingsFile, SshState,
    SystemState, UpdatePhaseState, UpdateState, UpdateStatus,
};
pub(crate) use types::{PoweroffRequestFile, UpdateRequestFile};
#[cfg(test)]
use update::{ReleaseAsset, interpret_curl_output, select_channels_from_assets};
use update::{
    fetch_channels_from_release, read_rollback_info, read_update_status, write_update_request,
};
pub use update::{parse_channel_asset_name, write_update_status};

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

#[cfg(test)]
mod tests;
