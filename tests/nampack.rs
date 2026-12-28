//! TONE3000 ZIP 取り込み・複数件バリアント選択・音声切替・パッチ保存/再起動復元の統合テスト。

use std::collections::HashSet;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use vertfx::assets::load_nams;
use vertfx::assets::nampack::{import_nam_pack_zip, load_nam_packs};
use vertfx::assets::wav::Sample;
use vertfx::control::{Engine, GraphStore, LiveOp, Shared};
use vertfx::nodes::Resources;
use vertfx::realtime::MAX_BLOCK;
use zip::write::SimpleFileOptions;

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "vertfx-nampack-int-{label}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture_bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/nam")
            .join(name),
    )
    .unwrap()
}

fn make_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();
        for (name, data) in files {
            zw.start_file(*name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }
    buf.into_inner()
}

fn sine_samples() -> Arc<Vec<Arc<Sample>>> {
    let frames: Vec<f32> = (0..48000)
        .map(|i| (0.25 * (2.0 * std::f64::consts::PI * 220.0 * i as f64 / 48000.0).sin()) as f32)
        .collect();
    Arc::new(vec![Arc::new(Sample {
        name: "sine".into(),
        path: PathBuf::from("sine"),
        frames,
        source_rate: 48000,
        source_channels: 1,
    })])
}

/// エンジンで数ブロック回して出力の RMS と先頭サンプルのハッシュ的特徴を得る
fn render_rms(engine: &mut Engine, graph: &GraphStore, blocks: usize) -> Vec<f32> {
    let mut taps = graph.taps();
    // テスト前に過去の溜まりを空ける
    for t in taps.iter_mut() {
        while t.ring.pop().is_ok() {}
    }
    drop(taps);

    let mut out = Vec::new();
    for _ in 0..blocks {
        engine.render(MAX_BLOCK, None);
        let mut taps = graph.taps();
        for t in taps.iter_mut() {
            while let Ok(v) = t.ring.pop() {
                out.push(v);
            }
        }
    }
    out
}

fn rms(buf: &[f32]) -> f64 {
    if buf.is_empty() {
        return 0.0;
    }
    (buf.iter().map(|&x| (x as f64) * (x as f64)).sum::<f64>() / buf.len() as f64).sqrt()
}

fn diff_rms(a: &[f32], b: &[f32]) -> f64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    (a[..n]
        .iter()
        .zip(&b[..n])
        .map(|(&x, &y)| ((x - y) as f64).powi(2))
        .sum::<f64>()
        / n as f64)
        .sqrt()
}

