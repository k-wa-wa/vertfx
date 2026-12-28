//! Virtues Stella（推定回路）を DK 法（`dk.rs`）で解く。
//!
//! 実機の回路図は非公開のため、ProCo RAT（ElectroSmash の解析記事）を骨格とし、公開されている製品説明
//! （「RAT 系を発展」「バイポーラトランジスタと LED のクリップ」「Bass はアクティブ、Treble はパッシブ」）、
//! 実機基板写真（TI MC1458 1 個＝2 回路、赤色 LED 2 本、TO-92 2 個、抵抗とコンデンサの値）、
//! 実機を録った NAM との比較に沿って構成した推定回路である（`resources/gear/stella/model.md`）。
//! 入力段 → 非反転増幅段（U1: MC1458）→ 赤色 LED のクリップ → BJT B-E 接合のクリップ
//! → アクティブ Bass（U2: MC1458）→ パッシブ Treble → VOLUME を、
//! 一つの回路として 2 倍オーバーサンプリング（96kHz）で解く。

use std::f64::consts::PI;

use super::taper::audio_taper;
use crate::core::oversample::{Downsampler, Upsampler};
use crate::solver::dk::{Circuit, Devices, Dk, GND, ResId, Source, VoltageLimiter};

/// オーバーサンプリング倍率
pub const STELLA_FACTOR: usize = 2;
/// ポットの値を追いかけて行列を組み直す間隔（基本レートのサンプル数）
const REBUILD_EVERY: usize = 32;
/// 素子を評価してよい回数（内部サンプルあたりの平均）
const EVAL_BUDGET_PER_SAMPLE: u64 = 10;
/// ポットのなめらか化の時定数（秒）
const POT_TAU: f64 = 0.03;
/// ポットの端の抵抗の下限（ワイパーの接触抵抗程度）
const POT_MIN: f64 = 10.0;

/// 実機基板写真で確認した TI MC1458（SLOS067）のパラメータ
/// 開ループ利得 100dB（1e5）、GBW 1MHz、スルーレート 0.5V/µs、9V 単電源の頭打ち（約 1.5V〜7.5V）
pub const OPAMP_GAIN: f64 = 1e5;
pub const OPAMP_GBW: f64 = 1e6;
pub const OPAMP_SR: f64 = 0.5e6;
pub const OPAMP_POLE_C: f64 = 10e-9;
pub const OPAMP_POLE_LEAK: f64 = 1e9;
pub const OPAMP_SR_IMAX: f64 = OPAMP_SR * OPAMP_POLE_C;
pub const OPAMP_POLE_R: f64 = OPAMP_GAIN / (2.0 * PI * OPAMP_GBW * OPAMP_POLE_C);
pub const OPAMP_SR_V: f64 = OPAMP_SR_IMAX * OPAMP_POLE_R;
pub const OPAMP_LIM_IS: f64 = 1e-12;
pub const OPAMP_LIM_POS: f64 = 2.45;
pub const OPAMP_LIM_NEG: f64 = 2.45;

/// 電源の半分のバイアス電圧
pub const VBIAS: f64 = 4.5;

/// 仮定したバイポーラトランジスタ B-E 接合（2SC1815 相当、コレクタ・ベース短絡のダイオード接続）
pub const BJT_IS: f64 = 1e-14;
pub const BJT_N: f64 = 1.0;
/// 実機基板写真で確認した赤色 LED 逆並列（Vf ≒ 1.70V @ 1mA）
pub const LED_IS: f64 = 5e-18;
pub const LED_N: f64 = 2.0;
const VT: f64 = 0.025852;

/// 部品の定数（ProCo RAT 骨格＋基板写真で読んだ値。ポットの値は NAM との比較で決めた推定）
pub mod part {
    /// 入力段（RAT 骨格）: R1 1M、C1 22n、R2 1M、R3 1k、C2 1n
    pub const R_IN_PD: f64 = 1e6;
    pub const C_IN: f64 = 22e-9;
    pub const R_IN_BIAS: f64 = 1e6;
    pub const R_IN_SER: f64 = 1e3;
    pub const C_IN_SHUNT: f64 = 1e-9;

