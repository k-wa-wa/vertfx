//! root 権限の systemd サービスから実行する特権処理（SSH 同期・OTA 更新・自動ロールバック）。

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use super::{
    DEFAULT_HOSTNAME, PendingUpdate, PoweroffPhaseState, PoweroffRequestFile, RollbackInfo,
    SystemConfig, UpdatePhaseState, UpdateRequestFile, UpdateStatus, is_sshd_active,
    is_valid_commit, is_valid_store_path, is_valid_system_store_path, read_current_commit,
    read_kernel_hostname, unix_now, validate_hostname, write_atomic_bytes, write_hostname_status,
    write_poweroff_status, write_update_status,
};

const SYSTEM_PROFILE: &str = "/nix/var/nix/profiles/system";
const POWEROFF_WAIT_DURATION: Duration = Duration::from_millis(800);
const MAX_HOSTNAME_FILE_BYTES: u64 = 256;

/// シンボリックリンクを追わず、通常ファイルかつ上限サイズ以内のときだけ設定ファイルを読む。
fn read_hostname_file_safe(path: &Path) -> Result<Option<String>> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = match opts.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("{} を開けない", path.display())),
    };
    let meta = file
        .metadata()
        .with_context(|| format!("{} の情報を取得できない", path.display()))?;
    if !meta.is_file() {
        bail!("{} は通常ファイルではない", path.display());
    }
    if meta.len() > MAX_HOSTNAME_FILE_BYTES {
        bail!(
            "{} のサイズが大きすぎる（上限 {} バイト）",
            path.display(),
            MAX_HOSTNAME_FILE_BYTES
        );
    }
    let mut buf = Vec::new();
    file.take(MAX_HOSTNAME_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .with_context(|| format!("{} を読めない", path.display()))?;
    if buf.len() as u64 > MAX_HOSTNAME_FILE_BYTES {
        bail!(
            "{} のサイズが大きすぎる（上限 {} バイト）",
            path.display(),
            MAX_HOSTNAME_FILE_BYTES
        );
    }
    let text = String::from_utf8(buf)
        .map_err(|_| anyhow::anyhow!("{} を UTF-8 として読めない", path.display()))?;
    Ok(Some(text))
}

/// `/dev/vcio` から `get_throttled` の値だけを読み、`cfg.run_dir/throttled` へ書き出す（root 用）。
pub fn run_throttled_sync(cfg: &SystemConfig) -> Result<()> {
    let target = cfg.run_dir.join("throttled");
    if super::thermal::sync_throttled_to(&target)?.is_none() {
        anyhow::bail!("温度制限の状態を /dev/vcio から読めない");
    }
    Ok(())
}

/// `/var/lib/vertfx/ssh-state/enabled` を読み、`sshd.service` を起動または停止する。
pub fn run_ssh_sync(cfg: &SystemConfig) -> Result<()> {
    let want_enabled = match fs::read_to_string(cfg.ssh_enabled_path()) {
        Ok(raw) => match raw.trim() {
            "1" => true,
            "0" | "" => false,
            other => bail!("ssh-state/enabled の値が不正である: {other:?}"),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e).context("ssh-state/enabled を読めない"),
    };

    let active = is_sshd_active();
    if want_enabled && !active {
        tracing::info!("開発者モード: sshd.service を起動する");
        run_cmd("systemctl", &["start", "sshd.service"])?;
    } else if !want_enabled && active {
        tracing::info!("開発者モード: sshd.service を停止する");
        run_cmd("systemctl", &["stop", "sshd.service"])?;
    }

    let status_body = serde_json::to_vec_pretty(&serde_json::json!({
        "enabled": want_enabled,
        "active": is_sshd_active(),
        "updated_at": unix_now(),
    }))?;
    let _ = write_atomic_bytes(
        &cfg.run_dir,
        &cfg.run_dir.join("ssh-status.json"),
        &status_body,
        0o644,
    );
    Ok(())
}

/// `/var/lib/vertfx/hostname-state/hostname` を検証してカーネルホスト名と Avahi に反映する。
///
/// 起動時（`avahi-daemon.service` の前）は `allow_restart_avahi = false` で呼び、
/// 再起動による循環依存（デッドロック）を避けつつ初回起動前から正しい名前を適用する。
pub fn run_hostname_sync(cfg: &SystemConfig, allow_restart_avahi: bool) -> Result<()> {
    run_hostname_sync_with(
        cfg,
        allow_restart_avahi,
        read_kernel_hostname,
        |name| {
            let body = format!("{name}\n");
            fs::write("/proc/sys/kernel/hostname", body)
                .with_context(|| format!("カーネルのホスト名を「{name}」へ変更できませんでした"))
        },
        |need| {
            if allow_restart_avahi {
                restart_avahi_if_active(need)
            } else {
                Ok(false)
            }
        },
    )
}

fn consume_hostname_request(cfg: &SystemConfig) -> Result<()> {
    let req_path = cfg.hostname_request_path();
    match fs::remove_file(&req_path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("{} を削除できない", req_path.display())),
    }
}

