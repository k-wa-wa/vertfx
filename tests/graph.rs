//! 配線（グラフ）の操作と、それに沿った音の流れを確かめる。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use vertfx::assets::wav::Sample;
use vertfx::control::{CableSpec, GraphStore, NodeLink};
use vertfx::nodes::Resources;
use vertfx::realtime::MAX_BLOCK;
use vertfx::realtime::rig::{Capture, Rig};
use vertfx_dsp::core::convolver::Ir;

const FS: f64 = 48000.0;
/// 0.1V の正弦波の RMS
const SINE_RMS: f64 = 0.0707;

/// 375Hz の正弦波（周期が IR の遅れ 128 サンプルと同じで、並列に足しても打ち消し合わない）
fn sine(amp: f64, i: usize) -> f32 {
    (amp * (2.0 * std::f64::consts::PI * 375.0 * i as f64 / FS).sin()) as f32
}

fn store(path: Option<&std::path::Path>) -> GraphStore {
    let h: Vec<f64> = (0..300).map(|i| if i == 0 { 1.0 } else { 0.0 }).collect();
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![Arc::new(Ir::from_samples("x", &h, FS).unwrap())],
        nam_packs: vec![],
    });
    // 0.1V と 0.05V の正弦波（10 秒。テストの間にループの継ぎ目に来ない）
    let samples = [("loud", 0.1), ("soft", 0.05)]
        .iter()
        .map(|(name, amp)| {
            Arc::new(Sample {
                name: name.to_string(),
                path: PathBuf::from(name),
                frames: (0..480_000).map(|i| sine(*amp, i)).collect(),
                source_rate: 48000,
                source_channels: 1,
            })
        })
        .collect();
    GraphStore::load(path, res, Arc::new(samples), MAX_BLOCK).unwrap()
}

/// secs 秒回し、ブラウザ出力ごとに最後の 0.1 秒の音を返す
fn run(g: &GraphStore, rig: &mut Rig, secs: f64) -> HashMap<String, Vec<f32>> {
    let n = (secs * FS) as usize;
    let mut got: HashMap<String, Vec<f32>> = HashMap::new();
    for _ in 0..n / 256 {
        rig.process(256, None);
        for t in g.taps().iter_mut() {
            let k = t.ring.slots();
            let c = t.ring.read_chunk(k).unwrap();
            let (a, b) = c.as_slices();
            got.entry(t.id.clone())
                .or_default()
                .extend(a.iter().chain(b));
            c.commit_all();
        }
    }
    got.into_iter()
        .map(|(id, v)| (id, v[v.len() - 4800..].to_vec()))
        .collect()
}

