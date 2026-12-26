//! クロマチックチューナー用の音程検出（FFT ベース YIN、A=440Hz 固定）。
//!
//! 音声スレッドの外で呼ぶ。7 弦ギターの低い B（約 61.74Hz）から高音域まで対応する。

use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

/// 基準ピッチ（A4, Hz）
pub const A4_HZ: f64 = 440.0;
/// 対応する最低周波数（Hz）。7 弦ギターの低い B1（61.74Hz）より下に余裕を持たせる
const MIN_FREQ_HZ: f64 = 50.0;
/// 対応する最高周波数（Hz）
const MAX_FREQ_HZ: f64 = 1400.0;
/// 無音とみなす RMS しきい値（約 -55 dBFS）
const MIN_RMS: f64 = 1.78e-3;
/// YIN の最初の極小点を探すしきい値（倍音へのオクターブ飛びを抑える）
const YIN_THRESHOLD: f64 = 0.15;
/// 極小点がしきい値未満に見つからない場合に許容する最小 CMND 値
const YIN_FALLBACK_MAX: f64 = 0.25;
/// 同じ音名が続いたときの指数移動平均の係数（大きいほど追従が速い）
const SMOOTH_ALPHA: f64 = 0.35;

/// YIN の積分窓長と FFT 長。`WINDOW + ceil(48000 / 50) = 3008 <= FFT_SIZE` で回り込みが無い
const WINDOW: usize = 2048;
const FFT_SIZE: usize = 4096;

const NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// 検出した音程
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Pitch {
    pub freq: f64,
    pub note: &'static str,
    pub octave: i32,
    /// 最も近い平均律音からのずれ（-50.0〜+50.0 セント）
    pub cents: f64,
}

/// 周波数（Hz）を A=440Hz 基準の音名・オクターブ・セントへ変換する
pub fn freq_to_pitch(freq: f64) -> Pitch {
    let midi_float = 69.0 + 12.0 * (freq / A4_HZ).log2();
    let midi = midi_float.round() as i32;
    let cents = (midi_float - f64::from(midi)) * 100.0;
    let note = NOTE_NAMES[midi.rem_euclid(12) as usize];
    let octave = midi.div_euclid(12) - 1;
    Pitch {
        freq,
        note,
        octave,
        cents,
    }
}

pub struct Tuner {
    sample_rate: f64,
    tau_min: usize,
    tau_max: usize,
    r2c: Arc<dyn RealToComplex<f64>>,
    c2r: Arc<dyn ComplexToReal<f64>>,
    buf_a: Vec<f64>,
    buf_b: Vec<f64>,
    spec_a: Vec<Complex<f64>>,
    spec_b: Vec<Complex<f64>>,
    corr: Vec<f64>,
    scratch_fwd: Vec<Complex<f64>>,
    scratch_inv: Vec<Complex<f64>>,
    prefix_sq: Vec<f64>,
    diff: Vec<f64>,
    cmnd: Vec<f64>,
    smoothed_freq: Option<f64>,
}

impl Tuner {
    pub fn new(sample_rate: f64) -> Self {
        let mut planner = RealFftPlanner::<f64>::new();
        let r2c = planner.plan_fft_forward(FFT_SIZE);
        let c2r = planner.plan_fft_inverse(FFT_SIZE);
        let spec_len = FFT_SIZE / 2 + 1;
        let tau_min = (sample_rate / MAX_FREQ_HZ).floor().max(2.0) as usize;
        let tau_max = ((sample_rate / MIN_FREQ_HZ).ceil() as usize).min(FFT_SIZE - WINDOW - 1);
        let scratch_fwd = r2c.make_scratch_vec();
        let scratch_inv = c2r.make_scratch_vec();
        Self {
            sample_rate,
            tau_min,
            tau_max,
            r2c,
            c2r,
            buf_a: vec![0.0; FFT_SIZE],
            buf_b: vec![0.0; FFT_SIZE],
            spec_a: vec![Complex::new(0.0, 0.0); spec_len],
            spec_b: vec![Complex::new(0.0, 0.0); spec_len],
            corr: vec![0.0; FFT_SIZE],
            scratch_fwd,
            scratch_inv,
            prefix_sq: vec![0.0; FFT_SIZE + 1],
            diff: vec![0.0; tau_max + 2],
            cmnd: vec![0.0; tau_max + 2],
            smoothed_freq: None,
        }
    }

