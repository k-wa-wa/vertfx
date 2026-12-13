//! Ibanez TS808 Tube Screamer を、回路図の部品定数から DK 法（`dk.rs`）で解く。
//!
//! 定数は ElectroSmash の解析記事、接続は LTspice の回路図による（出典と近似は resources/gear/ts808/model.md）。
//! 入力バッファ → クリッピング段（非反転増幅の帰還にダイオード）→ ローパス＋アクティブのトーン段
//! → VOLUME → 出力バッファ を、一つの回路として 4 倍オーバーサンプリング（192kHz）で解く。
//! 入力と出力の単位はボルト（ギターの出力電圧）である。

use super::deluxe::audio_taper;
use super::dk::{Circuit, Devices, Dk, GND, ResId, Source};
use super::oversample::{Downsampler, Upsampler};

/// オーバーサンプリング倍率
pub const TS808_FACTOR: usize = 4;
/// ポットの値を追いかけて行列を組み直す間隔（基本レートのサンプル数）
const REBUILD_EVERY: usize = 32;
/// 素子を評価してよい回数（内部サンプルあたりの平均）
const EVAL_BUDGET_PER_SAMPLE: u64 = 6;
/// ポットのなめらか化の時定数（秒）
const POT_TAU: f64 = 0.03;
/// ポットの端の抵抗の下限（ワイパーの接触抵抗程度）
const POT_MIN: f64 = 10.0;

/// オペアンプ（JRC4558）の開ループ利得。周波数特性と出力の振れ幅の上限は入れない
pub const OPAMP_GAIN: f64 = 1e5;
/// 電源の半分のバイアス電圧
pub const VBIAS: f64 = 4.5;
/// クリップ用ダイオード（MA150 / 1N4148 系）。1N4148 の SPICE モデルの値
pub const DIODE_IS: f64 = 2.52e-9;
pub const DIODE_N: f64 = 1.752;
const VT: f64 = 0.025852;

/// 部品の定数（ElectroSmash の部品表の値）
pub mod part {
    /// 入力: 結合 C1、直列 1k、バイアス 510k、エミッタ抵抗 10k
    pub const C_IN: f64 = 0.02e-6;
    pub const R_IN: f64 = 1e3;
    pub const R_IN_BIAS: f64 = 510e3;
    pub const R_EMITTER: f64 = 10e3;
    /// クリッピング段: 結合 1µ、+ 入力のバイアス 10k、− 入力から接地への 4k7 と 47n、帰還の 51k と 51p
    pub const C_CLIP_IN: f64 = 1e-6;
    pub const R_CLIP_BIAS: f64 = 10e3;
    pub const R_CLIP_GND: f64 = 4.7e3;
    pub const C_CLIP_GND: f64 = 0.047e-6;
    pub const R_CLIP_FB: f64 = 51e3;
    pub const C_CLIP_FB: f64 = 51e-12;
    /// DRIVE（500k、A カーブ）
    pub const POT_DRIVE: f64 = 500e3;
    /// トーン段: 受動ローパスの 1k と 0.22µ、+ 入力のバイアス 10k、帰還の 1k、ワイパーの 220 と 0.22µ
    pub const R_TONE_LP: f64 = 1e3;
    pub const C_TONE_LP: f64 = 0.22e-6;
    pub const R_TONE_BIAS: f64 = 10e3;
    pub const R_TONE_FB: f64 = 1e3;
    pub const R_TONE_WIPER: f64 = 220.0;
    pub const C_TONE_WIPER: f64 = 0.22e-6;
    /// TONE（20k、G カーブ）
    pub const POT_TONE: f64 = 20e3;
    /// 出力: 結合 1µ、直列 1k、VOLUME（100k、A カーブ）、出力バッファの結合 1µ とバイアス 510k
    pub const C_OUT: f64 = 1e-6;
    pub const R_OUT: f64 = 1e3;
    pub const POT_LEVEL: f64 = 100e3;
    pub const C_BUF_IN: f64 = 1e-6;
    pub const R_BUF_BIAS: f64 = 510e3;
    /// 出力バッファのエミッタ 10k、直列 100Ω、結合 10µ、出力の 10k
    pub const R_B: f64 = 100.0;
    pub const C_FINAL: f64 = 10e-6;
    pub const R_C: f64 = 10e3;
}

