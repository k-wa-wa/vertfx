//! Tycobrahe Octavia を、回路図の部品定数から DK 法（`dk.rs`）で解く。
//!
//! 定数と接続は Aion FX Octagon と Fuzz Central を突き合わせた（出典と近似は resources/gear/octavia/model.md）。
//! Q1（PNP 反転増幅・負帰還付き）→ Q2（NPN エミッタフォロワ）→ Q3（NPN トランスドライバ）
//! → 42TM022 トランス（位相反転）→ 1N34A × 2 全波整流 → VOLUME を、
//! 一つの非線形回路として 2 倍オーバーサンプリング（96kHz）で解く。
//! 入力と出力の単位はボルト（ギターの出力電圧）である。

use super::taper::audio_taper;
use crate::core::oversample::{Downsampler, Upsampler};
use crate::solver::dk::{Circuit, Devices, Dk, GND, ResId, Source, VoltageLimiter};

/// オーバーサンプリング倍率
pub const OCTAVIA_FACTOR: usize = 2;
/// ポットの値を追いかけて行列を組み直す間隔（基本レートのサンプル数）
const REBUILD_EVERY: usize = 32;
/// 素子を評価してよい回数（内部サンプルあたりの平均）
const EVAL_BUDGET_PER_SAMPLE: u64 = 8;
/// ポットのなめらか化の時定数（秒）
const POT_TAU: f64 = 0.03;
/// ポットの端の抵抗の下限（ワイパーの接触抵抗程度）
const POT_MIN: f64 = 10.0;

/// 電源電圧（負接地 9V）
pub const VCC: f64 = 9.0;
/// 熱電圧 Vt (300.15K)
const VT: f64 = 0.025864;

/// 部品の定数
pub mod part {
    /// 入力部: プルダウン 2.2M、結合 100n、RF除去 150p、ベースバイアス 680k / 820k / 180k、バイアスデカップリング 33µ
    pub const R_PD: f64 = 2.2e6;
    pub const C_IN: f64 = 100e-9;
    pub const C_RF: f64 = 150e-12;
    pub const R_B1_GND: f64 = 680e3;
    pub const R_B1_MID: f64 = 820e3;
    pub const R_B1_VCC: f64 = 180e3;
    pub const C_BIAS: f64 = 33e-6;

    /// Q1 周り: エミッタ帰還 1k / 47k、バイパス 100µ + BOOST 1k(B)、コレクタ 220k と位相補償 220Ω + 1n
    pub const R_E1: f64 = 1e3;
    pub const R_FB: f64 = 47e3;
    pub const C_BOOST: f64 = 100e-6;
    pub const POT_BOOST: f64 = 1e3;
    pub const R_C1: f64 = 220e3;
    pub const R_COMP: f64 = 220.0;
    pub const C_COMP: f64 = 1e-9;

    /// Q2・Q3 周り: Q2 エミッタ 22k、Q3 コレクタ 1.2k、エミッタ 470Ω // 220µ
    pub const R_E2: f64 = 22e3;
    pub const R_C3: f64 = 1.2e3;
    pub const R_E3: f64 = 470.0;
    pub const C_E3: f64 = 220e-6;

    /// トランス 42TM022（1.5kCT : 600CT）。二次（600Ω 側）を Q3 で駆動し、一次（1.5kΩ 側）を整流に使う（逆向き）
    pub const C_XFM: f64 = 33e-6;
    /// 駆動側（600Ω 側の全巻線）の直流抵抗とインダクタンス
    pub const R_XFM_DRIVE: f64 = 45.0;
    pub const L_XFM_DRIVE: f64 = 195e-3;
    /// 整流側（1.5kΩ 側）の半巻線の直流抵抗
    pub const R_XFM_RECT_HALF: f64 = 32.5;
    /// 巻数比（データシート: 1.5kΩ 側 1.725 : 600Ω 側 1.0。整流側は中点タップで半分ずつ使う）
    pub const N_DRIVE: f64 = 1.0;
    pub const N_RECT_HALF: f64 = 1.725 / 2.0;

