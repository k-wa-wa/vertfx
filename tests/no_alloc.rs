//! 音声スレッドの処理 (Engine::render) がヒープを確保しないことを、アロケータを差し替えて確かめる。

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use vertfx::dsp::convolver::Ir;
use vertfx::dsp::nam::NamModel;
use vertfx::engine::{Engine, Shared};
use vertfx::params;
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
        Ir::from_samples(name, &h, 48000.0).unwrap()
    };
    let nam = |name: &str| {
        let path = format!(
            "{}/tests/fixtures/nam/{name}.nam",
            env!("CARGO_MANIFEST_DIR")
        );
        NamModel::load(std::path::Path::new(&path), vertfx::engine::MAX_BLOCK).unwrap()
    };
    let shared = Arc::new(Shared::new(
        vec![sample("a", 48000), sample("b", 30000)],
        vec![ir("x", 0), ir("y", 5)],
        vec![nam("wavenet_a1_standard"), nam("lstm")],
    ));
    let mut engine = Engine::new(shared.clone());
    let mut out = vec![0f32; 480];
    shared.playing.store(true, Ordering::Relaxed);

    COUNTING.with(|c| c.set(true));
    for i in 0..300 {
        // 再生中にパラメータ・音源・ループ・シーク・バイパスを変える
        shared
            .params
            .set(params::find("gain").unwrap(), (i % 10) as f64 / 10.0);
        shared
            .params
            .set(params::find("tone_cap_nf").unwrap(), 18.0 + i as f64 * 0.2);
        shared
            .params
            .set(params::find("bypass").unwrap(), ((i / 50) % 2) as f64);
        // アンプのつまみと種類（OFF → NAM 2 つ → 回路モデル）を動かす
        shared
            .params
            .set(params::find("amp_volume").unwrap(), (i % 7) as f64 / 7.0);
        shared
            .params
            .set(params::find("amp_type").unwrap(), ((i / 30) % 4) as f64);
        shared
            .params
            .set(params::find("nam_input_db").unwrap(), (i % 5) as f64);
        // キャビの種類を 簡易 EQ → IR x → IR y と切り替える
        shared
            .params
            .set(params::find("cab_type").unwrap(), ((i / 40) % 3) as f64);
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
        engine.render(&mut out);
    }
    COUNTING.with(|c| c.set(false));

    assert_eq!(
        ALLOCS.load(Ordering::Relaxed),
        0,
        "Engine::render がヒープを確保・解放した"
    );
    assert!(out.iter().all(|v| v.is_finite()));
}
