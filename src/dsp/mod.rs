//! DSP。回路のモデルそのものは dsp/*.dsp（Faust）にあり、ここは Rust 側のつなぎである。

pub mod bd2;
pub mod chain;
pub mod dk;
pub mod oversample;
