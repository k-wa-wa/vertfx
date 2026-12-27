//! Shin's Music Dumbloid Special（互換基板の回路）を、回路図の部品定数から DK 法（`dk.rs`）で解く。
//!
//! 部品定数と接続は PedalPCB「Special Overdrive」（Revision 09.05.18）の資料による
//! （出典・仮定・近似・推測値は resources/gear/dumbloid/model.md）。
//! 入力段（Q1 エミッタフォロワ）→ 第 1 増幅段（IC1.1 非反転、ダイオード無し、電源レールクリップ）
//! → 段間ローパス → 第 2 増幅・トーン段（IC1.2、TONE・ACCENT・D1 LED 1 本の非対称クリップ）
//! → VOLUME → 出力段（Q2 エミッタフォロワ・SW1 Jazz/Rock 切り替え）を、
//! 一つの回路として 4 倍オーバーサンプリング（192kHz）で解く。
//! 入力と出力の単位はボルト（ギターの出力電圧）である。

use super::taper::audio_taper;
use crate::core::oversample::{Downsampler, Upsampler};
use crate::solver::dk::{Circuit, Devices, Dk, GND, ResId, Source, VoltageLimiter};

/// オーバーサンプリング倍率
pub const DUMBLOID_FACTOR: usize = 4;
/// ポットの値を追いかけて行列を組み直す間隔（基本レートのサンプル数）
const REBUILD_EVERY: usize = 32;
/// 素子を評価してよい回数（内部サンプルあたりの平均）
const EVAL_BUDGET_PER_SAMPLE: u64 = 6;
/// ポットのなめらか化の時定数（秒）
const POT_TAU: f64 = 0.03;
/// ポットの端の抵抗の下限（ワイパーの接触抵抗程度）
const POT_MIN: f64 = 10.0;

/// オペアンプ（OPA2134）の開ループ利得。周波数特性（GBW 8MHz）は入れず、9V 単電源の頭打ちだけを入れる
pub const OPAMP_GAIN: f64 = 1e5;
/// オペアンプ内部の電流制限抵抗（1MΩ）と 9V 単電源クリップ（VREF=4.5V に対して -3.3V〜+3.0V 付近）
pub const OPAMP_POLE_R: f64 = 1e6;
pub const OPAMP_LIM_IS: f64 = 1e-12;
pub const OPAMP_LIM_POS: f64 = 2.4;
pub const OPAMP_LIM_NEG: f64 = 2.7;

/// 電源電圧（9V）と電源の半分のバイアス電圧（4.5V、どちらも理想電圧源とする）
pub const VCC: f64 = 9.0;
pub const VBIAS: f64 = 4.5;

/// 出力エミッタフォロワ Q2（BC548B 相当）の Ebers-Moll 定数（寄生容量・直列抵抗なし）
pub const BJT_IS: f64 = 1.8e-14;
pub const BJT_BF: f64 = 290.0;
pub const BJT_BR: f64 = 4.0;
pub const BJT_VAF: f64 = 100.0;

/// 3mm LED（D1）の SPICE モデル値（推測: 一般的な赤色 LED 相当、Vf ≒ 1.70V @ 1mA、RS・CJO なし）
pub const LED_IS: f64 = 5e-18;
pub const LED_N: f64 = 2.0;
const VT: f64 = 0.025852;

/// 部品の定数（PedalPCB Special Overdrive Revision 09.05.18 の値）
pub mod part {
    /// 入力段: R1 1M、C1 100p、C2 470n、R2 100、R3 150k（VREF）、Q1（BC548B）、R4 10k
    pub const R_IN_PD: f64 = 1e6;
    pub const C_IN_LP: f64 = 100e-12;
    pub const C_IN: f64 = 470e-9;
    pub const R_IN_SER: f64 = 100.0;
    pub const R_IN_BIAS: f64 = 150e3;
    pub const R_Q1_EMIT: f64 = 10e3;

    /// 第 1 増幅段（IC1.1）: C3 1u、R5 10k（VREF）、C4 220n、R6 1k8、R7 10k、DRIVE 1M(A)、C5 82p
    pub const C_S1_IN: f64 = 1e-6;
    pub const R_S1_BIAS: f64 = 10e3;
    pub const C_S1_SHUNT: f64 = 220e-9;
    pub const R_S1_SHUNT: f64 = 1.8e3;
    pub const R_DRIVE_MIN: f64 = 10e3;
    pub const POT_DRIVE: f64 = 1e6;
    pub const C_S1_FB: f64 = 82e-12;