pub(crate) fn run_hostname_sync_with<G, S, R>(
    cfg: &SystemConfig,
    consume_request: bool,
    get_kernel_hostname: G,
    set_kernel_hostname: S,
    restart_avahi: R,
) -> Result<()>
where
    G: Fn() -> String,
    S: FnOnce(&str) -> Result<()>,
    R: FnOnce(bool) -> Result<bool>,
{
    // PathExists と組み合わせ、処理中に届いた次の要求を終了後に確実に再実行させる
    if consume_request && let Err(e) = consume_hostname_request(cfg) {
        let current_active = get_kernel_hostname();
        let configured = read_hostname_file_safe(&cfg.hostname_path())
            .ok()
            .flatten()
            .map(|s| s.trim().to_string())
            .filter(|s| validate_hostname(s).is_ok())
            .unwrap_or_else(|| current_active.clone());
        tracing::error!("ホスト名変更要求ファイルを削除できない: {e:#}");
        let _ = write_hostname_status(
            cfg,
            &configured,
            &current_active,
            Some(
                "ホスト名の変更要求を処理できませんでした。もう一度「変更」を押してください。直らなければ本体を再起動してください",
            ),
            false,
        );
        return Err(e);
    }

    let current_active = get_kernel_hostname();
    let raw = match read_hostname_file_safe(&cfg.hostname_path()) {
        Ok(Some(s)) => s,
        Ok(None) => DEFAULT_HOSTNAME.to_string(),
        Err(e) => {
            tracing::error!("ホスト名設定ファイルを読めない: {e:#}");
            let _ = write_hostname_status(
                cfg,
                &current_active,
                &current_active,
                Some(
                    "ホスト名設定ファイルを読めませんでした。もう一度「変更」を押してください。直らなければ本体を再起動してください",
                ),
                false,
            );
            return Err(e);
        }
    };

    let trimmed = raw.trim();
    let target = if trimmed.is_empty() {
        DEFAULT_HOSTNAME.to_string()
    } else {
        match validate_hostname(trimmed) {
            Ok(name) => name,
            Err(reason) => {
                // 不正な値（リンク先の中身を含む）は状態ファイルにもログにも出さず、理由だけを残す
                let _ = write_hostname_status(
                    cfg,
                    &current_active,
                    &current_active,
                    Some(&reason),
                    false,
                );
                bail!("hostname-state/hostname の値が不正である: {reason}");
            }
        }
    };

    let kernel_changed = current_active != target;
    let active_after_kernel = if kernel_changed {
        if let Err(e) = set_kernel_hostname(&target) {
            tracing::error!("カーネルホスト名の変更に失敗した ({target}): {e:#}");
            let _ = write_hostname_status(
                cfg,
                &target,
                &current_active,
                Some(
                    "ホスト名を変更できませんでした。もう一度「変更」を押してください。直らなければ本体を再起動してください",
                ),
                false,
            );
            return Err(e);
        }
        target.clone()
    } else {
        current_active
    };

    let prev_avahi = fs::read_to_string(cfg.avahi_hostname_path())
        .ok()
        .map(|s| s.trim().to_string());
    let need_avahi_restart = kernel_changed || prev_avahi.as_deref() != Some(target.as_str());

    match restart_avahi(need_avahi_restart) {
        Ok(restarted) => {
            if restarted || prev_avahi.is_none() || !need_avahi_restart {
                let _ = write_atomic_bytes(
                    &cfg.run_dir,
                    &cfg.avahi_hostname_path(),
                    format!("{target}\n").as_bytes(),
                    0o644,
                );
            }
        }
        Err(e) => {
            // systemd の英語の詳細出力はログへ残し、画面には短い日本語の理由と次の行動を出す
            tracing::error!("avahi-daemon へのホスト名反映に失敗した ({target}): {e:#}");
            let _ = write_hostname_status(
                cfg,
                &target,
                &active_after_kernel,
                Some(
                    "新しい名前で接続できるようにする処理に失敗しました。もう一度「変更」を押してください。直らなければ本体を再起動してください",
                ),
                true,
            );
            return Err(e).context("avahi-daemon へのホスト名反映に失敗した");
        }
    }

    write_hostname_status(cfg, &target, &target, None, false)?;
    tracing::info!("ホスト名を「{target}」に同期した（kernel_changed={kernel_changed}）");
    Ok(())
}

/// `avahi-daemon.service` が読み込まれて稼働中・失敗状態・または有効化済みのときに再起動する。
/// （`systemctl reset-failed` 直後のように一時的に `inactive` でも有効化済みなら再起動して復帰させる。）
/// 起動時に `avahi-daemon` より前に動く間は何もしない（新しいカーネルホスト名で初回起動するため）。
/// 再起動したら `Ok(true)`、無効・未導入なら `Ok(false)` を返す。
fn restart_avahi_if_active(need_restart: bool) -> Result<bool> {
    if !need_restart {
        return Ok(false);
    }
    let loaded = Command::new("systemctl")
        .args(["show", "-p", "LoadState", "--value", "avahi-daemon.service"])
        .output()
        .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "loaded")
        .unwrap_or(false);
    if !loaded {
        return Ok(false);
    }
    let active_state = Command::new("systemctl")
        .args([
            "show",
            "-p",
            "ActiveState",
            "--value",
            "avahi-daemon.service",
        ])
        .output()
        .map(|o| {
            if o.status.success() {
                String::from_utf8_lossy(&o.stdout).trim().to_string()
            } else {
                String::new()
            }
        })
        .unwrap_or_default();
    let should_restart = matches!(
        active_state.as_str(),
        "active" | "reloading" | "activating" | "failed"
    ) || Command::new("systemctl")
        .args(["is-enabled", "--quiet", "avahi-daemon.service"])
        .status()
        .is_ok_and(|s| s.success());
    if !should_restart {
        return Ok(false);
    }
    tracing::info!("ホスト名変更を反映するため avahi-daemon.service を再起動する");
    // 短時間の連続変更で start-limit-hit に当たって再起動が止まるのを防ぐ
    let _ = Command::new("systemctl")
        .args(["reset-failed", "avahi-daemon.service"])
        .status();
    run_cmd("systemctl", &["restart", "avahi-daemon.service"])?;
    Ok(true)
}

