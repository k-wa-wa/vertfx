//! 同じ配線と操作を 1 コア・2 コアで処理し、フレーム位置を合わせて比較する。

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;
use vertfx::assets::{nam::load_nam, wav};
use vertfx::control::{Engine, GraphStore, Shared};
use vertfx::nodes::Resources;
use vertfx::realtime::{AudioRtConfig, Capture, MAX_BLOCK};

fn graph(nam: bool) -> GraphStore {
    let mut res = Resources {
        nams: vec![],
        irs: vec![],
    };
    if nam {
        res.nams.push(
            load_nam(
                Path::new("resources/nams/bundled/marshall-jcm800.nam"),
                MAX_BLOCK,
            )
            .unwrap(),
        );
    }
    let sample = wav::load(Path::new("resources/samples/riff1.wav")).unwrap();
    let g = GraphStore::load(
        None,
        Arc::new(res),
        Arc::new(vec![Arc::new(sample)]),
        MAX_BLOCK,
    )
    .unwrap();
    g.set_bypass("n1", false).unwrap();
    g.seek("n1", 1.0).unwrap();
    g.set_port("n2", "ch:1@device:test").unwrap();
    g
}

fn compare(single: &[f32], dual: &[f32], delay: usize, skip: &[std::ops::Range<usize>]) {
    assert!(single.iter().any(|v| v.abs() > 1e-5));
    for (i, &y) in dual.iter().enumerate() {
        if skip.iter().any(|r| r.contains(&i)) {
            continue;
        }
        let x = i.checked_sub(delay).map_or(0., |j| single[j]);
        assert!((x - y).abs() < 1e-6, "位置 {i} 遅れ {delay}: {x} != {y}");
    }
}

fn branches(dual: bool, block: usize) -> [Vec<f32>; 3] {
    let g = graph(false);
    let add = |kind| g.add_node(kind, 0., 0.).unwrap();
    let sw = add("switcher");
    let delay = add("delay");
    let reverb = add("reverb");
    let out = add("output");
    let browser = add("output");
    g.set_port(&out, "ch:2@device:test").unwrap();
    g.connect("n1", &sw).unwrap();
    g.connect_ports(&sw, "send1", &delay, "").unwrap();
    g.connect_ports(&delay, "", &sw, "ret1").unwrap();
    g.connect_ports(&sw, "send2", &sw, "ret2").unwrap();
    g.connect(&sw, &reverb).unwrap();
    g.connect(&sw, "n2").unwrap();
    g.connect(&reverb, "n2").unwrap();
    g.connect("n1", "n2").unwrap();
    g.connect("n1", &out).unwrap();
    g.connect(&reverb, &browser).unwrap();
    g.set_param(&sw, "loop1", 1.).unwrap();
    let sh = Arc::new(Shared::new(g));
    let mut engine = Engine::new(sh.clone(), None);
    if dual {
        engine.enable_pipeline(block, || Ok(())).unwrap();
    }
    let mut result = [vec![], vec![], vec![]];
    for i in 0..60 {
        let n = [11, 57, 1, 720, 33, 512, 9, 97][i % 8];
        match i {
            11 => {
                sh.graph.set_param(&sw, "loop1", 0.).unwrap();
            }
            17 => {
                sh.graph.set_param("n2", "master_db", -9.).unwrap();
            }
            23 => {
                sh.graph.set_param(&reverb, "mix", 0.8).unwrap();
            }
            31 => sh.graph.set_bypass(&reverb, true).unwrap(),
            36 => sh.graph.set_bypass(&delay, true).unwrap(),
            46 => sh.graph.set_bypass(&reverb, false).unwrap(),
            _ => {}
        }
        let mut buf = vec![0.; n * 2];
        engine.render(n, Some((&mut buf, 2)));
        for frame in buf.as_chunks::<2>().0 {
            result[0].push(frame[0]);
            result[1].push(frame[1]);
        }
        let mut taps = sh.graph.taps();
        let tap = taps.iter_mut().find(|t| t.id == browser).unwrap();
        assert_eq!(tap.ring.slots(), n);
        while let Ok(v) = tap.ring.pop() {
            result[2].push(v);
        }
    }
    assert!(!sh.meters.helper_stalled.load(Ordering::Relaxed));
    result
}

#[test]
fn parallel_paths_switcher_and_controls_keep_a_fixed_delay() {
    let single = branches(false, 0);
    for block in [0, 32, 128, MAX_BLOCK, 1024] {
        let dual = branches(true, block);
        for (a, b) in single.iter().zip(dual.iter()) {
            compare(
                a,
                b,
                if block == 0 { 11 } else { block.min(MAX_BLOCK) },
                &[],
            );
        }
    }
}

