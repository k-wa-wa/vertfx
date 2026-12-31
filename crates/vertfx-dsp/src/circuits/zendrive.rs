//! Hermida Audio Zendrive を、回路図の部品定数から DK 法（`dk.rs`）で解く。
//!
//! 部品定数と接続は Aion FX Azimuth・PedalPCB Mahayana Drive・GuitarPCB Zenith の突き合わせによる
//! （出典・差異の採択・仮定・近似は resources/gear/zendrive/model.md）。
//! 入力段 → クリッピング段（U1A 非反転増幅・VOICE 可変シャント・帰還に BAT41 / 1N34A / 2N7000 非対称クリップ）
//! → 受動ローパス（TONE）→ ボルテージフォロワ（U1B）→ VOLUME を、
//! 一つの回路として 4 倍オーバーサンプリング（192kHz）で解く。
//! 入力と出力の単位はボルト（ギターの出力電圧）である。

use crate::core::oversample::{Downsampler, Upsampler};
use crate::solver::dk::{Circuit, Devices, Dk, GND, ResId, Source};

/// オーバーサンプリング倍率
pub const ZENDRIVE_FACTOR: usize = 4;
/// ポットの値を追いかけて行列を組み直す間隔（基本レートのサンプル数）
const REBUILD_EVERY: usize = 32;
/// 素子を評価してよい回数（内部サンプルあたりの平均）
const EVAL_BUDGET_PER_SAMPLE: u64 = 6;
/// ポットのなめらか化の時定数（秒）
const POT_TAU: f64 = 0.03;
/// ポットの端の抵抗の下限（ワイパーの接触抵抗程度）
const POT_MIN: f64 = 10.0;

/// オペアンプ（AD712 / NE5532 相当）の開ループ利得。周波数特性と出力の振れ幅の上限は入れない
pub const OPAMP_GAIN: f64 = 1e5;
/// 電源の半分のバイアス電圧（9V の半分を理想電圧源とする）
pub const VBIAS: f64 = 4.5;

/// ショットキーダイオード BAT41 の SPICE モデル値（CJO なし）。Vishay のデータシートの順方向特性
/// （25℃で 0.13V 1µA、0.255V 0.1mA、代表 0.40V 1mA）に合わせた
pub const BAT41_IS: f64 = 8.0e-9;
pub const BAT41_N: f64 = 1.04;
pub const BAT41_RS: f64 = 80.0;
/// ゲルマニウムダイオード 1N34A の SPICE モデル値（RS・CJO なし）
pub const D1N34A_IS: f64 = 2.0e-7;
pub const D1N34A_N: f64 = 1.3;
/// MOSFET 2N7000 の寄生ボディダイオード（S → D 方向）の SPICE モデル値（RS・CJO なし）
pub const BODY_IS: f64 = 2.71011e-10;
pub const BODY_N: f64 = 1.5;
const VT: f64 = 0.025852;

/// 部品の定数（Aion FX Azimuth・PedalPCB Mahayana Drive・GuitarPCB Zenith 共通値）
pub mod part {
    /// 入力段: プルダウン 2.2M、結合 470n、+ 入力バイアス 470k
    pub const R_IN_PD: f64 = 2.2e6;
    pub const C_IN: f64 = 470e-9;
    pub const R_IN_BIAS: f64 = 470e3;

    /// クリッピング段（U1A）: VOICE 直列 1k、VOICE ポット 10k(B)、シャント容量 100n、
    /// 帰還 GAIN 直列 1k、GAIN ポット 500k(B)、帰還容量 100p
    pub const R_VOICE_SER: f64 = 1e3;
    pub const POT_VOICE: f64 = 10e3;
    pub const C_VOICE: f64 = 100e-9;
    pub const R_GAIN_SER: f64 = 1e3;
    pub const POT_GAIN: f64 = 500e3;
    pub const C_FB: f64 = 100e-12;

    /// トーン段: 直列 10k、TONE ポット 50k(B)、シャント容量 3.3n
    pub const R_TONE_SER: f64 = 10e3;
    pub const POT_TONE: f64 = 50e3;
    pub const C_TONE: f64 = 3.3e-9;

