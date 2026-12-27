//! 同じ配線と操作を 1 コア・2 コアで処理し、フレーム位置を合わせて比較する。

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use vertfx::assets::{nam::load_nam, wav};
use vertfx::control::library::FootAction;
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
            47 | 52 => {
                sh.graph
                    .run_action(&FootAction::Boost, None, Instant::now())
                    .unwrap();
            }
            53 | 57 => {
                sh.graph
                    .run_action(&FootAction::Tuner, None, Instant::now())
                    .unwrap();
            }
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
    let cfg = AudioRtConfig::new(None, None, Some("invalid".into())).unwrap();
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

fn scene_engine(sh: &Arc<Shared>, dual: bool, pin: bool) -> Engine {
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
    engine
}

fn run_scene(sh: &Arc<Shared>, dual: bool) -> Vec<f32> {
    let mut engine = scene_engine(sh, dual, false);
    let mut output = vec![0.; 256 * 32];
    for out in output.as_chunks_mut::<32>().0 {
        engine.render(32, Some((out, 1)));
    }
    assert!(!sh.meters.helper_stalled.load(Ordering::Relaxed));
    output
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
        let single = run_scene(&sh, false);
        for _ in 0..2 {
            let dual = run_scene(&sh, true);
            compare(&single, &dual, 32, &[]);
        }
    }
}

// 主スレッドの CPU 時間は補助待ちのスピンも含み、OS が実行を止めた時間を含まない。
#[cfg(target_os = "linux")]
fn thread_time() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: 初期化した timespec への有効なポインタを書き込み先として渡す。
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    assert_eq!(rc, 0);
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

struct Timing {
    elapsed: Duration,
    wake: Duration,
    wait: Duration,
    helper: Duration,
    #[cfg(target_os = "linux")]
    cpu: Duration,
}

fn measure(engine: &mut Engine) -> Timing {
    let mut out = [0.; 32];
    #[cfg(target_os = "linux")]
    let cpu = thread_time();
    let start = Instant::now();
    let meters = engine.render_timed(32, Some((&mut out, 1)));
    Timing {
        elapsed: start.elapsed(),
        wake: meters.wake_time,
        wait: meters.wait_time,
        helper: meters.helper_time,
        #[cfg(target_os = "linux")]
        cpu: thread_time() - cpu,
    }
}

fn report(label: &str, samples: &mut [Timing]) {
    let us = |d: Duration| d.as_secs_f64() * 1e6;
    samples.sort_unstable_by_key(|t| t.elapsed);
    let max = samples.last().unwrap();
    let late = samples.iter().filter(|t| us(t.elapsed) > 1e6 / 1500.);
    let missed = late.clone().count();
    let waited = late
        .filter(|t| us(t.elapsed - t.wait) <= 1e6 / 1500.)
        .count();
    println!(
        "{label} (µs) 中央値 {:.2}, p99.9 {:.2}, 最大 {:.2} (起床 {:.2}, 待ち {:.2}, 補助 {:.2}), 超過 {missed} (待ちによる超過 {waited})",
        us(samples[samples.len() / 2].elapsed),
        us(samples[(samples.len() * 999).div_ceil(1000) - 1].elapsed),
        us(max.elapsed),
        us(max.wake),
        us(max.wait),
        us(max.helper)
    );
    #[cfg(target_os = "linux")]
    println!("最大時の主 CPU {:.2} µs", us(max.cpu));
    if samples.iter().any(|t| !t.helper.is_zero()) {
        let mut detail = |name: &str, time: fn(&Timing) -> Duration| {
            samples.sort_unstable_by_key(time);
            println!(
                "{name} (µs) 中央値 {:.2}, p99.9 {:.2}, 最大 {:.2}",
                us(time(&samples[samples.len() / 2])),
                us(time(&samples[(samples.len() * 999).div_ceil(1000) - 1])),
                us(time(samples.last().unwrap()))
            );
        };
        detail("起床", |t| t.wake);
        detail("待ち", |t| t.wait);
        detail("補助", |t| t.helper);
    }
}

#[test]
#[ignore = "x86 で 32 フレームごとの処理時間を比較する"]
fn bench_scenes() {
    pin_cpu("2");
    for i in [2, 3] {
        let graphs = [scene(i), scene(i)];
        let mut engines = [
            scene_engine(&graphs[0], false, true),
            scene_engine(&graphs[1], true, true),
        ];
        let mut times = [Vec::with_capacity(20000), Vec::with_capacity(20000)];
        // 同じ入力位置で両構成を交互に実行し、先に処理する側も入れ替える。
        for k in 0..21000 {
            for j in [k % 2, 1 - k % 2] {
                let t = measure(&mut engines[j]);
                if k >= 1000 {
                    times[j].push(t);
                }
            }
        }
        for j in 0..2 {
            assert!(!graphs[j].meters.helper_stalled.load(Ordering::Relaxed));
            report(&format!("シーン {i} / {} コア", j + 1), &mut times[j]);
        }
    }
    // 切り替えは実際の呼び出し間隔で測り、直後の回収待ちも別に確認する。
    let sh = scene(2);
    let mut engine = scene_engine(&sh, true, true);
    for _ in 0..1000 {
        measure(&mut engine);
    }
    let graph = sh.graph.view();
    let mut groups = [vec![], vec![], vec![]];
    let mut direct: Option<String> = None;
    for k in 0..60 {
        // OFF だけが移る場合は分割を保つ。直結の追加・削除を伴わせ、毎回差し替えを通す。
        if let Some(id) = direct.take() {
            sh.graph.disconnect(&id).unwrap();
        } else {
            direct = Some(sh.graph.connect("n1", "n2").unwrap());
        }
        for node in graph["nodes"].as_array().unwrap() {
            let bypass = match node["kind"].as_str().unwrap() {
                "stella" => k % 2 != 0,
                "zendrive" | "dumbloid" => k % 2 == 0,
                _ => continue,
            };
            sh.graph
                .set_bypass(node["id"].as_str().unwrap(), bypass)
                .unwrap();
        }
        for block in 0..64 {
            let start = Instant::now();
            let t = measure(&mut engine);
            match block {
                7 => groups[0].push(t),
                8 => groups[1].push(t),
                32.. => groups[2].push(t),
                _ => {}
            }
            std::thread::sleep(
                Duration::from_secs_f64(32. / 48000.).saturating_sub(start.elapsed()),
            );
        }
    }
    assert!(!sh.meters.helper_stalled.load(Ordering::Relaxed));
    for (label, samples) in ["差し替え", "回収", "定常"].into_iter().zip(&mut groups) {
        report(label, samples);
    }
}

