//! Fender 6G15 / Accutronics タンク風のスプリングリバーブ物理モデル。
//!
//! Välimäki, Parker, Abel (JAES 2010) および Parker (EURASIP 2011) のパラメトリックモデル（`Clf` + `Chf`）に基づく。
//! 遷移周波数 fC（48kHz 時 K=6 で 4.0kHz）以下の主な chirp 系列（`Clf`）は正の係数の伸長型オールパス列で作り、
//! 低い音ほど速く、fC に向かって高い音ほど遅れて届く（上昇 chirp）。
//! 全帯域に薄く広がる第 2 の系列（`Chf`、高域スプラッシュ側）は負の係数の 1 次オールパス列で作り、
//! 高い音ほど速く届く。
//! 音声スレッドでヒープを確保しないよう、遅延線と状態配列はすべて `Spring::new` で確保する。

use std::f64::consts::PI;

use crate::circuits::taper::audio_taper;

/// 伸長型オールパスの遅延係数 K（48kHz で遷移周波数 fC = fs / (2K) = 4.0kHz）
const STRETCH_K: usize = 6;
/// 主な低中域ばね（Clf）のオールパス係数（正値で直流側が速く、fC に向かって群遅延が増える）
const AP_COEFF_LOW: f64 = 0.74;
/// 各ばね（3 本）のオールパス段数
const LOW_AP_STAGES: [usize; 3] = [64, 72, 80];
/// 各ばねの低域基準での片道遅延目標 [s]（Accutronics 4AB3C1B の 34ms / 41ms と中間値）
const SPRING_DELAY_SEC: [f64; 3] = [0.0333, 0.0371, 0.0414];
/// 低中域の目標残響時間 T60 [s]（Accutronics Long 2.75〜4.0s の範囲内）
const TARGET_RT60_SEC: f64 = 3.2;
/// Clf の遷移周波数上側を抑えるローパス遮断周波数 [Hz]（fC = 4.0kHz に合わせる）
const CLF_LPF_HZ: f64 = 4000.0;
/// 駆動段トランスの低域ロールオフ周波数 [Hz]（直流除去も兼ねる）
const DRIVER_HPF_HZ: f64 = 85.0;

/// 第 2 の全帯域スプラッシュ系列（Chf）の 1 次オールパス段数と係数（負値で高域ほど速く届く）
const HF_AP_STAGES: usize = 48;
const HF_AP_COEFF: f64 = -0.60;
const HF_DELAY_SEC: f64 = 0.0185;
const HF_FEEDBACK: f64 = -0.55;
const HF_DAMP_HZ: f64 = 10000.0;
/// Chf は Clf より十分に小さく（-24dB 程度）足す（Parker 2011 で少なくとも 30dB 小さいとされる帯域）
const HF_MIX_WEIGHT: f64 = 0.06;

/// つまみのなめらか化の時定数 [s]
const SMOOTH_TAU_SEC: f64 = 0.02;
/// 非正規化数（denormal）を 0 に落とすしきい値
const DENORMAL_FLOOR: f64 = 1e-28;

#[inline]
fn flush_denormal(x: f64) -> f64 {
    if x.abs() < DENORMAL_FLOOR { 0.0 } else { x }
}

/// 2 次バターワースローパスフィルタ（Direct Form II transposed）
#[derive(Clone, Debug)]
struct BiquadLp {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl BiquadLp {
    fn new(fs: f64, fc: f64, q: f64) -> Self {
        let w0 = 2.0 * PI * fc / fs;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 - cos_w0) * 0.5) / a0,
            b1: (1.0 - cos_w0) / a0,
            b2: ((1.0 - cos_w0) * 0.5) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = flush_denormal(self.b1 * x - self.a1 * y + self.z2);
        self.z2 = flush_denormal(self.b2 * x - self.a2 * y);
        y
    }
}

/// 4 次バターワースローパスフィルタ（fC より上の折り返しを急峻に抑える Hlow）
#[derive(Clone, Debug)]
struct Butter4Lp {
    s1: BiquadLp,
    s2: BiquadLp,
}

