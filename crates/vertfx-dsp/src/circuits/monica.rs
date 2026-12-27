//! Virtues monica（推定回路）を DK 法（`dk.rs`）で解く。
//!
//! 実機の回路図は非公開のため、TS808 の骨格に、公開されている製品説明（「古典的 OD を JFET 入力オペアンプで再設計」
//! 「クリップにダイオードではなくバイポーラトランジスタを使用」）と、解析記事の基板写真・記述（8 ピンの 2 回路入り
//! オペアンプ 1 個、入力バッファ、抵抗の値、500kΩ を超える GAIN、トーンを補助する低域トリマー）を合わせた
//! 推定回路である（`resources/gear/monica/model.md`）。
//! 入力バッファ（Q4）→ クリッピング段（U1A、帰還に BJT 逆並列）→ トーン段（U1B、帰還に Low Boost トリマー）
//! → VOLUME を、一つの回路として 4 倍オーバーサンプリング（192kHz）で解く。

use super::taper::{audio_taper, g_taper};
use crate::core::oversample::{Downsampler, Upsampler};
use crate::solver::dk::{Circuit, Devices, Dk, GND, ResId, Source};

/// オーバーサンプリング倍率
pub const MONICA_FACTOR: usize = 4;
/// ポットの値を追いかけて行列を組み直す間隔（基本レートのサンプル数）
const REBUILD_EVERY: usize = 32;
/// 素子を評価してよい回数（内部サンプルあたりの平均）
const EVAL_BUDGET_PER_SAMPLE: u64 = 6;
/// ポットのなめらか化の時定数（秒）
const POT_TAU: f64 = 0.03;
/// ポットの端の抵抗の下限（ワイパーの接触抵抗程度）
const POT_MIN: f64 = 10.0;

/// JFET 入力の 2 回路入りオペアンプ（写真の刻印から LF412CN とみる）を、理想 VCVS 利得で近似する
pub const OPAMP_GAIN: f64 = 1e5;
/// 電源の半分のバイアス電圧
pub const VBIAS: f64 = 4.5;

/// 仮定したバイポーラトランジスタ B-E 接合（2SC1815 相当、コレクタ・ベース短絡のダイオード接続）
pub const BJT_IS: f64 = 1e-14;
pub const BJT_N: f64 = 1.0;
const VT: f64 = 0.025852;

/// 部品の定数（TS808 骨格＋基板写真で読めた抵抗＋推定した残り）
pub mod part {
    /// 入力バッファ（Q4、TS808 と同じ）: R1 1M、C1 47n、R2 510k、R3 1k、R4 10k、C2 1µ、R5 10k
    pub const R_IN_PD: f64 = 1e6;
    pub const C_IN: f64 = 47e-9;
    pub const R_IN_BIAS: f64 = 510e3;
    pub const R_IN_SER: f64 = 1e3;
    pub const R_EMITTER: f64 = 10e3;
    pub const C_BUF_OUT: f64 = 1e-6;
    pub const R_BUF_BIAS: f64 = 10e3;

    /// クリッピング増幅段（U1A）: R6 4k7 + C3 100n、R7 27k + GAIN 1MA、C7 33p
    pub const R_CLIP_GND: f64 = 4.7e3;
    pub const C_CLIP_GND: f64 = 100e-9;
    pub const R_CLIP_FB: f64 = 27e3;
    pub const C_CLIP_FB: f64 = 33e-12;
    pub const POT_GAIN: f64 = 1e6;

    /// トーン段（U1B、ワイドレンジ化）: R8 1k、C4 47n、R9 10k、R10 1k、TONE 20kG、R11 220、C5 68n
    pub const R_TONE_LP: f64 = 1e3;
    pub const C_TONE_LP: f64 = 47e-9;
    pub const R_TONE_BIAS: f64 = 10e3;
    pub const R_TONE_FB: f64 = 1e3;
    pub const POT_TONE: f64 = 20e3;
    pub const R_TONE_WIPER: f64 = 220.0;
    pub const C_TONE_WIPER: f64 = 68e-9;

    /// Low Boost（U1B の帰還に入れたトリマー）: R12 4k7、LOW BOOST 10kB ∥ C6 220n
    pub const R_LB_GND: f64 = 4.7e3;
    pub const POT_LOW_BOOST: f64 = 10e3;
    pub const C_LB: f64 = 220e-9;

    /// 出力段: C8 1µ、R14 1k、VOLUME 100kA
    pub const C_OUT: f64 = 1e-6;
    pub const R_OUT: f64 = 1e3;
    pub const POT_VOLUME: f64 = 100e3;
}