#[test]
fn packs_with_varying_counts_select_switch_audio_save_and_restore() {
    let dir = TempDir::new("lifecycle");
    let bundled = dir.path().join("bundled");
    let extra = dir.path().join("extra");
    std::fs::create_dir_all(&bundled).unwrap();
    std::fs::create_dir_all(&extra).unwrap();

    // 既存の単体 NAM を同梱・追加それぞれに置く（保護されていることの確認）
    let lstm = fixture_bytes("lstm.nam");
    let wn = fixture_bytes("wavenet.nam");
    std::fs::write(bundled.join("base-bundled.nam"), &lstm).unwrap();
    std::fs::write(extra.join("my-standalone.nam"), &wn).unwrap();

    // 件数違いの ZIP（1 件・3 件・5 件）を取り込む
    let zip1 = make_zip(&[("only.nam", &lstm)]);
    let zip3 = make_zip(&[
        ("Amp3/01_clean.nam", &lstm),
        ("Amp3/02_crunch.nam", &wn),
        ("Amp3/03_lead.nam", &lstm),
    ]);
    let zip5 = make_zip(&[
        ("Pack5/v1.nam", &lstm),
        ("Pack5/v2.nam", &wn),
        ("Pack5/v3.nam", &lstm),
        ("Pack5/v4.nam", &wn),
        ("Pack5/v5.nam", &lstm),
    ]);

    let mut existing = HashSet::new();
    let p1 = import_nam_pack_zip(&extra, Some("One.zip"), &zip1, MAX_BLOCK, &existing)
        .unwrap()
        .pack;
    existing.insert(p1.id.clone());
    let p3 = import_nam_pack_zip(&extra, Some("Three.zip"), &zip3, MAX_BLOCK, &existing)
        .unwrap()
        .pack;
    existing.insert(p3.id.clone());
    let p5 = import_nam_pack_zip(&extra, Some("Five.zip"), &zip5, MAX_BLOCK, &existing)
        .unwrap()
        .pack;
    assert_eq!(p1.variants.len(), 1);
    assert_eq!(p3.variants.len(), 3);
    assert_eq!(p5.variants.len(), 5);

    // 起動相当: 単体 NAM とパックの両方が読まれ、カタログに出る
    let nams = load_nams(&bundled, &extra, MAX_BLOCK).unwrap();
    assert_eq!(nams.len(), 2);
    let nam_packs = load_nam_packs(&extra);
    assert_eq!(nam_packs.len(), 3);

    let res = Arc::new(Resources {
        nams,
        irs: vec![],
        nam_packs,
    });
    let catalog = res.catalog();
    assert!(catalog.iter().any(|p| p.id == "nam:base-bundled"));
    assert!(catalog.iter().any(|p| p.id == "nam:my-standalone"));
    let cat3 = catalog.iter().find(|p| p.id == p3.kind()).unwrap();
    assert_eq!(
        cat3.variants,
        vec!["01_clean.nam", "02_crunch.nam", "03_lead.nam"]
    );

    let graph_path = dir.path().join("library.json");
    let samples = sine_samples();
    let store = GraphStore::load(Some(&graph_path), res, samples.clone(), MAX_BLOCK).unwrap();
    let pack_node = store.add_node(&p3.kind(), 200.0, 200.0).unwrap();
    store.connect("n1", &pack_node).unwrap();
    store.connect(&pack_node, "n2").unwrap();
    store.set_bypass("n1", false).unwrap();

    let shared = Arc::new(Shared::new(store));
    let mut engine = Engine::new(shared.clone(), None);
    let g = &shared.graph;

    // バリアント 0（LSTM）の出力を記録
    let out0 = render_rms(&mut engine, g, 12);
    assert!(rms(&out0) > 1e-4, "バリアント 0 から音が出るべき");

    // 範囲外の値は末尾（2.0）へ丸められ、整数化される
    let clamped = g.set_param(&pack_node, "variant", 99.0).unwrap();
    assert_eq!(clamped, 2.0);
    // バリアント 1（WaveNet）へ切り替える
    let applied = g.set_param(&pack_node, "variant", 1.4).unwrap();
    assert_eq!(applied, 1.0);

    // 絞り・差し替え・復帰が終わるまで回す
    let _ = render_rms(&mut engine, g, 8);
    let out1 = render_rms(&mut engine, g, 12);
    assert!(rms(&out1) > 1e-4, "バリアント 1 から音が出るべき");
    assert!(
        diff_rms(&out0, &out1) > 1e-3,
        "異なる .nam モデルへ切り替えたら音が変わるべき"
    );

    // パッチを保存せずに再起動しても draft から復元する
    drop(engine);
    drop(shared);
    let nams = load_nams(&bundled, &extra, MAX_BLOCK).unwrap();
    let nam_packs = load_nam_packs(&extra);
    let res = Arc::new(Resources {
        nams,
        irs: vec![],
        nam_packs,
    });
    let reloaded = GraphStore::load(Some(&graph_path), res, samples.clone(), MAX_BLOCK).unwrap();
    let v = reloaded.view();
    let node_v = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == pack_node)
        .unwrap();
    assert_eq!(node_v["params"]["variant"], 1.0);

    // パッチ保存後も復元でき、シーン切替でもバリアントが切り替わる
    reloaded
        .live_op(LiveOp::SceneAdd {
            patch: "p1".to_string(),
        })
        .unwrap();
    let scene2_id = reloaded.live_view()["position"]["scene"]
        .as_str()
        .unwrap()
        .to_string();
    reloaded.set_param(&pack_node, "variant", 0.0).unwrap();
    reloaded
        .live_op(LiveOp::PatchSave {
            patch: "p1".to_string(),
        })
        .unwrap();

    // シーン 1（variant 1）とシーン 2（variant 0）を行き来して音が切り替わることを確かめる
    let shared = Arc::new(Shared::new(reloaded));
    let mut engine = Engine::new(shared.clone(), None);
    let g = &shared.graph;
    g.set_bypass("n1", false).unwrap();
    let _ = render_rms(&mut engine, g, 8);
    let scene2_out = render_rms(&mut engine, g, 12);

    g.live_op(LiveOp::GotoScene {
        scene: "s1".to_string(),
    })
    .unwrap();
    let _ = render_rms(&mut engine, g, 8);
    let scene1_out = render_rms(&mut engine, g, 12);
    assert!(
        diff_rms(&scene2_out, &scene1_out) > 1e-3,
        "シーン切替で NAM パックのモデルも切り替わるべき"
    );

    // 再起動後も保存済みシーン 2 の variant が維持される
    g.live_op(LiveOp::GotoScene { scene: scene2_id }).unwrap();
    g.live_op(LiveOp::PatchSave {
        patch: "p1".to_string(),
    })
    .unwrap();
    drop(engine);
    drop(shared);

    let res = Arc::new(Resources {
        nams: load_nams(&bundled, &extra, MAX_BLOCK).unwrap(),
        irs: vec![],
        nam_packs: load_nam_packs(&extra),
    });
    let final_store = GraphStore::load(Some(&graph_path), res, samples, MAX_BLOCK).unwrap();
    let v = final_store.view();
    let node_v = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == pack_node)
        .unwrap();
    assert_eq!(node_v["params"]["variant"], 0.0);
}