    /// 増幅段（U1）: R4 39 + C3 2.2µ、R5 560 + C4 4.7µ、C5 100p、GAIN 100kA
    pub const R_SHUNT_HI: f64 = 39.0;
    pub const C_SHUNT_HI: f64 = 2.2e-6;
    pub const R_SHUNT_LO: f64 = 560.0;
    pub const C_SHUNT_LO: f64 = 4.7e-6;
    pub const C_FB: f64 = 100e-12;
    pub const POT_GAIN: f64 = 100e3;

    /// クリップ段: R6 1k → 赤色 LED、R10 3k → BJT（どちらも 4.5V バイアスへ落とす）
    pub const R_CLIP_LED: f64 = 1e3;
    pub const R_CLIP_BJT: f64 = 3e3;

    /// アクティブ Bass（U2、バクサンドール型の低域だけ）: R7・R8 4k7、C6・C7 22n、R9 10k、BASS 50kB
    pub const R_BASS_ARM: f64 = 4.7e3;
    pub const C_BASS: f64 = 22e-9;
    pub const R_BASS_MID: f64 = 10e3;
    pub const POT_BASS: f64 = 50e3;

    /// パッシブ Treble（RAT の FILTER と同じ 1 次ローパス）: TREBLE 10kC、C8 22n
    pub const POT_TREBLE: f64 = 10e3;
    pub const C_TREBLE: f64 = 22e-9;

    /// 出力段: C9 1µ、VOLUME 100kA
    pub const C_OUT: f64 = 1e-6;
    pub const POT_VOLUME: f64 = 100e3;
}

/// Stella（推定）のつまみ（0..1。実機配置の Volume・Gain・Treble・Bass）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct StellaKnobs {
    pub volume: f64,
    pub gain: f64,
    pub treble: f64,
    pub bass: f64,
}

impl Default for StellaKnobs {
    fn default() -> Self {
        Self {
            volume: 0.5,
            gain: 0.65,
            treble: 0.5,
            bass: 0.5,
        }
    }
}

/// ポットを分けた抵抗の値（オーム）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PotValues {
    pub gain: f64,
    pub bass_in: f64,
    pub bass_fb: f64,
    pub treble: f64,
    pub vol_top: f64,
    pub vol_bottom: f64,
}

/// つまみからポットの抵抗を求める。SPICE との突き合わせでも同じ値を使う
pub fn pot_values(k: StellaKnobs) -> PotValues {
    use part::*;
    let g = audio_taper(k.gain);
    let b = k.bass.clamp(0.0, 1.0);
    let v = audio_taper(k.volume);
    PotValues {
        gain: (POT_GAIN * g).max(POT_MIN),
        bass_in: (POT_BASS * (1.0 - b)).max(POT_MIN),
        bass_fb: (POT_BASS * b).max(POT_MIN),
        // 右に回すほど抵抗が減り、高域を削らなくなる（C カーブ）
        treble: (POT_TREBLE * audio_taper(1.0 - k.treble)).max(POT_MIN),
        vol_top: (POT_VOLUME * (1.0 - v)).max(POT_MIN),
        vol_bottom: (POT_VOLUME * v).max(POT_MIN),
    }
}

struct Pots {
    gain: ResId,
    bass_in: ResId,
    bass_fb: ResId,
    treble: ResId,
    vol_top: ResId,
    vol_bottom: ResId,
}

mod port {
    pub const U1_SLEW: usize = 0;
    pub const U1_RAIL: usize = 1;
    pub const LED: usize = 2;
    pub const BJT: usize = 3;
    pub const U2_SLEW: usize = 4;
    pub const U2_RAIL: usize = 5;
    pub const COUNT: usize = 6;
}

/// MC1458（GBW 1MHz・スルーレート 0.5V/µs・9V 単電源の頭打ち）を組む
fn add_mc1458(
    c: &mut Circuit,
    plus: usize,
    minus: usize,
    out: usize,
    vb: usize,
    raw_name: &'static str,
    pole_name: &'static str,
) -> (usize, usize) {
    let raw = c.node(raw_name);
    let pole = c.node(pole_name);
    c.vcvs(raw, vb, plus, minus, OPAMP_GAIN);
    let slew = c.port(raw, pole);
    c.capacitor(pole, vb, OPAMP_POLE_C);
    c.resistor(pole, vb, OPAMP_POLE_LEAK);
    let rail = c.port(pole, vb);
    c.vcvs(out, GND, pole, GND, 1.0);
    (slew, rail)
}