/// 電源オフ要求を受け取り、状態書き出し・`sync`・短時間待機の後に `systemctl poweroff` を実行する。
pub fn run_poweroff(cfg: &SystemConfig) -> Result<()> {
    run_poweroff_with(
        cfg,
        || {
            run_sync();
            std::thread::sleep(POWEROFF_WAIT_DURATION);
        },
        || run_cmd("systemctl", &["poweroff"]),
    )
}

pub(crate) fn run_poweroff_with<W, P>(
    cfg: &SystemConfig,
    before_poweroff: W,
    exec_poweroff: P,
) -> Result<()>
where
    W: FnOnce(),
    P: FnOnce() -> Result<()>,
{
    let req_path = cfg.poweroff_request_path();
    if !req_path.exists() {
        return Ok(());
    }

    let raw = match fs::read(&req_path) {
        Ok(b) => b,
        Err(e) => {
            tracing::error!("電源オフ要求を読めない ({}): {e:#}", req_path.display());
            let _ = fs::remove_file(&req_path);
            let _ = write_poweroff_status(cfg, PoweroffPhaseState::Idle);
            return Err(e).with_context(|| format!("{} を読めない", req_path.display()));
        }
    };

    let req: PoweroffRequestFile = match serde_json::from_slice(&raw) {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("電源オフ要求 JSON の解析に失敗した: {e:#}");
            let _ = fs::remove_file(&req_path);
            let _ = write_poweroff_status(cfg, PoweroffPhaseState::Idle);
            return Err(e).context("電源オフ要求 JSON の解析に失敗した");
        }
    };

    if req.requested_at == 0 {
        tracing::error!("電源オフ要求の requested_at が不正である");
        let _ = fs::remove_file(&req_path);
        let _ = write_poweroff_status(cfg, PoweroffPhaseState::Idle);
        bail!("電源オフ要求の requested_at が不正である");
    }

    if let Err(e) = write_poweroff_status(cfg, PoweroffPhaseState::ShuttingDown) {
        tracing::error!("終了状態の書き出しに失敗した: {e:#}");
        let _ = fs::remove_file(&req_path);
        let _ = write_poweroff_status(cfg, PoweroffPhaseState::Idle);
        return Err(e).context("終了状態の書き出しに失敗した");
    }

    // 再起動後の再実行を防ぐため、状態書き出し直後に要求ファイルを削除する
    if let Err(e) = fs::remove_file(&req_path) {
        tracing::error!(
            "電源オフ要求ファイルの削除に失敗した ({}): {e:#}",
            req_path.display()
        );
        let _ = write_poweroff_status(cfg, PoweroffPhaseState::Idle);
        return Err(e).with_context(|| format!("{} の削除に失敗した", req_path.display()));
    }

    before_poweroff();

    if let Err(e) = exec_poweroff() {
        tracing::error!("電源オフの実行に失敗した: {e:#}");
        if let Err(reset_err) = write_poweroff_status(cfg, PoweroffPhaseState::Idle) {
            tracing::warn!("終了状態の復帰に失敗した: {reset_err:#}");
        }
        return Err(e);
    }

    Ok(())
}

/// 更新要求ファイルを読み取り、検証・`checking_boot` 状態の書き出しを済ませてから要求ファイルを削除する。
pub(crate) fn consume_ota_request(cfg: &SystemConfig) -> Result<Option<UpdateRequestFile>> {
    let req_path = cfg.update_request_path();
    if !req_path.exists() {
        return Ok(None);
    }

    let raw = match fs::read(&req_path) {
        Ok(b) => b,
        Err(e) => {
            let _ = fs::remove_file(&req_path);
            return Err(e).with_context(|| format!("{} を読めない", req_path.display()));
        }
    };

    let req: UpdateRequestFile = match serde_json::from_slice(&raw) {
        Ok(r) => r,
        Err(e) => {
            let _ = write_update_status(
                cfg,
                &UpdateStatus {
                    state: UpdatePhaseState::Failed,
                    stage: Some("validate".to_string()),
                    message: None,
                    error: Some("更新データの読み込みに失敗しました".to_string()),
                    target_commit: None,
                    target_channel: None,
                },
            );
            let _ = fs::remove_file(&req_path);
            return Err(e).context("更新要求 JSON の解析に失敗した");
        }
    };

    if !is_valid_commit(&req.commit) || !is_valid_system_store_path(&req.toplevel) {
        let _ = write_update_status(
            cfg,
            &UpdateStatus {
                state: UpdatePhaseState::Failed,
                stage: Some("validate".to_string()),
                message: None,
                error: Some("更新データの形式が正しくありません".to_string()),
                target_commit: Some(req.commit.clone()),
                target_channel: Some(req.channel.clone()),
            },
        );
        let _ = fs::remove_file(&req_path);
        bail!(
            "更新要求の commit ({}) または toplevel ({}) の形式が不正である",
            req.commit,
            req.toplevel
        );
    }

    // 状態ファイルを先に書き出してから要求ファイルを消すことで、監視側の状態が一瞬でも idle に戻らないようにする
    if let Err(e) = write_update_status(
        cfg,
        &UpdateStatus {
            state: UpdatePhaseState::Running,
            stage: Some("checking_boot".to_string()),
            message: Some("更新前の確認をしています…".to_string()),
            error: None,
            target_commit: Some(req.commit.clone()),
            target_channel: Some(req.channel.clone()),
        },
    ) {
        tracing::warn!("更新状態の書き出しに失敗: {e:#}");
    }
    let _ = fs::remove_file(&req_path);
    Ok(Some(req))
}