#[test]
fn scene_switch_failure_keeps_previous_variant_and_allows_retry() {
    let dir = TempDir::new("scene-fail");
    let extra = dir.path().join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    let lstm = fixture_bytes("lstm.nam");
    let wn = fixture_bytes("wavenet.nam");
    let zip = make_zip(&[("01.nam", &lstm), ("02.nam", &wn)]);
    let pack = import_nam_pack_zip(
        &extra,
        Some("RetryAmp.zip"),
        &zip,
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap()
    .pack;
    let pack_dir = pack.dir.clone();
    let kind = pack.kind();

    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![Arc::new(pack)],
    });
    let graph_path = dir.path().join("library.json");
    let store = GraphStore::load(Some(&graph_path), res, sine_samples(), MAX_BLOCK).unwrap();
    let node_id = store.add_node(&kind, 100.0, 100.0).unwrap();
    store
        .live_op(LiveOp::SceneAdd {
            patch: "p1".to_string(),
        })
        .unwrap();
    let scene2_id = store.live_view()["position"]["scene"]
        .as_str()
        .unwrap()
        .to_string();
    store.set_param(&node_id, "variant", 1.0).unwrap();
    store
        .live_op(LiveOp::PatchSave {
            patch: "p1".to_string(),
        })
        .unwrap();

    // シーン 1（variant 0）に戻してから保存し、0001.nam を壊して再起動相当の読み込みにする
    store
        .live_op(LiveOp::GotoScene {
            scene: "s1".to_string(),
        })
        .unwrap();
    store
        .live_op(LiveOp::PatchSave {
            patch: "p1".to_string(),
        })
        .unwrap();
    drop(store);

    std::fs::write(pack_dir.join("0001.nam"), "{broken").unwrap();
    let reloaded_res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: load_nam_packs(&extra),
    });
    let store =
        GraphStore::load(Some(&graph_path), reloaded_res, sine_samples(), MAX_BLOCK).unwrap();

    // シーン 2（variant 1）へ切り替えると失敗し、位置も variant もシーン 1 のまま守られる
    assert!(
        store
            .live_op(LiveOp::GotoScene {
                scene: scene2_id.clone()
            })
            .is_err()
    );
    assert_eq!(store.live_view()["position"]["scene"], "s1");
    let v = store.view();
    let n = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == node_id)
        .unwrap();
    assert_eq!(n["params"]["variant"], 0.0);

    // 失敗後に同じ機材の input_db を変えても、シーン 2 に保存済みの variant=1 は上書きされない
    store.set_param(&node_id, "input_db", 3.0).unwrap();
    store
        .live_op(LiveOp::PatchSave {
            patch: "p1".to_string(),
        })
        .unwrap();

    // ファイルを戻すとシーン 2 の保存済み variant=1 がそのまま開き、音も切り替わる
    std::fs::write(pack_dir.join("0001.nam"), &wn).unwrap();
    store
        .live_op(LiveOp::GotoScene { scene: scene2_id })
        .unwrap();
    let v = store.view();
    let n = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == node_id)
        .unwrap();
    assert_eq!(n["params"]["variant"], 1.0);
}