    /// 段間ローパス・第 2 増幅段（IC1.2）: R8 1k、C6 220n、R9 10k（VREF）、TONE 20k(B)、C7 100n、R10 220、ACCENT 25k(B)、R11 1k
    pub const R_INTER: f64 = 1e3;
    pub const C_INTER: f64 = 220e-9;
    pub const R_S2_BIAS: f64 = 10e3;
    pub const POT_TONE: f64 = 20e3;
    pub const C_TONE: f64 = 100e-9;
    pub const R_TONE: f64 = 220.0;
    pub const POT_ACCENT: f64 = 25e3;
    pub const R_ACCENT: f64 = 1e3;

    /// 出力段: C8 2.2u、R12 1k、VOLUME 100k(B)、C9 220n、R13 100k（VREF）、Q2（BC548B）、R14 10k、R15 100、C10 470n（SW1）、C11 22u、R16 10k
    pub const C_S2_OUT: f64 = 2.2e-6;
    pub const R_VOL_SER: f64 = 1e3;
    pub const POT_VOLUME: f64 = 100e3;
    pub const C_BUF_IN: f64 = 220e-9;
    pub const R_BUF_BIAS: f64 = 100e3;
    pub const R_Q2_EMIT: f64 = 10e3;
    pub const R_OUT_SER: f64 = 100.0;
    pub const C_JAZZ: f64 = 470e-9;
    /// Jazz（SW1 オン）時の接地抵抗と Rock（SW1 オフ）時の開放相当抵抗
    pub const R_SW_JAZZ: f64 = 0.1;
    pub const R_SW_ROCK: f64 = 100e6;
    pub const C_OUT: f64 = 22e-6;
    pub const R_OUT_PD: f64 = 10e3;
}

/// Dumbloid Special のつまみとスイッチ（0..1 と Jazz/Rock）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct DumbloidKnobs {
    pub volume: f64,
    pub drive: f64,
    pub tone: f64,
    pub accent: f64,
    /// false = Rock（C10 開放）、true = Jazz（C10 470n を接地）
    pub jazz: bool,
}

impl Default for DumbloidKnobs {
    fn default() -> Self {
        Self {
            volume: 0.025,
            drive: 0.5,
            tone: 0.5,
            accent: 0.5,
            jazz: false,
        }
    }
}

/// ポットとスイッチを変換した抵抗の値（オーム）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PotValues {
    /// DRIVE（A カーブ、R7 10k と直列）
    pub drive: f64,
    /// TONE の + 入力側（1 番）からワイパー（2 番）まで
    pub tone_plus: f64,
    /// TONE のワイパー（2 番）から − 入力側（3 番）まで
    pub tone_minus: f64,
    /// ACCENT（R11 1k と直列）
    pub accent: f64,
    /// VOLUME の上側（3 番〜ワイパー）と下側（ワイパー〜1 番 VREF）
    pub vol_top: f64,
    pub vol_bottom: f64,
    /// SW1（Jazz で 0.1Ω、Rock で 100MΩ）
    pub sw_gnd: f64,
}

/// つまみからポットの抵抗を求める。SPICE との突き合わせでも同じ値を使う
pub fn pot_values(k: DumbloidKnobs) -> PotValues {
    use part::*;
    let v = k.volume.clamp(0.0, 1.0);
    let d = audio_taper(k.drive);
    let t = k.tone.clamp(0.0, 1.0);
    let a = k.accent.clamp(0.0, 1.0);
    PotValues {
        drive: (POT_DRIVE * d).max(POT_MIN),
        tone_plus: (POT_TONE * t).max(POT_MIN),
        tone_minus: (POT_TONE * (1.0 - t)).max(POT_MIN),
        accent: (POT_ACCENT * a).max(POT_MIN),
        vol_top: (POT_VOLUME * (1.0 - v)).max(POT_MIN),
        vol_bottom: (POT_VOLUME * v).max(POT_MIN),
        sw_gnd: if k.jazz { R_SW_JAZZ } else { R_SW_ROCK },
    }
}

struct Pots {
    drive: ResId,
    tone_plus: ResId,
    tone_minus: ResId,
    accent: ResId,
    vol_top: ResId,
    vol_bottom: ResId,
    sw_gnd: ResId,
}

