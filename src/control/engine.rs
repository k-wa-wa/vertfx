//! 音声エンジン: `GraphStore` と `Rig` をつなぐ。
//! `Engine::render` は音声スレッドから呼ばれる。ヒープ確保・ロック・I/O をしない。
//! 制御スレッドとは `Shared` の原子変数と、配線の命令の列だけでやりとりする。

use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::store::GraphStore;
use crate::realtime::rig::{Capture, Rig};
use crate::realtime::{AudioRtConfig, AudioRtStatus, MAX_BLOCK, Meters};

/// 制御スレッドと音声スレッドで共有する状態
pub struct Shared {
    /// 配線（ノード・ケーブル・つまみの値・音源）
    pub graph: GraphStore,
    pub meters: Meters,
    /// 音声スレッドのリアルタイム優先度・コア固定の設定
    pub rt_config: AudioRtConfig,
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
        let rig = shared.graph.build_rig(capture);
        Self { shared, rig }
    }

    /// 音を作らない間に、制御スレッドからの命令だけを反映する
    pub fn settle(&mut self) {
        self.rig.settle();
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