#[test]
fn failed_dsp_surfaces_error_and_allows_reloading_same_variant_index() {
    let dir = TempDir::new("failed-dsp-same");
    let extra = dir.path().join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    let lstm = fixture_bytes("lstm.nam");
    let wn = fixture_bytes("wavenet.nam");
    let zip = make_zip(&[("01.nam", &lstm), ("02.nam", &wn)]);
    let pack = import_nam_pack_zip(
        &extra,
        Some("SameRetry.zip"),
        &zip,
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap()
    .pack;
    let pack_dir = pack.dir.clone();
    let kind = pack.kind();

    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![Arc::new(pack)],
    });
    let graph_path = dir.path().join("library.json");
    let store = GraphStore::load(Some(&graph_path), res, sine_samples(), MAX_BLOCK).unwrap();
    let node_id = store.add_node(&kind, 100.0, 100.0).unwrap();
    store.connect("n1", &node_id).unwrap();
    store.connect(&node_id, "n2").unwrap();
    store.set_bypass("n1", false).unwrap();
    store.set_param(&node_id, "variant", 1.0).unwrap();
    store
        .live_op(LiveOp::PatchSave {
            patch: "p1".to_string(),
        })
        .unwrap();
    drop(store);

    // 選択中の 0001.nam を壊して起動（build_rig）する
    std::fs::write(pack_dir.join("0001.nam"), "{broken").unwrap();
    let reloaded_res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: load_nam_packs(&extra),
    });
    let store =
        GraphStore::load(Some(&graph_path), reloaded_res, sine_samples(), MAX_BLOCK).unwrap();
    let shared = Arc::new(Shared::new(store));
    let mut engine = Engine::new(shared.clone(), None);
    let g = &shared.graph;

    // 画面へ送る view() に dsp_error が乗り、音は Missing で無音になる
    let v = g.view();
    let n = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == node_id)
        .unwrap();
    assert_eq!(n["params"]["variant"], 1.0);
    assert!(
        n["dsp_error"].as_str().is_some_and(|s| !s.is_empty()),
        "読み込み失敗時は view() に dsp_error を載せるべき"
    );
    let silent = render_rms(&mut engine, g, 8);
    assert!(rms(&silent) < 1e-6, "壊れたモデルでは無音になるべき");

    // ファイルを直してから同じバリアント番号（1 -> 1）を選び直すと読み直しが走り、エラーが消えて音が出る
    std::fs::write(pack_dir.join("0001.nam"), &wn).unwrap();
    assert_eq!(g.set_param(&node_id, "variant", 1.0).unwrap(), 1.0);
    let v_after = g.view();
    let n_after = v_after["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == node_id)
        .unwrap();
    assert!(n_after.get("dsp_error").is_none());
    let _ = render_rms(&mut engine, g, 8);
    let recovered = render_rms(&mut engine, g, 12);
    assert!(
        rms(&recovered) > 1e-4,
        "同じ番号の再選択で読み直されて音が出るべき"
    );
}

#[test]
fn add_node_rejects_pack_when_initial_variant_is_broken() {
    let dir = TempDir::new("add-broken");
    let extra = dir.path().join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    let lstm = fixture_bytes("lstm.nam");
    let zip = make_zip(&[("01.nam", &lstm)]);
    let pack = import_nam_pack_zip(
        &extra,
        Some("BrokenFirst.zip"),
        &zip,
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap()
    .pack;
    let pack_dir = pack.dir.clone();
    let kind = pack.kind();
    std::fs::write(pack_dir.join("0000.nam"), "{broken").unwrap();

    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: load_nam_packs(&extra),
    });
    let store = GraphStore::load(None, res, sine_samples(), MAX_BLOCK).unwrap();
    let err = store.add_node(&kind, 100.0, 100.0).unwrap_err();
    assert!(
        err.to_string().contains("読み込めませんでした"),
        "got: {err}"
    );
    let v = store.view();
    assert!(
        !v["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["kind"] == kind),
        "追加に失敗した機材が配線に残ってはいけない"
    );
}

