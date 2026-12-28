//! 音声スレッドの処理 (Engine::render) がヒープを確保しないことを、アロケータを差し替えて確かめる。

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use vertfx::assets::nam::load_nam;
use vertfx::assets::wav::Sample;
use vertfx::control::library::FootAction;
use vertfx::control::{Engine, GraphStore, LiveOp, Shared, demo};
use vertfx::nodes::Resources;
use vertfx::realtime::rig::Capture;
use vertfx::realtime::{AudioRtConfig, CpuSet, MAX_BLOCK, RtThreadKind, apply_audio_thread_rt};
use vertfx_dsp::core::convolver::Ir;

struct CountingAlloc;

static GRAPH: AtomicBool = AtomicBool::new(false);
static SCENES: AtomicBool = AtomicBool::new(false);
static ALLOCS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static HELPER: Cell<Option<&'static AtomicBool>> = const { Cell::new(None) };
    static COUNTING: Cell<bool> = const { Cell::new(false) };
}

fn counting() -> bool {
    COUNTING.with(Cell::get)
        || (HELPER
            .with(Cell::get)
            .is_some_and(|gate| gate.load(Ordering::Acquire)))
}

// SAFETY: 実際のメモリ管理はすべて標準の System アロケータへそのまま委譲するため、GlobalAlloc の契約を満たす
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if counting() {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: 呼び出し元から渡された layout をそのまま System.alloc に渡している
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if counting() {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: System.alloc で確保した ptr と対応する layout をそのまま System.dealloc に渡している
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if counting() {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: System.alloc で確保した ptr と対応する layout・new_size をそのまま System.realloc に渡している
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

fn sample(name: &str, len: usize) -> Sample {
    Sample {
        name: name.into(),
        path: PathBuf::from(name),
        frames: (0..len).map(|i| ((i as f32) * 0.05).sin() * 0.3).collect(),
        source_rate: 48000,
        source_channels: 1,
    }
}

#[test]
fn render_does_not_allocate() {
    for dual in [false, true] {
        render_graph(dual);
    }
}

// 切り替え直後は render の外でも補助が旧配線を処理する。起動から最後の回収まで計数する。
fn count_helper(engine: &mut Engine, gate: &'static AtomicBool) {
    engine
        .enable_pipeline(128, move || {
            HELPER.with(|c| c.set(Some(gate)));
            Ok(())
        })
        .unwrap();
    // 補助スレッドが起動通知の mpsc::Sender を解放して処理ループに入ってから計数を始める。
    // 先に gate を立てると、mpsc::Sender::drop（スレッド横断で 2 回の解放）を誤って数える。
    engine.render(128, None);
    engine.settle();
    gate.store(true, Ordering::Release);
}

fn finish_helper(engine: &mut Engine, shared: &Shared, gate: &AtomicBool) {
    COUNTING.with(|c| c.set(true));
    engine.settle();
    COUNTING.with(|c| c.set(false));
    gate.store(false, Ordering::Release);
    assert!(!shared.meters.helper_stalled.load(Ordering::Relaxed));
    assert!(shared.meters.helper_load.load() > 0.);
}

fn render_graph(dual: bool) {
    let gate = &GRAPH;
    let ir = |name: &str, d: usize| {
        let h: Vec<f64> = (0..600).map(|i| if i == d { 1.0 } else { 0.0 }).collect();
        Arc::new(Ir::from_samples(name, &h, 48000.0).unwrap())
    };
    let nam = |name: &str| {
        let path = format!(
            "{}/tests/fixtures/nam/{name}.nam",
            env!("CARGO_MANIFEST_DIR")
        );
        load_nam(std::path::Path::new(&path), MAX_BLOCK).unwrap()
    };
    let res = Arc::new(Resources {
        nams: vec![
            nam("wavenet_a1_standard"),
            nam("A2").with_clean_channel(-40.0, MAX_BLOCK),
            nam("lstm"),
        ],
        irs: vec![ir("x", 0), ir("y", 5)],
        nam_packs: vec![],
    });
    let samples = Arc::new(vec![
        Arc::new(sample("a", 48000)),
        Arc::new(sample("b", 30000)),
    ]);
    let graph = GraphStore::load(None, res, samples, MAX_BLOCK).unwrap();
    let (input, out) = ("n1", "n2");
    // WAV → BD-2 → NAM → IR → ブラウザ出力 と、WAV → 2 つ目の IR → ブラウザ出力 の並列。
    // インターフェースの入力 2 → インターフェースの出力 1
    let bd2 = graph.add_node("bd2", 0.0, 0.0).unwrap();
    let amp = graph.add_node("nam:wavenet_a1_standard", 0.0, 0.0).unwrap();
    let amp_a2 = graph.add_node("nam:A2", 0.0, 0.0).unwrap();
    let cab = graph.add_node("ir:x", 0.0, 0.0).unwrap();
    let eq = graph.add_node("ir:y", 0.0, 0.0).unwrap();
    graph.connect(input, &bd2).unwrap();
    graph.connect(&bd2, &amp).unwrap();
    graph.connect(&amp, &cab).unwrap();
    graph.connect(&cab, out).unwrap();
    graph.connect(&bd2, &amp_a2).unwrap();
    graph.connect(&amp_a2, out).unwrap();
    graph.connect(input, &eq).unwrap();
    // 2 つ目の IR の後ろにディレイとリバーブを直列に挟む
    // ディレイの前に TS808 と Jan Ray と Xotic 3 兄弟と Stella（推定）と monica（推定）と Zendrive と Dumbloid と DM-2 と Octavia と Big Muff を挟む
    let ts = graph.add_node("ts808", 0.0, 0.0).unwrap();
    let janray = graph.add_node("janray", 0.0, 0.0).unwrap();
    let ac = graph.add_node("acbooster", 0.0, 0.0).unwrap();
    let rc = graph.add_node("rcbooster", 0.0, 0.0).unwrap();
    let bb = graph.add_node("bbpreamp", 0.0, 0.0).unwrap();
    let stella = graph.add_node("stella", 0.0, 0.0).unwrap();
    let monica = graph.add_node("monica", 0.0, 0.0).unwrap();
    let zendrive = graph.add_node("zendrive", 0.0, 0.0).unwrap();
    let dumbloid = graph.add_node("dumbloid", 0.0, 0.0).unwrap();
    let dm2 = graph.add_node("dm2", 0.0, 0.0).unwrap();
    let octavia = graph.add_node("octavia", 0.0, 0.0).unwrap();
    let bigmuff = graph.add_node("bigmuff", 0.0, 0.0).unwrap();
    let delay = graph.add_node("delay", 0.0, 0.0).unwrap();
    let reverb = graph.add_node("reverb", 0.0, 0.0).unwrap();
    let spring = graph.add_node("spring", 0.0, 0.0).unwrap();
    graph.connect(&eq, &ts).unwrap();
    graph.connect(&ts, &janray).unwrap();
    graph.connect(&janray, &ac).unwrap();
    graph.connect(&ac, &rc).unwrap();
    graph.connect(&rc, &bb).unwrap();
    graph.connect(&bb, &stella).unwrap();
    graph.connect(&stella, &monica).unwrap();
    graph.connect(&monica, &zendrive).unwrap();
    graph.connect(&zendrive, &dumbloid).unwrap();
    graph.connect(&dumbloid, &dm2).unwrap();
    graph.connect(&dm2, &octavia).unwrap();
    graph.connect(&octavia, &bigmuff).unwrap();
    graph.connect(&bigmuff, &delay).unwrap();
    graph.connect(&delay, &reverb).unwrap();
    graph.connect(&reverb, &spring).unwrap();
    graph.connect(&spring, out).unwrap();
    // 2 つ目の IR の出口をループスイッチャーにも通す: ループ 1 に IR、ループ 2 は SEND と RETURN を直結
    let sw = graph.add_node("switcher", 0.0, 0.0).unwrap();
    let loop_ir = graph.add_node("ir:y", 0.0, 0.0).unwrap();
    graph.connect(&eq, &sw).unwrap();
    graph.connect_ports(&sw, "send1", &loop_ir, "").unwrap();
    graph.connect_ports(&loop_ir, "", &sw, "ret1").unwrap();
    graph.connect_ports(&sw, "send2", &sw, "ret2").unwrap();
    graph.connect(&sw, out).unwrap();
    // ルーパーを出力の直前に並列で足す
    let looper = graph.add_node("looper", 0.0, 0.0).unwrap();
    graph.connect(&eq, &looper).unwrap();
    graph.connect(&looper, out).unwrap();
    let dev_in = graph.add_node("input", 0.0, 0.0).unwrap();
    graph.set_port(&dev_in, "ch:2@device:x").unwrap();
    let dev_out = graph.add_node("output", 0.0, 0.0).unwrap();
    graph.set_port(&dev_out, "ch:1@device:x").unwrap();
    graph.connect(&dev_in, &dev_out).unwrap();

    let (mut rec, cons) = rtrb::RingBuffer::new(48000 * 2);
    // 音声スレッドの RT 設定（失敗時の errno 記録を含む）がヒープを確保しないことも計数区間で確かめる
    let rt_config = AudioRtConfig::new(Some(CpuSet::parse("1023").unwrap()), None, None).unwrap();
    let shared = Arc::new(Shared::with_rt(graph, rt_config));
    let mut engine = Engine::new(
        shared.clone(),
        Some(Capture {
            ring: cons,
            channels: 2,
        }),
    );
    if dual {
        count_helper(&mut engine, gate);
    }
    let mut buf = vec![0f32; 480 * 2];
    let g = &shared.graph;
    g.set_bypass(input, false).unwrap();

    let mut extra: Option<String> = None;
    let mut cable: Option<String> = None;
    let mut heard = 0f32;
    let mut browser_peak = -120f64;
    let mut saw_rec_pending = false;
    let mut saw_rec_track = false;
    let mut saw_auto_finish = false;
    let mut saw_pending_mute = false;
    let mut saw_muted = false;
    let mut saw_wave_update = false;
    for i in 0..300 {
        // 制御スレッドの操作（ヒープを使ってよい）: つまみ・ON/OFF・配線・ノードの追加と削除・再生の操作
        g.set_param(&bd2, "gain", (i % 10) as f64 / 10.0).unwrap();
        g.set_param(&bd2, "tone_cap_nf", 18.0 + i as f64 * 0.2)
            .unwrap();
        g.set_param(&amp, "input_db", (i % 5) as f64).unwrap();
        g.set_param(&amp_a2, "channel", ((i / 9) % 2) as f64)
            .unwrap();
        g.set_param(out, "master_db", -((i % 6) as f64)).unwrap();
        g.set_bypass(&bd2, (i / 50) % 2 == 1).unwrap();
        g.set_param(&delay, "time", 100.0 + i as f64).unwrap();
        g.set_param(&dm2, "repeat_rate", (i % 10) as f64 / 10.0)
            .unwrap();
        g.set_param(&dm2, "echo", 0.5).unwrap();
        g.set_param(&dm2, "intensity", 0.4).unwrap();
        // ポットを動かして行列を組み直しても確保しない
        g.set_param(&ts, "drive", (i % 10) as f64 / 10.0).unwrap();
        g.set_param(&janray, "gain", (i % 10) as f64 / 10.0)
            .unwrap();
        g.set_param(&ac, "gain", (i % 10) as f64 / 10.0).unwrap();
        g.set_param(&rc, "bass", (i % 10) as f64 / 10.0).unwrap();
        g.set_param(&bb, "volume", (i % 10) as f64 / 10.0).unwrap();
        g.set_param(&stella, "gain", (i % 10) as f64 / 10.0)
            .unwrap();
        g.set_param(&stella, "treble", (i % 10) as f64 / 10.0)
            .unwrap();
        g.set_param(&monica, "gain", (i % 10) as f64 / 10.0)
            .unwrap();
        g.set_param(&monica, "low_boost", (i % 10) as f64 / 10.0)
            .unwrap();
        g.set_param(&zendrive, "gain", (i % 10) as f64 / 10.0)
            .unwrap();
        g.set_param(&zendrive, "voice", (i % 10) as f64 / 10.0)
            .unwrap();
        g.set_param(&dumbloid, "drive", (i % 10) as f64 / 10.0)
            .unwrap();
        g.set_param(&dumbloid, "accent", ((i + 4) % 10) as f64 / 10.0)
            .unwrap();
        g.set_param(&dumbloid, "jazz", ((i / 15) % 2) as f64)
            .unwrap();
        g.set_param(&octavia, "boost", (i % 10) as f64 / 10.0)
            .unwrap();
        g.set_param(&octavia, "volume", ((i + 3) % 10) as f64 / 10.0)
            .unwrap();
        g.set_param(&bigmuff, "sustain", (i % 10) as f64 / 10.0)
            .unwrap();
        g.set_param(&bigmuff, "tone", ((i + 5) % 10) as f64 / 10.0)
            .unwrap();
        // 部品を交換しても確保しない（コンデンサ・抵抗・ダイオード・hFE）
        g.set_param(&bigmuff, "c9", 1.0 + (i % 10) as f64).unwrap();
        g.set_param(&bigmuff, "r8", 10.0 + (i % 7) as f64 * 5.0)
            .unwrap();
        g.set_param(
            &bigmuff,
            "diode_is",
            if (i / 20) % 2 == 0 { 2.52e-9 } else { 1.4e-7 },
        )
        .unwrap();
        g.set_param(&bigmuff, "hfe", 150.0 + (i % 5) as f64 * 100.0)
            .unwrap();
        g.set_param(&reverb, "decay", 0.5 + (i % 7) as f64).unwrap();
        g.set_param(&spring, "dwell", (i % 10) as f64 / 10.0)
            .unwrap();
        g.set_param(&spring, "tone", ((i + 3) % 10) as f64 / 10.0)
            .unwrap();
        // スイッチャーのループを踏みかえる
        for (l, every) in [(1, 7), (2, 11), (3, 13)] {
            g.set_param(&sw, &format!("loop{l}"), ((i / every) % 2) as f64)
                .unwrap();
        }
        // ルーパーの録音・頭待ち・自動終了・重ね録り・Retarget・分割マージ・波形再計算・取り消し・ミュート待ち・消去が音声スレッドで確保しない
        match i {
            2 => {
                // 最初の録音開始（10 ブロック = 4800 サンプル）
                g.run_short_action(&FootAction::LooperRec, std::time::Instant::now())
                    .unwrap();
            }
            12 => {
                // 最初の録音終了（loop_len = 4800 サンプル = 10 ブロック）
                g.run_action(&FootAction::LooperRec, None, std::time::Instant::now())
                    .unwrap();
            }
            15 => {
                // 再生中の 2 本目録音は待ちになり、頭（i=22）で開始→1 周（i=32）で自動終了する
                g.run_action(&FootAction::LooperRec, None, std::time::Instant::now())
                    .unwrap();
            }
            38 => {
                // 再生中のミュートは待ちになり、頭（i=42）で切り替わる
                g.run_action(&FootAction::LooperMute, None, std::time::Instant::now())
                    .unwrap();
            }
            48 => {
                // 短押し Rec（待ち）→ 2 回踏み Overdub（待ち取消＋即重ね録り）
                let u = g
                    .run_short_action(&FootAction::LooperRec, std::time::Instant::now())
                    .unwrap();
                g.run_action(&FootAction::LooperOverdub, u, std::time::Instant::now())
                    .unwrap();
            }
            60 => {
                // 重ね録り終了 → 波形再計算ジョブを走らせる
                g.run_action(&FootAction::LooperOverdub, None, std::time::Instant::now())
                    .unwrap();
            }
            65 => {
                // 停止してから即座に録音を開始し、分割マージ（pending_merges）を実際に積む
                g.run_action(&FootAction::LooperPlayStop, None, std::time::Instant::now())
                    .unwrap();
            }
            68 => {
                g.run_action(&FootAction::LooperRec, None, std::time::Instant::now())
                    .unwrap();
            }
            82 => {
                // 取り消し・やり直し（波形再送を含む）
                g.run_action(&FootAction::LooperUndo, None, std::time::Instant::now())
                    .unwrap();
            }
            86 => {
                g.run_action(&FootAction::LooperUndo, None, std::time::Instant::now())
                    .unwrap();
            }
            92 => {
                // 短押し Rec（待ち）を取り消す（RevertShort）
                let u = g
                    .run_short_action(&FootAction::LooperRec, std::time::Instant::now())
                    .unwrap();
                g.run_action(&FootAction::Boost, u, std::time::Instant::now())
                    .unwrap();
            }
            96 => {
                // 短押し Mute（待ち）を取り消す（RevertShort）
                let u = g
                    .run_short_action(&FootAction::LooperMute, std::time::Instant::now())
                    .unwrap();
                g.run_action(&FootAction::Boost, u, std::time::Instant::now())
                    .unwrap();
            }
            105 => {
                g.run_action(
                    &FootAction::LooperClearTrack,
                    None,
                    std::time::Instant::now(),
                )
                .unwrap();
            }
            130 => {
                g.run_action(&FootAction::LooperClearAll, None, std::time::Instant::now())
                    .unwrap();
            }
            _ => {}
        }
        if i % 10 == 0 {
            let _ = g.maintain_looper();
        }
        if i % 40 == 10 {
            let id = g.add_node("lstm_missing_check", 0.0, 0.0);
            assert!(id.is_err(), "知らない製品は置けない");
            let n = g.add_node("nam:lstm", 0.0, 0.0).unwrap();
            cable = Some(g.connect(&bd2, &n).unwrap());
            g.connect(&n, out).unwrap();
            extra = Some(n);
        }
        if i % 40 == 25 {
            if let Some(c) = cable.take() {
                g.disconnect(&c).unwrap();
            }
            if let Some(n) = extra.take() {
                g.remove_node(&n).unwrap();
            }
        }
        if i % 60 == 30 {
            // 出力ノードの追加と削除（ブラウザへの受け口も増減する）
            let o = g.add_node("output", 0.0, 0.0).unwrap();
            g.connect(&eq, &o).unwrap();
            g.remove_node(&o).unwrap();
        }
        if i == 100 {
            g.set_sample(input, 1).unwrap();
        }
        if i == 150 {
            g.set_bypass(input, true).unwrap();
            g.set_bypass(&dev_in, true).unwrap();
        }
        if i == 200 {
            g.seek(input, 0.1).unwrap();
            g.set_bypass(input, false).unwrap();
            g.set_bypass(&dev_in, false).unwrap();
            g.set_port(&dev_out, "ch:2@device:x").unwrap();
        }
        for k in 0..480 {
            let _ = rec.push(0.0);
            let _ = rec.push(((k as f32) * 0.07).sin() * 0.2);
        }
        buf.fill(0.0);
        COUNTING.with(|c| c.set(true));
        if i == 0 {
            apply_audio_thread_rt(&shared.rt_config, &shared.audio_rt, RtThreadKind::Device);
        }
        engine.render(480, Some((&mut buf, 2)));
        COUNTING.with(|c| c.set(false));
        heard = heard.max(buf.iter().fold(0f32, |m, v| m.max(v.abs())));
        // ブラウザへ配る係の代わりに読み捨てる
        for t in g.taps().iter_mut() {
            let n = t.ring.slots();
            t.ring.read_chunk(n).unwrap().commit_all();
        }
        let _ = g.take_loads();
        let m = g.take_meters();
        browser_peak = browser_peak.max(m[out]["peak_db"].as_f64().unwrap());
        if let Some(lp) = m.values().find_map(|v| v.get("looper")) {
            let phase = lp["phase"].as_str().unwrap_or("");
            if lp["rec_pending"].as_bool() == Some(true) {
                saw_rec_pending = true;
            }
            if phase == "rec_track" {
                saw_rec_track = true;
            }
            if saw_rec_track
                && phase == "playing"
                && lp["tracks"].as_array().is_some_and(|a| a.len() >= 2)
            {
                saw_auto_finish = true;
            }
            if lp["tracks"]
                .as_array()
                .is_some_and(|a| a.iter().any(|t| t["pending_mute"].as_bool() == Some(true)))
            {
                saw_pending_mute = true;
            }
            if lp["tracks"]
                .as_array()
                .is_some_and(|a| a.iter().any(|t| t["muted"].as_bool() == Some(true)))
            {
                saw_muted = true;
            }
            if lp["wave_updates"]
                .as_object()
                .is_some_and(|w| !w.is_empty())
            {
                saw_wave_update = true;
            }
        }
    }

    if dual {
        finish_helper(&mut engine, &shared, gate);
    }
    assert_eq!(
        ALLOCS.load(Ordering::Relaxed),
        0,
        "Engine::render がヒープを確保・解放した"
    );
    assert!(
        saw_rec_pending,
        "録音待ちの経路を通っていない (dual={dual})"
    );
    assert!(
        saw_rec_track,
        "頭での録音開始の経路を通っていない (dual={dual})"
    );
    assert!(
        saw_auto_finish,
        "1 周での自動終了の経路を通っていない (dual={dual})"
    );
    assert!(
        saw_pending_mute,
        "ミュート待ちの経路を通っていない (dual={dual})"
    );
    assert!(
        saw_muted,
        "頭でのミュート切替の経路を通っていない (dual={dual})"
    );
    assert!(
        saw_wave_update,
        "波形差分送信の経路を通っていない (dual={dual})"
    );
    assert!(buf.iter().all(|v| v.is_finite()));
    assert!(heard > 0.1, "インターフェースへ音が出ていない");
    assert!(browser_peak > -60.0, "ブラウザ出力に音が出ていない");
}

#[test]
fn switching_scenes_and_patches_does_not_allocate() {
    for dual in [false, true] {
        switch_scenes(dual);
    }
}

fn switch_scenes(dual: bool) {
    let gate = &SCENES;
    // 見本のパッチはキャビに IR を使う（無いと部品が作られず鳴らない）
    let h: Vec<f64> = (0..600).map(|i| if i == 0 { 1.0 } else { 0.0 }).collect();
    let ir = Ir::from_samples("04-greenback-e606", &h, 48000.0).unwrap();
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![Arc::new(ir)],
        nam_packs: vec![],
    });
    let samples = ["riff1", "riff3"].map(|n| Arc::new(sample(n, 48000)));
    let samples = Arc::new(samples.to_vec());
    let graph = GraphStore::load_or(None, res, samples, MAX_BLOCK, demo::library()).unwrap();
    let shared = Arc::new(Shared::new(graph));
    let mut engine = Engine::new(shared.clone(), None);
    if dual {
        count_helper(&mut engine, gate);
    }
    let g = &shared.graph;
    let open = |at: usize| {
        let setlist = "l40".to_string();
        g.live_op(LiveOp::GotoSetlist { setlist, at }).unwrap();
    };
    open(0);
    g.set_bypass("n1", false).unwrap();
    let mut heard = [0f32; 3];
    let mut at = 0;
    for i in 0..240 {
        let now = std::time::Instant::now();
        // シーンを 1 つずつ進め、パッチの最後まで来たらセットリストの次（別のパッチ）へ替える
        if g.run_action(&FootAction::NextScene, None, now)
            .unwrap()
            .is_none()
        {
            at = (at + 1) % 3;
            open(at);
        }
        if i % 5 == 0 {
            g.run_action(&FootAction::Boost, None, now).unwrap();
        }
        if i == 30 || i == 60 {
            g.run_action(&FootAction::Tuner, None, now).unwrap();
        }
        for _ in 0..4 {
            COUNTING.with(|c| c.set(true));
            engine.render(480, None);
            COUNTING.with(|c| c.set(false));
        }
        for t in g.taps().iter_mut() {
            let c = t.ring.read_chunk(t.ring.slots()).unwrap();
            let (a, b) = c.as_slices();
            let peak = a.iter().chain(b).fold(0f32, |m, v| m.max(v.abs()));
            heard[at] = heard[at].max(peak);
            c.commit_all();
        }
    }
    if dual {
        finish_helper(&mut engine, &shared, gate);
    }
    assert_eq!(
        ALLOCS.load(Ordering::Relaxed),
        0,
        "Engine::render がヒープを確保・解放した"
    );
    assert!(
        heard.iter().all(|p| *p > 0.01),
        "鳴らないパッチがある: {heard:?}"
    );
}

#[test]
fn stella_recovery_does_not_allocate() {
    // 強い 4kHz 信号と NaN を含む音源を stella へ流し、失敗と自動復帰の経路でも
    // 音声スレッド（Engine::render）がヒープを確保しないことを確かめる
    let mut frames = Vec::with_capacity(48000);
    for t in 0..4800 {
        frames.push((2.0 * std::f32::consts::PI * 4000.0 * t as f32 / 48000.0).sin() * 2.0);
    }
    frames.extend(std::iter::repeat_n(f32::NAN, 128));
    frames.extend(std::iter::repeat_n(0.0f32, 48000 - frames.len()));
    let samples = Arc::new(vec![Arc::new(Sample {
        name: "fault".into(),
        path: PathBuf::from("fault"),
        frames,
        source_rate: 48000,
        source_channels: 1,
    })]);
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![],
    });
    let graph = GraphStore::load(None, res, samples, MAX_BLOCK).unwrap();
    let (input, out) = ("n1", "n2");
    let stella = graph.add_node("stella", 0.0, 0.0).unwrap();
    graph.connect(input, &stella).unwrap();
    graph.connect(&stella, out).unwrap();
    let shared = Arc::new(Shared::new(graph));
    let mut engine = Engine::new(shared.clone(), None);
    let g = &shared.graph;
    g.set_bypass(input, false).unwrap();

    for _ in 0..100 {
        COUNTING.with(|c| c.set(true));
        engine.render(256, None);
        COUNTING.with(|c| c.set(false));
        for t in g.taps().iter_mut() {
            let n = t.ring.slots();
            t.ring.read_chunk(n).unwrap().commit_all();
        }
    }
    let failures = shared.meters.amp_failures.load(Ordering::Relaxed);
    assert!(failures > 0, "失敗の経路が通っていない");
    assert_eq!(
        ALLOCS.load(Ordering::Relaxed),
        0,
        "失敗・復帰時に Engine::render がヒープを確保・解放した"
    );

    // 同じ信号で Stella 自体を回し、実際に自動復帰（recoveries > 0）を通りつつ
    // ヒープを確保しないことも確かめる
    let mut st = vertfx_dsp::circuits::stella::Stella::new(48000.0, 256);
    st.jump_to_target();
    let mut out = vec![0.0; 256];
    for pos in (0..25600).step_by(256) {
        let inp: Vec<f64> = g.samples()[0].frames[pos..pos + 256]
            .iter()
            .map(|&v| v as f64)
            .collect();
        COUNTING.with(|c| c.set(true));
        st.process(&inp, &mut out);
        COUNTING.with(|c| c.set(false));
    }
    assert!(
        st.recoveries() > 0,
        "自動復帰の経路が通っていない (failures={})",
        st.newton_failures()
    );
    assert_eq!(
        ALLOCS.load(Ordering::Relaxed),
        0,
        "自動復帰時に Stella::process がヒープを確保・解放した"
    );
}

