//! Virtues monica（推定回路）を DK 法（`dk.rs`）で解く。
//!
//! 実機の回路図は非公開のため、公開されている製品説明（「古典的 OD を JFET 入力オペアンプで再設計」
//! 「クリップにダイオードではなくバイポーラトランジスタを使用」「Volume・Tone・Gain の 3 つまみ＋
//! 上面に中域を変えず低域を調整する Low Boost トリム」）に沿って、TS808 の非反転増幅＋アクティブトーン
//! 骨格をベースに構成した推定回路である（`resources/gear/monica/model.md`）。
//! 入力段（JFET 入力オペアンプ受け）→ クリッピング段（U1A、帰還に BJT 逆並列）
//! → ワイドレンジ・トーン段（U1B）→ ポストゲイン Low Boost 段（U2、反転加算型ローシェルフ）
//! → VOLUME を、一つの回路として 4 倍オーバーサンプリング（192kHz）で解く。

use super::deluxe::audio_taper;
use super::dk::{Circuit, Devices, Dk, GND, ResId, Source};
use super::oversample::{Downsampler, Upsampler};
use super::ts808::g_taper;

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

/// JFET 入力オペアンプ（TL072 / OPA2134 等）と推定し、理想 VCVS 利得で近似する
pub const OPAMP_GAIN: f64 = 1e5;
/// 電源の半分のバイアス電圧
pub const VBIAS: f64 = 4.5;

/// 仮定したバイポーラトランジスタ B-E 接合（2SC1815 相当、コレクタ・ベース短絡のダイオード接続）
pub const BJT_IS: f64 = 1e-14;
pub const BJT_N: f64 = 1.0;
const VT: f64 = 0.025852;

/// 部品の定数（TS808 骨格＋JFET オペアンプ受け＋BJT クリップ＋ワイドトーン＋ポストゲイン Low Boost）
pub mod part {
    /// 入力段（JFET 入力オペアンプ受け）: R1 1M、C1 47n、R2 1M、R3 1k、C2 1n
    pub const R_IN_PD: f64 = 1e6;
    pub const C_IN: f64 = 47e-9;
    pub const R_IN_BIAS: f64 = 1e6;
    pub const R_IN_SER: f64 = 1e3;
    pub const C_IN_SHUNT: f64 = 1e-9;

    /// クリッピング増幅段（U1A）: R4 4k7 + C3 100n、R5 4k7 + GAIN 500kA、C4 33p
    pub const R_CLIP_GND: f64 = 4.7e3;
    pub const C_CLIP_GND: f64 = 100e-9;
    pub const R_CLIP_FB: f64 = 4.7e3;
    pub const C_CLIP_FB: f64 = 33e-12;
    pub const POT_GAIN: f64 = 500e3;

    /// トーン段（U1B、ワイドレンジ化）: R6 1k、C5 47n、R7 10k、R8 1k、TONE 20kG、R9 220、C6 68n
    pub const R_TONE_LP: f64 = 1e3;
    pub const C_TONE_LP: f64 = 47e-9;
    pub const R_TONE_BIAS: f64 = 10e3;
    pub const R_TONE_FB: f64 = 1e3;
    pub const POT_TONE: f64 = 20e3;
    pub const R_TONE_WIPER: f64 = 220.0;
    pub const C_TONE_WIPER: f64 = 68e-9;

    /// ポストゲイン Low Boost 段（U2、反転加算ローシェルフ）:
    /// R10 10k、R11 10k、R12 1k5、C7 1µ、LOW BOOST 10kB、R13 4k7
    pub const R_LB_IN: f64 = 10e3;
    pub const R_LB_FB: f64 = 10e3;
    pub const R_LB_LP: f64 = 1.5e3;
    pub const C_LB_LP: f64 = 1e-6;
    pub const POT_LOW_BOOST: f64 = 10e3;
    pub const R_LB_SUM: f64 = 4.7e3;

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
            volume: 0.55,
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
    pub lb_top: f64,
    pub lb_bot: f64,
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
        // Low Boost = 0 でワイパーを VBIAS 側（ブースト 0 dB）、1 でローパス側（最大ブースト）
        lb_top: (POT_LOW_BOOST * (1.0 - lb)).max(POT_MIN),
        lb_bot: (POT_LOW_BOOST * lb).max(POT_MIN),
        vol_top: (POT_VOLUME * (1.0 - v)).max(POT_MIN),
        vol_bottom: (POT_VOLUME * v).max(POT_MIN),
    }
}

struct Pots {
    gain: ResId,
    tone_plus: ResId,
    tone_minus: ResId,
    lb_top: ResId,
    lb_bot: ResId,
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

    // 1. 入力段（JFET 入力オペアンプ受け）
    let in_c1 = c.node("in_c1");
    let plus1 = c.node("u1a_plus");
    c.resistor(input, GND, R_IN_PD);
    c.capacitor(input, in_c1, C_IN);
    c.resistor(in_c1, vb, R_IN_BIAS);
    c.resistor(in_c1, plus1, R_IN_SER);
    c.capacitor(plus1, GND, C_IN_SHUNT);

    // 2. 非反転クリッピング増幅段（U1A、帰還に逆並列 BJT クリップ）
    let minus1 = c.node("u1a_minus");
    let u1a_out = c.node("u1a_out");
    let r4_c3 = c.node("r4_c3");
    let fb_mid = c.node("r5_gain");
    c.vcvs(u1a_out, GND, plus1, minus1, OPAMP_GAIN);
    c.resistor(minus1, r4_c3, R_CLIP_GND);
    c.capacitor(r4_c3, GND, C_CLIP_GND);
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
    c.resistor(u1b_out, minus2, R_TONE_FB);
    let tone_plus = c.resistor(plus2, tone_wiper, p.tone_plus);
    let tone_minus = c.resistor(tone_wiper, minus2, p.tone_minus);
    c.resistor(tone_wiper, tone_rc, R_TONE_WIPER);
    c.capacitor(tone_rc, GND, C_TONE_WIPER);

    // 4. ポストゲイン Low Boost 段（U2、反転加算型ローシェルフ）
    let minus3 = c.node("u2_minus");
    let u2_out = c.node("u2_out");
    let lb_lp = c.node("lb_lp");
    let lb_wiper = c.node("lb_wiper");
    c.vcvs(u2_out, GND, vb, minus3, OPAMP_GAIN);
    c.resistor(u1b_out, minus3, R_LB_IN);
    c.resistor(minus3, u2_out, R_LB_FB);
    c.resistor(u1b_out, lb_lp, R_LB_LP);
    c.capacitor(lb_lp, GND, C_LB_LP);
    let lb_top = c.resistor(lb_lp, lb_wiper, p.lb_top);
    let lb_bot = c.resistor(lb_wiper, vb, p.lb_bot);
    c.resistor(lb_wiper, minus3, R_LB_SUM);

    // 5. 出力段（VOLUME）
    let c8_r14 = c.node("c8_r14");
    let vol_in = c.node("vol_in");
    let out = c.node("out");
    c.capacitor(u2_out, c8_r14, C_OUT);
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
            lb_top,
            lb_bot,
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
        self.dk.set_resistance(self.pots.lb_top, p.lb_top);
        self.dk.set_resistance(self.pots.lb_bot, p.lb_bot);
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