    /// 出力段: 結合 470n、直列 1k、VOLUME ポット 100k(B)
    pub const C_OUT: f64 = 470e-9;
    pub const R_OUT_SER: f64 = 1e3;
    pub const POT_VOLUME: f64 = 100e3;
}

/// Zendrive のつまみ（0..1、実機表記: Volume・Gain・Tone・Voice）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ZendriveKnobs {
    pub volume: f64,
    pub gain: f64,
    pub tone: f64,
    pub voice: f64,
}

impl Default for ZendriveKnobs {
    fn default() -> Self {
        Self {
            volume: 0.1,
            gain: 0.5,
            tone: 0.5,
            voice: 0.5,
        }
    }
}

/// ポットを分けた抵抗の値（オーム）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PotValues {
    /// GAIN の 3 番（−入力）からワイパーまで
    pub gain_hi: f64,
    /// GAIN のワイパーから 1 番（出力）まで
    pub gain_lo: f64,
    /// VOICE（R3 1k と直列。1 で 0Ω になり高ゲイン・引き締まった低域になる）
    pub voice: f64,
    /// TONE（R4 10k と直列。1 で 0Ω になり高域が出る）
    pub tone: f64,
    /// VOLUME の上側（信号側からワイパーまで）と下側（ワイパーから接地まで）
    pub vol_top: f64,
    pub vol_bottom: f64,
}

/// つまみからポットの抵抗を求める。SPICE との突き合わせでも同じ値を使う
pub fn pot_values(k: ZendriveKnobs) -> PotValues {
    use part::*;
    let v = k.volume.clamp(0.0, 1.0);
    let g = k.gain.clamp(0.0, 1.0);
    let t = k.tone.clamp(0.0, 1.0);
    let vo = k.voice.clamp(0.0, 1.0);
    PotValues {
        gain_hi: (POT_GAIN * (1.0 - g)).max(POT_MIN),
        gain_lo: (POT_GAIN * g).max(POT_MIN),
        voice: (POT_VOICE * (1.0 - vo)).max(POT_MIN),
        tone: (POT_TONE * (1.0 - t)).max(POT_MIN),
        vol_top: (POT_VOLUME * (1.0 - v)).max(POT_MIN),
        vol_bottom: (POT_VOLUME * v).max(POT_MIN),
    }
}

struct Pots {
    gain_hi: ResId,
    gain_lo: ResId,
    voice: ResId,
    tone: ResId,
    vol_top: ResId,
    vol_bottom: ResId,
}

/// 回路を組む。オペアンプは利得 OPAMP_GAIN の電圧制御電圧源にする
fn build_circuit(knobs: ZendriveKnobs) -> (Circuit, Pots) {
    use part::*;
    let p = pot_values(knobs);
    let mut c = Circuit::new();
    let input = c.node("input");
    let vb = c.node("vbias");
    c.vsource(input, GND, Source::Input);
    c.vsource(vb, GND, Source::Dc(VBIAS));

    // 入力段
    let plus1 = c.node("u1a_plus");
    c.resistor(input, GND, R_IN_PD);
    c.capacitor(input, plus1, C_IN);
    c.resistor(plus1, vb, R_IN_BIAS);

    // クリッピング段（U1A 非反転増幅＋VOICE シャント＋非対称ダイオード/MOSFET クリップ）
    let minus1 = c.node("u1a_minus");
    let out1 = c.node("u1a_out");
    let voice_3 = c.node("voice_3");
    let voice_c3 = c.node("voice_c3");
    let gain_w = c.node("gain_wiper");

    c.vcvs(out1, GND, plus1, minus1, OPAMP_GAIN);
    c.resistor(minus1, voice_3, R_VOICE_SER);
    let voice = c.resistor(voice_3, voice_c3, p.voice);
    c.capacitor(voice_c3, vb, C_VOICE);

    let gain_hi = c.resistor(minus1, gain_w, p.gain_hi);
    let gain_lo = c.resistor(gain_w, out1, p.gain_lo);
    c.resistor(minus1, gain_w, R_GAIN_SER);
    c.capacitor(minus1, out1, C_FB);
    // port 0: minus1 → out1 の向きを正としてクリップ素子をつなぐ
    c.port(minus1, out1);

    // トーン段（受動ローパス）＋出力バッファ（U1B ボルテージフォロワ）
    let tone_1 = c.node("tone_1");
    let plus2 = c.node("u1b_plus");
    let out2 = c.node("u1b_out");
    c.resistor(out1, tone_1, R_TONE_SER);
    let tone = c.resistor(tone_1, plus2, p.tone);
    c.capacitor(plus2, GND, C_TONE);
    c.vcvs(out2, GND, plus2, out2, OPAMP_GAIN);

    // 出力段（結合＋1k＋VOLUME）
    let c5_r5 = c.node("c5_r5");
    let vol_in = c.node("vol_in");
    let out = c.node("out");
    c.capacitor(out2, c5_r5, C_OUT);
    c.resistor(c5_r5, vol_in, R_OUT_SER);
    let vol_top = c.resistor(vol_in, out, p.vol_top);
    let vol_bottom = c.resistor(out, GND, p.vol_bottom);
    c.output(out, GND);

    (
        c,
        Pots {
            gain_hi,
            gain_lo,
            voice,
            tone,
            vol_top,
            vol_bottom,
        },
    )
}

