//! 音声エンジン: 入力（音源のループ再生か USB 入力）と、配線（`crate::rig`）を回す。
//! `Engine::render` は音声スレッドから呼ばれる。ヒープ確保・ロック・I/O をしない。
//! 制御スレッドとは `Shared` の原子変数だけでやりとりする。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crate::dsp::bd2::BASE_RATE;
use crate::graph::GraphStore;
use crate::input::InputManager;
use crate::rig::Rig;
use crate::wav::Sample;

/// 一度に処理する最大のフレーム数
pub const MAX_BLOCK: usize = 512;
/// 再生・停止とループの継ぎ目のフェード時間
const FADE_SEC: f64 = 0.005;

/// f32 を原子的に読み書きする
#[derive(Default)]
pub struct AtomicF32(AtomicU32);

impl AtomicF32 {
    pub fn new(v: f32) -> Self {
        Self(AtomicU32::new(v.to_bits()))
    }
    pub fn load(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
    pub fn store(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed)
    }
    /// 今より大きいときだけ書く
    pub fn fetch_max(&self, v: f32) {
        let mut cur = self.0.load(Ordering::Relaxed);
        while v > f32::from_bits(cur) {
            match self.0.compare_exchange_weak(
                cur,
                v.to_bits(),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(c) => cur = c,
            }
        }
    }
    /// 読んでから `reset` に戻す
    pub fn take(&self, reset: f32) -> f32 {
        f32::from_bits(self.0.swap(reset.to_bits(), Ordering::Relaxed))
    }
}

/// 状態表示用の計測値。音声スレッドが書き、状態配信のタスクが読んで戻す
pub struct Meters {
    pub in_peak: AtomicF32,
    pub out_peak: AtomicF32,
    pub limiter_gain: AtomicF32,
    /// 実時間に対する DSP の処理時間の比（最大値）
    pub dsp_load: AtomicF32,
    /// アンプの回路の解が収束しなかった回数（エンジンを作ってからの累計）
    pub amp_failures: AtomicU64,
    /// USB 入力が足りなかったサンプル数（累計）
    pub input_underruns: AtomicU64,
}

impl Default for Meters {
    fn default() -> Self {
        Self {
            in_peak: AtomicF32::new(0.0),
            out_peak: AtomicF32::new(0.0),
            limiter_gain: AtomicF32::new(1.0),
            dsp_load: AtomicF32::new(0.0),
            amp_failures: AtomicU64::new(0),
            input_underruns: AtomicU64::new(0),
        }
    }
}

/// 制御スレッドと音声スレッドで共有する状態
pub struct Shared {
    /// 起動時に読み込んだ音源。以後は変えない（音声スレッドで解放が起きないようにする）
    pub samples: Vec<Arc<Sample>>,
    /// 配線（ノード・ケーブル・つまみの値）
    pub graph: GraphStore,
    /// 入力の選択（WAV か デバイス）
    pub input: InputManager,
    pub current: AtomicUsize,
    pub playing: AtomicBool,
    /// ループ区間（フレーム）。loop_end が 0 なら最後まで
    pub loop_start: AtomicU64,
    pub loop_end: AtomicU64,
    /// 再生位置の移動要求（フレーム）。-1 は要求なし
    pub seek: AtomicI64,
    /// 現在の再生位置（フレーム）
    pub position: AtomicU64,
    pub meters: Meters,
}

impl Shared {
    pub fn new(samples: Vec<Sample>, graph: GraphStore) -> Self {
        Self {
            samples: samples.into_iter().map(Arc::new).collect(),
            graph,
            input: InputManager::default(),
            current: AtomicUsize::new(0),
            playing: AtomicBool::new(false),
            loop_start: AtomicU64::new(0),
            loop_end: AtomicU64::new(0),
            seek: AtomicI64::new(-1),
            position: AtomicU64::new(0),
            meters: Meters::default(),
        }
    }