impl Butter4Lp {
    fn new(fs: f64, fc: f64) -> Self {
        // 4 次バターワース極の Q: 0.5411961, 1.3065630
        Self {
            s1: BiquadLp::new(fs, fc, 0.541_196_100_146_197),
            s2: BiquadLp::new(fs, fc, 1.306_562_964_876_376_6),
        }
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let y = self.s1.process(x);
        self.s2.process(y)
    }
}

/// 1 次ローパスフィルタ（高域減衰および Tone 用）
#[derive(Clone, Debug)]
struct OnePoleLp {
    p: f64,
    y: f64,
}

impl OnePoleLp {
    fn new(fs: f64, fc: f64) -> Self {
        let mut f = Self { p: 0.0, y: 0.0 };
        f.set_cutoff(fs, fc);
        f
    }

    fn set_cutoff(&mut self, fs: f64, fc: f64) {
        let clamped = fc.clamp(20.0, fs * 0.45);
        self.p = (-2.0 * PI * clamped / fs).exp();
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        self.y = flush_denormal((1.0 - self.p) * x + self.p * self.y);
        self.y
    }
}

/// 1 次ハイパスフィルタ（駆動段トランス・直流遮断用）
#[derive(Clone, Debug)]
struct OnePoleHp {
    r: f64,
    x_prev: f64,
    y: f64,
}

impl OnePoleHp {
    fn new(fs: f64, fc: f64) -> Self {
        let r = (-2.0 * PI * fc.clamp(5.0, fs * 0.25) / fs).exp();
        Self {
            r,
            x_prev: 0.0,
            y: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        self.y = flush_denormal(self.r * (self.y + x - self.x_prev));
        self.x_prev = x;
        self.y
    }
}

/// 固定長のリングバッファ遅延線
#[derive(Clone, Debug)]
struct DelayLine {
    buf: Vec<f64>,
    idx: usize,
}

impl DelayLine {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
        }
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let y = self.buf[self.idx];
        self.buf[self.idx] = x;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        y
    }
}

/// 伸長型 1 次オールパス縦続（Direct Form II、全段同じ位相位置で回る）
/// `A(z) = (a + z^-K) / (1 + a * z^-K)`
#[derive(Clone, Debug)]
struct StretchedAllpassChain {
    coeff: f64,
    k: usize,
    /// 長さ `stages * k` の連続メモリ（ヒープ確保は生成時のみ）
    state: Vec<f64>,
    stages: usize,
    pos: usize,
}

impl StretchedAllpassChain {
    fn new(stages: usize, k: usize, coeff: f64) -> Self {
        Self {
            coeff,
            k: k.max(1),
            state: vec![0.0; stages * k.max(1)],
            stages,
            pos: 0,
        }
    }

    #[inline]
    fn process(&mut self, mut x: f64) -> f64 {
        let a = self.coeff;
        let k = self.k;
        let pos = self.pos;
        for s in 0..self.stages {
            let slot = s * k + pos;
            let delayed = self.state[slot];
            let w = flush_denormal(x - a * delayed);
            let y = a * w + delayed;
            self.state[slot] = w;
            x = y;
        }
        self.pos += 1;
        if self.pos >= k {
            self.pos = 0;
        }
        x
    }
}

/// 単体のばね経路（分散オールパス列 + ループ内 Hlow + バルク遅延線）
#[derive(Clone, Debug)]
struct SpringLine {
    delay: DelayLine,
    disp: StretchedAllpassChain,
    h_low: Butter4Lp,
    loop_gain: f64,
    last_out: f64,
}

impl SpringLine {
    fn new(fs: f64, total_delay_sec: f64, stages: usize, k: usize, coeff: f64) -> Self {
        // 正係数（a > 0）では直流付近の群遅延 k * (1 - a) / (1 + a) が最小になるので、それを差し引く
        let min_stage_delay = (k as f64) * (1.0 - coeff.abs()) / (1.0 + coeff.abs());
        let ap_min_samples = (stages as f64 * min_stage_delay).round() as usize;
        let total_samples = (total_delay_sec * fs).round() as usize;
        let bulk_samples = total_samples.saturating_sub(ap_min_samples).max(64);
        // 低中域（約 1kHz）の 1 周時間から目標 T60 に合わせた帰還係数
        let loop_gain = 10f64.powf(-3.0 * total_delay_sec / TARGET_RT60_SEC);
        Self {
            delay: DelayLine::new(bulk_samples),
            disp: StretchedAllpassChain::new(stages, k, coeff),
            h_low: Butter4Lp::new(fs, CLF_LPF_HZ),
            loop_gain,
            last_out: 0.0,
        }
    }

