//! WAV の読み書きと、48kHz・モノラルへの変換（起動時にだけ行う。音声スレッドでは使わない）。

use std::f64::consts::PI;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use vertfx_dsp::core::BASE_RATE;

/// 48kHz・モノラルに変換済みの音源
pub struct Sample {
    pub name: String,
    pub path: PathBuf,
    pub frames: Vec<f32>,
    pub source_rate: u32,
    pub source_channels: u16,
}

impl Sample {
    pub fn duration_sec(&self) -> f64 {
        self.frames.len() as f64 / BASE_RATE as f64
    }
}

/// WAV を読み、チャンネルを平均してモノラルにし、48kHz 以外ならリサンプルする
pub fn load(path: &Path) -> Result<Sample> {
    let mut reader = hound::WavReader::open(path)
        .with_context(|| format!("WAV を開けない: {}", path.display()))?;
    let spec = reader.spec();
    let channels = spec.channels as usize;
    if channels == 0 {
        bail!("チャンネル数が 0: {}", path.display());
    }
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 * scale))
                .collect::<Result<_, _>>()?
        }
    };
    let mono: Vec<f32> = interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect();
    let frames = if spec.sample_rate == BASE_RATE {
        mono
    } else {
        resample(&mono, spec.sample_rate, BASE_RATE)
    };
    Ok(Sample {
        name: path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default(),
        path: path.to_path_buf(),
        frames,
        source_rate: spec.sample_rate,
        source_channels: spec.channels,
    })
}

/// ディレクトリ内の .wav をすべて読む（名前順）
pub fn load_dir(dir: &Path) -> Result<Vec<Sample>> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("サンプルのディレクトリを読めない: {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav")))
        .collect();
    paths.sort();
    // リサンプルが重いので、ファイルごとにスレッドを分ける
    std::thread::scope(|scope| {
        let handles: Vec<_> = paths.iter().map(|p| scope.spawn(move || load(p))).collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("WAV 読み込みのスレッドが落ちた"))
            .collect()
    })
}

/// 32bit float の WAV を書く
pub fn write_f32(path: &Path, rate: u32, frames: &[f32]) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(path, spec)
        .with_context(|| format!("WAV を書けない: {}", path.display()))?;
    for s in frames {
        w.write_sample(*s)?;
    }
    w.finalize()?;
    Ok(())
}

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let y = x * x / 4.0;
    for k in 1..64 {
        term *= y / ((k * k) as f64);
        sum += term;
        if term < 1e-17 * sum {
            break;
        }
    }
    sum
}

/// カイザー窓付き sinc による任意比のリサンプル（オフライン用。遅いが品質を優先する）
pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    const HALF: isize = 32; // 片側の零交差の数
    const BETA: f64 = 9.0;
    let ratio = to as f64 / from as f64;
    let cutoff = ratio.min(1.0) * 0.96;
    let out_len = (input.len() as f64 * ratio).round() as usize;
    // 窓は表引きにする（1点ごとにベッセル関数を計算すると遅い）
    const TABLE: usize = 8192;
    let denom = bessel_i0(BETA);
    let window: Vec<f64> = (0..=TABLE)
        .map(|i| {
            let r = i as f64 / TABLE as f64;
            bessel_i0(BETA * (1.0 - r * r).max(0.0).sqrt()) / denom
        })
        .collect();
    let mut out = Vec::with_capacity(out_len);
    for j in 0..out_len {
        let t = j as f64 / ratio; // 入力のサンプル位置
        let center = t.floor() as isize;
        let span = (HALF as f64 / cutoff).ceil() as isize;
        let mut acc = 0.0;
        for k in (center - span + 1)..=(center + span) {
            if k < 0 || k as usize >= input.len() {
                continue;
            }
            let x = (t - k as f64) * cutoff;
            if x.abs() >= HALF as f64 {
                continue;
            }
            let sinc = if x == 0.0 {
                1.0
            } else {
                (PI * x).sin() / (PI * x)
            };
            let pos = x.abs() / HALF as f64 * TABLE as f64;
            let i0 = pos as usize;
            let frac = pos - i0 as f64;
            let w = window[i0] + (window[(i0 + 1).min(TABLE)] - window[i0]) * frac;
            acc += input[k as usize] as f64 * sinc * w * cutoff;
        }
        out.push(acc as f32);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_keeps_sine_amplitude() {
        let from = 44100;
        let f = 1000.0;
        let input: Vec<f32> = (0..from)
            .map(|i| (2.0 * PI * f * i as f64 / from as f64).sin() as f32)
            .collect();
        let out = resample(&input, from, 48000);
        assert_eq!(out.len(), 48000);
        let mid = &out[10000..38000];
        let peak = mid.iter().fold(0f32, |a, v| a.max(v.abs()));
        assert!((peak - 1.0).abs() < 0.01, "peak={peak}");
    }
}
