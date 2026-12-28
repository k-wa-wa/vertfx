use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, RwLock};

use tokio::sync::broadcast;

use super::App;
use super::devices::{
    DevicePollState, needs_device_poll, poll_devices_with, reconcile_devices_with,
};
use super::static_files::is_captive_redirect;
use crate::assets::wav::Sample;
use crate::audio_io::{AudioManager, DeviceInfo};
use crate::control::{GraphStore, Shared};
use crate::nodes::Resources;
use crate::realtime::MAX_BLOCK;
use crate::system::SystemManager;
use crate::wifi::WifiConfig;

fn test_graph() -> GraphStore {
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![],
    });
    let samples = Arc::new(vec![Arc::new(Sample {
        name: "s".into(),
        path: PathBuf::from("s"),
        frames: vec![0.0; 128],
        source_rate: 48000,
        source_channels: 1,
    })]);
    GraphStore::load(None, res, samples, MAX_BLOCK).unwrap()
}

fn test_app() -> App {
    test_app_with(test_graph())
}

/// 配線を渡して作る（保存はしない）
pub(super) fn test_app_with(graph: GraphStore) -> App {
    test_app_with_shared(Arc::new(Shared::new(graph)))
}

fn test_app_with_shared(shared: Arc<Shared>) -> App {
    let (audio_tx, _) = broadcast::channel(4);
    let (events_tx, _) = broadcast::channel(4);
    let (audio, _fail_rx) = AudioManager::new(shared.clone(), audio_tx.clone(), 128);
    let test_dir = std::env::temp_dir().join(format!("vertfx-srv-test-{}", std::process::id()));
    App {
        shared,
        audio,
        audio_tx,
        events_tx,
        devices: RwLock::new(Vec::new()),
        wifi: WifiConfig::default(),
        system: SystemManager::for_test(&test_dir),
        listen_port: AtomicU16::new(8787),
        midi: Arc::default(),
        foot_tx: std::sync::mpsc::channel().0,
        publishing: std::sync::Mutex::new(()),
        nams_dir: test_dir.join("nams"),
        nam_upload_lock: tokio::sync::Mutex::new(()),
    }
}

fn capture_warnings() -> (
    tracing::subscriber::DefaultGuard,
    tokio::sync::mpsc::UnboundedReceiver<String>,
) {
    use tokio::sync::mpsc;

    struct Log(mpsc::UnboundedSender<String>);
    impl std::io::Write for Log {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .send(String::from_utf8_lossy(buf).into_owned())
                .unwrap();
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let (tx, logs) = mpsc::unbounded_channel();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || Log(tx.clone()))
        .finish();
    (tracing::subscriber::set_default(subscriber), logs)
}