/// 更新要求を受け取り、`/boot/firmware` の確認・ダウンロード・世代切り替え・再起動を行う。
pub fn run_ota_apply(cfg: &SystemConfig) -> Result<()> {
    let Some(req) = consume_ota_request(cfg)? else {
        return Ok(());
    };

    let set_status =
        |state: UpdatePhaseState, stage: &str, message: Option<&str>, error: Option<&str>| {
            let st = UpdateStatus {
                state,
                stage: Some(stage.to_string()),
                message: message.map(str::to_string),
                error: error.map(str::to_string),
                target_commit: Some(req.commit.clone()),
                target_channel: Some(req.channel.clone()),
            };
            if let Err(e) = write_update_status(cfg, &st) {
                tracing::warn!("更新状態の書き出しに失敗: {e:#}");
            }
        };

    if let Err(e) = verify_firmware_mount(&cfg.firmware_path) {
        let msg = format!("{e:#}");
        tracing::error!("起動区画の確認に失敗: {msg}");
        set_status(UpdatePhaseState::Failed, "checking_boot", None, Some(&msg));
        return Err(e);
    }

    let previous_system = fs::canonicalize("/run/current-system")
        .context("/run/current-system を解決できない")?
        .to_string_lossy()
        .into_owned();
    let previous_gen = read_current_system_gen();
    let previous_commit = read_current_commit(&cfg.version_file);

    set_status(
        UpdatePhaseState::Running,
        "downloading",
        Some("新しいバージョンをダウンロードしています…"),
        None,
    );
    if let Err(e) = fetch_and_verify_toplevel(cfg, &req.toplevel) {
        tracing::error!("OS の取得に失敗した: {e:#}");
        let msg = format!("新しいバージョンを取得できませんでした: {e:#}");
        set_status(UpdatePhaseState::Failed, "downloading", None, Some(&msg));
        return Err(e);
    }

    set_status(
        UpdatePhaseState::Running,
        "switching",
        Some("新しいバージョンを適用しています…"),
        None,
    );
    if let Err(e) = activate_boot_generation(&req.toplevel, &previous_system, previous_gen) {
        tracing::error!("起動世代の切り替えに失敗した: {e:#}");
        let msg = format!("新しいバージョンの適用に失敗しました: {e:#}");
        set_status(UpdatePhaseState::Failed, "switching", None, Some(&msg));
        return Err(e);
    }

    let pending = PendingUpdate {
        target_system: req.toplevel.clone(),
        target_commit: req.commit.clone(),
        target_channel: req.channel.clone(),
        previous_system,
        previous_gen,
        previous_commit,
        started_at: unix_now(),
    };
    if let Err(e) = write_atomic_bytes(
        &cfg.ota_priv_dir,
        &cfg.pending_path(),
        &serde_json::to_vec_pretty(&pending)?,
        0o600,
    ) {
        tracing::error!("ロールバック情報の保存に失敗した: {e:#}");
        let msg = format!("更新の記録を保存できませんでした: {e:#}");
        set_status(UpdatePhaseState::Failed, "switching", None, Some(&msg));
        return Err(e);
    }

    // 新しい更新を始めるので古いロールバック通知は消す
    let _ = fs::remove_file(cfg.rollback_path());

    set_status(
        UpdatePhaseState::Rebooting,
        "rebooting",
        Some("更新を反映するため再起動しています…"),
        None,
    );
    run_sync();
    // UI が最終状態をポーリングで拾えるよう少し待ってから再起動する
    std::thread::sleep(Duration::from_millis(800));
    // Plymouth が再起動時の画面を「更新中…」へ切り替えられるよう印を残す（/run 上なので再起動後は自動で消える）
    if let Err(e) = write_updating_marker(&cfg.run_dir) {
        tracing::warn!("更新中マーカーの書き込みに失敗した: {e:#}");
    }
    run_cmd("systemctl", &["reboot"])?;
    Ok(())
}

fn write_updating_marker(run_dir: &Path) -> Result<()> {
    fs::create_dir_all(run_dir)?;
    fs::write(run_dir.join("updating"), b"1\n")?;
    Ok(())
}

/// 更新後の初回起動で HTTP 応答を待ち、時間内に応答しなければ前の世代へ戻して再起動する。
pub fn run_ota_boot_guard(cfg: &SystemConfig) -> Result<()> {
    let pending_path = cfg.pending_path();
    if !pending_path.exists() {
        return Ok(());
    }

    let raw = fs::read(&pending_path)
        .with_context(|| format!("{} を読めない", pending_path.display()))?;
    let pending: PendingUpdate = match serde_json::from_slice(&raw) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("pending.json が壊れているため破棄する: {e}");
            let _ = fs::remove_file(&pending_path);
            return Ok(());
        }
    };

    let current_system = fs::canonicalize("/run/current-system")
        .context("/run/current-system を解決できない")?
        .to_string_lossy()
        .into_owned();

    if current_system != pending.target_system {
        tracing::warn!(
            "起動中システム ({current_system}) が更新先 ({}) と異なるため確認を終了する",
            pending.target_system
        );
        let _ = fs::remove_file(&pending_path);
        return Ok(());
    }

    let timeout = Duration::from_secs(cfg.boot_timeout_secs);
    tracing::info!(
        "更新後の確認を開始する（commit={}, 猶予={}秒）",
        pending.target_commit,
        timeout.as_secs()
    );

    let deadline = Instant::now() + timeout;
    loop {
        if check_health_http(&cfg.health_url) {
            tracing::info!(
                "vertfx の HTTP 応答を確認したため新しい世代（{}）を確定する",
                pending.target_commit
            );
            let _ = fs::remove_file(&pending_path);
            return Ok(());
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_secs(2));
    }

    tracing::error!(
        "{} 秒以内に {} が応答しないため、前の世代（{}）へ戻して再起動する",
        timeout.as_secs(),
        cfg.health_url,
        pending.previous_system
    );

    if !is_valid_store_path(&pending.previous_system)
        || !Path::new(&pending.previous_system)
            .join("bin/switch-to-configuration")
            .exists()
    {
        bail!(
            "戻り先のシステム（{}）が見つからないためロールバックできない",
            pending.previous_system
        );
    }

    // automount を起こしてから boot 切り替えを実行する（上限 5 秒）
    trigger_automount(&cfg.firmware_path);

    if let Some(gen_num) = pending.previous_gen
        && generation_matches(gen_num, &pending.previous_system)
    {
        run_cmd(
            "nix-env",
            &[
                "-p",
                SYSTEM_PROFILE,
                "--switch-generation",
                &gen_num.to_string(),
            ],
        )?;
    } else {
        run_cmd(
            "nix-env",
            &["-p", SYSTEM_PROFILE, "--set", &pending.previous_system],
        )?;
    }

    let switch_bin = Path::new(&pending.previous_system).join("bin/switch-to-configuration");
    run_cmd_path(&switch_bin, &["boot"])?;

    let rollback = RollbackInfo {
        from_commit: pending.target_commit,
        from_channel: pending.target_channel,
        to_commit: pending.previous_commit,
        reason: format!(
            "更新後の起動で {} 秒以内に本体が応答しませんでした。",
            timeout.as_secs()
        ),
        at: unix_now(),
    };
    write_atomic_bytes(
        &cfg.state_dir.join("ota"),
        &cfg.rollback_path(),
        &serde_json::to_vec_pretty(&rollback)?,
        0o644,
    )?;

    let _ = fs::remove_file(&pending_path);
    run_sync();
    run_cmd("systemctl", &["reboot"])?;
    Ok(())
}