/// monica（推定）のつまみ（0..1）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct MonicaKnobs {
    pub volume: f64,
    pub tone: f64,
    pub gain: f64,
    pub low_boost: f64,
}

impl Default for MonicaKnobs {
    fn default() -> Self {
        Self {
            volume: 0.5,
            tone: 0.5,
            gain: 0.5,
            low_boost: 0.5,
        }
    }
}

/// ポットを分けた抵抗の値（オーム）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PotValues {
    pub gain: f64,
    pub tone_plus: f64,
    pub tone_minus: f64,
    pub low_boost: f64,
    pub vol_top: f64,
    pub vol_bottom: f64,
}

/// つまみからポットの抵抗を求める。SPICE との突き合わせでも同じ値を使う
pub fn pot_values(k: MonicaKnobs) -> PotValues {
    use part::*;
    let g = audio_taper(k.gain);
    let t = g_taper(k.tone);
    let lb = k.low_boost.clamp(0.0, 1.0);
    let v = audio_taper(k.volume);
    PotValues {
        gain: (POT_GAIN * g).max(POT_MIN),
        tone_plus: (POT_TONE * t).max(POT_MIN),
        tone_minus: (POT_TONE * (1.0 - t)).max(POT_MIN),
        low_boost: (POT_LOW_BOOST * lb).max(POT_MIN),
        vol_top: (POT_VOLUME * (1.0 - v)).max(POT_MIN),
        vol_bottom: (POT_VOLUME * v).max(POT_MIN),
    }
}

struct Pots {
    gain: ResId,
    tone_plus: ResId,
    tone_minus: ResId,
    low_boost: ResId,
    vol_top: ResId,
    vol_bottom: ResId,
}

/// 回路を組む
fn build_circuit(knobs: MonicaKnobs) -> (Circuit, Pots) {
    use part::*;
    let p = pot_values(knobs);
    let mut c = Circuit::new();
    let input = c.node("input");
    let vb = c.node("vbias");
    c.vsource(input, GND, Source::Input);
    c.vsource(vb, GND, Source::Dc(VBIAS));

    // 1. 入力バッファ（Q4、利得 1 で近似する）
    let in_c1 = c.node("in_c1");
    let q4_b = c.node("q4_base");
    let q4_e = c.node("q4_emitter");
    let plus1 = c.node("u1a_plus");
    c.resistor(input, GND, R_IN_PD);
    c.resistor(input, in_c1, R_IN_SER);
    c.capacitor(in_c1, q4_b, C_IN);
    c.resistor(q4_b, vb, R_IN_BIAS);
    c.vcvs(q4_e, GND, q4_b, GND, 1.0);
    c.resistor(q4_e, GND, R_EMITTER);
    c.capacitor(q4_e, plus1, C_BUF_OUT);
    c.resistor(plus1, vb, R_BUF_BIAS);

    // 2. 非反転クリッピング増幅段（U1A、帰還に逆並列 BJT クリップ）
    let minus1 = c.node("u1a_minus");
    let u1a_out = c.node("u1a_out");
    let r6_c3 = c.node("r6_c3");
    let fb_mid = c.node("r7_gain");
    c.vcvs(u1a_out, GND, plus1, minus1, OPAMP_GAIN);
    c.resistor(minus1, r6_c3, R_CLIP_GND);
    c.capacitor(r6_c3, GND, C_CLIP_GND);
    c.resistor(minus1, fb_mid, R_CLIP_FB);
    let gain = c.resistor(fb_mid, u1a_out, p.gain);
    c.capacitor(u1a_out, minus1, C_CLIP_FB);
    c.port(u1a_out, minus1);

    // 3. パッシブ LP＋アクティブ・トーン段（U1B）
    let plus2 = c.node("u1b_plus");
    let minus2 = c.node("u1b_minus");
    let u1b_out = c.node("u1b_out");
    let tone_wiper = c.node("tone_wiper");
    let tone_rc = c.node("tone_rc");
    c.resistor(u1a_out, plus2, R_TONE_LP);
    c.capacitor(plus2, GND, C_TONE_LP);
    c.resistor(plus2, vb, R_TONE_BIAS);
    c.vcvs(u1b_out, GND, plus2, minus2, OPAMP_GAIN);
    // 帰還: R10 の先に、低域だけ抵抗が見える Low Boost（トリマー ∥ C6）を入れる
    let lb = c.node("lb");
    c.resistor(minus2, lb, R_TONE_FB);
    let low_boost = c.resistor(lb, u1b_out, p.low_boost);
    c.capacitor(lb, u1b_out, C_LB);
    c.resistor(minus2, vb, R_LB_GND);
    let tone_plus = c.resistor(plus2, tone_wiper, p.tone_plus);
    let tone_minus = c.resistor(tone_wiper, minus2, p.tone_minus);
    c.resistor(tone_wiper, tone_rc, R_TONE_WIPER);
    c.capacitor(tone_rc, GND, C_TONE_WIPER);

    // 4. 出力段（VOLUME）
    let c8_r14 = c.node("c8_r14");
    let vol_in = c.node("vol_in");
    let out = c.node("out");
    c.capacitor(u1b_out, c8_r14, C_OUT);
    c.resistor(c8_r14, vol_in, R_OUT);
    let vol_top = c.resistor(vol_in, out, p.vol_top);
    let vol_bottom = c.resistor(out, GND, p.vol_bottom);
    c.output(out, GND);

    (
        c,
        Pots {
            gain,
            tone_plus,
            tone_minus,
            low_boost,
            vol_top,
            vol_bottom,
        },
    )
}