/// 回路を組む
fn build_circuit(knobs: StellaKnobs) -> (Circuit, Pots) {
    use part::*;
    let p = pot_values(knobs);
    let mut c = Circuit::new();
    let input = c.node("input");
    let vb = c.node("vbias");
    c.vsource(input, GND, Source::Input);
    c.vsource(vb, GND, Source::Dc(VBIAS));

    // 1. 入力段
    let in_c1 = c.node("in_c1");
    let plus = c.node("u1_plus");
    c.resistor(input, GND, R_IN_PD);
    c.capacitor(input, in_c1, C_IN);
    c.resistor(in_c1, vb, R_IN_BIAS);
    c.resistor(in_c1, plus, R_IN_SER);
    c.capacitor(plus, GND, C_IN_SHUNT);

    // 2. 非反転増幅段（U1: MC1458）
    let minus = c.node("u1_minus");
    let op_out = c.node("u1_out");
    let r4_c3 = c.node("r4_c3");
    let r5_c4 = c.node("r5_c4");
    let (u1_slew, u1_rail) = add_mc1458(&mut c, plus, minus, op_out, vb, "u1_raw", "u1_pole");
    c.resistor(minus, r4_c3, R_SHUNT_HI);
    c.capacitor(r4_c3, GND, C_SHUNT_HI);
    c.resistor(minus, r5_c4, R_SHUNT_LO);
    c.capacitor(r5_c4, GND, C_SHUNT_LO);
    c.capacitor(minus, op_out, C_FB);
    let gain = c.resistor(minus, op_out, p.gain);

    // 3. クリップ段（赤色 LED、続いて B-E 接合の逆並列を 4.5V バイアスへ）
    let clip_led = c.node("clip_led");
    let clip = c.node("clip");
    c.resistor(op_out, clip_led, R_CLIP_LED);
    let led_port = c.port(clip_led, vb);
    c.resistor(clip_led, clip, R_CLIP_BJT);
    let bjt_port = c.port(clip, vb);

    // 4. アクティブ Bass（U2: MC1458、クリップ段から直流でつながる）
    let bass_3 = c.node("bass_3");
    let bass_2 = c.node("bass_2");
    let bass_1 = c.node("bass_1");
    let eq_m = c.node("eq_minus");
    let eq_out = c.node("eq_out");
    c.resistor(clip, bass_3, R_BASS_ARM);
    let bass_in = c.resistor(bass_3, bass_2, p.bass_in);
    let bass_fb = c.resistor(bass_2, bass_1, p.bass_fb);
    c.resistor(bass_1, eq_out, R_BASS_ARM);
    c.capacitor(bass_3, bass_2, C_BASS);
    c.capacitor(bass_2, bass_1, C_BASS);
    c.resistor(bass_2, eq_m, R_BASS_MID);
    let (u2_slew, u2_rail) = add_mc1458(&mut c, vb, eq_m, eq_out, vb, "u2_raw", "u2_pole");

    assert_eq!(bjt_port, port::BJT);
    assert_eq!(led_port, port::LED);
    assert_eq!(u1_slew, port::U1_SLEW);
    assert_eq!(u1_rail, port::U1_RAIL);
    assert_eq!(u2_slew, port::U2_SLEW);
    assert_eq!(u2_rail, port::U2_RAIL);

    // 5. パッシブ Treble＋VOLUME
    let treb_2 = c.node("treb_2");
    let vol_in = c.node("vol_in");
    let out = c.node("out");
    let treble = c.resistor(eq_out, treb_2, p.treble);
    c.capacitor(treb_2, GND, C_TREBLE);
    c.capacitor(treb_2, vol_in, C_OUT);
    let vol_top = c.resistor(vol_in, out, p.vol_top);
    let vol_bottom = c.resistor(out, GND, p.vol_bottom);
    c.output(out, GND);

    (
        c,
        Pots {
            gain,
            bass_in,
            bass_fb,
            treble,
            vol_top,
            vol_bottom,
        },
    )
}

/// あふれを防ぐ滑らかな指数関数 e^z とその微分（z > 35 では接線で伸ばす）
#[inline]
fn exp_smooth(z: f64) -> (f64, f64) {
    const MAX_Z: f64 = 35.0;
    if z < -80.0 {
        (0.0, 0.0)
    } else if z > MAX_Z {
        let e = MAX_Z.exp();
        (e * (1.0 + z - MAX_Z), e)
    } else {
        let e = z.exp();
        (e, e)
    }
}

