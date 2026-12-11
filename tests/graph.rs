//! 配線（グラフ）の操作と、それに沿った音の流れを確かめる。

use std::sync::Arc;

use vertfx::dsp::convolver::Ir;
use vertfx::dsp::nodes::Resources;
use vertfx::engine::MAX_BLOCK;
use vertfx::graph::GraphStore;
use vertfx::rig::Rig;

fn store(path: Option<&std::path::Path>) -> GraphStore {
    let h: Vec<f64> = (0..300).map(|i| if i == 0 { 1.0 } else { 0.0 }).collect();
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![Arc::new(Ir::from_samples("x", &h, 48000.0).unwrap())],
    });
    GraphStore::load(path, res, MAX_BLOCK).unwrap()
}

/// 375Hz の正弦波（0.1V。周期が IR の遅れ 128 サンプルと同じで、並列に足しても打ち消し合わない）を secs 秒流し、最後の 0.1 秒の出力を返す
fn run(rig: &mut Rig, secs: f64) -> Vec<f32> {
    let n = (secs * 48000.0) as usize;
    let x: Vec<f32> = (0..n)
        .map(|i| (0.1 * (2.0 * std::f64::consts::PI * 375.0 * i as f64 / 48000.0).sin()) as f32)
        .collect();
    let mut y = vec![0f32; n];
    for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
        rig.process(Some(xi), yi);
    }
    y[n - 4800..].to_vec()
}

fn rms(v: &[f32]) -> f64 {
    (v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
}

#[test]
fn starts_with_only_input_and_output_and_is_silent() {
    let g = store(None);
    let v = g.view();
    assert_eq!(v["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(v["cables"].as_array().unwrap().len(), 0);
    let mut rig = g.build_rig(None);
    assert!(rms(&run(&mut rig, 0.3)) < 1e-9);
}

#[test]
fn cables_route_the_signal() {
    let g = store(None);
    let mut rig = g.build_rig(None);
    // 入力から出力へ直結すると、入力がそのまま出る（0.1V の正弦波の RMS は 0.0707）
    let c = g.connect("in", "out").unwrap();
    let direct = rms(&run(&mut rig, 0.3));
    assert!((direct - 0.0707).abs() < 0.001, "直結 {direct}");
    // 同じ信号を IR（素通しのインパルス）経由でも足すと、2 倍になる
    let ir = g.add_node("ir:x", 100.0, 0.0).unwrap();
    g.connect("in", &ir).unwrap();
    g.connect(&ir, "out").unwrap();
    let both = rms(&run(&mut rig, 0.3));
    assert!(both > 1.5 * direct, "並列 {both}");
    // 直結を外し、IR を OFF（バイパス）にすると、また 1 倍に戻る
    g.disconnect(&c).unwrap();
    g.set_bypass(&ir, true).unwrap();
    let bypassed = rms(&run(&mut rig, 0.3));
    assert!((bypassed - direct).abs() < 0.002, "バイパス {bypassed}");
    // ノードを消すと無音になる
    g.remove_node(&ir).unwrap();
    assert!(rms(&run(&mut rig, 0.3)) < 1e-9);
    // マスターで絞れる
    g.connect("in", "out").unwrap();
    g.set_param("out", "master_db", -6.0).unwrap();
    let quiet = rms(&run(&mut rig, 0.3));
    assert!((quiet / direct - 0.501).abs() < 0.01, "マスター {quiet}");
}

#[test]
fn rejects_bad_cables() {
    let g = store(None);
    let a = g.add_node("bd2", 0.0, 0.0).unwrap();
    let b = g.add_node("cab_eq", 0.0, 0.0).unwrap();
    g.connect(&a, &b).unwrap();
    assert!(g.connect(&b, &a).is_err(), "ループ");
    assert!(g.connect(&a, &a).is_err(), "自分自身");
    assert!(g.connect(&a, &b).is_err(), "重複");
    assert!(g.connect("out", &a).is_err(), "出力から出す");
    assert!(g.connect(&a, "in").is_err(), "入力へ入れる");
    assert!(g.remove_node("in").is_err());
    assert!(g.add_node("output", 0.0, 0.0).is_err());
    assert!(g.add_node("nam:none", 0.0, 0.0).is_err());
    assert!(g.set_param(&a, "nope", 1.0).is_err());
    assert_eq!(g.set_param(&a, "gain", 5.0).unwrap(), 1.0, "範囲に丸める");
}

#[test]
fn saves_and_loads() {
    let dir = std::env::temp_dir().join(format!("vertfx-graph-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("graph.json");
    let _ = std::fs::remove_file(&path);
    {
        let g = store(Some(&path));
        let a = g.add_node("bd2", 120.0, 80.0).unwrap();
        g.connect("in", &a).unwrap();
        g.connect(&a, "out").unwrap();
        g.set_param(&a, "gain", 0.8).unwrap();
        g.set_bypass(&a, true).unwrap();
        g.move_node("out", 700.0, 90.0).unwrap();
    }
    let g = store(Some(&path));
    let v = g.view();
    let nodes = v["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 3);
    let bd2 = nodes.iter().find(|n| n["kind"] == "bd2").unwrap();
    assert_eq!(bd2["params"]["gain"], 0.8);
    assert_eq!(bd2["bypass"], true);
    assert_eq!(bd2["x"], 120.0);
    let out = nodes.iter().find(|n| n["id"] == "out").unwrap();
    assert_eq!(out["x"], 700.0);
    assert_eq!(v["cables"].as_array().unwrap().len(), 2);
    // 新しく置くノードの id が、読み込んだものと重ならない
    let b = g.add_node("cab_eq", 0.0, 0.0).unwrap();
    assert!(nodes.iter().all(|n| n["id"] != b.as_str()));
    let _ = std::fs::remove_dir_all(&dir);
}