/// G カーブ（S 字）のポットの近似。中央付近で細かく動く。回転角 0..1 → 抵抗の比 0..1
pub fn g_taper(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    if x < 0.5 {
        0.5 * audio_taper(2.0 * x)
    } else {
        1.0 - 0.5 * audio_taper(2.0 * (1.0 - x))
    }
}

/// TS808 のつまみ（0..1）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Ts808Knobs {
    pub drive: f64,
    pub tone: f64,
    pub level: f64,
}

impl Default for Ts808Knobs {
    fn default() -> Self {
        Self {
            drive: 0.5,
            tone: 0.5,
            level: 0.5,
        }
    }
}

/// ポットを分けた抵抗の値（オーム）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PotValues {
    /// DRIVE（帰還の 51k と直列）
    pub drive: f64,
    /// TONE の + 入力側の端からワイパーまで（0 で低域側）
    pub tone_plus: f64,
    /// TONE のワイパーから − 入力側の端まで
    pub tone_minus: f64,
    /// VOLUME の上側（信号側の端からワイパーまで）と下側（ワイパーから接地まで）
    pub level_top: f64,
    pub level_bottom: f64,
}

/// つまみからポットの抵抗を求める。SPICE との突き合わせでも同じ値を使う
pub fn pot_values(k: Ts808Knobs) -> PotValues {
    use part::*;
    let t = g_taper(k.tone);
    let l = audio_taper(k.level);
    PotValues {
        drive: (POT_DRIVE * audio_taper(k.drive)).max(POT_MIN),
        // TONE を 0 にするとワイパーが + 入力側（低域を削る側）、1 で − 入力側（高域を持ち上げる側）
        tone_plus: (POT_TONE * t).max(POT_MIN),
        tone_minus: (POT_TONE * (1.0 - t)).max(POT_MIN),
        level_top: (POT_LEVEL * (1.0 - l)).max(POT_MIN),
        level_bottom: (POT_LEVEL * l).max(POT_MIN),
    }
}

struct Pots {
    drive: ResId,
    tone_plus: ResId,
    tone_minus: ResId,
    level_top: ResId,
    level_bottom: ResId,
}

/// 回路を組む。オペアンプは利得 OPAMP_GAIN の電圧制御電圧源、トランジスタのエミッタフォロワは利得 1 のバッファにする
fn build_circuit(knobs: Ts808Knobs) -> (Circuit, Pots) {
    use part::*;
    let p = pot_values(knobs);
    let mut c = Circuit::new();
    let input = c.node("input");
    let vb = c.node("vbias");
    c.vsource(input, GND, Source::Input);
    c.vsource(vb, GND, Source::Dc(VBIAS));

    // 入力バッファ（Q1 のエミッタフォロワ）
    let n_c1 = c.node("c1");
    let base1 = c.node("q1_base");
    let buf = c.node("q1_emitter");
    c.capacitor(input, n_c1, C_IN);
    c.resistor(n_c1, base1, R_IN);
    c.resistor(base1, vb, R_IN_BIAS);
    c.vcvs(buf, GND, base1, GND, 1.0);
    c.resistor(buf, GND, R_EMITTER);

    // クリッピング段（U1A の非反転増幅。帰還に DRIVE と逆並列ダイオード）
    let plus1 = c.node("u1a_plus");
    let minus1 = c.node("u1a_minus");
    let clip = c.node("u1a_out");
    let gnd_leg = c.node("c3_r4");
    let fb = c.node("r6_drive");
    c.capacitor(buf, plus1, C_CLIP_IN);
    c.resistor(plus1, vb, R_CLIP_BIAS);
    c.vcvs(clip, GND, plus1, minus1, OPAMP_GAIN);
    c.capacitor(minus1, gnd_leg, C_CLIP_GND);
    c.resistor(gnd_leg, GND, R_CLIP_GND);
    c.resistor(minus1, fb, R_CLIP_FB);
    let drive = c.resistor(fb, clip, p.drive);
    c.capacitor(clip, minus1, C_CLIP_FB);
    c.port(clip, minus1);

    // トーン段（受動ローパス → U1B。TONE はワイパーから 220Ω と 0.22µ で接地へ）
    let plus2 = c.node("u1b_plus");
    let minus2 = c.node("u1b_minus");
    let tone_out = c.node("u1b_out");
    let wiper = c.node("tone_wiper");
    let wiper_rc = c.node("tone_rc");
    c.resistor(clip, plus2, R_TONE_LP);
    c.capacitor(plus2, GND, C_TONE_LP);
    c.resistor(plus2, vb, R_TONE_BIAS);
    c.vcvs(tone_out, GND, plus2, minus2, OPAMP_GAIN);
    c.resistor(tone_out, minus2, R_TONE_FB);
    let tone_plus = c.resistor(plus2, wiper, p.tone_plus);
    let tone_minus = c.resistor(wiper, minus2, p.tone_minus);
    c.resistor(wiper, wiper_rc, R_TONE_WIPER);
    c.capacitor(wiper_rc, GND, C_TONE_WIPER);

    // VOLUME と出力バッファ（Q2 のエミッタフォロワ → 100Ω → 10µ → 10k）
    let n_c7 = c.node("c7");
    let level_in = c.node("level_in");
    let level_w = c.node("level_wiper");
    let base2 = c.node("q2_base");
    let emitter2 = c.node("q2_emitter");
    let n_rb = c.node("rb");
    let out = c.node("out");
    c.capacitor(tone_out, n_c7, C_OUT);
    c.resistor(n_c7, level_in, R_OUT);
    let level_top = c.resistor(level_in, level_w, p.level_top);
    let level_bottom = c.resistor(level_w, GND, p.level_bottom);
    c.capacitor(level_w, base2, C_BUF_IN);
    c.resistor(base2, vb, R_BUF_BIAS);
    c.vcvs(emitter2, GND, base2, GND, 1.0);
    c.resistor(emitter2, GND, R_EMITTER);
    c.resistor(emitter2, n_rb, R_B);
    c.capacitor(n_rb, out, C_FINAL);
    c.resistor(out, GND, R_C);
    c.output(out, GND);

    (
        c,
        Pots {
            drive,
            tone_plus,
            tone_minus,
            level_top,
            level_bottom,
        },
    )
}

