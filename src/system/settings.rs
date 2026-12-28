//! `settings.json` の安全な読み書き・更新パラメータ検証・現在バージョン確認。

use std::fs;
use std::path::Path;

use anyhow::Result;
use serde::Deserialize;

use crate::realtime::MAX_BUFFER_SIZE;
use crate::storage::{SETTINGS_FILE, settings_path};

use super::config::unix_now;
use super::types::SettingsFile;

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

pub(super) fn is_valid_store_name(name: &str) -> bool {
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

pub(super) fn backup_corrupt_settings(path: &Path) -> Result<String, String> {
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

pub(super) fn load_settings_from_disk(state_dir: &Path) -> (SettingsFile, Option<String>) {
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

pub(super) fn save_settings_to_disk(state_dir: &Path, settings: &SettingsFile) -> Result<()> {
    write_atomic_bytes(
        state_dir,
        &settings_path(state_dir),
        &serde_json::to_vec_pretty(settings)?,
        0o644,
    )
}

pub fn write_atomic_bytes(tmp_dir: &Path, target: &Path, body: &[u8], mode: u32) -> Result<()> {
    crate::storage::write_atomic_with(tmp_dir, target, body, mode)?;
    Ok(())
}

pub(super) fn read_current_commit(version_file: &Path) -> String {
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

pub(super) fn read_current_toplevel() -> Option<String> {
    fs::canonicalize("/run/current-system")
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}