#[test]
fn background_preload_warms_other_scene_variant_after_build_rig() {
    let dir = TempDir::new("preload");
    let extra = dir.path().join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    let lstm = fixture_bytes("lstm.nam");
    let wn = fixture_bytes("wavenet.nam");
    let zip = make_zip(&[("01.nam", &lstm), ("02.nam", &wn)]);
    let pack = import_nam_pack_zip(
        &extra,
        Some("PreloadAmp.zip"),
        &zip,
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap()
    .pack;
    let kind = pack.kind();
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![Arc::new(pack)],
    });
    let graph_path = dir.path().join("library.json");
    let store = GraphStore::load(Some(&graph_path), res, sine_samples(), MAX_BLOCK).unwrap();
    let node_id = store.add_node(&kind, 100.0, 100.0).unwrap();
    store
        .live_op(LiveOp::SceneAdd {
            patch: "p1".to_string(),
        })
        .unwrap();
    store.set_param(&node_id, "variant", 1.0).unwrap();
    store
        .live_op(LiveOp::GotoScene {
            scene: "s1".to_string(),
        })
        .unwrap();
    store
        .live_op(LiveOp::PatchSave {
            patch: "p1".to_string(),
        })
        .unwrap();
    drop(store);

    // 新規ロード直後はまだ 0 も 1 も未キャッシュ
    let reloaded_packs = load_nam_packs(&extra);
    let pack_arc = reloaded_packs[0].clone();
    assert!(!pack_arc.is_cached(0));
    assert!(!pack_arc.is_cached(1));
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: reloaded_packs,
    });
    let store = GraphStore::load(Some(&graph_path), res, sine_samples(), MAX_BLOCK).unwrap();
    let shared = Arc::new(Shared::new(store));
    let _engine = Engine::new(shared, None);

    // 現在のシーン（variant 0）は同期で済み、他シーン（variant 1）は裏で先読みされる
    assert!(pack_arc.is_cached(0));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !pack_arc.is_cached(1) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        pack_arc.is_cached(1),
        "他シーンのバリアントが先読みされるべき"
    );
}

#[test]
fn missing_nam_pack_does_not_panic_on_startup_or_scene_switch() {
    let dir = TempDir::new("missing-pack");
    let extra = dir.path().join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    let lstm = fixture_bytes("lstm.nam");
    let zip = make_zip(&[("01.nam", &lstm), ("02.nam", &lstm)]);
    let pack = import_nam_pack_zip(
        &extra,
        Some("Vanishing.zip"),
        &zip,
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap()
    .pack;
    let kind = pack.kind();
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![Arc::new(pack)],
    });
    let graph_path = dir.path().join("library.json");
    let store = GraphStore::load(Some(&graph_path), res, sine_samples(), MAX_BLOCK).unwrap();
    let node_id = store.add_node(&kind, 100.0, 100.0).unwrap();
    store
        .live_op(LiveOp::SceneAdd {
            patch: "p1".to_string(),
        })
        .unwrap();
    let scene2 = store.live_view()["position"]["scene"]
        .as_str()
        .unwrap()
        .to_string();
    store.set_param(&node_id, "variant", 1.0).unwrap();
    store
        .live_op(LiveOp::GotoScene {
            scene: "s1".to_string(),
        })
        .unwrap();
    store
        .live_op(LiveOp::PatchSave {
            patch: "p1".to_string(),
        })
        .unwrap();
    drop(store);

    // パックが無い状態で起動・シーン切替しても panic しない
    let empty_res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![],
    });
    let store = GraphStore::load(Some(&graph_path), empty_res, sine_samples(), MAX_BLOCK).unwrap();
    let shared = Arc::new(Shared::new(store));
    let _engine = Engine::new(shared.clone(), None);
    shared
        .graph
        .live_op(LiveOp::GotoScene { scene: scene2 })
        .unwrap();
    let v = shared.graph.view();
    let n = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == node_id)
        .unwrap();
    assert_eq!(n["missing"], true);
}