/// 逆並列のダイオード接続バイポーラトランジスタ B-E 接合（電流 = Is (e^{v/nVt} − e^{−v/nVt})）
struct BjtClip;

impl Devices for BjtClip {
    fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]) {
        let nvt = BJT_N * VT;
        let x = (v[0] / nvt).clamp(-80.0, 80.0);
        let (a, b) = (x.exp(), (-x).exp());
        i[0] = BJT_IS * (a - b);
        jac[0] = BJT_IS * (a + b) / nvt;
    }

    fn step_limit(&self, _port: usize) -> f64 {
        0.06
    }
}

/// 回路の本体。内部のサンプリング周波数で 1 サンプルずつ進める（SPICE との突き合わせに使う）
pub struct MonicaCore {
    dk: Dk<BjtClip>,
    pots: Pots,
}

impl MonicaCore {
    pub fn new(knobs: MonicaKnobs, fs: f64) -> Self {
        let (circuit, pots) = build_circuit(knobs);
        Self {
            dk: Dk::new(circuit, BjtClip, fs),
            pots,
        }
    }

    /// ポットの値を変えて行列を組み直す。ヒープを確保しない
    pub fn set_knobs(&mut self, k: MonicaKnobs) {
        let p = pot_values(k);
        self.dk.set_resistance(self.pots.gain, p.gain);
        self.dk.set_resistance(self.pots.tone_plus, p.tone_plus);
        self.dk.set_resistance(self.pots.tone_minus, p.tone_minus);
        self.dk.set_resistance(self.pots.low_boost, p.low_boost);
        self.dk.set_resistance(self.pots.vol_top, p.vol_top);
        self.dk.set_resistance(self.pots.vol_bottom, p.vol_bottom);
        self.dk.rebuild();
    }

    pub fn set_eval_budget(&mut self, n: u64) {
        self.dk.set_eval_budget(n);
    }

    /// 入力電圧 u を与えて 1 サンプル進め、出力電圧を返す
    pub fn step(&mut self, u: f64) -> f64 {
        self.dk.step(u);
        self.dk.output(0)
    }

    /// ニュートン法が収束しなかったサンプル数の累計
    pub fn newton_failures(&self) -> u64 {
        self.dk.newton_failures
    }
}

/// Virtues monica（推定回路）の部品（基本レートで入出力する）
pub struct Monica {
    core: MonicaCore,
    up: Upsampler<MONICA_FACTOR>,
    down: Downsampler<MONICA_FACTOR>,
    hi_in: Vec<f64>,
    hi_out: Vec<f64>,
    target: MonicaKnobs,
    current: MonicaKnobs,
    pot_coef: f64,
    max_block: usize,
}

impl Monica {
    /// base_rate: 基本サンプリング周波数。max_block: 一度に処理する基本レートのサンプル数の上限
    pub fn new(base_rate: f64, max_block: usize) -> Self {
        let knobs = MonicaKnobs::default();
        Self {
            core: MonicaCore::new(knobs, base_rate * MONICA_FACTOR as f64),
            up: Upsampler::new(),
            down: Downsampler::new(),
            hi_in: vec![0.0; max_block * MONICA_FACTOR],
            hi_out: vec![0.0; max_block * MONICA_FACTOR],
            target: knobs,
            current: knobs,
            pot_coef: (-(REBUILD_EVERY as f64) / (POT_TAU * base_rate)).exp(),
            max_block,
        }
    }

    pub fn set_knobs(&mut self, knobs: MonicaKnobs) {
        self.target = knobs;
    }

    pub fn knobs(&self) -> MonicaKnobs {
        self.target
    }