fn trigger_automount(path: &Path) {
    let _ = Command::new("timeout")
        .args(["5", "ls", "-A"])
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

fn resolve_fstab_device(src: &str) -> Option<PathBuf> {
    if src.starts_with('/') {
        return Some(PathBuf::from(src));
    }
    if let Some(label) = src.strip_prefix("LABEL=") {
        return Some(PathBuf::from(format!("/dev/disk/by-label/{label}")));
    }
    if let Some(uuid) = src.strip_prefix("UUID=") {
        return Some(PathBuf::from(format!("/dev/disk/by-uuid/{uuid}")));
    }
    if let Some(partlabel) = src.strip_prefix("PARTLABEL=") {
        return Some(PathBuf::from(format!("/dev/disk/by-partlabel/{partlabel}")));
    }
    if let Some(partuuid) = src.strip_prefix("PARTUUID=") {
        return Some(PathBuf::from(format!("/dev/disk/by-partuuid/{partuuid}")));
    }
    None
}

fn proc_mounts_has_vfat(target: &str) -> bool {
    let Ok(raw) = fs::read_to_string("/proc/mounts") else {
        return false;
    };
    raw.lines().any(|line| {
        let mut cols = line.split_whitespace();
        let _dev = cols.next();
        let mnt = cols.next();
        let fstype = cols.next();
        mnt == Some(target) && fstype == Some("vfat")
    })
}

fn fstab_source_for(target: &str) -> Option<String> {
    let raw = fs::read_to_string("/etc/fstab").ok()?;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut cols = trimmed.split_whitespace();
        let src = cols.next()?;
        let mnt = cols.next()?;
        if mnt == target {
            return Some(src.to_string());
        }
    }
    None
}

/// `/boot/firmware`（または設定した起動区画）が FAT（vfat）としてマウント済みかつ書き込み可能か確かめる。
pub fn verify_firmware_mount(firmware_path: &Path) -> Result<()> {
    let target = firmware_path.to_string_lossy();

    // direct autofs マウントは stat / lstat だけで 90 秒のデバイス待ちが走るため、
    // まず /proc/mounts と /etc/fstab（平文）だけで実体デバイスの有無を確かめる
    if !proc_mounts_has_vfat(&target) {
        let Some(src) = fstab_source_for(&target) else {
            bail!(
                "更新に必要な領域を準備できないため更新できません（{target} がマウントされていません）"
            );
        };
        if let Some(dev_path) = resolve_fstab_device(&src)
            && !dev_path.exists()
        {
            bail!("更新に必要な領域が見つからないため更新できません（{target}: {src}）");
        }
    }

    // systemd.automount の環境では一度触ってマウントを発動させる
    trigger_automount(firmware_path);

    let out = Command::new("findmnt")
        .args(["-n", "-M"])
        .arg(firmware_path)
        .args(["-o", "FSTYPE"])
        .output()
        .context("更新に必要な領域を確認できませんでした（findmnt の実行に失敗しました）")?;
    if !out.status.success() {
        bail!(
            "更新に必要な領域を準備できないため更新できません（{} がマウントされていません）",
            firmware_path.display()
        );
    }
    let fstypes = String::from_utf8_lossy(&out.stdout);
    let has_vfat = fstypes.lines().any(|line| line.trim() == "vfat");
    if !has_vfat {
        bail!(
            "更新に必要な領域の形式が対応していないため更新できません（{}: {}）",
            firmware_path.display(),
            fstypes.trim()
        );
    }

    let probe = firmware_path.join(format!(".vertfx-ota-probe-{}", std::process::id()));
    fs::write(&probe, b"ok").with_context(|| {
        format!(
            "更新に必要な領域に書き込めないため更新できません（{} が読み取り専用または権限不足です）",
            firmware_path.display()
        )
    })?;
    let _ = fs::remove_file(&probe);
    Ok(())
}