fn serial(dual: bool) -> Vec<f32> {
    let g = graph(false);
    g.set_port("n1", "ch:1@device:test").unwrap();
    let mut prev = "n1".to_owned();
    let mut ids = vec![];
    for kind in ["zendrive", "dumbloid", "reverb"] {
        let id = g.add_node(kind, 0., 0.).unwrap();
        g.connect(&prev, &id).unwrap();
        prev = id.clone();
        ids.push(id);
    }
    g.connect(&prev, "n2").unwrap();
    let (mut rec, ring) = rtrb::RingBuffer::new(2048);
    let sh = Arc::new(Shared::new(g));
    let mut engine = Engine::new(sh.clone(), Some(Capture { ring, channels: 1 }));
    if dual {
        engine.enable_pipeline(32, || Ok(())).unwrap();
    }
    let mut result = vec![];
    for i in 0..220 {
        match i {
            40 => sh.graph.set_bypass(&ids[0], true).unwrap(),
            90 => {
                sh.graph.connect("n1", "n2").unwrap();
            }
            140 => sh.graph.set_bypass(&ids[0], false).unwrap(),
            _ => {}
        }
        for k in 0..32 {
            rec.push(((i * 32 + k) as f32 * 0.041).sin() * 0.06)
                .unwrap();
        }
        let mut buf = [0.; 32];
        engine.render(32, Some((&mut buf, 1)));
        result.extend(buf);
    }
    result
}

#[test]
fn serial_repartition_and_rewire_preserve_state_outside_duck() {
    let skip = [40, 90, 140].map(|i| i * 32..(i + 17) * 32);
    compare(&serial(false), &serial(true), 32, &skip);
}

#[test]
fn failed_helper_keeps_the_original_latency() {
    let g = graph(false);
    g.connect("n1", "n2").unwrap();
    let mut cfg = AudioRtConfig::default();
    cfg.helper_cpu = Some("invalid".into());
    let sh = Arc::new(Shared::with_rt(g, cfg));
    let mut engine = Engine::new(sh.clone(), None);
    assert!(
        sh.helper_error
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .contains("invalid")
    );
    let mut buf = [0.; 512];
    engine.render(512, Some((&mut buf, 1)));
    assert!(buf.iter().any(|s| s.abs() > 0.));
    assert_eq!(sh.meters.helper_load.load(), 0.);
}

fn scene(scene: usize) -> Arc<Shared> {
    let g = graph(true);
    let add = |kind| g.add_node(kind, 0., 0.).unwrap();
    let mut prev = "n1".to_string();
    for kind in ["stella", "zendrive", "dumbloid", "nam:marshall-jcm800"] {
        let id = add(kind);
        let off = match kind {
            "stella" => scene != 3,
            "zendrive" | "dumbloid" => scene != 2,
            _ => false,
        };
        g.set_bypass(&id, off).unwrap();
        g.connect(&prev, &id).unwrap();
        prev = id;
    }
    for kind in ["reverb", "delay"] {
        let id = add(kind);
        g.connect(&prev, &id).unwrap();
        g.connect(&id, "n2").unwrap();
    }
    Arc::new(Shared::new(g))
}

fn run_scene(sh: &Arc<Shared>, dual: bool, blocks: usize, pin: bool) -> (Vec<f32>, Vec<u128>) {
    sh.graph.seek("n1", 1.0).unwrap();
    let mut engine = Engine::new(sh.clone(), None);
    if dual {
        engine
            .enable_pipeline(32, move || {
                if pin {
                    pin_cpu("3");
                }
                Ok(())
            })
            .unwrap();
    }
    let mut output = vec![0.; blocks * 32];
    let mut times = Vec::with_capacity(blocks);
    for out in output.as_chunks_mut::<32>().0 {
        let start = Instant::now();
        engine.render(32, Some((out, 1)));
        times.push(start.elapsed().as_nanos());
    }
    assert!(!sh.meters.helper_stalled.load(Ordering::Relaxed));
    (output, times)
}

fn pin_cpu(cpu: &str) {
    #[cfg(target_os = "linux")]
    vertfx::realtime::apply_process_affinity(&vertfx::realtime::CpuSet::parse(cpu).unwrap())
        .unwrap();
    #[cfg(not(target_os = "linux"))]
    let _ = cpu;
}

#[test]
fn recreating_engine_for_both_scenes() {
    for i in [2, 3] {
        let sh = scene(i);
        let single = run_scene(&sh, false, 256, false).0;
        for _ in 0..2 {
            let dual = run_scene(&sh, true, 256, false).0;
            compare(&single, &dual, 32, &[]);
        }
    }
}

#[test]
#[ignore = "x86 で 32 フレームごとの処理時間を比較する"]
fn bench_scenes() {
    pin_cpu("2");
    for i in [2, 3] {
        let sh = scene(i);
        for dual in [false, true] {
            let (_, mut elapsed) = run_scene(&sh, dual, 21000, true);
            let t = &mut elapsed[1000..];
            t.sort_unstable();
            let us = |i: usize| t[i] as f64 / 1000.;
            println!(
                "シーン {i} / {} コア: 中央値 {:.2} µs, p99.9 {:.2} µs, 最大 {:.2} µs",
                if dual { 2 } else { 1 },
                us(t.len() / 2),
                us(t.len() * 999 / 1000 - 1),
                us(t.len() - 1)
            );
        }
    }
}
