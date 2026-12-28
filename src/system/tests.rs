use super::config::POWEROFF_REQUEST_TIMEOUT_SECS;
use super::*;
use crate::storage::settings_path;
use anyhow::bail;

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
        toplevel: "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-vertfx-42".to_string(),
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
        toplevel: "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nixos-system-vertfx-1".to_string(),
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
    let dir = std::env::temp_dir().join(format!("vertfx-sys-dismiss-err-{}", std::process::id()));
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
    let kernel_mismatch = read_hostname_state_with(&mgr.config, || "vertfx".to_string(), || true);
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