/// 逆並列ダイオード対（BJT B-E 接合および LED）
#[inline]
fn eval_antiparallel_diode(v: f64, is: f64, n: f64) -> (f64, f64) {
    let nvt = n * VT;
    let x = v / nvt;
    let (ep, dep) = exp_smooth(x);
    let (en, den) = exp_smooth(-x);
    (is * (ep - en), is * (dep + den) / nvt)
}

/// スルーレート制限付き相互コンダクタンス（tanh で電流を ±OPAMP_SR_IMAX に制限）
#[inline]
fn eval_slew(v: f64) -> (f64, f64) {
    let x = v / OPAMP_SR_V;
    if x.abs() > 20.0 {
        (OPAMP_SR_IMAX * x.signum(), 0.0)
    } else {
        let th = x.tanh();
        let i = OPAMP_SR_IMAX * th;
        let g = (OPAMP_SR_IMAX / OPAMP_SR_V) * (1.0 - th * th);
        (i, g)
    }
}

/// 電源クリップ用ダイオード対（正方向: v > OPAMP_LIM_POS、負方向: v < -OPAMP_LIM_NEG）
#[inline]
fn eval_rail_clamp(v: f64) -> (f64, f64) {
    let (ep, dep) = exp_smooth((v - OPAMP_LIM_POS) / VT);
    let (en, den) = exp_smooth((-v - OPAMP_LIM_NEG) / VT);
    let i = OPAMP_LIM_IS * (ep - en);
    let g = OPAMP_LIM_IS * (dep + den) / VT;
    (i, g)
}

/// SPICE の pnjlim による PN 接合電圧のステップ制限
#[inline]
fn pnjlim(v_old: f64, v_new: f64, vt: f64, vcrit: f64) -> f64 {
    if v_new > vcrit && (v_new - v_old) > 2.0 * vt {
        let floor = vcrit - 2.0 * vt;
        if v_old >= floor {
            let arg = 1.0 + (v_new - v_old) / vt;
            v_old + vt * arg.ln()
        } else {
            floor
        }
    } else {
        v_new
    }
}

/// 逆並列ダイオードの正負対称ステップ制限
#[inline]
fn pnjlim_sym(v: f64, trial: f64, vt: f64, vcrit: f64) -> f64 {
    if trial > v && trial > vcrit {
        pnjlim(v, trial, vt, vcrit)
    } else if trial < v && -trial > vcrit {
        -pnjlim(-v, -trial, vt, vcrit)
    } else {
        trial
    }
}

fn limit_stella_voltage(port_id: usize, v: f64, trial: f64) -> f64 {
    match port_id {
        port::BJT => {
            // VT * ln(VT / (sqrt(2) * 1e-14)) ≒ 0.614V
            const BJT_VCRIT: f64 = 0.614;
            pnjlim_sym(v, trial, VT, BJT_VCRIT)
        }
        port::LED => {
            // LED_N * VT * ln(LED_N * VT / (sqrt(2) * 5e-18)) ≒ 1.908V
            const LED_VT: f64 = LED_N * VT;
            const LED_VCRIT: f64 = 1.908;
            pnjlim_sym(v, trial, LED_VT, LED_VCRIT)
        }
        port::U1_RAIL | port::U2_RAIL => {
            // VT * ln(VT / (sqrt(2) * 1e-12)) ≒ 0.610V
            const LIM_VCRIT: f64 = 0.610;
            if trial > v && trial > OPAMP_LIM_POS + LIM_VCRIT {
                OPAMP_LIM_POS + pnjlim(v - OPAMP_LIM_POS, trial - OPAMP_LIM_POS, VT, LIM_VCRIT)
            } else if trial < v && -trial > OPAMP_LIM_NEG + LIM_VCRIT {
                -(OPAMP_LIM_NEG + pnjlim(-v - OPAMP_LIM_NEG, -trial - OPAMP_LIM_NEG, VT, LIM_VCRIT))
            } else {
                trial
            }
        }
        port::U1_SLEW | port::U2_SLEW => {
            // tanh の遷移域（±2 * OPAMP_SR_V）での飛び越し振動を防ぐ
            let knee = 2.0 * OPAMP_SR_V;
            let step_lim = 0.6 * OPAMP_SR_V;
            if v.abs() > knee && trial * v.signum() < 1.5 * OPAMP_SR_V {
                1.5 * OPAMP_SR_V * v.signum()
            } else if v.abs() <= knee && (trial - v).abs() > step_lim {
                v + step_lim * (trial - v).signum()
            } else {
                trial
            }
        }
        _ => trial,
    }
}

