//! DSP で共通に使う基本定数と下回り（オーバーサンプリング・IR 畳み込み・Faust 取り込み）。

pub mod convolver;
pub mod faust;
pub mod oversample;

/// 基本サンプリング周波数
pub const BASE_RATE: u32 = 48_000;
