//! 音声スレッドで回す部分（ヒープ確保・ロック・I/O 禁止）。

pub mod looper;
pub mod rig;
pub mod sched;

pub use looper::{
    CHUNK_SAMPLES, DEFAULT_MAX_CHUNKS, DEFAULT_RESERVE_CHUNKS, LooperAction, LooperCmd,
    LooperConfig, LooperEngine, LooperHandle, LooperPhase, LooperShared, LooperSnapshot,
    MAX_LOOP_CHUNKS, MAX_LOOP_SEC, TrackSnapshot, TrackState, WAVE_BINS, WaveUpdate, new_looper,
};
pub use rig::*;
pub use sched::{
    AUDIO_INPUT_RT_PRIORITY, AUDIO_RT_PRIORITY, AudioRtConfig, AudioRtSnapshot, AudioRtStatus,
    CpuSet, RtState, RtThreadKind, apply_audio_thread_rt, apply_audio_thread_rt_with_priority,
    apply_process_affinity,
};

use std::sync::atomic::AtomicU64;

use crate::sync::AtomicF32;

/// 一度に処理する最大のフレーム数
pub const MAX_BLOCK: usize = 512;
/// オーディオインターフェースに設定できるバッファサイズの上限（`audio_io::output` の作業バッファ長 `MAX_BLOCK * 8` に合わせる）
pub const MAX_BUFFER_SIZE: u32 = MAX_BLOCK as u32 * 8;

/// 状態表示用の計測値。音声スレッドが書き、状態配信のタスクが読んで戻す
pub struct Meters {
    /// 実時間に対する DSP の処理時間の比（最大値）
    pub dsp_load: AtomicF32,
    pub main_load: AtomicF32,
    pub helper_load: AtomicF32,
    pub wait_misses: AtomicU64,
    pub helper_stalled: std::sync::atomic::AtomicBool,
    /// アンプの回路の解が収束しなかった回数（エンジンを作ってからの累計）
    pub amp_failures: AtomicU64,
    /// インターフェースの入力が足りなかったフレーム数（累計）
    pub input_underruns: AtomicU64,
    /// 録音・再生ストリームの xrun 通知回数（サービス起動からの累計）
    pub input_xruns: AtomicU64,
    pub output_xruns: AtomicU64,
}

impl Default for Meters {
    fn default() -> Self {
        Self {
            dsp_load: AtomicF32::new(0.0),
            main_load: AtomicF32::default(),
            helper_load: AtomicF32::default(),
            wait_misses: AtomicU64::default(),
            helper_stalled: std::sync::atomic::AtomicBool::default(),
            amp_failures: AtomicU64::new(0),
            input_underruns: AtomicU64::new(0),
            input_xruns: AtomicU64::new(0),
            output_xruns: AtomicU64::new(0),
        }
    }
}