    /// 検出に必要な最小サンプル数
    pub fn min_samples(&self) -> usize {
        WINDOW + self.tau_max + 1
    }

    /// 推奨する解析窓のサンプル数
    pub fn window_samples(&self) -> usize {
        FFT_SIZE
    }

    /// 内部の平滑化状態を捨てる
    pub fn reset(&mut self) {
        self.smoothed_freq = None;
    }

    /// 最新の波形（`samples` の末尾）から音程を検出する
    pub fn detect(&mut self, samples: &[f32]) -> Option<Pitch> {
        let needed = self.min_samples();
        if samples.len() < needed {
            self.smoothed_freq = None;
            return None;
        }
        let use_len = samples.len().min(FFT_SIZE);
        let slice = &samples[samples.len() - use_len..];

        // RMS で無音を弾く（入力全体のうち解析窓で測る）
        let mut rms_sq = 0.0;
        for &s in &slice[..WINDOW] {
            let v = f64::from(s);
            rms_sq += v * v;
        }
        if (rms_sq / WINDOW as f64).sqrt() < MIN_RMS {
            self.smoothed_freq = None;
            return None;
        }

        // 自己相関用の入力準備と二乗和累積（O(N)）
        self.buf_a.fill(0.0);
        self.buf_b.fill(0.0);
        let mut acc = 0.0;
        self.prefix_sq[0] = 0.0;
        for (i, &s) in slice.iter().enumerate() {
            let v = f64::from(s);
            self.buf_b[i] = v;
            if i < WINDOW {
                self.buf_a[i] = v;
            }
            acc += v * v;
            self.prefix_sq[i + 1] = acc;
        }
        for i in use_len..FFT_SIZE {
            self.prefix_sq[i + 1] = acc;
        }

        // FFT で相互相関 c[tau] = sum_{j=0}^{W-1} x[j] * x[j + tau] を求める
        self.r2c
            .process_with_scratch(&mut self.buf_a, &mut self.spec_a, &mut self.scratch_fwd)
            .ok()?;
        self.r2c
            .process_with_scratch(&mut self.buf_b, &mut self.spec_b, &mut self.scratch_fwd)
            .ok()?;
        for (a, b) in self.spec_a.iter().zip(self.spec_b.iter_mut()) {
            *b *= a.conj();
        }
        self.c2r
            .process_with_scratch(&mut self.spec_b, &mut self.corr, &mut self.scratch_inv)
            .ok()?;

        // YIN の差分関数と累積平均正規化差分関数（CMND）
        let norm = 1.0 / FFT_SIZE as f64;
        let energy_0 = self.prefix_sq[WINDOW];
        let max_tau = self.tau_max + 1;
        self.diff[0] = 0.0;
        self.cmnd[0] = 1.0;
        let mut running_sum = 0.0;
        for tau in 1..=max_tau {
            let energy_tau = self.prefix_sq[tau + WINDOW] - self.prefix_sq[tau];
            let r = self.corr[tau] * norm;
            let d = (energy_0 + energy_tau - 2.0 * r).max(0.0);
            self.diff[tau] = d;
            running_sum += d;
            self.cmnd[tau] = if running_sum > 0.0 {
                d * tau as f64 / running_sum
            } else {
                1.0
            };
        }

        // しきい値未満の最初の極小点を探す（見つからなければ全体の最小値を見る）
        let mut tau_found = None;
        let mut tau = self.tau_min;
        while tau <= self.tau_max {
            if self.cmnd[tau] < YIN_THRESHOLD {
                while tau < self.tau_max && self.cmnd[tau + 1] < self.cmnd[tau] {
                    tau += 1;
                }
                tau_found = Some(tau);
                break;
            }
            tau += 1;
        }
        let mut tau = match tau_found {
            Some(t) => t,
            None => {
                let (best_tau, &best_val) = self.cmnd[self.tau_min..=self.tau_max]
                    .iter()
                    .enumerate()
                    .min_by(|a, b| a.1.total_cmp(b.1))?;
                if best_val >= YIN_FALLBACK_MAX {
                    self.smoothed_freq = None;
                    return None;
                }
                self.tau_min + best_tau
            }
        };

        // 基音が弱い低音弦で 2 倍音に引っかかった場合、2 周期目がほぼ完全に一致するときだけ採る。
        // 残響や 50/60Hz ハムが混ざる場合は 2 周期目の谷が十分に落ちないため、これでオクターブ下の誤検出を防ぐ
        let oct_center = tau.saturating_mul(2);
        if self.cmnd[tau] > 0.03 && oct_center <= self.tau_max {
            let margin = (tau / 16).max(2);
            let lo = oct_center.saturating_sub(margin).max(self.tau_min);
            let hi = (oct_center + margin).min(self.tau_max);
            if let Some((offset, &val)) = self.cmnd[lo..=hi]
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.total_cmp(b.1))
                && val < self.cmnd[tau] * 0.02
                && val < 0.01
            {
                tau = lo + offset;
            }
        }

