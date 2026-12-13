//! 音声エンジン: 配線（`crate::rig`）を回す。
//! `Engine::render` は音声スレッドから呼ばれる。ヒープ確保・ロック・I/O をしない。
//! 制御スレッドとは `Shared` の原子変数と、配線の命令の列だけでやりとりする。

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::graph::GraphStore;
use crate::rig::{Capture, Rig};

/// 一度に処理する最大のフレーム数
pub const MAX_BLOCK: usize = 512;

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
        self.0.store(v.to_bits(), Ordering::Relaxed);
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
    /// 実時間に対する DSP の処理時間の比（最大値）
    pub dsp_load: AtomicF32,
    /// アンプの回路の解が収束しなかった回数（エンジンを作ってからの累計）
    pub amp_failures: AtomicU64,
    /// インターフェースの入力が足りなかったフレーム数（累計）
    pub input_underruns: AtomicU64,
}

impl Default for Meters {
    fn default() -> Self {
        Self {
            dsp_load: AtomicF32::new(0.0),
            amp_failures: AtomicU64::new(0),
            input_underruns: AtomicU64::new(0),
        }
    }
}

/// 制御スレッドと音声スレッドで共有する状態
pub struct Shared {
    /// 配線（ノード・ケーブル・つまみの値・音源）
    pub graph: GraphStore,
    pub meters: Meters,
}

impl Shared {
    pub fn new(graph: GraphStore) -> Self {
        Self {
            graph,
            meters: Meters::default(),
        }
    }
}

pub struct Engine {
    shared: Arc<Shared>,
    rig: Rig,
}

impl Engine {
    /// 配線の部品を全部作る（回路モデルの空回しを含む）ので、音声スレッドを始める前に呼ぶ。
    /// capture はインターフェースの録音の受け口（インターフェースを使わないなら None）
    pub fn new(shared: Arc<Shared>, capture: Option<Capture>) -> Self {
        let rig = shared.graph.build_rig(capture);
        Self { shared, rig }
    }

    /// n フレームを 48kHz で処理する。ブラウザ出力の音は各出力ノードのリングバッファへ書く。
    /// dev_out はインターフェースへ出す音（フレームごとに channels 個が並ぶ。呼ぶ側で 0 にしておく）
    pub fn render(&mut self, n: usize, mut dev_out: Option<(&mut [f32], usize)>) {
        self.rig.set_capture_window(n);
        let mut done = 0;
        while done < n {
            let k = (n - done).min(MAX_BLOCK);
            let out = dev_out
                .as_mut()
                .map(|(buf, ch)| (&mut buf[done * *ch..(done + k) * *ch], *ch));
            let m = self.rig.process(k, out);
            let meters = &self.shared.meters;
            meters.amp_failures.store(m.amp_failures, Ordering::Relaxed);
            meters
                .input_underruns
                .fetch_add(m.input_underruns, Ordering::Relaxed);
            done += k;
        }
    }
}
