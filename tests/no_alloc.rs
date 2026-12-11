//! 音声スレッドの処理 (Engine::render) がヒープを確保しないことを、アロケータを差し替えて確かめる。

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use vertfx::dsp::convolver::Ir;
use vertfx::dsp::nam::NamModel;
use vertfx::dsp::nodes::Resources;
use vertfx::engine::{Engine, MAX_BLOCK, Shared};
use vertfx::graph::GraphStore;
use vertfx::wav::Sample;

struct CountingAlloc;

static ALLOCS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.with(|c| c.get()) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if COUNTING.with(|c| c.get()) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if COUNTING.with(|c| c.get()) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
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
    let ir = |name: &str, d: usize| {
        let h: Vec<f64> = (0..600).map(|i| if i == d { 1.0 } else { 0.0 }).collect();
        Arc::new(Ir::from_samples(name, &h, 48000.0).unwrap())
    };
    let nam = |name: &str| {
        let path = format!(
            "{}/tests/fixtures/nam/{name}.nam",
            env!("CARGO_MANIFEST_DIR")
        );
        NamModel::load(std::path::Path::new(&path), MAX_BLOCK).unwrap()
    };
    let res = Arc::new(Resources {
        nams: vec![nam("wavenet_a1_standard"), nam("lstm")],
        irs: vec![ir("x", 0), ir("y", 5)],
    });
    let graph = GraphStore::load(None, res, MAX_BLOCK).unwrap();
    // in → BD-2 → NAM → IR → out と、in → 簡易キャビ → out の並列
    let bd2 = graph.add_node("bd2", 0.0, 0.0).unwrap();
    let amp = graph.add_node("nam:wavenet_a1_standard", 0.0, 0.0).unwrap();
    let cab = graph.add_node("ir:x", 0.0, 0.0).unwrap();
    let eq = graph.add_node("cab_eq", 0.0, 0.0).unwrap();
    graph.connect("in", &bd2).unwrap();
    graph.connect(&bd2, &amp).unwrap();
    graph.connect(&amp, &cab).unwrap();
    graph.connect(&cab, "out").unwrap();
    graph.connect("in", &eq).unwrap();
    graph.connect(&eq, "out").unwrap();

    let shared = Arc::new(Shared::new(
        vec![sample("a", 48000), sample("b", 30000)],
        graph,
    ));
    let mut engine = Engine::new(shared.clone());
    let mut out = vec![0f32; 480];
    shared.playing.store(true, Ordering::Relaxed);

    let g = &shared.graph;
    let mut extra: Option<String> = None;
    let mut cable: Option<String> = None;
    for i in 0..300 {
        // 制御スレッドの操作（ヒープを使ってよい）: つまみ・ON/OFF・配線・ノードの追加と削除
        g.set_param(&bd2, "gain", (i % 10) as f64 / 10.0).unwrap();
        g.set_param(&bd2, "tone_cap_nf", 18.0 + i as f64 * 0.2)
            .unwrap();
        g.set_param(&amp, "input_db", (i % 5) as f64).unwrap();
        g.set_param("out", "master_db", -((i % 6) as f64)).unwrap();
        g.set_bypass(&bd2, (i / 50) % 2 == 1).unwrap();
        if i % 40 == 10 {
            let id = g.add_node("lstm_missing_check", 0.0, 0.0);
            assert!(id.is_err(), "知らない製品は置けない");
            let n = g.add_node("nam:lstm", 0.0, 0.0).unwrap();
            cable = Some(g.connect(&bd2, &n).unwrap());
            g.connect(&n, "out").unwrap();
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
        if i == 100 {
            shared.current.store(1, Ordering::Relaxed);
        }
        if i == 150 {
            shared.loop_start.store(1000, Ordering::Relaxed);
            shared.loop_end.store(9000, Ordering::Relaxed);
        }
        if i == 200 {
            shared.seek.store(5000, Ordering::Relaxed);
        }
        COUNTING.with(|c| c.set(true));
        engine.render(&mut out);
        COUNTING.with(|c| c.set(false));
        let _ = g.take_loads();
    }

    assert_eq!(
        ALLOCS.load(Ordering::Relaxed),
        0,
        "Engine::render がヒープを確保・解放した"
    );
    assert!(out.iter().all(|v| v.is_finite()));
    assert!(out.iter().any(|v| v.abs() > 1e-4), "音が出ていない");
}