/// 逆並列 BJT B-E・逆並列 LED・U1/U2（MC1458）のスルーレートと電源クリップ
struct StellaDevices;

impl Devices for StellaDevices {
    fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]) {
        let (ib, gb) = eval_antiparallel_diode(v[port::BJT], BJT_IS, BJT_N);
        let (il, gl) = eval_antiparallel_diode(v[port::LED], LED_IS, LED_N);
        let (iu1s, gu1s) = eval_slew(v[port::U1_SLEW]);
        let (iu1r, gu1r) = eval_rail_clamp(v[port::U1_RAIL]);
        let (iu2s, gu2s) = eval_slew(v[port::U2_SLEW]);
        let (iu2r, gu2r) = eval_rail_clamp(v[port::U2_RAIL]);

        i[port::BJT] = ib;
        i[port::LED] = il;
        i[port::U1_SLEW] = iu1s;
        i[port::U1_RAIL] = iu1r;
        i[port::U2_SLEW] = iu2s;
        i[port::U2_RAIL] = iu2r;

        jac[port::BJT * port::COUNT + port::BJT] = gb;
        jac[port::LED * port::COUNT + port::LED] = gl;
        jac[port::U1_SLEW * port::COUNT + port::U1_SLEW] = gu1s;
        jac[port::U1_RAIL * port::COUNT + port::U1_RAIL] = gu1r;
        jac[port::U2_SLEW * port::COUNT + port::U2_SLEW] = gu2s;
        jac[port::U2_RAIL * port::COUNT + port::U2_RAIL] = gu2r;
    }

    fn step_limit(&self, _port: usize) -> f64 {
        0.1
    }

    fn voltage_limiter(&self) -> Option<VoltageLimiter> {
        Some(limit_stella_voltage)
    }
}

/// 回路の本体。内部のサンプリング周波数で 1 サンプルずつ進める（SPICE との突き合わせに使う）
pub struct StellaCore {
    dk: Dk<StellaDevices>,
    pots: Pots,
}

impl StellaCore {
    pub fn new(knobs: StellaKnobs, fs: f64) -> Self {
        let (circuit, pots) = build_circuit(knobs);
        Self {
            dk: Dk::new(circuit, StellaDevices, fs),
            pots,
        }
    }

    /// ポットの値を変えて行列を組み直す。ヒープを確保しない
    pub fn set_knobs(&mut self, k: StellaKnobs) {
        let p = pot_values(k);
        self.dk.set_resistance(self.pots.gain, p.gain);
        self.dk.set_resistance(self.pots.bass_in, p.bass_in);
        self.dk.set_resistance(self.pots.bass_fb, p.bass_fb);
        self.dk.set_resistance(self.pots.treble, p.treble);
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

    /// 直流の動作点へ自動復帰した回数の累計
    pub fn recoveries(&self) -> u64 {
        self.dk.recoveries
    }
}

/// Virtues Stella（推定回路）の部品（基本レートで入出力する）
pub struct Stella {
    core: StellaCore,
    up: Upsampler<STELLA_FACTOR>,
    down: Downsampler<STELLA_FACTOR>,
    hi_in: Vec<f64>,
    hi_out: Vec<f64>,
    target: StellaKnobs,
    current: StellaKnobs,
    pot_coef: f64,
    max_block: usize,
}

impl Stella {
    /// base_rate: 基本サンプリング周波数。max_block: 一度に処理する基本レートのサンプル数の上限
    pub fn new(base_rate: f64, max_block: usize) -> Self {
        let knobs = StellaKnobs::default();
        Self {
            core: StellaCore::new(knobs, base_rate * STELLA_FACTOR as f64),
            up: Upsampler::new(),
            down: Downsampler::new(),
            hi_in: vec![0.0; max_block * STELLA_FACTOR],
            hi_out: vec![0.0; max_block * STELLA_FACTOR],
            target: knobs,
            current: knobs,
            pot_coef: (-(REBUILD_EVERY as f64) / (POT_TAU * base_rate)).exp(),
            max_block,
        }
    }