/// 同じ向きに直列につないだダイオード列の定数テーブル
struct DiodeTerm {
    r: f64,
    u: f64,
}

struct SeriesBranch<const N: usize> {
    is_min: f64,
    u_min: f64,
    u_sum: f64,
    asym_offset: f64,
    r0: f64,
    rs: f64,
    terms: [DiodeTerm; N],
}

impl<const N: usize> SeriesBranch<N> {
    /// ダイオードの (IS, N) の列と、枝全体の直列抵抗から作る
    fn new(diodes: [(f64, f64); N], rs: f64) -> Self {
        let mut is_min = f64::INFINITY;
        for &(is_k, _) in &diodes {
            if is_k < is_min {
                is_min = is_k;
            }
        }
        let mut u_min = 0.0;
        let mut u_sum = 0.0;
        let mut asym_offset = 0.0;
        let mut r0 = rs;
        let mut terms = [const { DiodeTerm { r: 1.0, u: 0.0 } }; N];
        let mut i = 0;
        while i < N {
            let (is_k, n_k) = diodes[i];
            let u = n_k * VT;
            let r = is_min / is_k;
            u_sum += u;
            r0 += u / is_k;
            if is_k == is_min {
                u_min += u;
            } else {
                asym_offset += u * r.ln();
            }
            terms[i] = DiodeTerm { r, u };
            i += 1;
        }
        Self {
            is_min,
            u_min,
            u_sum,
            asym_offset,
            r0,
            rs,
            terms,
        }
    }

    /// 電圧 v に対して電流 I(v) と微分コンダクタンス dI/dv を返す。
    /// 変数 s = ln(1 + I / is_min) で解くため全域で単調・滑らかであり、ゼロ除算が起きない。
    #[inline]
    fn eval(&self, v: f64) -> (f64, f64) {
        if v.abs() < 1e-12 {
            return (0.0, 1.0 / self.r0);
        }
        if v < -0.35 {
            let sc = (v / self.u_min).clamp(-80.0, 80.0);
            let es = sc.exp();
            return (self.is_min * (es - 1.0), self.is_min * es / self.u_min);
        }

        let mut s = if v > 0.0 {
            let s_asym = (v - self.asym_offset) / self.u_sum;
            let s_lin = v / (self.is_min * self.r0);
            // 直列抵抗だけで決まる電流を超えないようにして、大きな電圧でも出発点を解の近くに置く
            let s_rs = (v / (self.rs * self.is_min)).ln_1p();
            s_asym.max(0.0).min(s_lin).min(s_rs)
        } else {
            v / self.u_min
        };

        for _ in 0..16 {
            let sc = s.clamp(-80.0, 80.0);
            let es = sc.exp();
            let mut f = self.rs * self.is_min * (es - 1.0) - v;
            let mut df = self.rs * self.is_min * es;
            for t in &self.terms {
                if (t.r - 1.0).abs() < 1e-12 {
                    f += t.u * sc;
                    df += t.u;
                } else {
                    let arg = (1.0 - t.r) + t.r * es;
                    f += t.u * arg.ln();
                    df += t.u * (t.r * es) / arg;
                }
            }
            let step = f / df;
            s -= step;
            if step.abs() < 1e-9 {
                break;
            }
        }

        let sc = s.clamp(-80.0, 80.0);
        let es = sc.exp();
        let i = self.is_min * (es - 1.0);
        let mut denom = self.rs * self.is_min;
        for t in &self.terms {
            let arg = if (t.r - 1.0).abs() < 1e-12 {
                es
            } else {
                (1.0 - t.r) + t.r * es
            };
            denom += t.u * t.r / arg.max(1e-300);
        }
        let g = self.is_min / denom.max(1e-300);
        (i, g)
    }
}