fn fetch_and_verify_toplevel(cfg: &SystemConfig, toplevel: &str) -> Result<()> {
    let mut cmd = Command::new("nix-store");
    cmd.args(["--realise", toplevel, "--option", "require-sigs", "true"]);
    if let Some(sub) = &cfg.substituter {
        cmd.args(["--option", "extra-substituters", sub]);
    }
    if let Some(pubkey) = &cfg.ota_public_key {
        cmd.args(["--option", "extra-trusted-public-keys", pubkey]);
    }
    let out = cmd
        .output()
        .context("nix-store --realise を起動できませんでした")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("{}", stderr.trim());
    }

    if let Some(pubkey) = &cfg.ota_public_key {
        let verify_out = Command::new("nix")
            .args([
                "store",
                "verify",
                "--no-contents",
                "--sigs-needed",
                "1",
                "--trusted-public-keys",
                pubkey,
                toplevel,
            ])
            .output()
            .context("nix store verify を起動できませんでした")?;
        if !verify_out.status.success() {
            let stderr = String::from_utf8_lossy(&verify_out.stderr);
            bail!("署名の検証に失敗しました: {}", stderr.trim());
        }
    }

    let switch_bin = Path::new(toplevel).join("bin/switch-to-configuration");
    if !switch_bin.exists() {
        bail!("{toplevel} に switch-to-configuration がありません");
    }
    Ok(())
}

fn activate_boot_generation(
    toplevel: &str,
    previous_system: &str,
    previous_gen: Option<u64>,
) -> Result<()> {
    run_cmd("nix-env", &["-p", SYSTEM_PROFILE, "--set", toplevel])?;

    let switch_bin = Path::new(toplevel).join("bin/switch-to-configuration");
    if let Err(e) = run_cmd_path(&switch_bin, &["boot"]) {
        tracing::warn!("switch-to-configuration boot が失敗したため元の世代へ戻す: {e:#}");
        if let Some(gen_num) = previous_gen
            && generation_matches(gen_num, previous_system)
        {
            let _ = run_cmd(
                "nix-env",
                &[
                    "-p",
                    SYSTEM_PROFILE,
                    "--switch-generation",
                    &gen_num.to_string(),
                ],
            );
        } else {
            let _ = run_cmd("nix-env", &["-p", SYSTEM_PROFILE, "--set", previous_system]);
        }
        let prev_switch = Path::new(previous_system).join("bin/switch-to-configuration");
        if prev_switch.exists() {
            let _ = run_cmd_path(&prev_switch, &["boot"]);
        }
        return Err(e);
    }
    Ok(())
}

fn read_current_system_gen() -> Option<u64> {
    let target = fs::read_link(SYSTEM_PROFILE).ok()?;
    let name = target.file_name()?.to_str()?;
    let num = name.strip_prefix("system-")?.strip_suffix("-link")?;
    num.parse().ok()
}

fn generation_matches(gen_num: u64, expected_system: &str) -> bool {
    let link = format!("/nix/var/nix/profiles/system-{gen_num}-link");
    fs::canonicalize(link)
        .ok()
        .is_some_and(|p| p.to_string_lossy() == expected_system)
}

