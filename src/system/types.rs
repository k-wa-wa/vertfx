//! システム管理の公開状態・保存形式・特権サービス間ファイルの型定義。

use serde::{Deserialize, Serialize};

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
pub(super) struct CheckCache {
    pub(super) checking: bool,
    pub(super) last_checked_at: Option<u64>,
    pub(super) check_error: Option<String>,
    pub(super) channels: Vec<ChannelInfo>,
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
pub(super) struct PoweroffStatusFile {
    pub(super) state: PoweroffPhaseState,
    pub(super) updated_at: u64,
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
