//! 音声エンジン: `GraphStore` と `Rig` をつなぐ。
//! `Engine::render` は音声スレッドから呼ばれる。ヒープ確保・ロック・I/O をしない。
//! 制御スレッドとは `Shared` の原子変数と、配線の命令の列だけでやりとりする。

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vertfx_dsp::core::BASE_RATE;

use super::store::GraphStore;
use crate::realtime::rig::{Capture, Rig};
use crate::realtime::{AudioRtConfig, AudioRtStatus, Meters};

/// 制御スレッドと音声スレッドで共有する状態
pub struct Shared {
    /// 配線（ノード・ケーブル・つまみの値・音源）
    pub graph: GraphStore,
    pub meters: Meters,
    /// 音声スレッドのリアルタイム優先度・コア固定の設定
    pub rt_config: AudioRtConfig,
    /// エンジン構築時と状態配信だけが触る。音声処理中はロックしない。
    pub helper_error: Mutex<Option<String>>,
    /// 音声出力スレッドのリアルタイム優先度・コア固定の適用結果
    pub audio_rt: AudioRtStatus,
    /// 音声入力（録音）スレッドのリアルタイム優先度・コア固定の適用結果
    pub audio_input_rt: AudioRtStatus,
}

impl Shared {
    pub fn new(graph: GraphStore) -> Self {
        Self::with_rt(graph, AudioRtConfig::default())
    }

    pub fn with_rt(graph: GraphStore, rt_config: AudioRtConfig) -> Self {
        Self {
            graph,
            meters: Meters::default(),
            rt_config,
            helper_error: Mutex::default(),
            audio_rt: AudioRtStatus::default(),
            audio_input_rt: AudioRtStatus::default(),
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
        Self::with_block(shared, capture, 0)
    }

    /// デバイス既定（0）のときは最初の非空コールバックで遅れを確定する。
    pub fn with_block(shared: Arc<Shared>, capture: Option<Capture>, block: usize) -> Self {
        let rig = shared.graph.build_rig(capture);
        let mut engine = Self { shared, rig };
        if let Some(cpu) = engine.shared.rt_config.helper_cpu.clone() {
            let config = engine.shared.rt_config.clone();
            engine.shared.meters.main_load.store(0.);
            engine.shared.meters.helper_load.store(0.);
            engine.shared.meters.wait_misses.store(0, Ordering::Relaxed);
            let result = engine.enable_pipeline(block, move || config.setup_helper(&cpu));
            if let Err(e) = &result {
                tracing::error!("2 コア化できないため 1 コアで処理する: {e}");
            }
            *engine.shared.helper_error.lock().unwrap() = result.err();
            engine
                .shared
                .meters
                .helper_stalled
                .store(false, Ordering::Relaxed);
        }
        engine
    }

    /// 比較試験では権限を必要としない初期化を渡す。
    pub fn enable_pipeline(
        &mut self,
        block: usize,
        init: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Result<(), String> {
        self.rig.enable_pipeline(block, init)
    }

    /// 音を作らない間に、制御スレッドからの命令だけを反映する
    pub fn settle(&mut self) {
        self.rig.settle();
    }

    /// n フレームを 48kHz で処理する。ブラウザ出力の音は各出力ノードのリングバッファへ書く。
    /// dev_out はインターフェースへ出す音（フレームごとに channels 個が並ぶ。呼ぶ側で 0 にしておく）
    pub fn render(&mut self, n: usize, mut dev_out: Option<(&mut [f32], usize)>) {
        let start = Instant::now();
        let mut wait = Duration::ZERO;
        let mut helper = Duration::ZERO;
        self.rig.set_capture_window(n);
        let mut done = 0;
        while done < n {
            let max = self.rig.max_block();
            let remaining = (n - done).min(max - done % max);
            let k = self.rig.block_limit(remaining);
            let out = dev_out
                .as_mut()
                .map(|(buf, ch)| (&mut buf[done * *ch..(done + k) * *ch], *ch));
            let m = self.rig.process_part(k, out, k == remaining);
            let meters = &self.shared.meters;
            wait += m.wait_time;
            helper += m.helper_time;
            if m.stalled {
                meters.helper_stalled.store(true, Ordering::Relaxed);
                return;
            }
            meters.amp_failures.store(m.amp_failures, Ordering::Relaxed);
            meters
                .input_underruns
                .fetch_add(m.input_underruns, Ordering::Relaxed);
            done += k;
        }
        let elapsed = start.elapsed();
        let deadline = Duration::from_secs_f64(n.max(1) as f64 / BASE_RATE as f64);
        let main = elapsed.saturating_sub(wait);
        let meters = &self.shared.meters;
        meters
            .main_load
            .fetch_max((main.as_secs_f64() / deadline.as_secs_f64()) as f32);
        meters
            .helper_load
            .fetch_max((helper.as_secs_f64() / deadline.as_secs_f64()) as f32);
        if main <= deadline && elapsed > deadline {
            meters.wait_misses.fetch_add(1, Ordering::Relaxed);
        }
    }
}