/// 逆並列のクリップ用ダイオード（電流 = Is (e^{v/nVt} − e^{−v/nVt})）
struct Diodes;

impl Devices for Diodes {
    fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]) {
        let nvt = DIODE_N * VT;
        // 指数のあふれを防ぐ（通常の振れ幅は ±1V 未満）
        let x = (v[0] / nvt).clamp(-80.0, 80.0);
        let (a, b) = (x.exp(), (-x).exp());
        i[0] = DIODE_IS * (a - b);
        jac[0] = DIODE_IS * (a + b) / nvt;
    }

    fn step_limit(&self, _port: usize) -> f64 {
        0.1
    }
}

/// 回路の本体。内部のサンプリング周波数で 1 サンプルずつ進める（SPICE との突き合わせに使う）
pub struct Ts808Core {
    dk: Dk<Diodes>,
    pots: Pots,
}

impl Ts808Core {
    pub fn new(knobs: Ts808Knobs, fs: f64) -> Self {
        let (circuit, pots) = build_circuit(knobs);
        Self {
            dk: Dk::new(circuit, Diodes, fs),
            pots,
        }
    }

    /// ポットの値を変えて行列を組み直す。ヒープを確保しない
    pub fn set_knobs(&mut self, k: Ts808Knobs) {
        let p = pot_values(k);
        self.dk.set_resistance(self.pots.drive, p.drive);
        self.dk.set_resistance(self.pots.tone_plus, p.tone_plus);
        self.dk.set_resistance(self.pots.tone_minus, p.tone_minus);
        self.dk.set_resistance(self.pots.level_top, p.level_top);
        self.dk
            .set_resistance(self.pots.level_bottom, p.level_bottom);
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

/// TS808 の部品（基本レートで入出力する）
pub struct Ts808 {
    core: Ts808Core,
    up: Upsampler<TS808_FACTOR>,
    down: Downsampler<TS808_FACTOR>,
    hi_in: Vec<f64>,
    hi_out: Vec<f64>,
    target: Ts808Knobs,
    current: Ts808Knobs,
    pot_coef: f64,
    max_block: usize,
}

impl Ts808 {
    /// base_rate: 基本サンプリング周波数。max_block: 一度に処理する基本レートのサンプル数の上限
    pub fn new(base_rate: f64, max_block: usize) -> Self {
        let knobs = Ts808Knobs::default();
        Self {
            core: Ts808Core::new(knobs, base_rate * TS808_FACTOR as f64),
            up: Upsampler::new(),
            down: Downsampler::new(),
            hi_in: vec![0.0; max_block * TS808_FACTOR],
            hi_out: vec![0.0; max_block * TS808_FACTOR],
            target: knobs,
            current: knobs,
            pot_coef: (-(REBUILD_EVERY as f64) / (POT_TAU * base_rate)).exp(),
            max_block,
        }
    }

    pub fn set_knobs(&mut self, knobs: Ts808Knobs) {
        self.target = knobs;
    }

    pub fn knobs(&self) -> Ts808Knobs {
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
        self.current = Ts808Knobs {
            drive: step(self.current.drive, self.target.drive),
            tone: step(self.current.tone, self.target.tone),
            level: step(self.current.level, self.target.level),
        };
        self.core.set_knobs(self.current);
    }

    /// input と output は同じ長さで max_block 以下であること。単位はボルト。ヒープを確保しない
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        assert!(input.len() == output.len() && input.len() <= self.max_block);
        let n = input.len();
        let nh = n * TS808_FACTOR;
        self.up.process(input, &mut self.hi_in[..nh]);
        self.core
            .set_eval_budget(EVAL_BUDGET_PER_SAMPLE * nh as u64);
        for start in (0..n).step_by(REBUILD_EVERY) {
            self.track_pots();
            let end = (start + REBUILD_EVERY).min(n);
            for j in start * TS808_FACTOR..end * TS808_FACTOR {
                self.hi_out[j] = self.core.step(self.hi_in[j]);
            }
        }
        self.down.process(&self.hi_out[..nh], &mut output[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実時間の何倍で回るか（`cargo test --release --lib bench_ts808 -- --ignored --nocapture`）
    #[test]
    #[ignore]
    fn bench_ts808() {
        let mut ts = Ts808::new(48000.0, 128);
        ts.set_knobs(Ts808Knobs {
            drive: 1.0,
            tone: 0.5,
            level: 0.5,
        });
        ts.jump_to_target();
        let x: Vec<f64> = (0..48000)
            .map(|t| 0.5 * (2.0 * std::f64::consts::PI * 196.0 * t as f64 / 48000.0).sin())
            .collect();
        let mut y = vec![0.0; 48000];
        let start = std::time::Instant::now();
        let secs = 5;
        for _ in 0..secs {
            for (xi, yi) in x.chunks(128).zip(y.chunks_mut(128)) {
                ts.process(xi, yi);
            }
        }
        let el = start.elapsed().as_secs_f64();
        eprintln!(
            "TS808: 実時間の {:.1} 倍（未収束 {}）",
            secs as f64 / el,
            ts.newton_failures()
        );
    }

    #[test]
    fn g_taper_is_an_s_curve() {
        assert_eq!(g_taper(0.0), 0.0);
        assert!((g_taper(0.5) - 0.5).abs() < 1e-12);
        assert!((g_taper(1.0) - 1.0).abs() < 1e-12);
        // 中央付近の傾きが端より大きい
        let slope = |x: f64| (g_taper(x + 0.01) - g_taper(x)) / 0.01;
        assert!(slope(0.49) > slope(0.05) && slope(0.49) > slope(0.94));
    }

    #[test]
    fn is_silent_and_converges() {
        let mut ts = Ts808::new(48000.0, 256);
        let z = vec![0.0; 256];
        let mut o = vec![0.0; 256];
        for _ in 0..50 {
            ts.process(&z, &mut o);
        }
        assert!(o.iter().all(|v| v.abs() < 1e-6), "無音で直流が出ない");
        // 大きな入力でも解ける
        let x: Vec<f64> = (0..256).map(|t| 2.0 * (t as f64 * 0.05).sin()).collect();
        ts.set_knobs(Ts808Knobs {
            drive: 1.0,
            tone: 1.0,
            level: 1.0,
        });
        for _ in 0..200 {
            ts.process(&x, &mut o);
        }
        assert_eq!(ts.newton_failures(), 0);
        assert!(o.iter().all(|v| v.is_finite() && v.abs() < 5.0));
    }
}