#[test]
fn remove_scene_keeps_current_scene_when_neighbor_variant_fails_to_load() {
    let dir = TempDir::new("remove-scene-fail");
    let extra = dir.path().join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    let lstm = fixture_bytes("lstm.nam");
    let wn = fixture_bytes("wavenet.nam");
    let zip = make_zip(&[("01.nam", &lstm), ("02.nam", &wn)]);
    let pack = import_nam_pack_zip(
        &extra,
        Some("DeleteSceneAmp.zip"),
        &zip,
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap()
    .pack;
    let pack_dir = pack.dir.clone();
    let kind = pack.kind();
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![Arc::new(pack)],
    });
    let graph_path = dir.path().join("library.json");
    let store = GraphStore::load(Some(&graph_path), res, sine_samples(), MAX_BLOCK).unwrap();
    let node_id = store.add_node(&kind, 100.0, 100.0).unwrap();
    // シーン 1 は variant 1（壊す側）、シーン 2 は variant 0（今いる側）にする
    store.set_param(&node_id, "variant", 1.0).unwrap();
    store
        .live_op(LiveOp::SceneAdd {
            patch: "p1".to_string(),
        })
        .unwrap();
    let scene2 = store.live_view()["position"]["scene"]
        .as_str()
        .unwrap()
        .to_string();
    store.set_param(&node_id, "variant", 0.0).unwrap();
    store
        .live_op(LiveOp::PatchSave {
            patch: "p1".to_string(),
        })
        .unwrap();
    drop(store);

    std::fs::write(pack_dir.join("0001.nam"), "{broken").unwrap();
    let reloaded_res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: load_nam_packs(&extra),
    });
    let store =
        GraphStore::load(Some(&graph_path), reloaded_res, sine_samples(), MAX_BLOCK).unwrap();

    assert!(
        store
            .live_op(LiveOp::SceneRemove { id: scene2.clone() })
            .is_err()
    );
    let live = store.live_view();
    assert_eq!(live["position"]["scene"], scene2);
    let scenes = live["patches"][0]["scenes"].as_array().unwrap();
    assert_eq!(scenes.len(), 2, "移動に失敗したらシーンも削除しないべき");
    assert!(scenes.iter().any(|s| s["id"] == scene2));
}

#[test]
fn same_variant_dsp_error_does_not_block_scene_switch() {
    let dir = TempDir::new("same-err-switch");
    let extra = dir.path().join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    let lstm = fixture_bytes("lstm.nam");
    let wn = fixture_bytes("wavenet.nam");
    let zip = make_zip(&[("01.nam", &lstm), ("02.nam", &wn)]);
    let pack = import_nam_pack_zip(
        &extra,
        Some("SameErrAmp.zip"),
        &zip,
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap()
    .pack;
    let pack_dir = pack.dir.clone();
    let kind = pack.kind();
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![Arc::new(pack)],
    });
    let graph_path = dir.path().join("library.json");
    let store = GraphStore::load(Some(&graph_path), res, sine_samples(), MAX_BLOCK).unwrap();
    let node_id = store.add_node(&kind, 100.0, 100.0).unwrap();
    store.set_param(&node_id, "variant", 1.0).unwrap();
    store
        .live_op(LiveOp::SceneAdd {
            patch: "p1".to_string(),
        })
        .unwrap();
    let scene2 = store.live_view()["position"]["scene"]
        .as_str()
        .unwrap()
        .to_string();
    store.set_param(&node_id, "input_db", 4.0).unwrap();
    store
        .live_op(LiveOp::GotoScene {
            scene: "s1".to_string(),
        })
        .unwrap();
    store
        .live_op(LiveOp::PatchSave {
            patch: "p1".to_string(),
        })
        .unwrap();
    drop(store);

    // 両シーンとも variant=1 の状態で 0001.nam が壊れていても、シーン 2 へ切り替えられる
    std::fs::write(pack_dir.join("0001.nam"), "{broken").unwrap();
    let reloaded_res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: load_nam_packs(&extra),
    });
    let store =
        GraphStore::load(Some(&graph_path), reloaded_res, sine_samples(), MAX_BLOCK).unwrap();
    let shared = Arc::new(Shared::new(store));
    let _engine = Engine::new(shared.clone(), None);
    assert!(shared.graph.has_dsp_error(&node_id));

    shared
        .graph
        .live_op(LiveOp::GotoScene {
            scene: scene2.clone(),
        })
        .unwrap();
    assert_eq!(shared.graph.live_view()["position"]["scene"], scene2);
    assert_eq!(shared.graph.param_value(&node_id, "input_db"), Some(4.0));
}