    /// 出力: 1N34A 直列抵抗 6.5Ω、VOLUME 500k(A)、出力負荷 1M
    pub const R_DIODE_S: f64 = 6.5;
    pub const POT_VOLUME: f64 = 500e3;
    pub const R_LOAD: f64 = 1e6;
}

/// 半導体モデルパラメータ（NXP/Philips 2N3904・2N3906 相当、1N34A は LTspice 標準相当）
mod semi {
    pub const BJT_IS: f64 = 1e-14;
    pub const BJT_VAF: f64 = 100.0;
    pub const BJT_BR: f64 = 4.0;
    pub const Q1_BF: f64 = 200.0; // 2N3906 (PNP)
    pub const Q23_BF: f64 = 300.0; // 2N3904 (NPN)

    pub const D_IS: f64 = 2.6e-6;
    pub const D_N: f64 = 1.6;
}

/// ポート番号（Devices::eval と合わせる）。
/// BJT は (B,E)/(B,C)（PNP は (E,B)/(C,B)）にして各ポートが単独の PN 接合になるようにする
mod port {
    pub const Q1_EB: usize = 0;
    pub const Q1_CB: usize = 1;
    pub const Q2_BE: usize = 2;
    pub const Q2_BC: usize = 3;
    pub const Q3_BE: usize = 4;
    pub const Q3_BC: usize = 5;
    pub const D2: usize = 6;
    pub const D3: usize = 7;
    pub const COUNT: usize = 8;
}

/// Octavia のつまみ（0..1）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct OctaviaKnobs {
    pub boost: f64,
    pub volume: f64,
}

impl Default for OctaviaKnobs {
    fn default() -> Self {
        Self {
            boost: 0.5,
            volume: 0.33,
        }
    }
}

/// ポットの抵抗（オーム）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PotValues {
    /// BOOST（1kB、boost=1.0 で最小抵抗＝利得最大）
    pub boost: f64,
    /// VOLUME（500kA）の上側と下側
    pub vol_top: f64,
    pub vol_bottom: f64,
}

/// つまみからポットの抵抗を求める。SPICE との突き合わせでも同じ値を使う
pub fn pot_values(k: OctaviaKnobs) -> PotValues {
    use part::*;
    let b = k.boost.clamp(0.0, 1.0);
    let v = audio_taper(k.volume);
    PotValues {
        boost: (POT_BOOST * (1.0 - b)).max(POT_MIN),
        vol_top: (POT_VOLUME * (1.0 - v)).max(POT_MIN),
        vol_bottom: (POT_VOLUME * v).max(POT_MIN),
    }
}

struct Pots {
    boost: ResId,
    vol_top: ResId,
    vol_bottom: ResId,
}

