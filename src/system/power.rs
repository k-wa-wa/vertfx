//! 電源オフ要求と状態ファイルの読み書き。

use std::fs;

use anyhow::Result;

use super::config::{POWEROFF_REQUEST_TIMEOUT_SECS, SystemConfig, unix_now};
use super::settings::write_atomic_bytes;
use super::types::{PoweroffPhaseState, PoweroffRequestFile, PoweroffState, PoweroffStatusFile};

pub(super) fn write_poweroff_request(config: &SystemConfig) -> Result<()> {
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

pub(super) fn read_poweroff_phase(config: &SystemConfig) -> PoweroffPhaseState {
    read_poweroff_phase_at(config, unix_now())
}

pub(super) fn read_poweroff_phase_at(config: &SystemConfig, now_secs: u64) -> PoweroffPhaseState {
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

pub(super) fn read_poweroff_state(config: &SystemConfig) -> PoweroffState {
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