#[tokio::test]
async fn status_counts_stream_xruns_separately_and_keeps_totals() {
    use crate::audio_io::{input, output};
    use cpal::ErrorKind;
    use std::time::Duration;
    use tokio::time::timeout;

    let app = Arc::new(test_app());
    let (_guard, mut logs) = capture_warnings();
    assert_eq!(app.events_tx.receiver_count(), 0);
    let (fail_tx, mut failures) = tokio::sync::mpsc::channel(4);
    let record = input::error_callback(app.shared.clone(), 1, fail_tx.clone());
    let play = output::error_callback(app.shared.clone(), 1, fail_tx);
    record(ErrorKind::Xrun.into());
    play(ErrorKind::Xrun.into());
    play(ErrorKind::DeviceChanged.into());
    play(ErrorKind::Xrun.into());
    assert!(matches!(
        failures.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Empty)
    ));

    assert_eq!(app.shared.meters.input_xruns.load(Ordering::Relaxed), 1);
    assert_eq!(app.shared.meters.output_xruns.load(Ordering::Relaxed), 2);

    // 画面を閉じている間も入出力の警告を記録する。両方の出力を待ってから購読する。
    let task = tokio::spawn(super::status::status_loop(app.clone()));
    let limit = Duration::from_secs(2);
    let first = timeout(limit, logs.recv()).await.unwrap().unwrap();
    let second = timeout(limit, logs.recv()).await.unwrap().unwrap();
    let warnings = first + &second;
    assert!(warnings.contains("入力ストリームのアンダーラン/オーバーラン: 1 回"));
    assert!(warnings.contains("出力ストリームのアンダーラン/オーバーラン: 2 回"));

    // 購読前の通知は累計だけに残り、購読後の通知は次の配信で一度だけ増分に現れる。
    let mut events = app.events_tx.subscribe();
    let mut check_status = async |input: u64, output: u64, input_total: u64, output_total: u64| {
        let msg = timeout(limit, events.recv()).await.unwrap().unwrap();
        let status: serde_json::Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(status["t"], "status");
        assert_eq!(status["input_xruns"], input);
        assert_eq!(status["output_xruns"], output);
        assert_eq!(status["input_xruns_total"], input_total);
        assert_eq!(status["output_xruns_total"], output_total);
        assert_eq!(status["input_underruns"], 0);
    };
    check_status(0, 0, 1, 2).await;
    record(ErrorKind::Xrun.into());
    play(ErrorKind::Xrun.into());
    play(ErrorKind::Xrun.into());
    check_status(1, 2, 2, 4).await;
    check_status(0, 0, 2, 4).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn helper_timeout_recovers_without_status_subscribers() {
    use crate::control::Engine;
    use crate::realtime::AudioRtConfig;
    use std::time::Duration;

    let config = AudioRtConfig::new(None, None, Some("3".into())).unwrap();
    let shared = Arc::new(Shared::with_rt(test_graph(), config));
    let app = Arc::new(test_app_with_shared(shared.clone()));
    let (release, gate) = std::sync::mpsc::channel::<()>();
    let mut engine = Engine::with_helper_probe(shared.clone(), move || {
        let _ = gate.recv();
    });
    assert!(engine.render_timed(32, None).stalled);
    assert!(shared.meters.helper_stalled.load(Ordering::Acquire));
    drop(release);
    drop(engine);

    assert_eq!(app.events_tx.receiver_count(), 0);
    let task = tokio::spawn(super::status::status_loop(app.clone()));
    tokio::time::timeout(Duration::from_secs(5), async {
        while shared.audio_rt.generation() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    task.abort();
    let _ = task.await;
    app.audio.stop_for_test();
    assert!(!shared.meters.helper_stalled.load(Ordering::Acquire));
    assert!(
        shared
            .helper_error
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .contains("応答")
    );
}

#[tokio::test]
async fn concurrent_wifi_requests_are_rejected_before_saving() {
    use super::wifi::{api_wifi_ap, api_wifi_cancel_ap, api_wifi_connect, api_wifi_use};
    use crate::wifi::{
        ConnectRequest, UseSavedRequest,
        fake::{FakeWifiMode, FakeWifiState},
    };
    use axum::extract::{Json, State};
    use axum::http::StatusCode;
    let mut app = test_app();
    let fake = Arc::new(std::sync::Mutex::new(FakeWifiState::new(FakeWifiMode::Ap)));
    app.wifi.fake = Some(fake.clone());
    let app = Arc::new(app);
    let saved = fake.lock().unwrap().get_state(false).saved;
    let use_saved = || {
        api_wifi_use(
            State(app.clone()),
            Json(UseSavedRequest {
                uuid: saved[0].uuid.clone(),
            }),
        )
    };
    assert_eq!(use_saved().await.status(), StatusCode::OK);
    assert_eq!(use_saved().await.status(), StatusCode::CONFLICT);
    let req = ConnectRequest {
        ssid: "Other".into(),
        password: String::new(),
        hidden: false,
    };
    assert_eq!(
        api_wifi_connect(State(app.clone()), Json(req))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        api_wifi_cancel_ap(State(app.clone())).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(api_wifi_ap(State(app)).await.status(), StatusCode::CONFLICT);
    let state = fake.lock().unwrap().get_state(false);
    assert_eq!(state.switching_to.as_ref(), Some(&saved[0].ssid));
    assert_eq!(state.saved, saved);
}

#[tokio::test]
async fn reconcile_skips_enumeration_when_device_is_open() {
    let app = test_app();
    app.audio.set_open_device_for_test("device:hx");

    let called = Arc::new(AtomicBool::new(false));
    let called2 = called.clone();
    reconcile_devices_with(&app, false, move || {
        called2.store(true, Ordering::Relaxed);
        vec![DeviceInfo {
            id: "device:other".into(),
            label: "Other".into(),
            inputs: 2,
            outputs: 2,
            aliases: vec![],
        }]
    })
    .await;

    assert!(!called.load(Ordering::Relaxed));
    assert!(app.devices.read().unwrap().is_empty());
}

#[tokio::test]
async fn reconcile_enumerates_when_no_device_is_open() {
    let app = test_app();
    let called = Arc::new(AtomicBool::new(false));
    let called2 = called.clone();
    reconcile_devices_with(&app, false, move || {
        called2.store(true, Ordering::Relaxed);
        vec![DeviceInfo {
            id: "device:hx".into(),
            label: "HX Stomp".into(),
            inputs: 2,
            outputs: 2,
            aliases: vec![],
        }]
    })
    .await;

    assert!(called.load(Ordering::Relaxed));
    assert_eq!(app.devices.read().unwrap().len(), 1);
}

#[test]
fn needs_device_poll_until_a_device_is_open() {
    let app = test_app();
    assert!(needs_device_poll(&app));

    app.shared
        .graph
        .set_port("n1", "ch:1@device:hx")
        .expect("n1 is input");
    assert!(needs_device_poll(&app));

    app.audio.set_open_device_for_test("device:hx");
    assert!(!needs_device_poll(&app));
}

/// どのパッチも機器を使っていないとき（初期状態など）も、後から挿した機器が画面の一覧に出る
#[tokio::test]
async fn poll_devices_lists_plugged_device_even_when_no_patch_uses_one() {
    let app = test_app();
    let mut events = app.events_tx.subscribe();
    let before = "cards:\n0 [hdmi]\npcm:\n";
    let after = "cards:\n0 [hdmi]\n1 [hx]\npcm:\n";
    let mut poll = DevicePollState {
        last_topology: Some(before.into()),
        initialized: true,
        relist_retries_left: 0,
    };
    let list_calls = Arc::new(AtomicU16::new(0));
    // 挿す前 → 挿した直後（まだ開く権限が無く 0ch）→ 使える
    for (topology, inputs, want_calls) in [(before, 0, 0), (after, 0, 1), (after, 2, 2)] {
        let c = list_calls.clone();
        poll_devices_with(
            &app,
            &mut poll,
            || Some(topology.into()),
            move || {
                c.fetch_add(1, Ordering::Relaxed);
                vec![DeviceInfo {
                    id: "device:hx".into(),
                    label: "HX Stomp".into(),
                    inputs,
                    outputs: inputs,
                    aliases: vec![],
                }]
            },
            |_| panic!("選んでいない機器を開かない"),
        )
        .await;
        assert_eq!(list_calls.load(Ordering::Relaxed), want_calls);
    }
    assert_eq!(app.devices.read().unwrap()[0].inputs, 2);
    for _ in 0..2 {
        assert!(events.try_recv().unwrap().contains("device:hx"));
    }

    // 構成が落ち着けば列挙をやめる
    for _ in 0..10 {
        let c = list_calls.clone();
        poll_devices_with(
            &app,
            &mut poll,
            || Some(after.into()),
            move || {
                c.fetch_add(1, Ordering::Relaxed);
                vec![]
            },
            |_| panic!("選んでいない機器を開かない"),
        )
        .await;
    }
    assert_eq!(
        list_calls.load(Ordering::Relaxed),
        1 + u16::from(super::devices::RELIST_RETRIES_AFTER_CHANGE)
    );
}

#[tokio::test]
async fn poll_devices_skips_enumeration_without_topology_change_and_opens_on_change() {
    let app = test_app();
    app.shared
        .graph
        .set_port("n1", "ch:1@device:hx")
        .expect("n1 is input");

    let mut poll = DevicePollState {
        last_topology: Some("cards:\n0 [hdmi]\npcm:\n".into()),
        initialized: true,
        relist_retries_left: 0,
    };
    let list_calls = Arc::new(AtomicU16::new(0));
    let select_calls = Arc::new(AtomicU16::new(0));

    // 変化が無ければ列挙も選択もしない
    poll_devices_with(
        &app,
        &mut poll,
        || Some("cards:\n0 [hdmi]\npcm:\n".into()),
        {
            let c = list_calls.clone();
            move || {
                c.fetch_add(1, Ordering::Relaxed);
                vec![]
            }
        },
        |_| {
            select_calls.fetch_add(1, Ordering::Relaxed);
            Ok(())
        },
    )
    .await;
    assert_eq!(list_calls.load(Ordering::Relaxed), 0);
    assert_eq!(select_calls.load(Ordering::Relaxed), 0);

    // 構成が変わったら列挙して開く
    poll_devices_with(
        &app,
        &mut poll,
        || Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
        {
            let c = list_calls.clone();
            move || {
                c.fetch_add(1, Ordering::Relaxed);
                vec![DeviceInfo {
                    id: "device:hx".into(),
                    label: "HX Stomp".into(),
                    inputs: 2,
                    outputs: 2,
                    aliases: vec![],
                }]
            }
        },
        |id| {
            select_calls.fetch_add(1, Ordering::Relaxed);
            app.audio.set_open_device_for_test(id);
            Ok(())
        },
    )
    .await;
    assert_eq!(list_calls.load(Ordering::Relaxed), 1);
    assert_eq!(select_calls.load(Ordering::Relaxed), 1);
    assert_eq!(app.audio.current(), "device:hx");
}

#[tokio::test]
async fn poll_devices_retries_open_without_relisting_when_device_already_present() {
    let app = test_app();
    app.shared
        .graph
        .set_port("n1", "ch:1@device:hx")
        .expect("n1 is input");
    *app.devices.write().unwrap() = vec![DeviceInfo {
        id: "device:hx".into(),
        label: "HX Stomp".into(),
        inputs: 2,
        outputs: 2,
        aliases: vec![],
    }];

    let mut poll = DevicePollState {
        last_topology: Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
        initialized: true,
        relist_retries_left: 0,
    };
    let list_calls = Arc::new(AtomicU16::new(0));
    let select_calls = Arc::new(AtomicU16::new(0));

    // 最初は使用中で開くのに失敗するが、列挙はしない
    poll_devices_with(
        &app,
        &mut poll,
        || Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
        {
            let c = list_calls.clone();
            move || {
                c.fetch_add(1, Ordering::Relaxed);
                vec![]
            }
        },
        |_| {
            select_calls.fetch_add(1, Ordering::Relaxed);
            anyhow::bail!("device busy")
        },
    )
    .await;
    assert_eq!(list_calls.load(Ordering::Relaxed), 0);
    assert_eq!(select_calls.load(Ordering::Relaxed), 1);
    assert_eq!(app.audio.current(), "none");

    // 次の拍でも変化なしのまま開き直しを試み、解放されていれば開く
    poll_devices_with(
        &app,
        &mut poll,
        || Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
        {
            let c = list_calls.clone();
            move || {
                c.fetch_add(1, Ordering::Relaxed);
                vec![]
            }
        },
        |id| {
            select_calls.fetch_add(1, Ordering::Relaxed);
            app.audio.set_open_device_for_test(id);
            Ok(())
        },
    )
    .await;
    assert_eq!(list_calls.load(Ordering::Relaxed), 0);
    assert_eq!(select_calls.load(Ordering::Relaxed), 2);
    assert_eq!(app.audio.current(), "device:hx");
}

#[tokio::test]
async fn poll_devices_enumerates_when_topology_unavailable() {
    let app = test_app();
    app.shared
        .graph
        .set_port("n1", "ch:1@device:hx")
        .expect("n1 is input");

    let mut poll = DevicePollState {
        last_topology: None,
        initialized: true,
        relist_retries_left: 0,
    };
    let list_calls = Arc::new(AtomicU16::new(0));
    poll_devices_with(
        &app,
        &mut poll,
        || None,
        {
            let c = list_calls.clone();
            move || {
                c.fetch_add(1, Ordering::Relaxed);
                vec![]
            }
        },
        |_| Ok(()),
    )
    .await;
    assert_eq!(list_calls.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn poll_devices_keeps_relisting_briefly_when_changed_device_appears_late() {
    let app = test_app();
    app.shared
        .graph
        .set_port("n1", "ch:1@device:hx")
        .expect("n1 is input");

    let mut poll = DevicePollState {
        last_topology: Some("cards:\n0 [hdmi]\npcm:\n".into()),
        initialized: true,
        relist_retries_left: 0,
    };
    let list_calls = Arc::new(AtomicU16::new(0));

    // 1 拍目: 構成は変わったが、udev 権限待ち等でまだ一覧に出てこない
    poll_devices_with(
        &app,
        &mut poll,
        || Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
        {
            let c = list_calls.clone();
            move || {
                c.fetch_add(1, Ordering::Relaxed);
                vec![]
            }
        },
        |_| Ok(()),
    )
    .await;
    assert_eq!(list_calls.load(Ordering::Relaxed), 1);
    assert!(poll.relist_retries_left > 0);

    // 2 拍目: 構成は同じだが再列挙を続け、権限が付いた機器を見つけて開く
    poll_devices_with(
        &app,
        &mut poll,
        || Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
        {
            let c = list_calls.clone();
            move || {
                c.fetch_add(1, Ordering::Relaxed);
                vec![DeviceInfo {
                    id: "device:hx".into(),
                    label: "HX Stomp".into(),
                    inputs: 2,
                    outputs: 2,
                    aliases: vec![],
                }]
            }
        },
        |id| {
            app.audio.set_open_device_with_channels_for_test(id, 2, 2);
            Ok(())
        },
    )
    .await;
    assert_eq!(list_calls.load(Ordering::Relaxed), 2);
    assert_eq!(app.audio.current(), "device:hx");
    assert_eq!(poll.relist_retries_left, 0);
}

#[tokio::test]
async fn poll_devices_updates_zero_channels_after_opening_busy_device() {
    let app = test_app();
    app.shared
        .graph
        .set_port("n1", "ch:1@device:hx")
        .expect("n1 is input");
    *app.devices.write().unwrap() = vec![DeviceInfo {
        id: "device:hx".into(),
        label: "HX Stomp".into(),
        inputs: 0,
        outputs: 0,
        aliases: vec![],
    }];

    let mut poll = DevicePollState {
        last_topology: Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
        initialized: true,
        relist_retries_left: 0,
    };
    let list_calls = Arc::new(AtomicU16::new(0));
    poll_devices_with(
        &app,
        &mut poll,
        || Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
        {
            let c = list_calls.clone();
            move || {
                c.fetch_add(1, Ordering::Relaxed);
                vec![]
            }
        },
        |id| {
            app.audio.set_open_device_with_channels_for_test(id, 8, 8);
            Ok(())
        },
    )
    .await;
    assert_eq!(list_calls.load(Ordering::Relaxed), 0);
    assert_eq!(app.audio.current(), "device:hx");
    let dev = app.devices.read().unwrap()[0].clone();
    assert_eq!((dev.inputs, dev.outputs), (8, 8));
}

#[tokio::test]
async fn poll_devices_catches_topology_change_occurring_during_listing() {
    let app = test_app();
    app.shared
        .graph
        .set_port("n1", "ch:1@device:hx")
        .expect("n1 is input");

    // 起動時や切断直後の列挙前に読んだ構成（まだ挿さっていない）
    let mut poll =
        DevicePollState::after_initial_listing(Some("cards:\n0 [hdmi]\npcm:\n".into()), false);
    let list_calls = Arc::new(AtomicU16::new(0));

    // 次の拍では、前の列挙中に挿さった変化を確実に検知して列挙・オープンする
    poll_devices_with(
        &app,
        &mut poll,
        || Some("cards:\n0 [hdmi]\n1 [hx]\npcm:\n".into()),
        {
            let c = list_calls.clone();
            move || {
                c.fetch_add(1, Ordering::Relaxed);
                vec![DeviceInfo {
                    id: "device:hx".into(),
                    label: "HX Stomp".into(),
                    inputs: 2,
                    outputs: 2,
                    aliases: vec![],
                }]
            }
        },
        |id| {
            app.audio.set_open_device_with_channels_for_test(id, 2, 2);
            Ok(())
        },
    )
    .await;
    assert_eq!(list_calls.load(Ordering::Relaxed), 1);
    assert_eq!(app.audio.current(), "device:hx");
}

#[test]
fn captive_redirect_triggers_on_probes_and_ap_foreign_hosts() {
    assert!(is_captive_redirect(
        false,
        8787,
        Some("captive.apple.com"),
        "/hotspot-detect.html",
        || panic!("判定パスでは active_hostname を呼ばない")
    ));
    assert!(is_captive_redirect(
        true,
        8787,
        Some("connectivitycheck.gstatic.com"),
        "/generate_204",
        || panic!("判定パスでは active_hostname を呼ばない")
    ));
    assert!(is_captive_redirect(
        true,
        8787,
        Some("192.168.4.1"),
        "/",
        || "vertfx".to_string()
    ));
    assert!(!is_captive_redirect(
        true,
        8787,
        Some("192.168.4.1:8787"),
        "/",
        || "vertfx".to_string()
    ));
    assert!(!is_captive_redirect(
        true,
        8787,
        Some("vertfx-1.local:8787"),
        "/",
        || "vertfx-1".to_string()
    ));
    assert!(is_captive_redirect(
        true,
        8787,
        Some("other.local:8787"),
        "/",
        || "vertfx-1".to_string()
    ));
    assert!(!is_captive_redirect(
        false,
        8787,
        Some("atelier.local:8787"),
        "/",
        || panic!("AP 停止中は active_hostname を呼ばない")
    ));
}

#[tokio::test]
async fn static_handler_redirects_captive_probes_even_when_ap_inactive() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let app = test_app();
    assert!(!crate::wifi::is_ap_active(&app.wifi));
    let router = super::build_router(Arc::new(app));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    for (host, path) in [
        ("connectivitycheck.gstatic.com", "/generate_204"),
        ("captive.apple.com", "/hotspot-detect.html"),
    ] {
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.unwrap();
        let resp = String::from_utf8_lossy(&buf);
        assert!(resp.starts_with("HTTP/1.1 302"), "{path}: {resp}");
        assert!(
            resp.contains("location: http://192.168.4.1:8787/?wifi=1")
                || resp.contains("Location: http://192.168.4.1:8787/?wifi=1"),
            "{path}: {resp}"
        );
    }

    server.abort();
}

#[tokio::test]
async fn poweroff_api_returns_501_when_unavailable() {
    use super::system::{PoweroffRequest, api_system_poweroff};
    use axum::extract::{Json, State};
    use axum::http::StatusCode;
    let app = Arc::new(test_app());
    let resp = api_system_poweroff(State(app), Json(PoweroffRequest {})).await;
    assert_eq!(resp.status(), StatusCode::NOT_IMPLEMENTED);
}

#[tokio::test]
async fn poweroff_api_requires_json_content_type() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let dir = std::env::temp_dir().join(format!("vertfx-srv-pwr-json-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mut app = test_app();
    app.system = SystemManager::for_poweroff_test(&dir);
    let router = super::build_router(Arc::new(app));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    async fn send_raw(addr: std::net::SocketAddr, req: &str) -> String {
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.unwrap();
        String::from_utf8_lossy(&buf).into_owned()
    }

    // 単純リクエスト（Content-Type なし・form 等）は 415 で拒否される
    let plain = send_raw(
        addr,
        "POST /api/system/poweroff HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(plain.starts_with("HTTP/1.1 415"), "{plain}");

    // application/json + {} は 200 で受理される
    let json = send_raw(
        addr,
        "POST /api/system/poweroff HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
    )
    .await;
    assert!(json.starts_with("HTTP/1.1 200"), "{json}");

    server.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn poweroff_api_broadcasts_and_recovers_in_fake_mode() {
    use super::register_system_listener;
    use super::system::{PoweroffRequest, api_system_poweroff};
    use axum::extract::{Json, State};
    use axum::http::StatusCode;
    use std::time::Duration;

    let dir = std::env::temp_dir().join(format!("vertfx-srv-pwr-fake-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mut app = test_app();
    app.system = SystemManager::for_fake_poweroff_test(&dir, Duration::from_millis(200));
    let app = Arc::new(app);
    register_system_listener(&app);
    let mut rx = app.events_tx.subscribe();

    let resp = api_system_poweroff(State(app.clone()), Json(PoweroffRequest {})).await;
    assert_eq!(resp.status(), StatusCode::OK);

    // 重複呼び出しは 409 を返す
    let conflict = api_system_poweroff(State(app.clone()), Json(PoweroffRequest {})).await;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);

    // 最初に shutting_down、その後に自動復帰で idle が WebSocket イベントとして配信される
    let first: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
    assert_eq!(first["t"], "system");
    assert_eq!(first["system"]["poweroff"]["state"], "shutting_down");

    let second_raw = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("自動復帰の WebSocket 配信が時間内に届かない")
        .unwrap();
    let second: serde_json::Value = serde_json::from_str(&second_raw).unwrap();
    assert_eq!(second["t"], "system");
    assert_eq!(second["system"]["poweroff"]["state"], "idle");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn poweroff_api_writes_request_and_broadcasts_when_enabled() {
    use super::system::{PoweroffRequest, api_system_poweroff};
    use axum::extract::{Json, State};
    use axum::http::StatusCode;

    let dir = std::env::temp_dir().join(format!("vertfx-srv-pwr-real-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mut app = test_app();
    app.system = SystemManager::for_poweroff_test(&dir);
    let app = Arc::new(app);
    let mut rx = app.events_tx.subscribe();

    let resp = api_system_poweroff(State(app.clone()), Json(PoweroffRequest {})).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(app.system.config.poweroff_request_path().is_file());

    let msg: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
    assert_eq!(msg["t"], "system");
    assert_eq!(msg["system"]["poweroff"]["available"], true);
    assert_eq!(msg["system"]["poweroff"]["state"], "shutting_down");

    let conflict = api_system_poweroff(State(app.clone()), Json(PoweroffRequest {})).await;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn task_error_response_includes_japanese_prefix() {
    use axum::body::to_bytes;

    let join_err = tokio::task::spawn_blocking(|| panic!("simulated panic"))
        .await
        .unwrap_err();
    let resp = super::task_error_response(&join_err);
    assert_eq!(resp.status(), axum::http::StatusCode::INTERNAL_SERVER_ERROR);
    let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let err = json["error"].as_str().unwrap();
    assert!(err.starts_with("処理中に問題が発生しました:"), "{err}");
    assert!(err.contains("simulated panic"), "{err}");
}

#[tokio::test]
async fn hostname_api_validates_updates_and_broadcasts_in_fake_mode() {
    use super::system::{HostnameRequest, api_system_hostname};
    use axum::body::to_bytes;
    use axum::extract::{Json, State};
    use axum::http::StatusCode;

    let dir = std::env::temp_dir().join(format!("vertfx-srv-host-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mut app = test_app();
    app.system = SystemManager::for_fake_hostname_test(&dir);
    let app = Arc::new(app);
    let mut rx = app.events_tx.subscribe();

    // 不正値は 400 で弾く
    let bad = api_system_hostname(
        State(app.clone()),
        Json(HostnameRequest {
            hostname: "Bad.Host".to_string(),
        }),
    )
    .await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let bad_bytes = to_bytes(bad.into_body(), usize::MAX).await.unwrap();
    let bad_json: serde_json::Value = serde_json::from_slice(&bad_bytes).unwrap();
    assert!(bad_json["error"].as_str().is_some());

    // 正常値は 200 で反映し WebSocket 配信する
    let ok = api_system_hostname(
        State(app.clone()),
        Json(HostnameRequest {
            hostname: "vertfx-7".to_string(),
        }),
    )
    .await;
    assert_eq!(ok.status(), StatusCode::OK);
    let msg: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
    assert_eq!(msg["t"], "system");
    assert_eq!(msg["system"]["hostname"]["configured"], "vertfx-7");
    assert_eq!(msg["system"]["hostname"]["active"], "vertfx-7");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn hostname_api_broadcasts_error_state_on_500() {
    use super::system::{HostnameRequest, api_system_hostname};
    use crate::system::write_hostname_status;
    use axum::extract::{Json, State};
    use axum::http::StatusCode;

    let dir = std::env::temp_dir().join(format!("vertfx-srv-host-500-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mut app = test_app();
    app.system = SystemManager::for_hostname_test(&dir);
    // 保存先をディレクトリにして 500 失敗させ、配信される状態にエラーが入ることを確かめる
    std::fs::create_dir_all(app.system.config.hostname_path()).unwrap();
    write_hostname_status(
        &app.system.config,
        "vertfx-err",
        "vertfx",
        Some(
            "mDNS（avahi-daemon）を再起動できませんでした。もう一度「変更」を押してください。直らなければ本体を再起動してください",
        ),
        true,
    )
    .unwrap();

    let app = Arc::new(app);
    let mut rx = app.events_tx.subscribe();

    let res = api_system_hostname(
        State(app.clone()),
        Json(HostnameRequest {
            hostname: "vertfx-err".to_string(),
        }),
    )
    .await;
    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let expected_active = crate::system::read_kernel_hostname();
    let msg: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
    assert_eq!(msg["t"], "system");
    assert_eq!(msg["system"]["hostname"]["configured"], "vertfx-err");
    assert_eq!(msg["system"]["hostname"]["active"], expected_active);
    assert!(
        msg["system"]["hostname"]["error"]
            .as_str()
            .is_some_and(|s| s.contains("avahi-daemon")),
        "{msg}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn api_upload_nam_pack_registers_catalog_broadcasts_state_and_rejects_bad_zip() {
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    use super::media::{UploadNamPackQuery, api_upload_nam_pack};
    use axum::extract::{Query, State};
    use axum::http::{HeaderMap, StatusCode, header};

    let dir = std::env::temp_dir().join(format!("vertfx-api-nampack-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mut app = test_app();
    app.nams_dir = dir.clone();
    let app = Arc::new(app);
    let mut rx = app.events_tx.subscribe();

    let mut zip_headers = HeaderMap::new();
    zip_headers.insert(header::CONTENT_TYPE, "application/zip".parse().unwrap());

    // Content-Type が無い・text/plain は 415 で拒否する
    let no_ct = api_upload_nam_pack(
        State(app.clone()),
        HeaderMap::new(),
        Query(UploadNamPackQuery {
            filename: Some("a.zip".into()),
        }),
        axum::body::Body::empty(),
    )
    .await;
    assert_eq!(no_ct.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let mut plain_headers = HeaderMap::new();
    plain_headers.insert(header::CONTENT_TYPE, "text/plain".parse().unwrap());
    let plain_ct = api_upload_nam_pack(
        State(app.clone()),
        plain_headers,
        Query(UploadNamPackQuery {
            filename: Some("a.zip".into()),
        }),
        axum::body::Body::empty(),
    )
    .await;
    assert_eq!(plain_ct.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);

    // 空ボディは 400
    let bad = api_upload_nam_pack(
        State(app.clone()),
        zip_headers.clone(),
        Query(UploadNamPackQuery {
            filename: Some("empty.zip".into()),
        }),
        axum::body::Body::empty(),
    )
    .await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

    // 正常 ZIP は 201 となり、カタログ更新が WebSocket イベントへ配信される
    let lstm = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/nam/lstm.nam"),
    )
    .unwrap();
    let wn = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/nam/wavenet.nam"),
    )
    .unwrap();
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();
        zw.start_file("clean.nam", opts).unwrap();
        zw.write_all(&lstm).unwrap();
        zw.start_file("lead.nam", opts).unwrap();
        zw.write_all(&wn).unwrap();
        zw.finish().unwrap();
    }
    let ok = api_upload_nam_pack(
        State(app.clone()),
        zip_headers,
        Query(UploadNamPackQuery {
            filename: Some("Tone3000 Amp.zip".into()),
        }),
        axum::body::Body::from(buf.into_inner()),
    )
    .await;
    assert_eq!(ok.status(), StatusCode::CREATED);

    let msg: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
    assert_eq!(msg["t"], "state");
    let products = msg["catalog"]["products"].as_array().unwrap();
    let pack = products
        .iter()
        .find(|p| p["id"] == "nampack:tone3000-amp")
        .expect("追加したパックがカタログに出る");
    assert_eq!(pack["name"], "Tone3000 Amp");
    assert_eq!(
        pack["variants"],
        serde_json::json!(["clean.nam", "lead.nam"])
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn api_upload_nam_pack_rejects_oversized_body_with_413() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut app = test_app();
    let dir = std::env::temp_dir().join(format!("vertfx-api-nampack-413-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    app.nams_dir = dir.clone();
    let router = super::build_router(Arc::new(app));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    // 本文を送らずに Content-Length 超過のヘッダだけを送る（大量書き込み中の TCP RST 競合を避けつつ即時拒否を検証する）
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let over_limit = crate::assets::nampack::MAX_ZIP_BYTES + 1;
    let req = format!(
        "POST /api/nam-packs?filename=big.zip HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/zip\r\nContent-Length: {over_limit}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).await.unwrap();
    let head = String::from_utf8_lossy(&resp);
    assert!(head.starts_with("HTTP/1.1 413"), "got: {head}");
    let body = head.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
    let json: serde_json::Value = serde_json::from_str(body)
        .unwrap_or_else(|e| panic!("413 応答が JSON でない: {e}: {head}"));
    assert!(
        json["error"]
            .as_str()
            .is_some_and(|s| s.contains("ZIP ファイルが大きすぎます")),
        "got: {head}"
    );

    // Content-Length 無しで上限を超える本文も 413 JSON を返す
    use super::media::{UploadNamPackQuery, api_upload_nam_pack};
    use axum::extract::{Query, State};
    use axum::http::{HeaderMap, StatusCode, header};
    let mut zip_headers = HeaderMap::new();
    zip_headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/zip"),
    );
    let oversized = vec![0u8; over_limit];
    let chunked_res = api_upload_nam_pack(
        State(Arc::new(test_app())),
        zip_headers,
        Query(UploadNamPackQuery {
            filename: Some("big.zip".into()),
        }),
        axum::body::Body::from(oversized),
    )
    .await;
    assert_eq!(chunked_res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let chunked_bytes = axum::body::to_bytes(chunked_res.into_body(), 4096)
        .await
        .unwrap();
    let chunked_json: serde_json::Value = serde_json::from_slice(&chunked_bytes).unwrap();
    assert!(
        chunked_json["error"]
            .as_str()
            .is_some_and(|s| s.contains("ZIP ファイルが大きすぎます"))
    );

    server.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn command_node_param_variant_failure_broadcasts_graph_rollback() {
    use super::commands::apply_command;
    use super::protocol::Command;
    use std::collections::HashSet;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    let dir = std::env::temp_dir().join(format!("vertfx-cmd-variant-err-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let lstm = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/nam/lstm.nam"),
    )
    .unwrap();
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();
        zw.start_file("01.nam", opts).unwrap();
        zw.write_all(&lstm).unwrap();
        zw.start_file("02.nam", opts).unwrap();
        zw.write_all(&lstm).unwrap();
        zw.finish().unwrap();
    }
    let imported = crate::assets::nampack::import_nam_pack_zip(
        &dir,
        Some("Rollback.zip"),
        &buf.into_inner(),
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap();
    let pack_dir = imported.pack.dir.clone();
    let kind = imported.pack.kind();
    let app = test_app();
    app.shared.graph.add_nam_pack(imported.pack);
    let node_id = app.shared.graph.add_node(&kind, 0.0, 0.0).unwrap();
    // 2 番目の実体ファイルを壊して切替を失敗させる
    std::fs::write(pack_dir.join("0001.nam"), "{broken").unwrap();

    let mut rx = app.events_tx.subscribe();
    let err = apply_command(
        &app,
        Command::NodeParam {
            id: node_id.clone(),
            param: "variant".into(),
            v: 1.0,
        },
    )
    .unwrap_err();
    assert!(!err.to_string().is_empty());

    let msg: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(msg["t"], "graph");
    let n = msg["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == node_id)
        .unwrap();
    assert_eq!(n["params"]["variant"], 0.0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn command_node_param_variant_recovery_broadcasts_graph_to_clear_dsp_error() {
    use super::commands::apply_command;
    use super::protocol::Command;
    use std::collections::HashSet;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    let dir =
        std::env::temp_dir().join(format!("vertfx-cmd-variant-recover-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let lstm = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/nam/lstm.nam"),
    )
    .unwrap();
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();
        zw.start_file("01.nam", opts).unwrap();
        zw.write_all(&lstm).unwrap();
        zw.start_file("02.nam", opts).unwrap();
        zw.write_all(&lstm).unwrap();
        zw.finish().unwrap();
    }
    let imported = crate::assets::nampack::import_nam_pack_zip(
        &dir,
        Some("Recover.zip"),
        &buf.into_inner(),
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap();
    let pack_dir = imported.pack.dir.clone();
    let kind = imported.pack.kind();
    let base_app = test_app();
    let saved_samples = base_app.shared.graph.samples().clone();
    drop(base_app);

    // library.json に保存してから 0001.nam を壊して起動し、dsp_error が付いた状態にする
    let graph_file = dir.join("library.json");
    let saved_res = Arc::new(crate::nodes::Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![Arc::new(imported.pack)],
    });
    let store = crate::control::GraphStore::load(
        Some(&graph_file),
        saved_res,
        saved_samples.clone(),
        MAX_BLOCK,
    )
    .unwrap();
    let node_id = store.add_node(&kind, 0.0, 0.0).unwrap();
    store.set_param(&node_id, "variant", 1.0).unwrap();
    store
        .live_op(crate::control::LiveOp::PatchSave { patch: "p1".into() })
        .unwrap();
    drop(store);

    std::fs::write(pack_dir.join("0001.nam"), "{broken").unwrap();
    let reloaded_res = Arc::new(crate::nodes::Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: crate::assets::nampack::load_nam_packs(&dir),
    });
    let store =
        crate::control::GraphStore::load(Some(&graph_file), reloaded_res, saved_samples, MAX_BLOCK)
            .unwrap();
    let mut app = test_app();
    app.shared = Arc::new(crate::control::Shared::new(store));
    let _rig = app.shared.graph.build_rig(None);
    assert!(app.shared.graph.has_dsp_error(&node_id));
    // すでに下書きがある状態でも node_param ではなく graph を配って警告を消す
    app.shared
        .graph
        .set_param(&node_id, "input_db", 1.0)
        .unwrap();
    let _ = app.shared.graph.take_draft_started();

    std::fs::write(pack_dir.join("0001.nam"), &lstm).unwrap();
    let mut rx = app.events_tx.subscribe();
    apply_command(
        &app,
        Command::NodeParam {
            id: node_id.clone(),
            param: "variant".into(),
            v: 1.0,
        },
    )
    .unwrap();

    let msg: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(msg["t"], "graph", "dsp_error 解消時は graph を送るべき");
    let n = msg["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == node_id)
        .unwrap();
    assert!(n.get("dsp_error").is_none(), "dsp_error が消えているべき");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn api_upload_nam_pack_rejects_concurrent_upload_with_429() {
    use super::media::{UploadNamPackQuery, api_upload_nam_pack};
    use axum::extract::{Query, State};
    use axum::http::{HeaderMap, StatusCode, header};

    let app = Arc::new(test_app());
    let _guard = app.nam_upload_lock.lock().await;
    let mut zip_headers = HeaderMap::new();
    zip_headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/zip"),
    );
    let res = api_upload_nam_pack(
        State(app.clone()),
        zip_headers,
        Query(UploadNamPackQuery {
            filename: Some("dup.zip".into()),
        }),
        axum::body::Body::from(b"not read".to_vec()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[test]
fn save_error_is_included_in_state_and_broadcast_on_change() {
    let dir = std::env::temp_dir().join(format!("vertfx-srv-saveerr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let lib_path = crate::storage::library_path(&dir);

    let base = test_app();
    let res = base.shared.graph.resources().clone();
    let samples = base.shared.graph.samples().clone();
    let graph = crate::control::GraphStore::load(Some(&lib_path), res, samples, MAX_BLOCK).unwrap();
    let shared = Arc::new(crate::control::Shared::new(graph));
    let (audio_tx, _) = broadcast::channel(8);
    let (events_tx, mut rx) = broadcast::channel(8);
    let (audio, _) = crate::audio_io::AudioManager::new(shared.clone(), audio_tx.clone(), 128);
    let (foot_tx, _) = std::sync::mpsc::channel();
    let app = Arc::new(super::App {
        shared,
        audio,
        audio_tx,
        events_tx,
        devices: std::sync::RwLock::new(vec![]),
        wifi: base.wifi.clone(),
        system: crate::system::SystemManager::for_test(&dir),
        listen_port: AtomicU16::new(8787),
        midi: Arc::default(),
        foot_tx,
        publishing: std::sync::Mutex::new(()),
        nams_dir: crate::storage::nams_dir(&dir),
        nam_upload_lock: tokio::sync::Mutex::new(()),
    });

    // 初期状態は save_error: null
    let st = super::protocol::state_json(&app);
    assert!(st["save_error"].is_null());

    // ディレクトリを置いて保存を失敗させる
    std::fs::create_dir_all(&lib_path).unwrap();
    let _ = app.shared.graph.add_node("ts808", 0.0, 0.0);
    assert!(app.shared.graph.save_error().is_some());
    if let Some(err) = app.shared.graph.take_save_error_changed() {
        super::publish(
            &app,
            || serde_json::json!({"t": "save_error", "error": err}),
        );
    }
    let msg: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(msg["t"], "save_error");
    assert!(msg["error"].as_str().is_some());

    let st_err = super::protocol::state_json(&app);
    assert!(st_err["save_error"].as_str().is_some());

    // 同じ失敗が続いても通知は繰り返さない
    app.shared.graph.save_if_dirty();
    assert!(app.shared.graph.take_save_error_changed().is_none());

    // 障害を取り除くと回復し、null が配信される
    std::fs::remove_dir(&lib_path).unwrap();
    app.shared.graph.save_if_dirty();
    let cleared = app
        .shared
        .graph
        .take_save_error_changed()
        .expect("回復通知が出るべき");
    super::publish(
        &app,
        || serde_json::json!({"t": "save_error", "error": cleared}),
    );
    let msg_ok: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(msg_ok["t"], "save_error");
    assert!(msg_ok["error"].is_null());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn set_buffer_size_updates_audio_even_if_settings_save_fails() {
    let dir = std::env::temp_dir().join(format!("vertfx-srv-buf-fail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let base = test_app();
    let shared = base.shared.clone();
    let (audio_tx, _) = broadcast::channel(8);
    let (events_tx, _) = broadcast::channel(8);
    let (audio, _) = crate::audio_io::AudioManager::new(shared.clone(), audio_tx.clone(), 128);
    let (foot_tx, _) = std::sync::mpsc::channel();
    let app = Arc::new(super::App {
        shared,
        audio,
        audio_tx,
        events_tx,
        devices: std::sync::RwLock::new(vec![]),
        wifi: base.wifi.clone(),
        system: crate::system::SystemManager::for_test(&dir),
        listen_port: AtomicU16::new(8787),
        midi: Arc::default(),
        foot_tx,
        publishing: std::sync::Mutex::new(()),
        nams_dir: crate::storage::nams_dir(&dir),
        nam_upload_lock: tokio::sync::Mutex::new(()),
    });

    // settings.json の場所にディレクトリを置いて保存を失敗させる
    std::fs::create_dir_all(crate::storage::settings_path(&dir)).unwrap();
    let res =
        super::commands::apply_command(&app, super::protocol::Command::SetBufferSize { size: 64 });
    assert!(res.is_err(), "保存失敗時はエラーを返すべき");
    assert_eq!(app.audio.buffer_size(), 64, "音への反映は維持されるべき");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn status_loop_updates_weights_without_subscribers() {
    use crate::realtime::rig::weights::{CONFIRM_WINDOWS, MIN_SAMPLES};
    use std::time::Duration;

    let app = Arc::new(test_app());
    assert_eq!(
        app.events_tx.receiver_count(),
        0,
        "購読者 0 の状態を確かめる"
    );
    app.shared.graph.set_weight_block_size(32);
    let stats = app.shared.graph.stats_for("delay", 2);

    let task = tokio::spawn(super::status::status_loop(app.clone()));
    // 1 区間ずつ流して status_loop（100 ms 周期）に CONFIRM_WINDOWS 回吸い上げさせる
    for window in 1..=CONFIRM_WINDOWS {
        for _ in 0..MIN_SAMPLES {
            stats.record(0.50, 32, 0.2);
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            let st = app.shared.graph.weight_status("delay");
            let done = if window < CONFIRM_WINDOWS {
                st.is_some_and(|s| s.samples >= MIN_SAMPLES * window as u64)
            } else {
                st.is_some_and(|s| s.overridden && s.effective == 50)
            };
            if done {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "画面未接続のままでも status_loop が重みを更新するべき（区間 {window}）: {st:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    task.abort();
}