fn rms(v: &[f32]) -> f64 {
    (v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
}

/// 最初の配線の、WAV の入力とブラウザの出力
const IN: &str = "n1";
const OUT: &str = "n2";

#[test]
fn starts_with_unconnected_input_and_output_and_is_silent() {
    let g = store(None);
    let v = g.view();
    let nodes = v["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0]["kind"], "input");
    assert_eq!(nodes[0]["port"], "wav");
    assert_eq!(nodes[0]["sample"], "loud");
    assert_eq!(nodes[1]["kind"], "output");
    assert_eq!(nodes[1]["port"], "browser");
    assert_eq!(v["cables"].as_array().unwrap().len(), 0);
    let mut rig = g.build_rig(None);
    g.set_bypass(IN, false).unwrap();
    assert!(rms(&run(&g, &mut rig, 0.3)[OUT]) < 1e-9);
    // つないでいなくても、入力のメーターと再生位置は動く
    let m = g.take_meters();
    assert!(m[IN]["peak_db"].as_f64().unwrap() > -21.0);
    assert!(m[IN]["position"].as_f64().unwrap() > 0.2);
}

#[test]
fn cables_route_the_signal() {
    let g = store(None);
    let mut rig = g.build_rig(None);
    g.set_bypass(IN, false).unwrap();
    // 入力から出力へ直結すると、入力がそのまま出る
    let c = g.connect(IN, OUT).unwrap();
    let direct = rms(&run(&g, &mut rig, 0.3)[OUT]);
    assert!((direct - SINE_RMS).abs() < 0.001, "直結 {direct}");
    // 同じ信号を IR（素通しのインパルス）経由でも足すと、2 倍になる
    let ir = g.add_node("ir:x", 100.0, 0.0).unwrap();
    g.connect(IN, &ir).unwrap();
    g.connect(&ir, OUT).unwrap();
    let both = rms(&run(&g, &mut rig, 0.3)[OUT]);
    assert!(both > 1.5 * direct, "並列 {both}");
    // 直結を外し、IR を OFF（バイパス）にすると、また 1 倍に戻る
    g.disconnect(&c).unwrap();
    g.set_bypass(&ir, true).unwrap();
    let bypassed = rms(&run(&g, &mut rig, 0.3)[OUT]);
    assert!((bypassed - direct).abs() < 0.002, "バイパス {bypassed}");
    // ノードを消すと無音になる
    g.remove_node(&ir).unwrap();
    assert!(rms(&run(&g, &mut rig, 0.3)[OUT]) < 1e-9);
    // マスターで絞れる
    g.connect(IN, OUT).unwrap();
    g.set_param(OUT, "master_db", -6.0).unwrap();
    let quiet = rms(&run(&g, &mut rig, 0.3)[OUT]);
    assert!((quiet / direct - 0.501).abs() < 0.01, "マスター {quiet}");
    // 止めると無音になる
    g.set_bypass(IN, true).unwrap();
    assert!(rms(&run(&g, &mut rig, 0.3)[OUT]) < 1e-9);
}

#[test]
fn several_inputs_and_outputs() {
    let g = store(None);
    let mut rig = g.build_rig(None);
    // 2 つ目の WAV の入力（0.05V）と、2 つ目のブラウザ出力を置く
    let in2 = g.add_node("input", 0.0, 300.0).unwrap();
    g.set_sample(&in2, 1).unwrap();
    g.set_bypass(&in2, false).unwrap();
    let out2 = g.add_node("output", 900.0, 300.0).unwrap();
    g.set_bypass(IN, false).unwrap();
    // 1 つ目の出力には両方を足し、2 つ目の出力には 2 つ目の入力だけを送る
    g.connect(IN, OUT).unwrap();
    g.connect(&in2, OUT).unwrap();
    g.connect(&in2, &out2).unwrap();
    let got = run(&g, &mut rig, 0.3);
    let (a, b) = (rms(&got[OUT]), rms(&got[&out2]));
    assert!((a - SINE_RMS * 1.5).abs() < 0.002, "足した出力 {a}");
    assert!((b - SINE_RMS * 0.5).abs() < 0.002, "2 つ目の出力 {b}");
    assert_eq!(g.browser_outputs(), vec![OUT.to_string(), out2.clone()]);
    // 片方だけ止められる
    g.set_bypass(IN, true).unwrap();
    let a = rms(&run(&g, &mut rig, 0.3)[OUT]);
    assert!((a - SINE_RMS * 0.5).abs() < 0.002, "片方を止めた {a}");
    // 出力ノードを消すと、その受け口も無くなる
    g.remove_node(&out2).unwrap();
    assert!(g.taps().iter().all(|t| t.id != out2));
}

#[test]
fn interface_channels() {
    let g = store(None);
    // 2 チャンネルのインターフェース。入力 2 に 0.1V の正弦波、入力 1 は無音
    let (mut prod, cons) = rtrb::RingBuffer::new(48000 * 2);
    let mut rig = g.build_rig(Some(Capture {
        ring: cons,
        channels: 2,
    }));
    let dev_in = g.add_node("input", 0.0, 300.0).unwrap();
    g.set_port(&dev_in, "ch:2@device:x").unwrap();
    g.set_port(OUT, "ch:1@device:x").unwrap();
    g.connect(&dev_in, OUT).unwrap();
    let mut out = vec![0f32; 256 * 2];
    let mut last = Vec::new();
    for b in 0..60 {
        for i in 0..256 {
            prod.push(0.0).unwrap();
            prod.push(sine(0.1, b * 256 + i)).unwrap();
        }
        out.fill(0.0);
        let m = rig.process(256, Some((&mut out, 2)));
        assert_eq!(m.input_underruns, 0);
        last.extend_from_slice(&out);
    }
    let tail = &last[last.len() - 9600..];
    let ch1: Vec<f32> = tail.iter().step_by(2).copied().collect();
    let ch2: Vec<f32> = tail.iter().skip(1).step_by(2).copied().collect();
    assert!((rms(&ch1) - SINE_RMS).abs() < 0.001, "出力 1 {}", rms(&ch1));
    assert!(rms(&ch2) < 1e-9, "出力 2 は無音");
    // ブラウザへは配らない
    assert!(g.taps().iter().all(|t| t.ring.slots() == 0));
    // 録音が足りなければ数える
    out.fill(0.0);
    assert_eq!(rig.process(256, Some((&mut out, 2))).input_underruns, 256);
    // 使っているデバイスが分かる。別のデバイスは同時に使えない
    assert_eq!(g.required_device().as_deref(), Some("device:x"));
    assert!(g.set_port(&dev_in, "ch:1@device:y").is_err(), "2 台目");
    g.set_port(OUT, "browser").unwrap();
    g.set_port(&dev_in, "ch:1@device:y").unwrap();
    assert_eq!(
        g.required_device().as_deref(),
        Some("device:y"),
        "1 台だけなら切り替えられる"
    );
    g.remove_node(&dev_in).unwrap();
    assert_eq!(g.required_device(), None);
    // 形の合わない port は断る
    assert!(g.set_port(OUT, "ch:0@device:x").is_err());
    assert!(g.set_port(OUT, "ch:1").is_err(), "デバイスが無い");
    assert!(g.set_port(OUT, "ch:1@").is_err());
    assert!(g.set_port(OUT, "wav").is_err());
}

#[test]
fn interface_capture_trims_initial_and_excess_lag() {
    let g = store(None);
    let dev_in = g.add_node("input", 0.0, 300.0).unwrap();
    g.set_port(&dev_in, "ch:1@device:x").unwrap();
    g.set_port(OUT, "ch:1@device:x").unwrap();
    g.connect(&dev_in, OUT).unwrap();

    let (mut prod, cons) = rtrb::RingBuffer::new(48000);
    let mut rig = g.build_rig(Some(Capture {
        ring: cons,
        channels: 1,
    }));

    // 起動中に出力より先に溜まった古い音（0.05）と直近の立ち上がり（0.4）を押し込む
    for _ in 0..3000 {
        prod.push(0.05).unwrap();
    }
    for _ in 0..256 {
        prod.push(0.4).unwrap();
    }
    let mut out = vec![0f32; 128];
    let m = rig.process(128, Some((&mut out, 1)));
    assert_eq!(m.input_underruns, 0);
    // 初回で古い溜まりが落とされ、直近の 0.4 のブロックに追いつく
    assert!(
        out.iter().any(|&v| (v - 0.4).abs() < 0.01),
        "初回の溜まりが落ちて直近の音が出ること: {:?}",
        &out[..8]
    );
    // 残りの余裕（128）を消費したあと、余剰が max_lag を超えたときも詰められる
    for _ in 0..600 {
        prod.push(0.05).unwrap();
    }
    for _ in 0..256 {
        prod.push(0.3).unwrap();
    }
    out.fill(0.0);
    let m = rig.process(128, Some((&mut out, 1)));
    assert_eq!(m.input_underruns, 0);
    assert!(
        out.iter().any(|&v| (v - 0.3).abs() < 0.01),
        "定常時の過大な溜まりも落とされること: {:?}",
        &out[..8]
    );

    // MAX_BLOCK を超える要求（複数ブロック分割）でも同じコールバック内で途切れない
    let g2 = store(None);
    let in2 = g2.add_node("input", 0.0, 300.0).unwrap();
    g2.set_port(&in2, "ch:1@device:x").unwrap();
    g2.set_port(OUT, "ch:1@device:x").unwrap();
    g2.connect(&in2, OUT).unwrap();
    let shared = Arc::new(vertfx::control::Shared::new(g2));
    let mut engine = vertfx::control::Engine::new(
        shared.clone(),
        Some(Capture {
            ring: {
                let (mut p, c) = rtrb::RingBuffer::new(48000);
                for _ in 0..4000 {
                    p.push(0.2).unwrap();
                }
                c
            },
            channels: 1,
        }),
    );
    let mut big = vec![0f32; 1024];
    engine.render(1024, Some((&mut big, 1)));
    assert_eq!(
        shared
            .meters
            .input_underruns
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    assert!(
        big.iter().all(|&v| (v - 0.2).abs() < 0.01),
        "分割処理中も全サンプルが出ること: {:?}",
        &big[..8]
    );
}

#[test]
fn rejects_bad_operations() {
    let g = store(None);
    let a = g.add_node("bd2", 0.0, 0.0).unwrap();
    let b = g.add_node("ir:x", 0.0, 0.0).unwrap();
    g.connect(&a, &b).unwrap();
    assert!(g.connect(&b, &a).is_err(), "ループ");
    assert!(g.connect(&a, &a).is_err(), "自分自身");
    assert!(g.connect(&a, &b).is_err(), "重複");
    assert!(g.connect(OUT, &a).is_err(), "出力から出す");
    assert!(g.connect(&a, IN).is_err(), "入力へ入れる");
    assert!(g.add_node("nam:none", 0.0, 0.0).is_err());
    assert!(g.set_param(&a, "nope", 1.0).is_err());
    assert_eq!(g.set_param(&a, "gain", 5.0).unwrap(), 1.0, "範囲に丸める");
    assert!(
        g.set_bypass(OUT, true).is_err(),
        "ブラウザ出力は OFF にできない"
    );
    assert!(
        g.set_port(&a, "ch:1@device:x").is_err(),
        "エフェクトは port を持たない"
    );
    assert!(g.set_sample(OUT, 0).is_err(), "出力は音源を持たない");
    assert!(g.set_sample(IN, 5).is_err(), "知らない音源");
    // 入出力も消せる
    g.remove_node(IN).unwrap();
    g.remove_node(OUT).unwrap();
    assert_eq!(g.view()["nodes"].as_array().unwrap().len(), 2);
}

#[test]
fn switcher_routes_through_the_loops_that_are_on() {
    let g = store(None);
    let mut rig = g.build_rig(None);
    g.set_bypass(IN, false).unwrap();
    let sw = g.add_node("switcher", 0.0, 0.0).unwrap();
    g.connect(IN, &sw).unwrap();
    g.connect(&sw, OUT).unwrap();
    // ループが全部 OFF なら素通し
    let dry = rms(&run(&g, &mut rig, 0.3)[OUT]);
    assert!((dry - SINE_RMS).abs() < 0.001, "素通し {dry}");
    // ループ 1 に、素通しの IR を 2 つ並列に挟む（戻る音は 2 倍）
    for _ in 0..2 {
        let ir = g.add_node("ir:x", 0.0, 0.0).unwrap();
        g.connect_ports(&sw, "send1", &ir, "").unwrap();
        g.connect_ports(&ir, "", &sw, "ret1").unwrap();
    }
    let off = rms(&run(&g, &mut rig, 0.3)[OUT]);
    assert!((off - dry).abs() < 0.001, "OFF のループは通らない {off}");
    g.set_param(&sw, "loop1", 1.0).unwrap();
    let on = rms(&run(&g, &mut rig, 0.3)[OUT]);
    assert!((on / dry - 2.0).abs() < 0.01, "ON のループを通る {on}");
    // RETURN に何もつないでいないループを ON にすると無音（実物と同じ）
    g.set_param(&sw, "loop2", 1.0).unwrap();
    assert!(rms(&run(&g, &mut rig, 0.3)[OUT]) < 1e-9, "RETURN が空");
    // SEND と RETURN を直結すると、また通る
    g.connect_ports(&sw, "send2", &sw, "ret2").unwrap();
    let jumper = rms(&run(&g, &mut rig, 0.3)[OUT]);
    assert!((jumper / dry - 2.0).abs() < 0.01, "直結 {jumper}");
    // OFF のループの SEND には音を送らない
    let out2 = g.add_node("output", 0.0, 0.0).unwrap();
    g.connect_ports(&sw, "send4", &out2, "").unwrap();
    assert!(rms(&run(&g, &mut rig, 0.3)[&out2]) < 1e-9, "OFF の SEND");
    g.set_param(&sw, "loop4", 1.0).unwrap();
    let send = rms(&run(&g, &mut rig, 0.3)[&out2]);
    assert!((send / dry - 2.0).abs() < 0.01, "ON の SEND {send}");
    // ループ 1 を OFF に戻すと、1 倍に戻る（ループ 4 は RETURN が空なので OUT は無音）
    g.set_param(&sw, "loop1", 0.0).unwrap();
    let send = rms(&run(&g, &mut rig, 0.3)[&out2]);
    assert!((send - dry).abs() < 0.001, "ループ 1 を OFF {send}");
    assert!(
        rms(&run(&g, &mut rig, 0.3)[OUT]) < 1e-9,
        "ループ 4 の RETURN が空"
    );
}

#[test]
fn switcher_rejects_cycles_and_unknown_ports() {
    let g = store(None);
    let sw = g.add_node("switcher", 0.0, 0.0).unwrap();
    let a = g.add_node("ir:x", 0.0, 0.0).unwrap();
    let b = g.add_node("reverb", 0.0, 0.0).unwrap();
    // 後ろのループの SEND から前のループの RETURN へ戻すと、ループになる
    g.connect_ports(&sw, "send3", &a, "").unwrap();
    assert!(
        g.connect_ports(&a, "", &sw, "ret1").is_err(),
        "send3 → ret1"
    );
    assert!(
        g.connect_ports(&sw, "send2", &sw, "ret1").is_err(),
        "send2 → ret1"
    );
    // OUT から IN へ戻すのもループ
    g.connect(&sw, &b).unwrap();
    assert!(g.connect(&b, &sw).is_err(), "OUT → IN");
    // 同じループの SEND から RETURN へは、つなげる
    g.connect_ports(&a, "", &sw, "ret3").unwrap();
    g.connect_ports(&sw, "send1", &sw, "ret1").unwrap();
    assert!(g.connect_ports(&sw, "send1", &sw, "ret1").is_err(), "重複");
    // 無い端子
    assert!(g.connect_ports(&sw, "send5", &b, "").is_err());
    assert!(g.connect_ports(&b, "", &sw, "ret0").is_err());
    assert!(
        g.connect_ports(&a, "send1", &b, "").is_err(),
        "普通の箱に SEND は無い"
    );
    assert!(
        g.set_bypass(&sw, true).is_err(),
        "スイッチャーは OFF にしない"
    );
}

#[test]
fn saves_and_loads() {
    let dir = std::env::temp_dir().join(format!("vertfx-graph-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.json");
    let _ = std::fs::remove_file(&path);
    {
        let g = store(Some(&path));
        let a = g.add_node("bd2", 120.0, 80.0).unwrap();
        g.connect(IN, &a).unwrap();
        g.connect(&a, OUT).unwrap();
        g.set_param(&a, "gain", 0.8).unwrap();
        g.set_bypass(&a, true).unwrap();
        g.move_node(OUT, 700.0, 90.0).unwrap();
        g.set_sample(IN, 1).unwrap();
        g.set_port(OUT, "ch:2@device:x").unwrap();
        let sw = g.add_node("switcher", 0.0, 0.0).unwrap();
        // つまみの値はまとめて書くので、配線（すぐ書く）より先に変える
        g.set_param(&sw, "loop2", 1.0).unwrap();
        g.connect_ports(&sw, "send2", &sw, "ret2").unwrap();
    }
    let g = store(Some(&path));
    let v = g.view();
    let nodes = v["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 4);
    let bd2 = nodes.iter().find(|n| n["kind"] == "bd2").unwrap();
    assert_eq!(bd2["params"]["gain"], 0.8);
    assert_eq!(bd2["bypass"], true);
    assert_eq!(bd2["x"], 120.0);
    let input = nodes.iter().find(|n| n["id"] == IN).unwrap();
    assert_eq!(input["sample"], "soft");
    let out = nodes.iter().find(|n| n["id"] == OUT).unwrap();
    assert_eq!(out["x"], 700.0);
    assert_eq!(out["port"], "ch:2@device:x");
    let cables = v["cables"].as_array().unwrap();
    assert_eq!(cables.len(), 3);
    // スイッチャーの端子と、ループの ON / OFF も残る
    let jumper = cables.iter().find(|c| c["from_port"] == "send2").unwrap();
    assert_eq!(jumper["to_port"], "ret2");
    let sw = nodes.iter().find(|n| n["kind"] == "switcher").unwrap();
    assert_eq!(sw["params"]["loop2"], 1.0);
    // 普通のケーブルは端子を書かない（前の形のファイルと同じ）
    assert!(cables.iter().any(|c| c.get("from_port").is_none()));
    assert_eq!(g.required_device().as_deref(), Some("device:x"));
    // 新しく置くノードの id が、読み込んだものと重ならない
    let b = g.add_node("ir:x", 0.0, 0.0).unwrap();
    assert!(nodes.iter().all(|n| n["id"] != b.as_str()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rewire_atomically_updates_or_rolls_back() {
    let g = store(None);
    let mut rig = g.build_rig(None);
    g.set_bypass(IN, false).unwrap();

    // 入力 → 出力 を直結してから、IR を間に割り込み挿入する
    let c_direct = g.connect(IN, OUT).unwrap();
    let ir = g.add_node("ir:x", 100.0, 0.0).unwrap();
    let added = g
        .rewire(
            std::slice::from_ref(&c_direct),
            &[
                CableSpec {
                    from: IN.into(),
                    to: ir.clone(),
                    from_port: String::new(),
                    to_port: String::new(),
                },
                CableSpec {
                    from: ir.clone(),
                    to: OUT.into(),
                    from_port: String::new(),
                    to_port: String::new(),
                },
            ],
        )
        .unwrap();
    assert_eq!(added.len(), 2);
    let cables = g.view()["cables"].as_array().unwrap().clone();
    assert_eq!(cables.len(), 2);
    assert!(!cables.iter().any(|c| c["id"] == c_direct));
    assert!((rms(&run(&g, &mut rig, 0.3)[OUT]) - SINE_RMS).abs() < 0.002);

    // 途中で不正（ループになる接続）があると、1 本目や remove も含めて何も変わらない
    let before = g.view();
    let err = g.rewire(
        &added[0..1],
        &[
            CableSpec {
                from: IN.into(),
                to: OUT.into(),
                from_port: String::new(),
                to_port: String::new(),
            },
            CableSpec {
                from: OUT.into(),
                to: ir.clone(),
                from_port: String::new(),
                to_port: String::new(),
            },
        ],
    );
    assert!(err.is_err(), "出力から出す接続は失敗する");
    assert_eq!(g.view(), before, "失敗時は配線がまったく変わらない");

    // 知らないケーブル id を外そうとしても何も変わらない
    assert!(g.rewire(&["c999".into()], &[]).is_err());
    assert_eq!(g.view(), before);

    // 差し替えでループを解消する向きなら通る（ir → OUT を外し、別のノード経由にする）
    let sw = g.add_node("switcher", 200.0, 0.0).unwrap();
    g.rewire(
        &added[1..2],
        &[
            CableSpec {
                from: ir.clone(),
                to: sw.clone(),
                from_port: String::new(),
                to_port: String::new(),
            },
            CableSpec {
                from: sw.clone(),
                to: OUT.into(),
                from_port: String::new(),
                to_port: String::new(),
            },
        ],
    )
    .unwrap();
    assert!((rms(&run(&g, &mut rig, 0.3)[OUT]) - SINE_RMS).abs() < 0.002);
}

#[test]
fn add_node_with_link_places_and_connects_atomically() {
    let g = store(None);
    let mut rig = g.build_rig(None);
    g.set_bypass(IN, false).unwrap();

    // 入力から直接つなぎながら置く
    let ir = g
        .add_node_with_link(
            "ir:x",
            120.0,
            100.0,
            Some(&NodeLink {
                from: Some(IN.into()),
                from_port: String::new(),
                to: None,
                to_port: String::new(),
            }),
        )
        .unwrap();
    // 出力へつなぎながら別の IR を置く（from と to を両方指定）
    let ir2 = g
        .add_node_with_link(
            "ir:x",
            240.0,
            100.0,
            Some(&NodeLink {
                from: Some(ir.clone()),
                from_port: String::new(),
                to: Some(OUT.into()),
                to_port: String::new(),
            }),
        )
        .unwrap();
    assert!(!ir2.is_empty());
    assert!((rms(&run(&g, &mut rig, 0.3)[OUT]) - SINE_RMS).abs() < 0.002);

    // スイッチャーの SEND からつないで置くこともできる
    let sw = g.add_node("switcher", 0.0, 200.0).unwrap();
    let loop_fx = g
        .add_node_with_link(
            "ir:x",
            100.0,
            200.0,
            Some(&NodeLink {
                from: Some(sw.clone()),
                from_port: "send1".into(),
                to: Some(sw.clone()),
                to_port: "ret1".into(),
            }),
        )
        .unwrap();
    let v = g.view();
    assert!(
        v["cables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| { c["from"] == sw && c["from_port"] == "send1" && c["to"] == loop_fx })
    );

    // つなげないとき（入力ノードへ from を指定、存在しない接続先など）は置かずにエラーになる
    let before = g.view();
    assert!(
        g.add_node_with_link(
            "input",
            300.0,
            100.0,
            Some(&NodeLink {
                from: Some(IN.into()),
                ..Default::default()
            }),
        )
        .is_err()
    );
    assert!(
        g.add_node_with_link(
            "ir:x",
            300.0,
            100.0,
            Some(&NodeLink {
                from: Some("n999".into()),
                ..Default::default()
            }),
        )
        .is_err()
    );
    assert_eq!(g.view(), before, "link が不正ならノードも増えない");
}

fn bypass_of(g: &GraphStore, id: &str) -> bool {
    let v = g.view();
    let n = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id);
    n.unwrap()["bypass"].as_bool().unwrap()
}

#[test]
fn input_power_follows_the_kind_of_port() {
    let dir = std::env::temp_dir().join(format!("vertfx-input-power-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.json");
    let _ = std::fs::remove_file(&path);

    let g = store(Some(&path));
    assert!(bypass_of(&g, IN), "最初は鳴り出さない");
    g.set_bypass(IN, false).unwrap();
    let g = store(Some(&path));
    assert!(
        bypass_of(&g, IN),
        "ON のまま終えても、起動しただけで鳴り出さない"
    );

    // インターフェースへ替えると、すぐ弾けるように ON。チャンネルだけ替えるなら OFF のまま
    g.set_port(IN, "ch:1@device:x").unwrap();
    assert!(!bypass_of(&g, IN));
    g.set_bypass(IN, true).unwrap();
    g.set_port(IN, "ch:2@device:x").unwrap();
    assert!(bypass_of(&g, IN));
    let g = store(Some(&path));
    assert!(
        bypass_of(&g, IN),
        "インターフェースの OFF は再起動しても残る"
    );
    g.set_bypass(IN, false).unwrap();
    let g = store(Some(&path));
    assert!(!bypass_of(&g, IN), "インターフェースの ON も残る");
    g.set_port(IN, "wav").unwrap();
    assert!(bypass_of(&g, IN), "WAV へ替えただけで鳴り出さない");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn wav_input_resumes_where_it_was_turned_off() {
    let g = store(None);
    let mut rig = g.build_rig(None);
    let pos = |g: &GraphStore| g.take_meters()[IN]["position"].as_f64().unwrap();
    g.set_bypass(IN, false).unwrap();
    run(&g, &mut rig, 0.3);
    g.set_bypass(IN, true).unwrap();
    run(&g, &mut rig, 0.3);
    let stopped = pos(&g);
    assert!(stopped > 0.25 && stopped < 0.35, "OFF で止まる {stopped}");
    g.set_bypass(IN, false).unwrap();
    run(&g, &mut rig, 0.3);
    let resumed = pos(&g);
    assert!((resumed - stopped - 0.3).abs() < 0.02, "続きから {resumed}");
}

#[test]
fn wav_position_moves_while_nothing_is_rendered() {
    let g = store(None);
    let pos = |g: &GraphStore| g.take_meters()[IN]["position"].as_f64().unwrap();
    g.seek(IN, 4.0).unwrap();
    assert_eq!(pos(&g), 4.0, "計算を休んでいても位置が動く");
    let mut rig = g.build_rig(None);
    g.set_bypass(IN, false).unwrap();
    run(&g, &mut rig, 0.3);
    assert!((pos(&g) - 4.3).abs() < 0.02, "動かした位置から流れる");
    g.seek(IN, 8.0).unwrap();
    g.set_sample(IN, 1).unwrap();
    assert_eq!(pos(&g), 0.0, "音源を替えたら頭に戻る");
    run(&g, &mut rig, 0.3);
    assert!((pos(&g) - 0.3).abs() < 0.02, "前の音源の位置を持ち越さない");
}

#[test]
fn live_input_turns_silent_without_a_jump() {
    let g = store(None);
    let (mut prod, cons) = rtrb::RingBuffer::new(48000);
    let mut rig = g.build_rig(Some(Capture {
        ring: cons,
        channels: 1,
    }));
    g.set_port(IN, "ch:1@device:x").unwrap();
    g.set_port(OUT, "ch:1@device:x").unwrap();
    g.connect(IN, OUT).unwrap();
    // 一定の値を入れ、出力の段差を見る
    let mut play = |blocks: usize| {
        let mut all = Vec::new();
        for _ in 0..blocks {
            for _ in 0..256 {
                prod.push(0.1).unwrap();
            }
            let mut out = vec![0f32; 256];
            rig.process(256, Some((&mut out, 1)));
            all.extend(out);
        }
        all
    };
    let on = *play(40).last().unwrap();
    assert!((on - 0.1).abs() < 0.001, "ON は通す {on}");
    g.set_bypass(IN, true).unwrap();
    let off = play(20);
    assert!(off.last().unwrap().abs() < 1e-6, "OFF は無音");
    let jump = std::iter::once(&on)
        .chain(&off)
        .zip(&off)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    assert!(jump < 0.002, "プツッと鳴らない {jump}");
}

#[test]
fn interface_output_turns_silent_without_a_jump() {
    let g = store(None);
    let (mut prod, cons) = rtrb::RingBuffer::new(48000);
    let mut rig = g.build_rig(Some(Capture {
        ring: cons,
        channels: 1,
    }));
    g.set_port(IN, "ch:1@device:x").unwrap();
    g.set_port(OUT, "ch:1@device:x").unwrap();
    g.connect(IN, OUT).unwrap();
    let mut play = |blocks: usize| {
        let mut all = Vec::new();
        for _ in 0..blocks {
            for _ in 0..256 {
                prod.push(0.1).unwrap();
            }
            let mut out = vec![0f32; 256];
            rig.process(256, Some((&mut out, 1)));
            all.extend(out);
        }
        all
    };
    let on = *play(40).last().unwrap();
    assert!((on - 0.1).abs() < 0.001, "ON は通す {on}");
    g.set_bypass(OUT, true).unwrap();
    let off = play(20);
    assert!(off.last().unwrap().abs() < 1e-6, "OFF は無音");
    let jump = std::iter::once(&on)
        .chain(&off)
        .zip(&off)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    assert!(jump < 0.002, "プツッと鳴らない {jump}");
    g.set_bypass(OUT, false).unwrap();
    let back = *play(20).last().unwrap();
    assert!((back - 0.1).abs() < 0.001, "ON に戻すと通す {back}");
}

#[test]
fn output_power_is_kept_but_cleared_for_the_browser() {
    let dir = std::env::temp_dir().join(format!("vertfx-output-power-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.json");
    let _ = std::fs::remove_file(&path);

    let g = store(Some(&path));
    g.set_port(OUT, "ch:1@device:x").unwrap();
    assert!(!bypass_of(&g, OUT), "インターフェースへ替えても ON のまま");
    g.set_bypass(OUT, true).unwrap();
    g.set_port(OUT, "ch:2@device:x").unwrap();
    assert!(bypass_of(&g, OUT), "チャンネルだけ替えるなら OFF のまま");
    let g = store(Some(&path));
    assert!(
        bypass_of(&g, OUT),
        "インターフェース出力の OFF は再起動しても残る"
    );
    // ブラウザ出力には OFF を戻す操作が無いので、替えたら ON にする
    g.set_port(OUT, "browser").unwrap();
    assert!(!bypass_of(&g, OUT), "ブラウザへ替えると ON");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_product_node_loads_and_preserves_other_nodes_and_cables() {
    let dir = std::env::temp_dir().join(format!("vertfx-missing-node-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.json");

    // 削除された製品（deluxe）を含む配線を読み込む
    let json = r#"{
  "version": 3,
  "next_id": 4,
  "position": { "patch": "p1", "scene": "s1" },
  "patches": [
    {
      "id": "p1",
      "name": "パッチ 1",
      "nodes": [
        { "id": "n1", "kind": "input", "x": 40, "y": 140, "bypass": false, "params": { "input_db": 0 }, "port": "wav", "sample": "loud" },
        { "id": "n2", "kind": "bd2", "x": 220, "y": 140, "bypass": false, "params": { "gain": 0.5, "tone": 0.5, "level": 0.5 } },
        { "id": "n3", "kind": "deluxe", "x": 400, "y": 140, "bypass": false, "params": { "volume": 0.4, "treble": 0.6, "bass": 0.4 } },
        { "id": "n4", "kind": "output", "x": 580, "y": 140, "bypass": false, "params": { "master_db": 0 }, "port": "browser" }
      ],
      "cables": [
        { "id": "c1", "from": "n1", "to": "n2" },
        { "id": "c2", "from": "n2", "to": "n3" },
        { "id": "c3", "from": "n3", "to": "n4" }
      ],
      "scenes": [
        {
          "id": "s1",
          "name": "シーン 1",
          "color": "blue",
          "nodes": {
            "n1": { "bypass": false, "params": { "input_db": 0 } },
            "n2": { "bypass": false, "params": { "gain": 0.5, "tone": 0.5, "level": 0.5 } },
            "n3": { "bypass": false, "params": { "volume": 0.4, "treble": 0.6, "bass": 0.4 } },
            "n4": { "bypass": false, "params": { "master_db": 0 } }
          }
        }
      ]
    }
  ]
}"#;
    std::fs::write(&path, json).unwrap();

    let g = store(Some(&path));
    let view = g.view();
    let nodes = view["nodes"].as_array().unwrap();
    let cables = view["cables"].as_array().unwrap();
    assert_eq!(nodes.len(), 4);
    assert_eq!(cables.len(), 3);

    for (id, expected_missing) in [("n1", false), ("n2", false), ("n3", true), ("n4", false)] {
        let node = nodes.iter().find(|n| n["id"] == id).unwrap();
        assert_eq!(
            node["missing"].as_bool().unwrap_or(false),
            expected_missing,
            "{id} の missing が想定と違う: {node}"
        );
    }

    // 見つからない製品に付いていたパラメータも残す
    let deluxe = nodes.iter().find(|n| n["id"] == "n3").unwrap();
    assert_eq!(deluxe["params"]["volume"], 0.4);
    assert_eq!(deluxe["params"]["treble"], 0.6);
    assert_eq!(deluxe["params"]["bass"], 0.4);

    // ケーブルがそのまま残っている
    for (cid, from, to) in [("c1", "n1", "n2"), ("c2", "n2", "n3"), ("c3", "n3", "n4")] {
        let cable = cables.iter().find(|c| c["id"] == cid).unwrap();
        assert_eq!(cable["from"], from);
        assert_eq!(cable["to"], to);
    }

    // Rig を組んで音を通しても落ちず、missing の箱を通った出力は無音になる
    let mut rig = g.build_rig(None);
    g.set_bypass("n1", false).unwrap();
    let out = run(&g, &mut rig, 0.2);
    assert!(out["n4"].iter().all(|v| v.is_finite()));
    assert!(rms(&out["n4"]) < 1e-6, "missing の箱を通った出力は無音");

    let _ = std::fs::remove_dir_all(&dir);
}