        // パラボラ補間でサブサンプル精度の周期を求める
        let better_tau = if tau > 0 && tau < max_tau {
            let s0 = self.cmnd[tau - 1];
            let s1 = self.cmnd[tau];
            let s2 = self.cmnd[tau + 1];
            let denom = 2.0 * (2.0 * s1 - s2 - s0);
            if denom.abs() > 1e-12 {
                let shift = ((s2 - s0) / denom).clamp(-1.0, 1.0);
                tau as f64 + shift
            } else {
                tau as f64
            }
        } else {
            tau as f64
        };

        let raw_freq = self.sample_rate / better_tau;
        if !(MIN_FREQ_HZ..=MAX_FREQ_HZ).contains(&raw_freq) || !raw_freq.is_finite() {
            self.smoothed_freq = None;
            return None;
        }

        // 近接した音程（半音未満のゆらぎ）だけ軽く平滑化し、別の音への遷移は即追従する
        let freq = match self.smoothed_freq {
            Some(prev) if (12.0 * (raw_freq / prev).log2()).abs() < 0.8 => {
                prev + SMOOTH_ALPHA * (raw_freq - prev)
            }
            _ => raw_freq,
        };
        self.smoothed_freq = Some(freq);
        Some(freq_to_pitch(freq))
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    const SR: f64 = 48000.0;

    fn sine(freq: f64, len: usize, amp: f64) -> Vec<f32> {
        (0..len)
            .map(|i| (amp * (TAU * freq * i as f64 / SR).sin()) as f32)
            .collect()
    }

    /// 7 弦ギターの低 B 弦のように、2 倍音が基音より強い音
    fn guitar_like(freq: f64, len: usize, amp: f64) -> Vec<f32> {
        (0..len)
            .map(|i| {
                let p = TAU * freq * i as f64 / SR;
                (amp * (0.45 * p.sin() + 1.0 * (2.0 * p).sin() + 0.4 * (3.0 * p).sin())) as f32
            })
            .collect()
    }

    #[test]
    fn detects_guitar_strings_including_seven_string_low_b() {
        let cases = [
            (61.7354, "B", 1),
            (82.4069, "E", 2),
            (110.0, "A", 2),
            (146.8324, "D", 3),
            (195.9977, "G", 3),
            (246.9417, "B", 3),
            (329.6276, "E", 4),
            (440.0, "A", 4),
        ];
        let mut tuner = Tuner::new(SR);
        for (freq, note, octave) in cases {
            tuner.reset();
            let sig = guitar_like(freq, tuner.window_samples(), 0.25);
            let p = tuner
                .detect(&sig)
                .unwrap_or_else(|| panic!("{freq}Hz ({note}{octave}) を検出できなかった"));
            assert_eq!((p.note, p.octave), (note, octave), "freq={freq}, got={p:?}");
            assert!(
                p.cents.abs() < 1.5,
                "ずれが大きい: freq={freq}, cents={}",
                p.cents
            );
        }
    }

    #[test]
    fn reports_detune_in_cents_with_expected_sign() {
        let mut tuner = Tuner::new(SR);
        for expected_cents in [-25.0, -7.0, 0.0, 8.5, 30.0] {
            tuner.reset();
            let freq = 110.0 * 2f64.powf(expected_cents / 1200.0);
            let sig = sine(freq, tuner.window_samples(), 0.3);
            let p = tuner.detect(&sig).expect("検出できる");
            assert_eq!((p.note, p.octave), ("A", 2));
            assert!(
                (p.cents - expected_cents).abs() < 1.5,
                "expected={expected_cents}, got={}",
                p.cents
            );
        }
    }