#[test]
fn build_rig_serializes_concurrent_patch_switch_without_silence() {
    let dir = TempDir::new("build-rig-race");
    let extra = dir.path().join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    let wn = fixture_bytes("wavenet.nam");
    let zip = make_zip(&[("01.nam", &wn)]);
    let pack = import_nam_pack_zip(
        &extra,
        Some("HeavyAmp.zip"),
        &zip,
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap()
    .pack;
    let kind = pack.kind();
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![Arc::new(pack)],
    });
    let store = GraphStore::load(None, res, sine_samples(), MAX_BLOCK).unwrap();
    let p1_amp = store.add_node(&kind, 100.0, 100.0).unwrap();
    store.connect("n1", &p1_amp).unwrap();
    store.connect(&p1_amp, "n2").unwrap();
    store.set_bypass("n1", false).unwrap();
    store
        .live_op(LiveOp::PatchSave {
            patch: "p1".to_string(),
        })
        .unwrap();

    // パッチ 2 を作って直結（WAV 入力 -> 出力）にしておく
    store
        .live_op(LiveOp::PatchAdd {
            name: "Patch 2".to_string(),
            from: None,
            setlist: None,
        })
        .unwrap();
    let p2_id = store.live_view()["patches"][1]["id"]
        .as_str()
        .unwrap()
        .to_string();
    store
        .live_op(LiveOp::GotoPatch {
            patch: p2_id.clone(),
        })
        .unwrap();
    let p2_nodes = store.view()["nodes"].as_array().unwrap().clone();
    let p2_in = p2_nodes.iter().find(|n| n["kind"] == "input").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let p2_out = p2_nodes.iter().find(|n| n["kind"] == "output").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    store.connect(&p2_in, &p2_out).unwrap();
    store.set_bypass(&p2_in, false).unwrap();
    store
        .live_op(LiveOp::PatchSave {
            patch: p2_id.clone(),
        })
        .unwrap();

    // パッチ 1 に戻し、build_rig 構築中に別スレッドでパッチ 2 へ切り替えても無音にならない
    store
        .live_op(LiveOp::GotoPatch {
            patch: "p1".to_string(),
        })
        .unwrap();
    let shared = Arc::new(Shared::new(store));
    for _ in 0..5 {
        let s1 = shared.clone();
        let s2 = shared.clone();
        let target = p2_id.clone();
        let t_build = std::thread::spawn(move || Engine::new(s1, None));
        let t_switch = std::thread::spawn(move || {
            s2.graph
                .live_op(LiveOp::GotoPatch { patch: target })
                .unwrap();
        });
        let mut engine = t_build.join().unwrap();
        t_switch.join().unwrap();
        let out = render_rms(&mut engine, &shared.graph, 12);
        assert!(
            rms(&out) > 1e-3,
            "build_rig 中のパッチ切替が失われて無音になった"
        );
        shared
            .graph
            .live_op(LiveOp::GotoPatch {
                patch: "p1".to_string(),
            })
            .unwrap();
    }
}

#[test]
fn foot_action_rejects_nampack_variant_param() {
    use vertfx::control::library::FootAction;

    let dir = TempDir::new("foot-reject-variant");
    let extra = dir.path().join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    let lstm = fixture_bytes("lstm.nam");
    let wn = fixture_bytes("wavenet.nam");
    let zip = make_zip(&[("01.nam", &lstm), ("02.nam", &wn)]);
    let pack = import_nam_pack_zip(
        &extra,
        Some("FootAmp.zip"),
        &zip,
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap()
    .pack;
    let kind = pack.kind();
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![Arc::new(pack)],
    });
    let store = GraphStore::load(None, res, sine_samples(), MAX_BLOCK).unwrap();
    let node_id = store.add_node(&kind, 100.0, 100.0).unwrap();
    let err = store
        .run_action(
            &FootAction::Node {
                node: node_id.clone(),
                param: "variant".to_string(),
            },
            None,
            std::time::Instant::now(),
        )
        .unwrap_err();
    assert!(err.to_string().contains("割り当てられません"), "got: {err}");
    assert_eq!(store.param_value(&node_id, "variant"), Some(0.0));
}