/// 非対称クリップ（正方向: BAT41 + 1N34A + 2N7000 ボディ、負方向: BAT41 + 2N7000 ボディ）
struct Clipper {
    pos: SeriesBranch<3>,
    neg: SeriesBranch<2>,
}

impl Clipper {
    fn new() -> Self {
        Self {
            pos: SeriesBranch::new(
                [
                    (BAT41_IS, BAT41_N),
                    (D1N34A_IS, D1N34A_N),
                    (BODY_IS, BODY_N),
                ],
                BAT41_RS,
            ),
            neg: SeriesBranch::new([(BAT41_IS, BAT41_N), (BODY_IS, BODY_N)], BAT41_RS),
        }
    }
}

impl Devices for Clipper {
    fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]) {
        let (ip, gp) = self.pos.eval(v[0]);
        let (im, gm) = self.neg.eval(-v[0]);
        i[0] = ip - im;
        jac[0] = gp + gm;
    }

    fn step_limit(&self, _port: usize) -> f64 {
        0.15
    }
}

/// 回路の本体。内部のサンプリング周波数で 1 サンプルずつ進める（SPICE との突き合わせに使う）
pub struct ZendriveCore {
    dk: Dk<Clipper>,
    pots: Pots,
}

impl ZendriveCore {
    pub fn new(knobs: ZendriveKnobs, fs: f64) -> Self {
        let (circuit, pots) = build_circuit(knobs);
        Self {
            dk: Dk::new(circuit, Clipper::new(), fs),
            pots,
        }
    }

