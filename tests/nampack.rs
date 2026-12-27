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

    let graph_path = dir.path().join("graph.json");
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
    let graph_path = dir.path().join("graph.json");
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

    // シーン 2（variant 1）へ切り替えると失敗し、variant は 0 のまま表示と音が一致する
    assert!(
        store
            .live_op(LiveOp::GotoScene { scene: scene2_id })
            .is_err()
    );
    let v = store.view();
    let n = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == node_id)
        .unwrap();
    assert_eq!(n["params"]["variant"], 0.0);

    // ファイルを戻して同じバリアント 1 を再選択すると成功する
    std::fs::write(pack_dir.join("0001.nam"), &wn).unwrap();
    assert_eq!(store.set_param(&node_id, "variant", 1.0).unwrap(), 1.0);
}