static NAMPACK_SWAP: AtomicBool = AtomicBool::new(false);

#[test]
fn swapping_nampack_variant_does_not_allocate() {
    for dual in [false, true] {
        swap_nampack_variant(dual);
    }
}

fn swap_nampack_variant(dual: bool) {
    use std::collections::HashSet;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    let gate = &NAMPACK_SWAP;
    let dir = std::env::temp_dir().join(format!(
        "vertfx-no-alloc-nampack-{}-{dual}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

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
        zw.start_file("01_clean.nam", opts).unwrap();
        zw.write_all(&lstm).unwrap();
        zw.start_file("02_lead.nam", opts).unwrap();
        zw.write_all(&wn).unwrap();
        zw.finish().unwrap();
    }
    let pack = vertfx::assets::nampack::import_nam_pack_zip(
        &dir,
        Some("SwapPack.zip"),
        &buf.into_inner(),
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
    let samples = Arc::new(vec![Arc::new(sample("a", 48000))]);
    let graph = GraphStore::load(None, res, samples, MAX_BLOCK).unwrap();
    let node_id = graph.add_node(&kind, 0.0, 0.0).unwrap();
    graph.connect("n1", &node_id).unwrap();
    graph.connect(&node_id, "n2").unwrap();
    graph.set_bypass("n1", false).unwrap();

    let shared = Arc::new(Shared::new(graph));
    let mut engine = Engine::new(shared.clone(), None);
    if dual {
        count_helper(&mut engine, gate);
    }
    let g = &shared.graph;

    let mut last_energy = Vec::new();
    for i in 0..12 {
        let next = (i % 2) as f64;
        g.set_param(&node_id, "variant", next).unwrap();
        let mut out_samples = Vec::new();
        for _ in 0..4 {
            COUNTING.with(|c| c.set(true));
            engine.render(480, None);
            COUNTING.with(|c| c.set(false));
        }
        for t in g.taps().iter_mut() {
            while let Ok(v) = t.ring.pop() {
                out_samples.push(v);
            }
        }
        let rms = (out_samples
            .iter()
            .map(|&x| (x as f64) * (x as f64))
            .sum::<f64>()
            / out_samples.len().max(1) as f64)
            .sqrt();
        last_energy.push(rms);
    }
    if dual {
        finish_helper(&mut engine, &shared, gate);
    }
    assert!(
        last_energy.iter().any(|&e| e > 1e-4),
        "差し替え後の出力が無音でないことを確認すべき (dual={dual})"
    );
    assert_eq!(
        ALLOCS.load(Ordering::Relaxed),
        0,
        "NAM パックの variant 差し替え時にヒープを確保・解放した (dual={dual})"
    );
    // 偶数・奇数で異なるモデル（LSTM / WaveNet）が実際に差し替わっていることを確かめる
    let even_avg: f64 = last_energy[2..].iter().step_by(2).sum::<f64>() / 5.0;
    let odd_avg: f64 = last_energy[3..].iter().step_by(2).sum::<f64>() / 5.0;
    assert!(
        (even_avg - odd_avg).abs() > 1e-5,
        "SwapDsp が実際に反映され出力が変わるべき (dual={dual}, even={even_avg}, odd={odd_avg})"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