fn build_circuit(knobs: OctaviaKnobs) -> (Circuit, Pots) {
    use part::*;
    let p = pot_values(knobs);
    let mut c = Circuit::new();

    let input = c.node("input");
    let vcc = c.node("vcc");
    c.vsource(input, GND, Source::Input);
    c.vsource(vcc, GND, Source::Dc(VCC));

    // 入力部
    let q1b = c.node("q1_b");
    let bias_mid = c.node("bias_mid");
    c.resistor(input, GND, R_PD);
    c.capacitor(input, q1b, C_IN);
    c.capacitor(q1b, GND, C_RF);
    c.resistor(q1b, GND, R_B1_GND);
    c.resistor(q1b, bias_mid, R_B1_MID);
    c.resistor(bias_mid, vcc, R_B1_VCC);
    c.capacitor(bias_mid, GND, C_BIAS);

    // Q1 (PNP 2N3906): ポートは (E, B) と (C, B)
    let q1e = c.node("q1_e");
    let q1c = c.node("q1_c");
    let fb_mid = c.node("fb_mid");
    let boost_top = c.node("boost_top");
    let comp = c.node("comp");
    c.port(q1e, q1b);
    c.port(q1c, q1b);
    c.resistor(q1e, fb_mid, R_E1);
    c.capacitor(fb_mid, boost_top, C_BOOST);
    let boost = c.resistor(boost_top, GND, p.boost);
    c.resistor(q1c, GND, R_C1);
    c.resistor(q1c, comp, R_COMP);
    c.capacitor(comp, GND, C_COMP);

    // Q2 (NPN 2N3904): コレクタは VCC、エミッタは 22k で GND
    let q2e = c.node("q2_e");
    c.port(q1c, q2e);
    c.port(q1c, vcc);
    c.resistor(q2e, GND, R_E2);

    // Q3 (NPN 2N3904): ベースは Q2 エミッタ、コレクタは 1.2k で VCC、エミッタは 470 // 220µ
    let q3c = c.node("q3_c");
    let q3e = c.node("q3_e");
    c.port(q2e, q3e);
    c.port(q2e, q3c);
    c.resistor(q3c, vcc, R_C3);
    c.resistor(q3e, GND, R_E3);
    c.capacitor(q3e, GND, C_E3);
    // Q3 コレクタから Q1 帰還節点への 47k
    c.resistor(fb_mid, q3c, R_FB);

    // トランス 42TM022（逆向き）: 33µ → 45Ω → (195mH // 理想トランス 1 : 0.8625 : 0.8625) → 整流側の巻線抵抗
    let xfm_p = c.node("xfm_p");
    let xfm_core = c.node("xfm_core");
    let sec_a_raw = c.node("sec_a_raw");
    let sec_b_raw = c.node("sec_b_raw");
    let sec_a = c.node("sec_a");
    let sec_b = c.node("sec_b");
    c.capacitor(q3c, xfm_p, C_XFM);
    c.resistor(xfm_p, xfm_core, R_XFM_DRIVE);
    c.inductor(xfm_core, GND, L_XFM_DRIVE);
    c.transformer(&[
        (xfm_core, GND, N_DRIVE),
        (sec_a_raw, GND, N_RECT_HALF),
        (GND, sec_b_raw, N_RECT_HALF),
    ]);
    c.resistor(sec_a_raw, sec_a, R_XFM_RECT_HALF);
    c.resistor(sec_b_raw, sec_b, R_XFM_RECT_HALF);

    // 全波整流 1N34A × 2（直列抵抗 RS を各アノード側に分離）
    let sec_a_d = c.node("sec_a_d");
    let sec_b_d = c.node("sec_b_d");
    let rect_out = c.node("rect_out");
    c.resistor(sec_a, sec_a_d, R_DIODE_S);
    c.resistor(sec_b, sec_b_d, R_DIODE_S);
    c.port(sec_a_d, rect_out);
    c.port(sec_b_d, rect_out);

    // VOLUME 500k(A) と負荷 1M
    let out = c.node("out");
    let vol_top = c.resistor(rect_out, out, p.vol_top);
    let vol_bottom = c.resistor(out, GND, p.vol_bottom);
    c.resistor(out, GND, R_LOAD);

    // 出力 0: 本来の出力。出力 1: 整流前のトランスの整流側（小信号の周波数特性の確認用）
    c.output(out, GND);
    c.output(sec_a, GND);

    (
        c,
        Pots {
            boost,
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

/// Ebers-Moll BJT の電流と 2×2 ヤコビアンを書き込む。
/// ポート p0 = (B, E) or (E, B)、p1 = (B, C) or (C, B)
#[inline]
#[allow(clippy::too_many_arguments)]
fn eval_bjt(
    v0: f64,
    v1: f64,
    bf: f64,
    p0: usize,
    p1: usize,
    n: usize,
    i: &mut [f64],
    jac: &mut [f64],
) {
    use semi::*;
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

    // 微小な GMIN (1e-12 S) で遮断領域の数値安定性を保つ
    const GMIN: f64 = 1e-12;
    let it = (i_f - i_r) * f_va;
    let d_it_dv0 = gf * f_va + (i_f - i_r) * df_va;
    let d_it_dv1 = -gr * f_va - (i_f - i_r) * df_va;

    i[p0] = it + i_f / bf + GMIN * v0;
    i[p1] = -it + i_r / BJT_BR + GMIN * v1;

    jac[p0 * n + p0] = d_it_dv0 + gf / bf + GMIN;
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

fn limit_octavia_voltage(port: usize, v: f64, trial: f64) -> f64 {
    use port::*;
    use semi::*;
    match port {
        Q1_EB | Q1_CB | Q2_BE | Q2_BC | Q3_BE | Q3_BC => {
            // VT * ln(VT / (sqrt(2) * 1e-14)) ≒ 0.614V
            const BJT_VCRIT: f64 = 0.614;
            pnjlim(v, trial, VT, BJT_VCRIT)
        }
        D2 | D3 => {
            // D_N * VT * ln(D_N * VT / (sqrt(2) * 2.6e-6)) ≒ 0.212V
            const D_VT: f64 = D_N * VT;
            const D_VCRIT: f64 = 0.212;
            pnjlim(v, trial, D_VT, D_VCRIT)
        }
        _ => trial,
    }
}

struct OctaviaDevices;

impl Devices for OctaviaDevices {
    fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]) {
        use port::*;
        use semi::*;
        eval_bjt(v[Q1_EB], v[Q1_CB], Q1_BF, Q1_EB, Q1_CB, COUNT, i, jac);
        eval_bjt(v[Q2_BE], v[Q2_BC], Q23_BF, Q2_BE, Q2_BC, COUNT, i, jac);
        eval_bjt(v[Q3_BE], v[Q3_BC], Q23_BF, Q3_BE, Q3_BC, COUNT, i, jac);

        let nvt = D_N * VT;
        for d in [D2, D3] {
            let (e, de) = exp_smooth(v[d] / nvt);
            i[d] = D_IS * (e - 1.0);
            jac[d * COUNT + d] = D_IS * de / nvt;
        }
    }

    fn step_limit(&self, port: usize) -> f64 {
        use port::*;
        match port {
            Q1_EB | Q1_CB | Q2_BE | Q2_BC | Q3_BE | Q3_BC => 0.05,
            D2 | D3 => 0.08,
            _ => 0.1,
        }
    }

    fn voltage_limiter(&self) -> Option<VoltageLimiter> {
        Some(limit_octavia_voltage)
    }
}

/// 回路の本体。内部のサンプリング周波数で 1 サンプルずつ進める（SPICE との突き合わせに使う）
pub struct OctaviaCore {
    dk: Dk<OctaviaDevices>,
    pots: Pots,
}

impl OctaviaCore {
    pub fn new(knobs: OctaviaKnobs, fs: f64) -> Self {
        let (circuit, pots) = build_circuit(knobs);
        Self {
            dk: Dk::new(circuit, OctaviaDevices, fs),
            pots,
        }
    }

    /// ポットの値を変えて行列を組み直す。ヒープを確保しない
    pub fn set_knobs(&mut self, k: OctaviaKnobs) {
        let p = pot_values(k);
        self.dk.set_resistance(self.pots.boost, p.boost);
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

    /// 直前の step での整流前トランス二次側電圧 v(sec_a)
    pub fn sec_a(&self) -> f64 {
        self.dk.output(1)
    }

    /// ニュートン法が収束しなかったサンプル数の累計
    pub fn newton_failures(&self) -> u64 {
        self.dk.newton_failures
    }
}

/// Octavia の部品（基本レートで入出力する）
pub struct Octavia {
    core: OctaviaCore,
    up: Upsampler<OCTAVIA_FACTOR>,
    down: Downsampler<OCTAVIA_FACTOR>,
    hi_in: Vec<f64>,
    hi_out: Vec<f64>,
    target: OctaviaKnobs,
    current: OctaviaKnobs,
    pot_coef: f64,
    max_block: usize,
}

impl Octavia {
    /// base_rate: 基本サンプリング周波数。max_block: 一度に処理する基本レートのサンプル数の上限
    pub fn new(base_rate: f64, max_block: usize) -> Self {
        let knobs = OctaviaKnobs::default();
        Self {
            core: OctaviaCore::new(knobs, base_rate * OCTAVIA_FACTOR as f64),
            up: Upsampler::new(),
            down: Downsampler::new(),
            hi_in: vec![0.0; max_block * OCTAVIA_FACTOR],
            hi_out: vec![0.0; max_block * OCTAVIA_FACTOR],
            target: knobs,
            current: knobs,
            pot_coef: (-(REBUILD_EVERY as f64) / (POT_TAU * base_rate)).exp(),
            max_block,
        }
    }

    pub fn set_knobs(&mut self, knobs: OctaviaKnobs) {
        self.target = knobs;
    }

    pub fn knobs(&self) -> OctaviaKnobs {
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
        self.current = OctaviaKnobs {
            boost: step(self.current.boost, self.target.boost),
            volume: step(self.current.volume, self.target.volume),
        };
        self.core.set_knobs(self.current);
    }

    /// input と output は同じ長さで max_block 以下であること。単位はボルト。ヒープを確保しない
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        assert!(input.len() == output.len() && input.len() <= self.max_block);
        let n = input.len();
        let nh = n * OCTAVIA_FACTOR;
        self.up.process(input, &mut self.hi_in[..nh]);
        self.core
            .set_eval_budget(EVAL_BUDGET_PER_SAMPLE * nh as u64);
        for start in (0..n).step_by(REBUILD_EVERY) {
            self.track_pots();
            let end = (start + REBUILD_EVERY).min(n);
            for j in start * OCTAVIA_FACTOR..end * OCTAVIA_FACTOR {
                self.hi_out[j] = self.core.step(self.hi_in[j]);
            }
        }
        self.down.process(&self.hi_out[..nh], &mut output[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    /// 実時間の何倍で回るか（`cargo test --release --lib bench_octavia -- --ignored --nocapture`）
    #[test]
    #[ignore]
    fn bench_octavia() {
        let mut oct = Octavia::new(48000.0, 128);
        oct.set_knobs(OctaviaKnobs {
            boost: 1.0,
            volume: 0.7,
        });
        oct.jump_to_target();
        let x: Vec<f64> = (0..48000)
            .map(|t| 0.2 * (2.0 * PI * 440.0 * t as f64 / 48000.0).sin())
            .collect();
        let mut y = vec![0.0; 48000];
        let start = std::time::Instant::now();
        let secs = 5;
        for _ in 0..secs {
            for (xi, yi) in x.chunks(128).zip(y.chunks_mut(128)) {
                oct.process(xi, yi);
            }
        }
        let el = start.elapsed().as_secs_f64();
        eprintln!(
            "Octavia: 実時間の {:.1} 倍（未収束 {}）",
            secs as f64 / el,
            oct.newton_failures()
        );
    }

    #[test]
    fn is_silent_and_converges() {
        let mut oct = Octavia::new(48000.0, 256);
        let z = vec![0.0; 256];
        let mut o = vec![0.0; 256];
        for _ in 0..50 {
            oct.process(&z, &mut o);
        }
        assert!(o.iter().all(|v| v.abs() < 1e-6), "無音で直流が出ない");

        let x: Vec<f64> = (0..256).map(|t| 0.5 * (t as f64 * 0.05).sin()).collect();
        oct.set_knobs(OctaviaKnobs {
            boost: 1.0,
            volume: 1.0,
        });
        oct.jump_to_target();
        for _ in 0..200 {
            oct.process(&x, &mut o);
        }
        assert_eq!(oct.newton_failures(), 0);
        // 全開ではトランスの跳ね返りで、参照回路（spice_octavia の Real）でも約 24V が出る
        assert!(o.iter().all(|v| v.is_finite() && v.abs() < 28.0));
    }

    #[test]
    fn single_note_produces_octave_up() {
        let mut oct = Octavia::new(48000.0, 256);
        oct.set_knobs(OctaviaKnobs {
            boost: 0.5,
            volume: 1.0,
        });
        oct.jump_to_target();
        let fs = 48000.0;
        let f = 440.0;
        let n = (0.4 * fs) as usize;
        let x: Vec<f64> = (0..n)
            .map(|t| 0.02 * (2.0 * PI * f * t as f64 / fs).sin())
            .collect();
        let mut y = vec![0.0; n];
        for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
            oct.process(xi, yi);
        }
        assert_eq!(oct.newton_failures(), 0);
        let skip = (0.2 * fs) as usize;
        let len = ((20.0 / f) * fs).round() as usize;
        let seg = &y[skip..skip + len];
        let tone = |freq: f64| {
            let (mut re, mut im) = (0.0, 0.0);
            for (t, &v) in seg.iter().enumerate() {
                let ph = 2.0 * PI * freq * t as f64 / fs;
                re += v * ph.cos();
                im += v * ph.sin();
            }
            2.0 * re.hypot(im) / seg.len() as f64
        };
        let h1 = tone(f);
        let h2 = tone(2.0 * f);
        // 参照回路では 8.6 倍（+18.7dB）
        assert!(h2 > 0.1 && h2 > h1 * 6.0, "h1={h1} h2={h2}");
    }

    #[test]
    fn default_knobs_have_reasonable_output_level() {
        // 典型的なギターのピッキング出力（0.06 Vrms, 440Hz）で極端な音量差が出ないこと
        let amp = 0.06 * std::f64::consts::SQRT_2;
        let x: Vec<f64> = (0..9600)
            .map(|t| amp * (2.0 * PI * 440.0 * t as f64 / 48000.0).sin())
            .collect();
        let mut oct = Octavia::new(48000.0, 256);
        let mut y = vec![0.0; 9600];
        for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
            oct.process(xi, yi);
        }
        let rms = |s: &[f64]| (s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt();
        let ratio_db = 20.0 * (rms(&y[4800..]) / rms(&x[4800..])).log10();
        eprintln!("Octavia 既定つまみの音量差: {ratio_db:+.1} dB");
        assert!(
            ratio_db.abs() < 6.0,
            "既定つまみの音量が極端 ({ratio_db:+.1} dB)"
        );
    }

    #[test]
    fn two_notes_produce_intermodulation_and_break_octave() {
        // 和音（440Hz + 660Hz の完全 5 度）では全波整流による差音（220Hz 等）で濁る（実機どおり）
        let mut oct = Octavia::new(48000.0, 256);
        oct.set_knobs(OctaviaKnobs {
            boost: 0.5,
            volume: 1.0,
        });
        oct.jump_to_target();
        let fs = 48000.0;
        let n = (0.4 * fs) as usize;
        let x: Vec<f64> = (0..n)
            .map(|t| {
                let ph1 = 2.0 * PI * 440.0 * t as f64 / fs;
                let ph2 = 2.0 * PI * 660.0 * t as f64 / fs;
                0.015 * (ph1.sin() + ph2.sin())
            })
            .collect();
        let mut y = vec![0.0; n];
        for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
            oct.process(xi, yi);
        }
        assert_eq!(oct.newton_failures(), 0);
        let skip = (0.2 * fs) as usize;
        let len = (0.1 * fs) as usize; // 220Hz, 440Hz, 660Hz, 880Hz, 1100Hz すべて整数周期
        let seg = &y[skip..skip + len];
        let tone = |freq: f64| {
            let (mut re, mut im) = (0.0, 0.0);
            for (t, &v) in seg.iter().enumerate() {
                let ph = 2.0 * PI * freq * t as f64 / fs;
                re += v * ph.cos();
                im += v * ph.sin();
            }
            2.0 * re.hypot(im) / seg.len() as f64
        };
        let im_diff = tone(220.0); // |f2 - f1| = 220Hz
        let im_sum = tone(1100.0); // f1 + f2 = 1100Hz
        let oct1 = tone(880.0);
        eprintln!(
            "和音 (440+660Hz): 差音220Hz={im_diff:.4}, 和音1100Hz={im_sum:.4}, 880Hz={oct1:.4}"
        );
        assert!(im_diff > 0.05 && im_sum > 0.05);
    }
}
