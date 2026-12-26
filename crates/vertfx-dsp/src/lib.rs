//! vertfx-dsp: ギターエフェクト・アンプ・空間系の信号処理。
//!
//! 音声スレッドやオフライン処理から呼ばれる。外の I/O・サーバー・cpal には依存しない。

pub mod circuits;
pub mod core;
pub mod nam;
pub mod solver;
pub mod spring;
pub mod tuner;