    /// ニュートン法が収束しなかったサンプル数の累計
    pub fn newton_failures(&self) -> u64 {
        self.core.newton_failures()
    }

    /// つまみを置いたまま、なめらか化を飛ばして今の値にする（作った直後に使う）
    pub fn jump_to_target(&mut self) {
        self.current = self.target;
        self.core.set_knobs(self.current);
    }

    /// ポットを目標へ近づけ、動いていれば行列を組み直す
    fn track_pots(&mut self) {
        if self.current == self.target {
            return;
        }
        let c = self.pot_coef;
        let step = |cur: f64, tgt: f64| {
            let v = tgt + (cur - tgt) * c;
            if (v - tgt).abs() < 1e-4 { tgt } else { v }
        };
        self.current = MonicaKnobs {
            volume: step(self.current.volume, self.target.volume),
            tone: step(self.current.tone, self.target.tone),
            gain: step(self.current.gain, self.target.gain),
            low_boost: step(self.current.low_boost, self.target.low_boost),
        };
        self.core.set_knobs(self.current);
    }

    /// input と output は同じ長さで max_block 以下であること。単位はボルト。ヒープを確保しない
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        assert!(input.len() == output.len() && input.len() <= self.max_block);
        let n = input.len();
        let nh = n * MONICA_FACTOR;
        self.up.process(input, &mut self.hi_in[..nh]);
        self.core
            .set_eval_budget(EVAL_BUDGET_PER_SAMPLE * nh as u64);
        for start in (0..n).step_by(REBUILD_EVERY) {
            self.track_pots();
            let end = (start + REBUILD_EVERY).min(n);
            for j in start * MONICA_FACTOR..end * MONICA_FACTOR {
                self.hi_out[j] = self.core.step(self.hi_in[j]);
            }
        }
        self.down.process(&self.hi_out[..nh], &mut output[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実時間の何倍で回るか（`cargo test --release --lib bench_monica -- --ignored --nocapture`）
    #[test]
    #[ignore]
    fn bench_monica() {
        let mut m = Monica::new(48000.0, 128);
        m.set_knobs(MonicaKnobs {
            volume: 0.5,
            tone: 0.5,
            gain: 1.0,
            low_boost: 0.5,
        });
        m.jump_to_target();
        let x: Vec<f64> = (0..48000)
            .map(|t| 0.5 * (2.0 * std::f64::consts::PI * 196.0 * t as f64 / 48000.0).sin())
            .collect();
        let mut y = vec![0.0; 48000];
        let start = std::time::Instant::now();
        let secs = 5;
        for _ in 0..secs {
            for (xi, yi) in x.chunks(128).zip(y.chunks_mut(128)) {
                m.process(xi, yi);
            }
        }
        let el = start.elapsed().as_secs_f64();
        eprintln!(
            "monica: 実時間の {:.1} 倍（未収束 {}）",
            secs as f64 / el,
            m.newton_failures()
        );
    }

    #[test]
    fn is_silent_and_converges() {
        let mut m = Monica::new(48000.0, 256);
        let z = vec![0.0; 256];
        let mut o = vec![0.0; 256];
        for _ in 0..50 {
            m.process(&z, &mut o);
        }
        assert!(o.iter().all(|v| v.abs() < 1e-6), "無音で直流が出ない");
        let x: Vec<f64> = (0..256).map(|t| 2.0 * (t as f64 * 0.05).sin()).collect();
        m.set_knobs(MonicaKnobs {
            volume: 1.0,
            tone: 1.0,
            gain: 1.0,
            low_boost: 1.0,
        });
        for _ in 0..200 {
            m.process(&x, &mut o);
        }
        assert_eq!(m.newton_failures(), 0);
        assert!(o.iter().all(|v| v.is_finite() && v.abs() < 20.0));
    }

    #[test]
    fn default_knobs_have_reasonable_output_level() {
        let amp = 0.06 * std::f64::consts::SQRT_2;
        let x: Vec<f64> = (0..4800)
            .map(|t| amp * (2.0 * std::f64::consts::PI * 440.0 * t as f64 / 48000.0).sin())
            .collect();
        let mut m = Monica::new(48000.0, 256);
        let mut y = vec![0.0; 4800];
        for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
            m.process(xi, yi);
        }
        let rms = |s: &[f64]| (s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt();
        let ratio_db = 20.0 * (rms(&y[2400..]) / rms(&x[2400..])).log10();
        eprintln!("monica 既定つまみの音量差: {ratio_db:+.1} dB");
        assert!(
            ratio_db.abs() < 6.0,
            "monica: 既定つまみの音量が極端 ({ratio_db:+.1} dB)"
        );
    }
}
