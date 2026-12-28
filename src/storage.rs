//! 永続データの安全な書き込みと保存先パスの共通定義。
//!
//! `control`・`system`・`wifi`・`assets` の各層から参照する下回りモジュールである。
//! すべてのファイル更新は「一時ファイル → fsync → rename → 親ディレクトリ fsync」で
//! 電源断時の途中書き込みを防ぐ。

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// 配線・パッチ・シーン・セットリスト・スイッチ・位置・下書きの保存ファイル名
pub const LIBRARY_FILE: &str = "library.json";
/// バッファサイズ・計測表示・更新チャンネル・足元スイッチ（試用）の保存ファイル名
pub const SETTINGS_FILE: &str = "settings.json";
/// 追加用 NAM（`packs/` を含む）の保存ディレクトリ名
pub const NAMS_DIR: &str = "nams";
/// 開発時の既定の状態保存ディレクトリ（`.gitignore` 対象）
pub const DEFAULT_DEV_STATE_DIR: &str = ".vertfx-state";

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 状態保存ディレクトリ（`VERTFX_STATE_DIR`）配下のパスをまとめて解決する。
pub fn library_path(state_dir: &Path) -> PathBuf {
    state_dir.join(LIBRARY_FILE)
}

pub fn settings_path(state_dir: &Path) -> PathBuf {
    state_dir.join(SETTINGS_FILE)
}

pub fn nams_dir(state_dir: &Path) -> PathBuf {
    state_dir.join(NAMS_DIR)
}

/// 親ディレクトリを fsync する（Unix 以外は何もしない）。
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let target = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        File::open(target)?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

/// 新規ファイルを作って書き込み、fsync する（staging ディレクトリ内の展開などに使う）。
pub fn write_synced(path: &Path, body: &[u8]) -> io::Result<()> {
    let mut f = File::create(path)?;
    f.write_all(body)?;
    f.sync_all()?;
    Ok(())
}

/// `target` と同じディレクトリに一時ファイルを作って安全に置き換える。
pub fn write_atomic(target: &Path, body: &[u8]) -> io::Result<()> {
    let dir = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    write_atomic_with(dir, target, body, 0o644)
}

/// `tmp_dir` に一時ファイルを作って fsync し、`target` へ rename してから親ディレクトリを fsync する。
///
/// `tmp_dir` に `target` の親と別のディレクトリを指定すると、systemd の path ユニットで
/// 一時ファイル作成による重複発火を防げる。Unix では作成時の権限を `mode` に揃える。
pub fn write_atomic_with(tmp_dir: &Path, target: &Path, body: &[u8], mode: u32) -> io::Result<()> {
    fs::create_dir_all(tmp_dir)?;
    let parent = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    fs::create_dir_all(parent)?;

    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let pid = std::process::id();
    let (tmp_path, mut file) = loop {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = tmp_dir.join(format!(".{file_name}.{pid}.{seq}.tmp"));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(mode);
        }
        match opts.open(&candidate) {
            Ok(f) => break (candidate, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };

    let write_res = (|| -> io::Result<()> {
        file.write_all(body)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // umask の影響を除き、指定の mode に厳密に揃える
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
        file.sync_all()?;
        Ok(())
    })();

    drop(file);
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    if let Err(e) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    sync_dir(parent)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "vertfx-storage-{name}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn write_atomic_with_uses_separate_tmp_dir_and_sets_mode() {
        let dir = temp_dir("separate");
        let tmp_dir = dir.join("tmp");
        let target = dir.join("sub").join("data.txt");

        write_atomic_with(&tmp_dir, &target, b"hello", 0o600).unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"hello");
        assert!(fs::read_dir(&tmp_dir).unwrap().next().is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_atomic_cleans_up_tmp_file_on_rename_failure() {
        let dir = temp_dir("cleanup");
        let tmp_dir = dir.join("tmp");
        let target = dir.join("existing-dir");
        fs::create_dir_all(&target).unwrap();

        let err = write_atomic_with(&tmp_dir, &target, b"data", 0o644);
        assert!(err.is_err());
        assert!(fs::read_dir(&tmp_dir).unwrap().next().is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