fn looper_on_helper(dual: bool) -> (Vec<f32>, f64, f64, usize, bool) {
    let g = graph(false);
    let add = |kind| g.add_node(kind, 0., 0.).unwrap();
    let d1 = add("zendrive");
    let d2 = add("dumbloid");
    let lp = add("looper");
    g.connect("n1", &d1).unwrap();
    g.connect(&d1, &d2).unwrap();
    g.connect(&d2, &lp).unwrap();
    g.connect(&lp, "n2").unwrap();
    let sh = Arc::new(Shared::new(g));
    let mut engine = Engine::new(sh.clone(), None);
    if dual {
        engine.enable_pipeline(32, || Ok(())).unwrap();
    }
    let mut out = Vec::new();
    let now = Instant::now();
    // 2 コアの補助は 1 ブロック遅れの入力を処理するため、同じ入力位置で命令が届くようにする
    let shift = usize::from(dual);
    for i in 0usize..80 {
        match i.checked_sub(shift) {
            Some(2) => {
                sh.graph
                    .run_action(&FootAction::LooperRec, None, now)
                    .unwrap();
            }
            Some(20) => {
                sh.graph
                    .run_action(&FootAction::LooperRec, None, now)
                    .unwrap();
            }
            Some(25) => {
                // 再生中の 2 本目録音は待ちになり、ループ頭で開始する
                sh.graph
                    .run_action(&FootAction::LooperRec, None, now)
                    .unwrap();
            }
            Some(30) => {
                sh.graph
                    .run_action(&FootAction::LooperMute, None, now)
                    .unwrap();
            }
            _ => {}
        }
        let mut buf = [0f32; 32];
        engine.render(32, Some((&mut buf, 1)));
        out.extend(buf);
    }
    let meters = sh.graph.take_meters();
    let lp_meter = &meters[&lp]["looper"];
    let loop_len = lp_meter["loop_len"].as_f64().unwrap();
    let pos = lp_meter["position"].as_f64().unwrap();
    let tracks = lp_meter["tracks"].as_array().unwrap().len();
    let rec_pending = lp_meter["rec_pending"].as_bool().unwrap();
    assert!(!sh.meters.helper_stalled.load(Ordering::Relaxed));
    (out, loop_len, pos, tracks, rec_pending)
}

#[test]
fn looper_on_helper_core_matches_single_core_and_keeps_meters() {
    let (single_out, single_len, single_pos, single_tracks, single_pending) =
        looper_on_helper(false);
    let (dual_out, dual_len, dual_pos, dual_tracks, dual_pending) = looper_on_helper(true);
    // 2 コアではルーパーが補助コアに回るため、最初の 1 ブロック遅延分だけ遅れて同じ音・状態になる
    compare(&single_out, &dual_out, 32, &[]);
    assert!((single_len - dual_len).abs() < 1e-6);
    assert!((single_pos - dual_pos).abs() < 0.01);
    assert_eq!(single_tracks, dual_tracks);
    assert_eq!(single_pending, dual_pending);
    assert!(dual_len > 0.0);
}

#[test]
fn looper_continues_after_helper_stall_fallback_to_single_core() {
    let g = graph(false);
    let lp = g.add_node("looper", 0., 0.).unwrap();
    g.connect("n1", &lp).unwrap();
    g.connect(&lp, "n2").unwrap();
    let cfg = AudioRtConfig::new(None, None, Some("invalid".into())).unwrap();
    let sh = Arc::new(Shared::with_rt(g, cfg));
    let mut engine = Engine::new(sh.clone(), None);
    assert!(sh.helper_error.lock().unwrap().is_some());
    let now = Instant::now();
    sh.graph
        .run_action(&FootAction::LooperRec, None, now)
        .unwrap();
    for _ in 0..10 {
        let mut buf = [0f32; 32];
        engine.render(32, Some((&mut buf, 1)));
    }
    sh.graph
        .run_action(&FootAction::LooperRec, None, now)
        .unwrap();
    let mut buf = [0f32; 32];
    engine.render(32, Some((&mut buf, 1)));
    let meters = sh.graph.take_meters();
    assert!(meters[&lp]["looper"]["loop_len"].as_f64().unwrap() > 0.0);
    assert_eq!(sh.meters.helper_load.load(), 0.0);
}