    #[test]
    fn detects_weak_fundamental_low_strings_without_octave_jump() {
        let mut tuner = Tuner::new(SR);
        let weak_fundamental = |freq: f64, len: usize| -> Vec<f32> {
            (0..len)
                .map(|i| {
                    let p = TAU * freq * i as f64 / SR;
                    (0.25 * (0.2 * p.sin() + 1.0 * (2.0 * p).sin() + 0.1 * (3.0 * p).sin())) as f32
                })
                .collect()
        };
        for (freq, note, octave) in [(61.7354, "B", 1), (82.4069, "E", 2)] {
            tuner.reset();
            let sig = weak_fundamental(freq, tuner.window_samples());
            let p = tuner.detect(&sig).expect("検出できる");
            assert_eq!((p.note, p.octave), (note, octave), "freq={freq}, got={p:?}");
            assert!(
                p.cents.abs() < 1.5,
                "ずれが大きい: freq={freq}, cents={}",
                p.cents
            );
        }

        // 純音の上位オクターブを誤って 1 オクターブ下に落とさない
        for (freq, note, octave) in [(123.4708, "B", 2), (164.8138, "E", 3)] {
            tuner.reset();
            let sig = sine(freq, tuner.window_samples(), 0.25);
            let p = tuner.detect(&sig).expect("検出できる");
            assert_eq!((p.note, p.octave), (note, octave), "freq={freq}, got={p:?}");
            assert!(p.cents.abs() < 1.5, "freq={freq}, cents={}", p.cents);
        }
    }

    #[test]
    fn does_not_drop_an_octave_with_resonance_or_hum() {
        let mut tuner = Tuner::new(SR);
        let harmonic = |freq: f64, len: usize, phase: f64| -> Vec<f32> {
            (0..len)
                .map(|i| {
                    let p = TAU * freq * i as f64 / SR + phase;
                    (0.25 * (1.0 * p.sin() + 0.5 * (2.0 * p).sin() + 0.25 * (3.0 * p).sin())) as f32
                })
                .collect()
        };
        let hum = |freq: f64, len: usize, phase: f64| -> Vec<f32> {
            (0..len)
                .map(|i| (0.25 * (TAU * freq * i as f64 / SR + phase).sin()) as f32)
                .collect()
        };

        let cases = [
            (246.9417, "B", 3, 110.0, false),
            (195.9977, "G", 3, 110.0, false),
            (195.9977, "G", 3, 82.4069, false),
            (146.8324, "D", 3, 82.4069, false),
            (110.0, "A", 2, 61.7354, false),
            (110.0, "A", 2, 50.0, true),
            (110.0, "A", 2, 60.0, true),
            (146.8324, "D", 3, 60.0, true),
        ];
        let n = tuner.window_samples();
        for gain in [0.05, 0.1, 0.14, 0.2] {
            for (main_hz, note, octave, int_hz, is_hum) in cases {
                let main = harmonic(main_hz, n, 0.0);
                for k in 0..20 {
                    let phase = TAU * k as f64 / 20.0;
                    let interfere = if is_hum {
                        hum(int_hz, n, phase)
                    } else {
                        harmonic(int_hz, n, phase)
                    };
                    let mixed: Vec<f32> = main
                        .iter()
                        .zip(&interfere)
                        .map(|(&m, &x)| m + gain * x)
                        .collect();
                    tuner.reset();
                    let p = tuner.detect(&mixed).unwrap_or_else(|| {
                        panic!("main={main_hz}Hz, int={int_hz}Hz, gain={gain}, k={k} で未検出")
                    });
                    assert_eq!(
                        (p.note, p.octave),
                        (note, octave),
                        "main={main_hz}Hz, int={int_hz}Hz, gain={gain}, k={k}, got={p:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn rejects_silence_and_noise() {
        let mut tuner = Tuner::new(SR);
        let silence = vec![0.0f32; tuner.window_samples()];
        assert!(tuner.detect(&silence).is_none());

        let too_quiet = sine(110.0, tuner.window_samples(), 1e-4);
        assert!(tuner.detect(&too_quiet).is_none());

        // 決定論的な擬似ノイズ
        let mut state = 0x1234_5678_u64;
        let noise: Vec<f32> = (0..tuner.window_samples())
            .map(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                ((state >> 33) as f32 / (1u64 << 31) as f32 - 0.5) * 0.4
            })
            .collect();
        assert!(tuner.detect(&noise).is_none());
    }
}
