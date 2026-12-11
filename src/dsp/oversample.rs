//! オーバーサンプリング用のポリフェーズ FIR（カイザー窓付き sinc）。倍率は型引数で選ぶ（既定は 8 倍）。
//! 生成時にだけヒープを確保し、process 系はヒープを確保しない。

use std::f64::consts::PI;

/// 既定のオーバーサンプリング倍率（BD-2 の歪み部）
pub const FACTOR: usize = 8;
/// 1位相あたりのタップ数（全タップ数 = 倍率 * TAPS_PER_PHASE）
const TAPS_PER_PHASE: usize = 64;
/// 高レート側で見たカットオフ周波数（基本レートのナイキストに対する比）
const CUTOFF: f64 = 0.875; // 48kHz なら 21kHz
const KAISER_BETA: f64 = 8.6;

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

/// 高レート（factor 倍）で設計した、通過域の利得 1 のローパス FIR を返す。
fn design_lowpass(factor: usize) -> Vec<f64> {
    let taps = factor * TAPS_PER_PHASE;
    let fc = CUTOFF / factor as f64; // 高レートのナイキストに対する比
    let m = (taps - 1) as f64 / 2.0;
    let denom = bessel_i0(KAISER_BETA);
    let mut h: Vec<f64> = (0..taps)
        .map(|n| {
            let t = n as f64 - m;
            let sinc = if t == 0.0 {
                fc
            } else {
                (PI * fc * t).sin() / (PI * t)
            };
            let r = t / m;
            let w = bessel_i0(KAISER_BETA * (1.0 - r * r).max(0.0).sqrt()) / denom;
            sinc * w
        })
        .collect();
    let sum: f64 = h.iter().sum();
    for v in &mut h {
        *v /= sum;
    }
    h
}

/// 基本レート → F 倍
pub struct Upsampler<const F: usize = FACTOR> {
    /// phases[p][k] = h[p + F * k] * F
    phases: Vec<[f64; TAPS_PER_PHASE]>,
    /// 直近の入力（2倍の長さの環状バッファ。連続した窓を切り出せるようにする）
    hist: Vec<f64>,
    pos: usize,
}

impl<const F: usize> Upsampler<F> {
    pub fn new() -> Self {
        let h = design_lowpass(F);
        let mut phases = vec![[0.0; TAPS_PER_PHASE]; F];
        for (p, phase) in phases.iter_mut().enumerate() {
            for (k, c) in phase.iter_mut().enumerate() {
                *c = h[p + F * k] * F as f64;
            }
        }
        Self {
            phases,
            hist: vec![0.0; 2 * TAPS_PER_PHASE],
            pos: 0,
        }
    }

    /// input.len() * F == output.len() であること
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        debug_assert_eq!(input.len() * F, output.len());
        for (x, out) in input.iter().zip(output.as_chunks_mut::<F>().0.iter_mut()) {
            self.pos = if self.pos == 0 {
                TAPS_PER_PHASE - 1
            } else {
                self.pos - 1
            };
            self.hist[self.pos] = *x;
            self.hist[self.pos + TAPS_PER_PHASE] = *x;
            // window[k] = x[n - k]
            let window = &self.hist[self.pos..self.pos + TAPS_PER_PHASE];
            for (o, phase) in out.iter_mut().zip(&self.phases) {
                *o = phase.iter().zip(window).map(|(c, v)| c * v).sum();
            }
        }
    }
}

impl<const F: usize> Default for Upsampler<F> {
    fn default() -> Self {
        Self::new()
    }
}

/// F 倍 → 基本レート
pub struct Downsampler<const F: usize = FACTOR> {
    h: Vec<f64>,
    hist: Vec<f64>,
    pos: usize,
}

impl<const F: usize> Downsampler<F> {
    const TAPS: usize = F * TAPS_PER_PHASE;

    pub fn new() -> Self {
        Self {
            h: design_lowpass(F),
            hist: vec![0.0; 2 * Self::TAPS],
            pos: 0,
        }
    }

    /// input.len() == output.len() * F であること
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        let taps = Self::TAPS;
        debug_assert_eq!(input.len(), output.len() * F);
        for (chunk, out) in input.as_chunks::<F>().0.iter().zip(output.iter_mut()) {
            for x in chunk {
                self.pos = if self.pos == 0 {
                    taps - 1
                } else {
                    self.pos - 1
                };
                self.hist[self.pos] = *x;
                self.hist[self.pos + taps] = *x;
            }
            let window = &self.hist[self.pos..self.pos + taps];
            *out = self.h.iter().zip(window).map(|(c, v)| c * v).sum();
        }
    }
}

impl<const F: usize> Default for Downsampler<F> {
    fn default() -> Self {
        Self::new()
    }
}

/// 往復（アップ→ダウン）でかかる遅延（基本レートのサンプル数、端数あり）
pub fn round_trip_latency(factor: usize) -> f64 {
    (factor * TAPS_PER_PHASE - 1) as f64 / factor as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone_gain<const F: usize>(freq: f64) -> f64 {
        let fs = 48000.0;
        let n = 48000;
        let input: Vec<f64> = (0..n)
            .map(|i| (2.0 * PI * freq * i as f64 / fs).sin())
            .collect();
        let mut up = Upsampler::<F>::new();
        let mut down = Downsampler::<F>::new();
        let mut hi = vec![0.0; n * F];
        let mut out = vec![0.0; n];
        up.process(&input, &mut hi);
        down.process(&hi, &mut out);
        let tail = &out[n / 2..];
        (tail.iter().map(|v| v * v).sum::<f64>() / tail.len() as f64 * 2.0).sqrt()
    }

    #[test]
    fn passband_is_flat() {
        for f in [100.0, 1000.0, 10000.0, 18000.0] {
            for g in [tone_gain::<8>(f), tone_gain::<4>(f), tone_gain::<2>(f)] {
                assert!((g - 1.0).abs() < 0.01, "f={f} gain={g}");
            }
        }
    }

    #[test]
    fn image_is_rejected() {
        // 48kHz で 23.5kHz の成分は高レートで設計したフィルタの遷移域の外側で大きく減衰する
        for g in [
            tone_gain::<8>(23500.0),
            tone_gain::<4>(23500.0),
            tone_gain::<2>(23500.0),
        ] {
            assert!(g < 0.1, "gain={g}");
        }
    }
}
