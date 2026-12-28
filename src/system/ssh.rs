//! SSH 有効化の希望値・稼働状態確認。

use std::fs;
use std::process::Command;
use std::time::Duration;

use anyhow::{Result, bail};

use super::config::SystemConfig;
use super::settings::write_atomic_bytes;
use super::types::SshState;

pub(super) fn read_ssh_enabled(config: &SystemConfig) -> bool {
    match fs::read_to_string(config.ssh_enabled_path()) {
        Ok(raw) => raw.trim() == "1",
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => {
            tracing::warn!("ssh-state/enabled を読めない: {e}");
            false
        }
    }
}

pub(super) fn write_ssh_desired_state(config: &SystemConfig, enabled: bool) -> Result<()> {
    let val = if enabled { b"1\n" } else { b"0\n" };
    // tmp ファイルを別ディレクトリに作って rename し、path ユニットの重複発火を防ぐ
    write_atomic_bytes(&config.state_dir, &config.ssh_enabled_path(), val, 0o644)
}

pub(super) fn read_ssh_state(config: &SystemConfig) -> SshState {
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

pub(super) fn wait_for_ssh_state(want_active: bool, timeout: Duration) -> Result<()> {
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