    #[inline]
    fn step(&mut self, input: f64) -> f64 {
        let dispersed = self.disp.process(input);
        let lowpassed = self.h_low.process(dispersed);
        let delayed = self.delay.process(lowpassed);
        let out = delayed * self.loop_gain;
        self.last_out = out;
        out
    }
}

/// スプリングリバーブのつまみ（0..1）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SpringKnobs {
    pub dwell: f64,
    pub mix: f64,
    pub tone: f64,
}

impl Default for SpringKnobs {
    fn default() -> Self {
        Self {
            dwell: 0.5,
            mix: 0.35,
            tone: 0.6,
        }
    }
}

/// ばねタンクの物理モデル本体
pub struct Spring {
    fs: f64,
    smooth_coeff: f64,
    target: SpringKnobs,
    current: SpringKnobs,
    driver_hpf: OnePoleHp,
    springs: [SpringLine; 3],
    hf_delay: DelayLine,
    hf_disp: StretchedAllpassChain,
    hf_damp: OnePoleLp,
    hf_last: f64,
    tone_lpf: OnePoleLp,
}

impl Spring {
    /// 新しいスプリングリバーブを制御スレッドで作る（全バッファをここで確保する）
    pub fn new(fs: f64) -> Self {
        let smooth_coeff = 1.0 - (-1.0 / (SMOOTH_TAU_SEC * fs)).exp();
        let k = ((fs / (2.0 * 4000.0)).round() as usize).max(1);
        let _ = STRETCH_K; // 48kHz 時は 6 になる定数参照
        let springs = [
            SpringLine::new(fs, SPRING_DELAY_SEC[0], LOW_AP_STAGES[0], k, AP_COEFF_LOW),
            SpringLine::new(fs, SPRING_DELAY_SEC[1], LOW_AP_STAGES[1], k, AP_COEFF_LOW),
            SpringLine::new(fs, SPRING_DELAY_SEC[2], LOW_AP_STAGES[2], k, AP_COEFF_LOW),
        ];
        // Chf の高域基準の群遅延を差し引いてバルク遅延を決める
        let hf_min_ap =
            (HF_AP_STAGES as f64) * (1.0 - HF_AP_COEFF.abs()) / (1.0 + HF_AP_COEFF.abs());
        let hf_delay_samples = ((HF_DELAY_SEC * fs).round() as usize)
            .saturating_sub(hf_min_ap.round() as usize)
            .max(64);
        let def = SpringKnobs::default();
        let mut tone_lpf = OnePoleLp::new(fs, Self::tone_fc(def.tone));
        tone_lpf.set_cutoff(fs, Self::tone_fc(def.tone));
        Self {
            fs,
            smooth_coeff,
            target: def,
            current: def,
            driver_hpf: OnePoleHp::new(fs, DRIVER_HPF_HZ),
            springs,
            hf_delay: DelayLine::new(hf_delay_samples),
            hf_disp: StretchedAllpassChain::new(HF_AP_STAGES, 1, HF_AP_COEFF),
            hf_damp: OnePoleLp::new(fs, HF_DAMP_HZ),
            hf_last: 0.0,
            tone_lpf,
        }
    }

    pub fn set_knobs(&mut self, knobs: SpringKnobs) {
        self.target = SpringKnobs {
            dwell: knobs.dwell.clamp(0.0, 1.0),
            mix: knobs.mix.clamp(0.0, 1.0),
            tone: knobs.tone.clamp(0.0, 1.0),
        };
    }

    /// つまみのなめらか化を即座に目標値へ揃える（初期化・テスト用）
    pub fn jump_to_target(&mut self) {
        self.current = self.target;
        self.tone_lpf
            .set_cutoff(self.fs, Self::tone_fc(self.current.tone));
    }

    #[inline]
    fn tone_fc(tone: f64) -> f64 {
        500.0 * 16.0_f64.powf(tone.clamp(0.0, 1.0))
    }