mod port {
    pub const OP1_RAIL: usize = 0;
    pub const OP2_RAIL: usize = 1;
    pub const D1_LED: usize = 2;
    pub const Q2_BE: usize = 3;
    pub const Q2_BC: usize = 4;
    pub const COUNT: usize = 5;
}

/// 電源クリップ付きのオペアンプを組む（理想利得 OPAMP_GAIN + 出力クランプ用の 1 ポート + 出力バッファ）
fn add_opamp(
    c: &mut Circuit,
    plus: usize,
    minus: usize,
    out: usize,
    vb: usize,
    raw_name: &'static str,
    pole_name: &'static str,
) -> usize {
    let raw = c.node(raw_name);
    let pole = c.node(pole_name);
    c.vcvs(raw, GND, plus, minus, OPAMP_GAIN);
    c.resistor(raw, pole, OPAMP_POLE_R);
    let p = c.port(pole, vb);
    c.vcvs(out, GND, pole, GND, 1.0);
    p
}

/// 回路を組む。Q1 エミッタフォロワは利得 1 の理想バッファ、Q2 は BC548B の非線形素子にする
fn build_circuit(knobs: DumbloidKnobs) -> (Circuit, Pots) {
    use part::*;
    let p = pot_values(knobs);
    let mut c = Circuit::new();
    let input = c.node("input");
    let vcc = c.node("vcc");
    let vb = c.node("vbias");
    c.vsource(input, GND, Source::Input);
    c.vsource(vcc, GND, Source::Dc(VCC));
    c.vsource(vb, GND, Source::Dc(VBIAS));

    // 入力段 + Q1 エミッタフォロワ
    let c2_r2 = c.node("c2_r2");
    let q1_base = c.node("q1_base");
    let q1_emit = c.node("q1_emit");
    c.resistor(input, GND, R_IN_PD);
    c.capacitor(input, c2_r2, C_IN);
    c.capacitor(input, GND, C_IN_LP);
    c.resistor(c2_r2, q1_base, R_IN_SER);
    c.resistor(q1_base, vb, R_IN_BIAS);
    c.vcvs(q1_emit, GND, q1_base, GND, 1.0);
    c.resistor(q1_emit, GND, R_Q1_EMIT);

    // 第 1 増幅段（IC1.1 非反転、ダイオード無し、電源クリップあり）
    let plus1 = c.node("ic1a_plus");
    let minus1 = c.node("ic1a_minus");
    let out1 = c.node("ic1a_out");
    let c4_r6 = c.node("c4_r6");
    let drive_1 = c.node("drive_1");

    c.capacitor(q1_emit, plus1, C_S1_IN);
    c.resistor(plus1, vb, R_S1_BIAS);
    let op1_port = add_opamp(&mut c, plus1, minus1, out1, vb, "ic1a_raw", "ic1a_pole");
    debug_assert_eq!(op1_port, port::OP1_RAIL);

    c.capacitor(minus1, c4_r6, C_S1_SHUNT);
    c.resistor(c4_r6, vb, R_S1_SHUNT);
    c.resistor(minus1, drive_1, R_DRIVE_MIN);
    let drive = c.resistor(drive_1, out1, p.drive);
    c.capacitor(minus1, out1, C_S1_FB);

    // 段間ローパス + 第 2 増幅段（IC1.2 + TONE + ACCENT + D1 LED）
    let plus2 = c.node("ic1b_plus");
    let minus2 = c.node("ic1b_minus");
    let out2 = c.node("ic1b_out");
    let tone_w = c.node("tone_w");
    let c7_r10 = c.node("c7_r10");
    let accent_w = c.node("accent_w");

    c.resistor(out1, plus2, R_INTER);
    c.capacitor(plus2, GND, C_INTER);
    c.resistor(plus2, vb, R_S2_BIAS);

    let tone_plus = c.resistor(plus2, tone_w, p.tone_plus);
    let tone_minus = c.resistor(tone_w, minus2, p.tone_minus);
    c.capacitor(tone_w, c7_r10, C_TONE);
    c.resistor(c7_r10, GND, R_TONE);

    let op2_port = add_opamp(&mut c, plus2, minus2, out2, vb, "ic1b_raw", "ic1b_pole");
    debug_assert_eq!(op2_port, port::OP2_RAIL);

    let accent = c.resistor(minus2, accent_w, p.accent);
    c.resistor(accent_w, out2, R_ACCENT);
    // D1: アノード = minus2、カソード = out2
    let d1_port = c.port(minus2, out2);
    debug_assert_eq!(d1_port, port::D1_LED);

    // VOLUME + Q2 エミッタフォロワ + SW1（Jazz/Rock）+ 出力
    let c8_r12 = c.node("c8_r12");
    let vol_in = c.node("vol_in");
    let vol_w = c.node("vol_w");
    let q2_base = c.node("q2_base");
    let q2_emit = c.node("q2_emit");
    let out_pre = c.node("out_pre");
    let sw1_node = c.node("sw1_node");
    let out = c.node("out");

    c.capacitor(out2, c8_r12, C_S2_OUT);
    c.resistor(c8_r12, vol_in, R_VOL_SER);
    let vol_top = c.resistor(vol_in, vol_w, p.vol_top);
    let vol_bottom = c.resistor(vol_w, vb, p.vol_bottom);

    c.capacitor(vol_w, q2_base, C_BUF_IN);
    c.resistor(q2_base, vb, R_BUF_BIAS);
    let q2_be = c.port(q2_base, q2_emit);
    let q2_bc = c.port(q2_base, vcc);
    debug_assert_eq!(q2_be, port::Q2_BE);
    debug_assert_eq!(q2_bc, port::Q2_BC);
    c.resistor(q2_emit, GND, R_Q2_EMIT);

    c.resistor(q2_emit, out_pre, R_OUT_SER);
    c.capacitor(out_pre, sw1_node, C_JAZZ);
    let sw_gnd = c.resistor(sw1_node, GND, p.sw_gnd);

    c.capacitor(out_pre, out, C_OUT);
    c.resistor(out, GND, R_OUT_PD);
    c.output(out, GND);

    (
        c,
        Pots {
            drive,
            tone_plus,
            tone_minus,
            accent,
            vol_top,
            vol_bottom,
            sw_gnd,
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

/// 電源クリップ用ダイオード対（正方向: v > OPAMP_LIM_POS、負方向: v < -OPAMP_LIM_NEG）
#[inline]
fn eval_rail_clamp(v: f64) -> (f64, f64) {
    let (ep, dep) = exp_smooth((v - OPAMP_LIM_POS) / VT);
    let (en, den) = exp_smooth((-v - OPAMP_LIM_NEG) / VT);
    let i = OPAMP_LIM_IS * (ep - en);
    let g = OPAMP_LIM_IS * (dep + den) / VT;
    (i, g)
}

/// LED（D1: アノードからカソードへ片方向のみ導通）
#[inline]
fn eval_led(v: f64) -> (f64, f64) {
    let nvt = LED_N * VT;
    let (e, de) = exp_smooth(v / nvt);
    (LED_IS * (e - 1.0), LED_IS * de / nvt)
}

/// Ebers-Moll BJT（NPN）の電流と 2×2 ヤコビアンを書き込む。p0 = (B, E), p1 = (B, C)
#[inline]
fn eval_bjt(v0: f64, v1: f64, p0: usize, p1: usize, n: usize, i: &mut [f64], jac: &mut [f64]) {
    let (ef, def) = exp_smooth(v0 / VT);
    let (er, der) = exp_smooth(v1 / VT);
    let i_f = BJT_IS * (ef - 1.0);
    let i_r = BJT_IS * (er - 1.0);
    let gf = BJT_IS * def / VT;
    let gr = BJT_IS * der / VT;

    let vce = v0 - v1;
    let va_raw = 1.0 + vce / BJT_VAF;
    let (f_va, df_va) = if va_raw > 0.1 {
        (va_raw, 1.0 / BJT_VAF)
    } else {
        (0.1, 0.0)
    };

    const GMIN: f64 = 1e-12;
    let it = (i_f - i_r) * f_va;
    let d_it_dv0 = gf * f_va + (i_f - i_r) * df_va;
    let d_it_dv1 = -gr * f_va - (i_f - i_r) * df_va;

    i[p0] = it + i_f / BJT_BF + GMIN * v0;
    i[p1] = -it + i_r / BJT_BR + GMIN * v1;

    jac[p0 * n + p0] = d_it_dv0 + gf / BJT_BF + GMIN;
    jac[p0 * n + p1] = d_it_dv1;
    jac[p1 * n + p0] = -d_it_dv0;
    jac[p1 * n + p1] = -d_it_dv1 + gr / BJT_BR + GMIN;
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

fn limit_dumbloid_voltage(port: usize, v: f64, trial: f64) -> f64 {
    match port {
        port::OP1_RAIL | port::OP2_RAIL => {
            // 相対電圧 v - OPAMP_LIM_POS / -v - OPAMP_LIM_NEG に pnjlim を適用する
            // vcrit = VT * ln(VT / (sqrt(2) * 1e-12)) ≒ 0.610V
            const LIM_VCRIT: f64 = 0.610;
            if trial > v && trial > OPAMP_LIM_POS + LIM_VCRIT {
                OPAMP_LIM_POS + pnjlim(v - OPAMP_LIM_POS, trial - OPAMP_LIM_POS, VT, LIM_VCRIT)
            } else if trial < v && -trial > OPAMP_LIM_NEG + LIM_VCRIT {
                -(OPAMP_LIM_NEG + pnjlim(-v - OPAMP_LIM_NEG, -trial - OPAMP_LIM_NEG, VT, LIM_VCRIT))
            } else {
                trial
            }
        }
        port::D1_LED => {
            // LED_N * VT * ln(LED_N * VT / (sqrt(2) * 5e-18)) ≒ 1.91V
            const LED_VT: f64 = LED_N * VT;
            const LED_VCRIT: f64 = 1.91;
            pnjlim(v, trial, LED_VT, LED_VCRIT)
        }
        port::Q2_BE | port::Q2_BC => {
            // VT * ln(VT / (sqrt(2) * 1.8e-14)) ≒ 0.599V
            const BJT_VCRIT: f64 = 0.599;
            pnjlim(v, trial, VT, BJT_VCRIT)
        }
        _ => trial,
    }
}

struct DumbloidDevices;

impl Devices for DumbloidDevices {
    fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]) {
        let (i0, g0) = eval_rail_clamp(v[port::OP1_RAIL]);
        let (i1, g1) = eval_rail_clamp(v[port::OP2_RAIL]);
        let (i2, g2) = eval_led(v[port::D1_LED]);

        i[port::OP1_RAIL] = i0;
        i[port::OP2_RAIL] = i1;
        i[port::D1_LED] = i2;

        jac[port::OP1_RAIL * port::COUNT + port::OP1_RAIL] = g0;
        jac[port::OP2_RAIL * port::COUNT + port::OP2_RAIL] = g1;
        jac[port::D1_LED * port::COUNT + port::D1_LED] = g2;

        eval_bjt(
            v[port::Q2_BE],
            v[port::Q2_BC],
            port::Q2_BE,
            port::Q2_BC,
            port::COUNT,
            i,
            jac,
        );
    }

    fn step_limit(&self, _port: usize) -> f64 {
        0.1
    }

    fn voltage_limiter(&self) -> Option<VoltageLimiter> {
        Some(limit_dumbloid_voltage)
    }
}

/// 回路の本体。内部のサンプリング周波数で 1 サンプルずつ進める（SPICE との突き合わせに使う）
pub struct DumbloidCore {
    dk: Dk<DumbloidDevices>,
    pots: Pots,
}

impl DumbloidCore {
    pub fn new(knobs: DumbloidKnobs, fs: f64) -> Self {
        let (circuit, pots) = build_circuit(knobs);
        Self {
            dk: Dk::new(circuit, DumbloidDevices, fs),
            pots,
        }
    }

    /// ポットの値を変えて行列を組み直す。ヒープを確保しない
    pub fn set_knobs(&mut self, k: DumbloidKnobs) {
        let p = pot_values(k);
        self.dk.set_resistance(self.pots.drive, p.drive);
        self.dk.set_resistance(self.pots.tone_plus, p.tone_plus);
        self.dk.set_resistance(self.pots.tone_minus, p.tone_minus);
        self.dk.set_resistance(self.pots.accent, p.accent);
        self.dk.set_resistance(self.pots.vol_top, p.vol_top);
        self.dk.set_resistance(self.pots.vol_bottom, p.vol_bottom);
        self.dk.set_resistance(self.pots.sw_gnd, p.sw_gnd);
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

/// Dumbloid Special の部品（基本レートで入出力する）
pub struct Dumbloid {
    core: DumbloidCore,
    up: Upsampler<DUMBLOID_FACTOR>,
    down: Downsampler<DUMBLOID_FACTOR>,
    hi_in: Vec<f64>,
    hi_out: Vec<f64>,
    target: DumbloidKnobs,
    current: DumbloidKnobs,
    pot_coef: f64,
    max_block: usize,
}

impl Dumbloid {
    /// base_rate: 基本サンプリング周波数。max_block: 一度に処理する基本レートのサンプル数の上限
    pub fn new(base_rate: f64, max_block: usize) -> Self {
        let knobs = DumbloidKnobs::default();
        Self {
            core: DumbloidCore::new(knobs, base_rate * DUMBLOID_FACTOR as f64),
            up: Upsampler::new(),
            down: Downsampler::new(),
            hi_in: vec![0.0; max_block * DUMBLOID_FACTOR],
            hi_out: vec![0.0; max_block * DUMBLOID_FACTOR],
            target: knobs,
            current: knobs,
            pot_coef: (-(REBUILD_EVERY as f64) / (POT_TAU * base_rate)).exp(),
            max_block,
        }
    }

    pub fn set_knobs(&mut self, knobs: DumbloidKnobs) {
        self.target = knobs;
    }

    pub fn knobs(&self) -> DumbloidKnobs {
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
        self.current = DumbloidKnobs {
            volume: step(self.current.volume, self.target.volume),
            drive: step(self.current.drive, self.target.drive),
            tone: step(self.current.tone, self.target.tone),
            accent: step(self.current.accent, self.target.accent),
            jazz: self.target.jazz,
        };
        self.core.set_knobs(self.current);
    }

    /// input と output は同じ長さで max_block 以下であること。単位はボルト。ヒープを確保しない
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        assert!(input.len() == output.len() && input.len() <= self.max_block);
        let n = input.len();
        let nh = n * DUMBLOID_FACTOR;
        self.up.process(input, &mut self.hi_in[..nh]);
        self.core
            .set_eval_budget(EVAL_BUDGET_PER_SAMPLE * nh as u64);
        for start in (0..n).step_by(REBUILD_EVERY) {
            self.track_pots();
            let end = (start + REBUILD_EVERY).min(n);
            for j in start * DUMBLOID_FACTOR..end * DUMBLOID_FACTOR {
                self.hi_out[j] = self.core.step(self.hi_in[j]);
            }
        }
        self.down.process(&self.hi_out[..nh], &mut output[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実時間の何倍で回るか（`cargo test --release --lib bench_dumbloid -- --ignored --nocapture`）
    #[test]
    #[ignore]
    fn bench_dumbloid() {
        let mut ped = Dumbloid::new(48000.0, 128);
        ped.set_knobs(DumbloidKnobs {
            volume: 0.5,
            drive: 1.0,
            tone: 0.5,
            accent: 1.0,
            jazz: false,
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
            "Dumbloid: 実時間の {:.1} 倍（未収束 {}）",
            secs as f64 / el,
            ped.newton_failures()
        );
    }

    #[test]
    fn is_silent_and_converges() {
        let mut ped = Dumbloid::new(48000.0, 256);
        let z = vec![0.0; 256];
        let mut o = vec![0.0; 256];
        for _ in 0..50 {
            ped.process(&z, &mut o);
        }
        assert!(o.iter().all(|v| v.abs() < 1e-6), "無音で直流が出ない");
        // 大きな入力でも解ける（Rock / Jazz の両方で確かめる）
        let x: Vec<f64> = (0..256).map(|t| 2.0 * (t as f64 * 0.05).sin()).collect();
        for jazz in [false, true] {
            ped.set_knobs(DumbloidKnobs {
                volume: 1.0,
                drive: 1.0,
                tone: 1.0,
                accent: 1.0,
                jazz,
            });
            ped.jump_to_target();
            for _ in 0..200 {
                ped.process(&x, &mut o);
            }
            assert_eq!(ped.newton_failures(), 0, "jazz={jazz} で未収束");
            assert!(o.iter().all(|v| v.is_finite() && v.abs() < 10.0));
        }
    }

    #[test]
    fn default_level_matches_typical_guitar() {
        let mut ped = Dumbloid::new(48000.0, 256);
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