    pub fn set_knobs(&mut self, knobs: StellaKnobs) {
        self.target = knobs;
    }

    pub fn knobs(&self) -> StellaKnobs {
        self.target
    }

    /// ニュートン法が収束しなかったサンプル数の累計
    pub fn newton_failures(&self) -> u64 {
        self.core.newton_failures()
    }

    /// 直流の動作点へ自動復帰した回数の累計
    pub fn recoveries(&self) -> u64 {
        self.core.recoveries()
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
        self.current = StellaKnobs {
            volume: step(self.current.volume, self.target.volume),
            gain: step(self.current.gain, self.target.gain),
            treble: step(self.current.treble, self.target.treble),
            bass: step(self.current.bass, self.target.bass),
        };
        self.core.set_knobs(self.current);
    }

    /// input と output は同じ長さで max_block 以下であること。単位はボルト。ヒープを確保しない
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        assert!(input.len() == output.len() && input.len() <= self.max_block);
        let n = input.len();
        let nh = n * STELLA_FACTOR;
        self.up.process(input, &mut self.hi_in[..nh]);
        self.core
            .set_eval_budget(EVAL_BUDGET_PER_SAMPLE * nh as u64);
        for start in (0..n).step_by(REBUILD_EVERY) {
            self.track_pots();
            let end = (start + REBUILD_EVERY).min(n);
            for j in start * STELLA_FACTOR..end * STELLA_FACTOR {
                self.hi_out[j] = self.core.step(self.hi_in[j]);
            }
        }
        self.down.process(&self.hi_out[..nh], &mut output[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実時間の何倍で回るか（`cargo test --release --lib bench_stella -- --ignored --nocapture`）
    #[test]
    #[ignore]
    fn bench_stella() {
        let mut st = Stella::new(48000.0, 128);
        st.set_knobs(StellaKnobs {
            volume: 0.5,
            gain: 1.0,
            treble: 0.5,
            bass: 0.5,
        });
        st.jump_to_target();
        let x: Vec<f64> = (0..48000)
            .map(|t| 0.5 * (2.0 * std::f64::consts::PI * 196.0 * t as f64 / 48000.0).sin())
            .collect();
        let mut y = vec![0.0; 48000];
        let start = std::time::Instant::now();
        let secs = 5;
        for _ in 0..secs {
            for (xi, yi) in x.chunks(128).zip(y.chunks_mut(128)) {
                st.process(xi, yi);
            }
        }
        let el = start.elapsed().as_secs_f64();
        eprintln!(
            "Stella: 実時間の {:.1} 倍（未収束 {}）",
            secs as f64 / el,
            st.newton_failures(),
        );
    }

    #[test]
    fn is_silent_and_converges() {
        let mut st = Stella::new(48000.0, 256);
        let z = vec![0.0; 256];
        let mut o = vec![0.0; 256];
        for _ in 0..50 {
            st.process(&z, &mut o);
        }
        assert!(o.iter().all(|v| v.abs() < 1e-6), "無音で直流が出ない");
        let x: Vec<f64> = (0..256).map(|t| 2.0 * (t as f64 * 0.05).sin()).collect();
        st.set_knobs(StellaKnobs {
            volume: 1.0,
            gain: 1.0,
            treble: 1.0,
            bass: 1.0,
        });
        for _ in 0..200 {
            st.process(&x, &mut o);
        }
        assert_eq!(st.newton_failures(), 0);
        assert!(o.iter().all(|v| v.is_finite() && v.abs() < 20.0));
    }

    #[test]
    fn default_knobs_have_reasonable_output_level() {
        let amp = 0.06 * std::f64::consts::SQRT_2;
        let x: Vec<f64> = (0..4800)
            .map(|t| amp * (2.0 * std::f64::consts::PI * 440.0 * t as f64 / 48000.0).sin())
            .collect();
        let mut st = Stella::new(48000.0, 256);
        let mut y = vec![0.0; 4800];
        for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
            st.process(xi, yi);
        }
        let rms = |s: &[f64]| (s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt();
        let ratio_db = 20.0 * (rms(&y[2400..]) / rms(&x[2400..])).log10();
        eprintln!("Stella 既定つまみの音量差: {ratio_db:+.1} dB");
        assert!(
            ratio_db.abs() < 6.0,
            "Stella: 既定つまみの音量が極端 ({ratio_db:+.1} dB)"
        );
    }
}