fn check_health_http(url: &str) -> bool {
    Command::new("curl")
        .args(["-sf", "--max-time", "2", url])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn run_sync() {
    let _ = Command::new("sync").status();
}

fn run_cmd(bin: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(bin)
        .args(args)
        .output()
        .with_context(|| format!("{bin} を起動できませんでした"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("{bin} {} が失敗しました: {}", args.join(" "), stderr.trim());
    }
    Ok(())
}

fn run_cmd_path(bin: &Path, args: &[&str]) -> Result<()> {
    let out = Command::new(bin)
        .args(args)
        .output()
        .with_context(|| format!("{} を起動できませんでした", bin.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!(
            "{} {} が失敗しました: {}",
            bin.display(),
            args.join(" "),
            stderr.trim()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        consume_ota_request, run_hostname_sync_with, run_poweroff_with, write_updating_marker,
    };
    use crate::system::{
        PoweroffPhaseState, SystemConfig, UpdatePhaseState, UpdateStatus, write_atomic_bytes,
    };
    use anyhow::bail;
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn test_cfg(base: &Path) -> SystemConfig {
        let mut cfg = SystemConfig::from_env();
        cfg.state_dir = base.join("state");
        cfg.run_dir = base.join("run");
        cfg.poweroff_enabled = true;
        cfg
    }

    #[test]
    fn updating_marker_creates_parent_and_file() {
        let base = std::env::temp_dir().join(format!("vertfx-ops-test-{}", std::process::id()));
        let run_dir = base.join("nested-run");
        let _ = fs::remove_dir_all(&base);

        write_updating_marker(&run_dir).unwrap();
        let marker = run_dir.join("updating");
        assert!(marker.is_file());
        assert_eq!(fs::read_to_string(&marker).unwrap(), "1\n");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn poweroff_noop_when_request_missing() {
        let base = std::env::temp_dir().join(format!("vertfx-ops-pwr-noop-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let cfg = test_cfg(&base);

        let called = AtomicBool::new(false);
        run_poweroff_with(
            &cfg,
            || {},
            || {
                called.store(true, Ordering::SeqCst);
                Ok(())
            },
        )
        .unwrap();
        assert!(!called.load(Ordering::SeqCst));
        assert!(!cfg.poweroff_status_path().exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn poweroff_rejects_invalid_request_deletes_file_and_resets_status() {
        let base = std::env::temp_dir().join(format!("vertfx-ops-pwr-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let cfg = test_cfg(&base);

        write_atomic_bytes(
            &cfg.state_dir,
            &cfg.poweroff_request_path(),
            b"{invalid",
            0o644,
        )
        .unwrap();
        let called = AtomicBool::new(false);
        let err = run_poweroff_with(
            &cfg,
            || {},
            || {
                called.store(true, Ordering::SeqCst);
                Ok(())
            },
        )
        .unwrap_err();
        assert!(!called.load(Ordering::SeqCst));
        assert!(!cfg.poweroff_request_path().exists());
        let status = fs::read_to_string(cfg.poweroff_status_path()).unwrap();
        assert!(status.contains("\"idle\""), "{err:#}: {status}");

        // requested_at == 0 も拒否して削除する
        write_atomic_bytes(
            &cfg.state_dir,
            &cfg.poweroff_request_path(),
            br#"{"requested_at":0}"#,
            0o644,
        )
        .unwrap();
        assert!(run_poweroff_with(&cfg, || {}, || Ok(())).is_err());
        assert!(!cfg.poweroff_request_path().exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn poweroff_writes_shutting_down_removes_request_and_reverts_on_failure() {
        let base = std::env::temp_dir().join(format!("vertfx-ops-pwr-run-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let cfg = test_cfg(&base);

        write_atomic_bytes(
            &cfg.state_dir,
            &cfg.poweroff_request_path(),
            br#"{"requested_at":12345}"#,
            0o644,
        )
        .unwrap();

        let waited = AtomicBool::new(false);
        run_poweroff_with(
            &cfg,
            || {
                // 待機時点で要求ファイルは消えており、shutting_down が書かれていること
                assert!(!cfg.poweroff_request_path().exists());
                let st = fs::read_to_string(cfg.poweroff_status_path()).unwrap();
                assert!(st.contains("\"shutting_down\""), "{st}");
                waited.store(true, Ordering::SeqCst);
            },
            || Ok(()),
        )
        .unwrap();
        assert!(waited.load(Ordering::SeqCst));
        let st = fs::read_to_string(cfg.poweroff_status_path()).unwrap();
        assert!(st.contains("\"shutting_down\""), "{st}");

        // 実行失敗時は idle に戻す
        write_atomic_bytes(
            &cfg.state_dir,
            &cfg.poweroff_request_path(),
            br#"{"requested_at":12346}"#,
            0o644,
        )
        .unwrap();
        let err = run_poweroff_with(&cfg, || {}, || bail!("systemctl failed")).unwrap_err();
        assert!(format!("{err:#}").contains("systemctl failed"));
        assert!(!cfg.poweroff_request_path().exists());
        let reverted: serde_json::Value =
            serde_json::from_slice(&fs::read(cfg.poweroff_status_path()).unwrap()).unwrap();
        assert_eq!(
            reverted["state"],
            serde_json::to_value(PoweroffPhaseState::Idle).unwrap()
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn consume_ota_request_writes_running_status_before_removing_request() {
        let base = std::env::temp_dir().join(format!("vertfx-ops-ota-req-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let cfg = test_cfg(&base);

        write_atomic_bytes(
            &cfg.state_dir,
            &cfg.update_request_path(),
            serde_json::json!({
                "channel": "master",
                "commit": "0123456789abcdef",
                "toplevel": "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-vertfx-1",
                "requested_at": 12345
            })
            .to_string()
            .as_bytes(),
            0o644,
        )
        .unwrap();

        let req = consume_ota_request(&cfg).unwrap().unwrap();
        assert_eq!(req.channel, "master");
        assert!(!cfg.update_request_path().exists());

        let status: UpdateStatus =
            serde_json::from_slice(&fs::read(cfg.update_status_path()).unwrap()).unwrap();
        assert_eq!(status.state, UpdatePhaseState::Running);
        assert_eq!(status.stage.as_deref(), Some("checking_boot"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn hostname_sync_defaults_validates_and_reports_errors() {
        let base = std::env::temp_dir().join(format!("vertfx-ops-host-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let cfg = test_cfg(&base);

        // 1. 設定ファイル無し → 既定値 vertfx を適用
        let set_called = std::cell::RefCell::new(None::<String>);
        run_hostname_sync_with(
            &cfg,
            false,
            || "pi".to_string(),
            |name| {
                *set_called.borrow_mut() = Some(name.to_string());
                Ok(())
            },
            |need| {
                assert!(need);
                Ok(false)
            },
        )
        .unwrap();
        assert_eq!(set_called.borrow().as_deref(), Some("vertfx"));
        let st: serde_json::Value =
            serde_json::from_slice(&fs::read(cfg.hostname_status_path()).unwrap()).unwrap();
        assert_eq!(st["configured"], "vertfx");
        assert_eq!(st["active"], "vertfx");
        assert!(st["error"].is_null());
        assert_eq!(st["avahi_failed"], false);

        // 2. 不正な設定ファイル → 既定値へ戻さずエラーを記録して失敗し、生の値は状態ファイルにもログにも出さない
        write_atomic_bytes(&cfg.state_dir, &cfg.hostname_path(), b"Bad.Host\n", 0o644).unwrap();
        write_atomic_bytes(&cfg.state_dir, &cfg.hostname_request_path(), b"1\n", 0o644).unwrap();
        let err = run_hostname_sync_with(
            &cfg,
            true,
            || "vertfx".to_string(),
            |_| panic!("不正なホスト名で sethostname してはならない"),
            |_| panic!("不正なホスト名で avahi を再起動してはならない"),
        )
        .unwrap_err();
        let err_msg = format!("{err:#}");
        assert!(err_msg.contains("不正"), "{err_msg}");
        assert!(!err_msg.contains("Bad.Host"), "{err_msg}");
        assert!(!cfg.hostname_request_path().exists());
        let st_raw = fs::read_to_string(cfg.hostname_status_path()).unwrap();
        assert!(!st_raw.contains("Bad.Host"), "{st_raw}");
        let st_err: serde_json::Value = serde_json::from_str(&st_raw).unwrap();
        assert_eq!(st_err["configured"], "vertfx");
        assert_eq!(st_err["active"], "vertfx");
        assert!(st_err["error"].as_str().is_some());
        assert_eq!(st_err["avahi_failed"], false);

        // 3. 正常な値 → 処理開始時に要求ファイルを消し、avahi 再起動失敗時は avahi_failed と行動案内を記録して失敗
        write_atomic_bytes(&cfg.state_dir, &cfg.hostname_path(), b"vertfx-1\n", 0o644).unwrap();
        write_atomic_bytes(&cfg.state_dir, &cfg.hostname_request_path(), b"2\n", 0o644).unwrap();
        let err = run_hostname_sync_with(
            &cfg,
            true,
            || "vertfx".to_string(),
            |name| {
                assert!(!cfg.hostname_request_path().exists());
                assert_eq!(name, "vertfx-1");
                Ok(())
            },
            |need| {
                assert!(need);
                bail!(
                    "Job for avahi-daemon.service failed.\nSee \"journalctl -xeu avahi-daemon.service\" for details."
                )
            },
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("avahi-daemon"));
        let st_avahi_err: serde_json::Value =
            serde_json::from_slice(&fs::read(cfg.hostname_status_path()).unwrap()).unwrap();
        assert_eq!(st_avahi_err["configured"], "vertfx-1");
        assert_eq!(st_avahi_err["active"], "vertfx-1");
        assert_eq!(st_avahi_err["avahi_failed"], true);
        let ui_err = st_avahi_err["error"].as_str().unwrap();
        assert!(
            ui_err.contains("新しい名前で接続できるようにする処理"),
            "{ui_err}"
        );
        assert!(ui_err.contains("変更"), "{ui_err}");
        assert!(ui_err.contains("再起動"), "{ui_err}");
        assert!(!ui_err.contains("avahi-daemon"), "{ui_err}");
        assert!(!ui_err.contains("mDNS"), "{ui_err}");
        assert!(!ui_err.contains("カーネル"), "{ui_err}");
        assert!(!ui_err.contains("SSH"), "{ui_err}");
        assert!(!ui_err.contains("Job for"), "{ui_err}");
        assert!(!ui_err.contains("journalctl"), "{ui_err}");

        // 4. 正常な値で成功
        write_atomic_bytes(&cfg.state_dir, &cfg.hostname_request_path(), b"3\n", 0o644).unwrap();
        run_hostname_sync_with(
            &cfg,
            true,
            || "vertfx-1".to_string(),
            |_| panic!("同じ名前なので再設定不要"),
            |need| {
                assert!(need); // 前回 avahi 再起動が失敗しているので再試行する
                Ok(true)
            },
        )
        .unwrap();
        assert!(!cfg.hostname_request_path().exists());
        let st_ok: serde_json::Value =
            serde_json::from_slice(&fs::read(cfg.hostname_status_path()).unwrap()).unwrap();
        assert_eq!(st_ok["configured"], "vertfx-1");
        assert_eq!(st_ok["active"], "vertfx-1");
        assert!(st_ok["error"].is_null());
        assert_eq!(st_ok["avahi_failed"], false);

        // 5. 要求ファイルを削除できない場合は状態ファイルに理由を記録して失敗する
        let req_dir = cfg.hostname_request_path();
        fs::create_dir_all(req_dir.join("nested")).unwrap();
        let err_consume = run_hostname_sync_with(
            &cfg,
            true,
            || "vertfx-1".to_string(),
            |_| panic!("要求削除失敗時はカーネル名を変更しない"),
            |_| panic!("要求削除失敗時は avahi を再起動しない"),
        )
        .unwrap_err();
        assert!(format!("{err_consume:#}").contains("削除できない"));
        let st_consume_err: serde_json::Value =
            serde_json::from_slice(&fs::read(cfg.hostname_status_path()).unwrap()).unwrap();
        assert_eq!(st_consume_err["configured"], "vertfx-1");
        assert_eq!(st_consume_err["active"], "vertfx-1");
        let consume_ui_err = st_consume_err["error"].as_str().unwrap();
        assert!(consume_ui_err.contains("変更要求"), "{consume_ui_err}");
        assert_eq!(st_consume_err["avahi_failed"], false);

        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn hostname_sync_rejects_symlink_without_leaking_contents() {
        let base = std::env::temp_dir().join(format!("vertfx-ops-symlink-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let cfg = test_cfg(&base);

        let secret_path = base.join("secret.key");
        let secret_content = "SECRET-HOST-KEY-CONTENT-DO-NOT-LEAK";
        fs::create_dir_all(&base).unwrap();
        fs::write(&secret_path, secret_content).unwrap();

        let hostname_path = cfg.hostname_path();
        fs::create_dir_all(hostname_path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&secret_path, &hostname_path).unwrap();
        write_atomic_bytes(&cfg.state_dir, &cfg.hostname_request_path(), b"1\n", 0o644).unwrap();

        let err = run_hostname_sync_with(
            &cfg,
            true,
            || "vertfx".to_string(),
            |_| panic!("シンボリックリンク時に sethostname してはならない"),
            |_| panic!("シンボリックリンク時に avahi を再起動してはならない"),
        )
        .unwrap_err();
        let err_msg = format!("{err:#}");
        assert!(!err_msg.contains(secret_content), "{err_msg}");
        let status_raw = fs::read_to_string(cfg.hostname_status_path()).unwrap();
        assert!(!status_raw.contains(secret_content), "{status_raw}");
        let st: serde_json::Value = serde_json::from_str(&status_raw).unwrap();
        assert_eq!(st["configured"], "vertfx");
        assert_eq!(st["active"], "vertfx");
        assert!(st["error"].as_str().is_some());

        let _ = fs::remove_dir_all(&base);
    }
}