    /// ポットの値を変えて行列を組み直す。ヒープを確保しない
    pub fn set_knobs(&mut self, k: ZendriveKnobs) {
        let p = pot_values(k);
        self.dk.set_resistance(self.pots.gain_hi, p.gain_hi);
        self.dk.set_resistance(self.pots.gain_lo, p.gain_lo);
        self.dk.set_resistance(self.pots.voice, p.voice);
        self.dk.set_resistance(self.pots.tone, p.tone);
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

/// Zendrive の部品（基本レートで入出力する）
pub struct Zendrive {
    core: ZendriveCore,
    up: Upsampler<ZENDRIVE_FACTOR>,
    down: Downsampler<ZENDRIVE_FACTOR>,
    hi_in: Vec<f64>,
    hi_out: Vec<f64>,
    target: ZendriveKnobs,
    current: ZendriveKnobs,
    pot_coef: f64,
    max_block: usize,
}

impl Zendrive {
    /// base_rate: 基本サンプリング周波数。max_block: 一度に処理する基本レートのサンプル数の上限
    pub fn new(base_rate: f64, max_block: usize) -> Self {
        let knobs = ZendriveKnobs::default();
        Self {
            core: ZendriveCore::new(knobs, base_rate * ZENDRIVE_FACTOR as f64),
            up: Upsampler::new(),
            down: Downsampler::new(),
            hi_in: vec![0.0; max_block * ZENDRIVE_FACTOR],
            hi_out: vec![0.0; max_block * ZENDRIVE_FACTOR],
            target: knobs,
            current: knobs,
            pot_coef: (-(REBUILD_EVERY as f64) / (POT_TAU * base_rate)).exp(),
            max_block,
        }
    }

    pub fn set_knobs(&mut self, knobs: ZendriveKnobs) {
        self.target = knobs;
    }

    pub fn knobs(&self) -> ZendriveKnobs {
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
        self.current = ZendriveKnobs {
            volume: step(self.current.volume, self.target.volume),
            gain: step(self.current.gain, self.target.gain),
            tone: step(self.current.tone, self.target.tone),
            voice: step(self.current.voice, self.target.voice),
        };
        self.core.set_knobs(self.current);
    }

    /// input と output は同じ長さで max_block 以下であること。単位はボルト。ヒープを確保しない
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        assert!(input.len() == output.len() && input.len() <= self.max_block);
        let n = input.len();
        let nh = n * ZENDRIVE_FACTOR;
        self.up.process(input, &mut self.hi_in[..nh]);
        self.core
            .set_eval_budget(EVAL_BUDGET_PER_SAMPLE * nh as u64);
        for start in (0..n).step_by(REBUILD_EVERY) {
            self.track_pots();
            let end = (start + REBUILD_EVERY).min(n);
            for j in start * ZENDRIVE_FACTOR..end * ZENDRIVE_FACTOR {
                self.hi_out[j] = self.core.step(self.hi_in[j]);
            }
        }
        self.down.process(&self.hi_out[..nh], &mut output[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実時間の何倍で回るか（`cargo test --release --lib bench_zendrive -- --ignored --nocapture`）
    #[test]
    #[ignore]
    fn bench_zendrive() {
        let mut ped = Zendrive::new(48000.0, 128);
        ped.set_knobs(ZendriveKnobs {
            volume: 0.5,
            gain: 1.0,
            tone: 0.5,
            voice: 1.0,
        });
        ped.jump_to_target();
        let x: Vec<f64> = (0..48000)
            .map(|t| 0.5 * (2.0 * std::f64::consts::PI * 196.0 * t as f64 / 48000.0).sin())
            .collect();
        let mut y = vec![0.0; 48000];
        let start = std::time::Instant::now();
        let secs = 5;
        for _ in 0..secs {
            for (xi, yi) in x.chunks(128).zip(y.chunks_mut(128)) {
                ped.process(xi, yi);
            }
        }
        let el = start.elapsed().as_secs_f64();
        eprintln!(
            "Zendrive: 実時間の {:.1} 倍（未収束 {}）",
            secs as f64 / el,
            ped.newton_failures()
        );
    }

    #[test]
    fn is_silent_and_converges() {
        let mut ped = Zendrive::new(48000.0, 256);
        let z = vec![0.0; 256];
        let mut o = vec![0.0; 256];
        for _ in 0..50 {
            ped.process(&z, &mut o);
        }
        assert!(o.iter().all(|v| v.abs() < 1e-6), "無音で直流が出ない");
        // 大きな入力でも解ける
        let x: Vec<f64> = (0..256).map(|t| 2.0 * (t as f64 * 0.05).sin()).collect();
        ped.set_knobs(ZendriveKnobs {
            volume: 1.0,
            gain: 1.0,
            tone: 1.0,
            voice: 1.0,
        });
        for _ in 0..200 {
            ped.process(&x, &mut o);
        }
        assert_eq!(ped.newton_failures(), 0);
        assert!(o.iter().all(|v| v.is_finite() && v.abs() < 5.0));
    }

    #[test]
    fn default_level_matches_typical_guitar() {
        let mut ped = Zendrive::new(48000.0, 256);
        // 典型的なギター出力（0.06 Vrms, 440Hz）で極端に小さく・大きくならないことを確かめる
        let amp = 0.06 * std::f64::consts::SQRT_2;
        let n = 48000;
        let x: Vec<f64> = (0..n)
            .map(|t| amp * (2.0 * std::f64::consts::PI * 440.0 * t as f64 / 48000.0).sin())
            .collect();
        let mut y = vec![0.0; n];
        for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
            ped.process(xi, yi);
        }
        let rms = |s: &[f64]| (s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt();
        let in_rms = rms(&x[n / 2..]);
        let out_rms = rms(&y[n / 2..]);
        let diff_db = 20.0 * (out_rms / in_rms).log10();
        eprintln!("既定つまみ（440Hz 0.06Vrms）: 出力 {out_rms:.4}Vrms（{diff_db:+.1}dB）");
        assert!(
            diff_db.abs() < 6.0,
            "既定つまみの音量差が大きい: {diff_db:+.1}dB"
        );
    }
}
