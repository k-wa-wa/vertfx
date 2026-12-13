//! キャビネットのインパルス応答（IR）の読み込み（起動時・オフライン用）。

use std::path::Path;

use anyhow::{Context, Result, bail};
use vertfx_dsp::core::convolver::Ir;

/// WAV ファイルから読む。多チャンネルなら最初のチャンネルを使う。サンプリング周波数は fs と一致すること
pub fn load_ir(path: &Path, fs: u32) -> Result<Ir> {
    let mut reader = hound::WavReader::open(path)
        .with_context(|| format!("IR を開けない: {}", path.display()))?;
    let spec = reader.spec();
    if spec.sample_rate != fs {
        bail!(
            "IR のサンプリング周波数が {} Hz で、{} Hz ではない: {}",
            spec.sample_rate,
            fs,
            path.display()
        );
    }
    let ch = spec.channels as usize;
    let data: Vec<f64> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .map(|s| s.map(|v| v as f64))
            .collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f64;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f64 * scale))
                .collect::<Result<_, _>>()?
        }
    };
    let mono: Vec<f64> = data.chunks(ch).map(|f| f[0]).collect();
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ir::from_samples(&name, &mono, fs as f64)
}

/// ディレクトリ内の *.wav を名前順にすべて読む
pub fn load_ir_dir(dir: &Path, fs: u32) -> Result<Vec<Ir>> {
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| format!("IR のディレクトリを読めない: {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav")))
        .collect();
    paths.sort();
    paths.iter().map(|p| load_ir(p, fs)).collect()
}