#[test]
fn readding_missing_nam_pack_repairs_nodes_and_avoids_panic_on_scene_and_params() {
    let dir = TempDir::new("readd-missing-pack");
    let extra = dir.path().join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    let lstm = fixture_bytes("lstm.nam");
    let wn = fixture_bytes("wavenet.nam");
    let zip = make_zip(&[("01.nam", &lstm), ("02.nam", &wn)]);
    let pack = import_nam_pack_zip(
        &extra,
        Some("Vanishing.zip"),
        &zip,
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap()
    .pack;
    let kind = pack.kind();
    let pack_dir = pack.dir.clone();
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![Arc::new(pack)],
    });
    let graph_path = dir.path().join("library.json");
    let store = GraphStore::load(Some(&graph_path), res, sine_samples(), MAX_BLOCK).unwrap();
    let node_id = store.add_node(&kind, 100.0, 100.0).unwrap();
    store.connect("n1", &node_id).unwrap();
    store.connect(&node_id, "n2").unwrap();
    store.set_bypass("n1", false).unwrap();
    store
        .live_op(LiveOp::SceneAdd {
            patch: "p1".to_string(),
        })
        .unwrap();
    let scene2 = store.live_view()["position"]["scene"]
        .as_str()
        .unwrap()
        .to_string();
    store.set_param(&node_id, "variant", 1.0).unwrap();
    store
        .live_op(LiveOp::GotoScene {
            scene: "s1".to_string(),
        })
        .unwrap();
    store
        .live_op(LiveOp::PatchSave {
            patch: "p1".to_string(),
        })
        .unwrap();
    drop(store);

    // ディレクトリごと消して欠落状態で起動する（missing=true、shared.len()==0）
    std::fs::remove_dir_all(&pack_dir).unwrap();
    let empty_res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![],
    });
    let store = GraphStore::load(Some(&graph_path), empty_res, sine_samples(), MAX_BLOCK).unwrap();
    let shared = Arc::new(Shared::new(store));
    let mut engine = Engine::new(shared.clone(), None);
    let g = &shared.graph;
    let silent = render_rms(&mut engine, g, 8);
    assert!(rms(&silent) < 1e-6, "欠落中は無音のはず");

    // 同じ名前・同じ ID の ZIP を再追加しても panic せず、ノード・シーン・音声が復旧する
    let readded = import_nam_pack_zip(
        &extra,
        Some("Vanishing.zip"),
        &zip,
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap()
    .pack;
    assert_eq!(readded.kind(), kind);
    g.add_nam_pack(readded);

    let v = g.view();
    let n = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == node_id)
        .unwrap();
    assert_ne!(n["missing"], true, "再追加後は missing が解除されるべき");
    let _ = render_rms(&mut engine, g, 8);
    let recovered = render_rms(&mut engine, g, 12);
    assert!(rms(&recovered) > 1e-4, "再追加後は音が出るべき");

    // シーン切替・variant 変更・input_db 変更のどれも panic せず反映される
    g.live_op(LiveOp::GotoScene { scene: scene2 }).unwrap();
    assert_eq!(g.param_value(&node_id, "variant"), Some(1.0));
    assert_eq!(g.set_param(&node_id, "variant", 0.0).unwrap(), 0.0);
    assert_eq!(g.set_param(&node_id, "input_db", 2.0).unwrap(), 2.0);
    let _ = render_rms(&mut engine, g, 8);
    let after_switch = render_rms(&mut engine, g, 12);
    assert!(rms(&after_switch) > 1e-4);

    // 少ない件数の ZIP で同 ID を差し替えても、保存済み variant が範囲内へ丸められて panic しない
    let zip1 = make_zip(&[("only.nam", &lstm)]);
    std::fs::remove_dir_all(&pack_dir).unwrap();
    let smaller = import_nam_pack_zip(
        &extra,
        Some("Vanishing.zip"),
        &zip1,
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap()
    .pack;
    assert_eq!(smaller.kind(), kind);
    g.add_nam_pack(smaller);
    g.live_op(LiveOp::GotoScene {
        scene: "s1".to_string(),
    })
    .unwrap();
    assert_eq!(g.param_value(&node_id, "variant"), Some(0.0));
}