    /// 駆動段（Dwell ポット + 単段 6K6 真空管・駆動トランス風の非対称ソフトクリップ）
    #[inline]
    fn drive_stage(&mut self, x: f64, dwell: f64) -> f64 {
        if dwell <= 1e-6 {
            return self.driver_hpf.process(0.0);
        }
        let taper = 0.35 * dwell + 0.65 * audio_taper(dwell);
        let gain = 3.2 * taper;
        let driven = x * gain;
        const BIAS: f64 = 0.15;
        let sat = ((driven + BIAS).tanh() - BIAS.tanh()) * 0.78;
        self.driver_hpf.process(sat)
    }

    #[inline]
    fn step_sample(&mut self, x: f64) -> f64 {
        let c = self.smooth_coeff;
        self.current.dwell += (self.target.dwell - self.current.dwell) * c;
        self.current.mix += (self.target.mix - self.current.mix) * c;
        let prev_tone = self.current.tone;
        self.current.tone += (self.target.tone - self.current.tone) * c;
        if (self.current.tone - prev_tone).abs() > 1e-5 {
            self.tone_lpf
                .set_cutoff(self.fs, Self::tone_fc(self.current.tone));
        }

        let tank_in = self.drive_stage(x, self.current.dwell);

        // 3x3 直交ハウスホルダー行列でばね間のヨーク結合を作る: M = I - (2/3) * 1 * 1^T
        let fb0 = self.springs[0].last_out;
        let fb1 = self.springs[1].last_out;
        let fb2 = self.springs[2].last_out;
        let fb_sum_2_3 = (fb0 + fb1 + fb2) * (2.0 / 3.0);
        let mix0 = fb0 - fb_sum_2_3;
        let mix1 = fb1 - fb_sum_2_3;
        let mix2 = fb2 - fb_sum_2_3;

        // 入力の重みをわずかにずらし、全モードを励振する
        let y0 = self.springs[0].step(tank_in * 0.62 + mix0);
        let y1 = self.springs[1].step(tank_in * 0.56 + mix1);
        let y2 = self.springs[2].step(tank_in * 0.52 + mix2);
        let low_out = (y0 - 0.92 * y1 + 0.86 * y2) * 0.72;

        // 第 2 の全帯域スプラッシュ経路 Chf（全帯域入力、負係数の 1 次オールパスで高域ほど速く届く）
        let hf_disp = self.hf_disp.process(tank_in + self.hf_last * HF_FEEDBACK);
        let hf_del = self.hf_delay.process(hf_disp);
        let hf_out = self.hf_damp.process(hf_del);
        self.hf_last = hf_out;

        let tank_out = low_out + hf_out * HF_MIX_WEIGHT;
        let wet = self.tone_lpf.process(tank_out);
        let mix = self.current.mix;
        (1.0 - mix) * x + mix * wet
    }

    /// 1 ブロック処理する（ヒープ確保無し）
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        for (x, y) in input.iter().zip(output.iter_mut()) {
            *y = self.step_sample(*x);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実時間の何倍で回るか（`cargo test --release --lib bench_spring -- --ignored --nocapture`）
    #[test]
    #[ignore]
    fn bench_spring() {
        let mut spring = Spring::new(48000.0);
        spring.set_knobs(SpringKnobs {
            dwell: 0.8,
            mix: 0.5,
            tone: 0.6,
        });
        spring.jump_to_target();
        let x: Vec<f64> = (0..48000)
            .map(|t| 0.3 * (2.0 * PI * 196.0 * t as f64 / 48000.0).sin())
            .collect();
        let mut y = vec![0.0; 48000];
        let start = std::time::Instant::now();
        let secs = 10;
        for _ in 0..secs {
            for (xi, yi) in x.chunks(128).zip(y.chunks_mut(128)) {
                spring.process(xi, yi);
            }
        }
        let el = start.elapsed().as_secs_f64();
        eprintln!("Spring: 実時間の {:.1} 倍", secs as f64 / el);
    }

    #[test]
    fn silent_input_stays_silent() {
        let mut s = Spring::new(48000.0);
        s.set_knobs(SpringKnobs {
            dwell: 1.0,
            mix: 1.0,
            tone: 1.0,
        });
        s.jump_to_target();
        let z = vec![0.0; 256];
        let mut o = vec![0.0; 256];
        for _ in 0..200 {
            s.process(&z, &mut o);
            assert!(o.iter().all(|v| *v == 0.0));
        }
    }
}