    /// 現在の音源でのループ区間 [start, end)（フレーム）
    pub fn loop_range(&self, len: usize) -> (usize, usize) {
        let end = self.loop_end.load(Ordering::Relaxed) as usize;
        let end = if end == 0 || end > len { len } else { end };
        let start = (self.loop_start.load(Ordering::Relaxed) as usize).min(end.saturating_sub(1));
        (start, end)
    }
}

pub struct Engine {
    shared: Arc<Shared>,
    rig: Rig,
    sample_idx: usize,
    pos: usize,
    play_gain: f64,
    fade_step: f64,
    fade_len: usize,
    input: Vec<f32>,
}

impl Engine {
    /// 配線の部品を全部作る（回路モデルの空回しを含む）ので、音声スレッドを始める前に呼ぶ
    pub fn new(shared: Arc<Shared>) -> Self {
        let ring = shared.input.reattach();
        let rig = shared.graph.build_rig(ring);
        let sample_idx = shared.current.load(Ordering::Relaxed);
        Self {
            shared,
            rig,
            sample_idx,
            pos: 0,
            play_gain: 0.0,
            fade_step: 1.0 / (FADE_SEC * BASE_RATE as f64),
            fade_len: (FADE_SEC * BASE_RATE as f64) as usize,
            input: vec![0.0; MAX_BLOCK],
        }
    }

    /// out を 48kHz・モノラルの音で埋める
    pub fn render(&mut self, out: &mut [f32]) {
        for chunk in out.chunks_mut(MAX_BLOCK) {
            self.render_block(chunk);
        }
    }

    fn render_block(&mut self, out: &mut [f32]) {
        let n = out.len();
        let shared = &*self.shared;
        if shared.input.is_device() {
            let m = self.rig.process(None, out);
            self.store_meters(m);
            return;
        }

        let idx = shared.current.load(Ordering::Relaxed);
        if idx != self.sample_idx {
            self.sample_idx = idx;
            self.pos = 0;
        }
        let seek = shared.seek.swap(-1, Ordering::Relaxed);

        let input = &mut self.input[..n];
        match shared.samples.get(self.sample_idx) {
            Some(sample) if !sample.frames.is_empty() => {
                let frames = &sample.frames;
                let (start, end) = shared.loop_range(frames.len());
                if seek >= 0 {
                    self.pos = (seek as usize).clamp(start, end - 1);
                }
                if self.pos < start || self.pos >= end {
                    self.pos = start;
                }
                let playing = shared.playing.load(Ordering::Relaxed);
                let target = if playing { 1.0 } else { 0.0 };
                for x in input.iter_mut() {
                    self.play_gain = if self.play_gain < target {
                        (self.play_gain + self.fade_step).min(target)
                    } else {
                        (self.play_gain - self.fade_step).max(target)
                    };
                    if self.play_gain > 0.0 {
                        // ループの継ぎ目でプツッと鳴らないよう、端の数ミリ秒をフェードする
                        let edge = (self.pos - start).min(end - 1 - self.pos);
                        let edge_gain = if edge < self.fade_len {
                            edge as f64 / self.fade_len as f64
                        } else {
                            1.0
                        };
                        *x = (frames[self.pos] as f64 * self.play_gain * edge_gain) as f32;
                        self.pos += 1;
                        if self.pos >= end {
                            self.pos = start;
                        }
                    } else {
                        *x = 0.0;
                    }
                }
                shared.position.store(self.pos as u64, Ordering::Relaxed);
            }
            _ => input.fill(0.0),
        }

        let m = self.rig.process(Some(&self.input[..n]), out);
        self.store_meters(m);
    }

    fn store_meters(&self, m: crate::rig::RigMeters) {
        let meters = &self.shared.meters;
        meters.in_peak.fetch_max(m.in_peak);
        meters.out_peak.fetch_max(m.out_peak);
        if m.limiter_gain < meters.limiter_gain.load() {
            meters.limiter_gain.store(m.limiter_gain);
        }
        meters.amp_failures.store(m.amp_failures, Ordering::Relaxed);
        meters
            .input_underruns
            .fetch_add(m.input_underruns, Ordering::Relaxed);
    }
}
