//! Vemuram Jan Ray を、回路図の部品定数から DK 法（`dk.rs`）で解く。
//!
//! 回路図は Coda Effects の解析記事・製作記事による（出典と仮定・近似は resources/gear/janray/model.md）。
//! 入力段 → クリッピング段（U1A 非反転増幅・BASS・帰還に 1N4148×4 対称クリップ）
//! → TREBLE ローパス → 第 2 増幅段（U1B 2 倍増幅）→ VOLUME を、
//! 一つの回路として 4 倍オーバーサンプリング（192kHz）で解く。
//! 入力と出力の単位はボルト（ギターの出力電圧）である。

use crate::core::oversample::{Downsampler, Upsampler};
use crate::solver::dk::{Circuit, Devices, Dk, GND, ResId, Source};

/// オーバーサンプリング倍率
pub const JANRAY_FACTOR: usize = 4;
/// ポットの値を追いかけて行列を組み直す間隔（基本レートのサンプル数）
const REBUILD_EVERY: usize = 32;
/// 素子を評価してよい回数（内部サンプルあたりの平均）
const EVAL_BUDGET_PER_SAMPLE: u64 = 6;
/// ポットのなめらか化の時定数（秒）
const POT_TAU: f64 = 0.03;
/// ポットの端の抵抗の下限（ワイパーの接触抵抗程度）
const POT_MIN: f64 = 10.0;

/// オペアンプ（LM4558）の開ループ利得。周波数特性と出力の振れ幅の上限は入れない
pub const OPAMP_GAIN: f64 = 1e5;
/// 電源の半分のバイアス電圧（仮定により 4.5V の理想電圧源）
pub const VBIAS: f64 = 4.5;
/// クリップ用ダイオード（1N4148）。同じ向きに 2 本直列を n を 2 倍にした 1 本として扱う
pub const DIODE_IS: f64 = 2.52e-9;
pub const DIODE_N: f64 = 1.752;
const DIODE_SERIES_N: f64 = 2.0 * DIODE_N;
const VT: f64 = 0.025852;

/// 部品の定数（Coda Effects の回路図の値）
pub mod part {
    /// 入力: プルダウン R1 1M、結合 C1 0.047µ、C3 22p、バイアス R2 1M
    pub const R_IN_PD: f64 = 1e6;
    pub const C_IN: f64 = 0.047e-6;
    pub const C_IN_LP: f64 = 22e-12;
    pub const R_IN_BIAS: f64 = 1e6;

    /// クリッピング段（U1A）: C5 1µ、BASS 50k(B)、C4 0.047µ、R3 680Ω、TRIM 5k（中央固定）、R4 9.1k
    pub const C_BASS: f64 = 1e-6;
    pub const POT_BASS: f64 = 50e3;
    pub const C_CLIP_SHUNT: f64 = 0.047e-6;
    pub const R_TRIM_SER: f64 = 680.0;
    pub const R_TRIM: f64 = 5e3;
    pub const R_SHUNT: f64 = 9.1e3;

    /// 帰還: R5 3.3k、GAIN 500k(B)、C2 47p
    pub const R_GAIN_MIN: f64 = 3.3e3;
    pub const POT_GAIN: f64 = 500e3;
    pub const C_CLIP_FB: f64 = 47e-12;

    /// トーン段: TREBLE 10k(B)、R6 1.2k、C6 0.047µ
    pub const POT_TREBLE: f64 = 10e3;
    pub const R_TREBLE: f64 = 1.2e3;
    pub const C_TREBLE: f64 = 0.047e-6;

    /// 第 2 増幅段（U1B）: R7 3.3k、R8 3.3k、C7 150p
    pub const R_STAGE2_GND: f64 = 3.3e3;
    pub const R_STAGE2_FB: f64 = 3.3e3;
    pub const C_STAGE2_FB: f64 = 150e-12;

    /// 出力段: C8 1µ、VOLUME 10k(B)
    pub const C_OUT: f64 = 1e-6;
    pub const POT_VOLUME: f64 = 10e3;
}

/// Jan Ray のつまみ（0..1、回路図どおりすべて B カーブ = リニア）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct JanRayKnobs {
    pub volume: f64,
    pub treble: f64,
    pub bass: f64,
    pub gain: f64,
}

impl Default for JanRayKnobs {
    fn default() -> Self {
        Self {
            volume: 0.1,
            treble: 0.5,
            bass: 0.5,
            gain: 0.5,
        }
    }
}

/// ポットを分けた抵抗の値（オーム）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PotValues {
    /// GAIN（R5 3.3k と直列）
    pub gain: f64,
    /// BASS（C5 1µ と直列。つまみ 1 で 0Ω になり低域が増える）
    pub bass: f64,
    /// TREBLE（R6 1.2k と直列。つまみ 1 で 0Ω になり高域が通る）
    pub treble: f64,
    /// VOLUME の上側（C8 側からワイパーまで）と下側（ワイパーから接地まで）
    pub vol_top: f64,
    pub vol_bottom: f64,
}

/// つまみからポットの抵抗を求める。SPICE との突き合わせでも同じ値を使う
pub fn pot_values(k: JanRayKnobs) -> PotValues {
    use part::*;
    let v = k.volume.clamp(0.0, 1.0);
    let t = k.treble.clamp(0.0, 1.0);
    let b = k.bass.clamp(0.0, 1.0);
    let g = k.gain.clamp(0.0, 1.0);
    PotValues {
        gain: (POT_GAIN * g).max(POT_MIN),
        bass: (POT_BASS * (1.0 - b)).max(POT_MIN),
        treble: (POT_TREBLE * (1.0 - t)).max(POT_MIN),
        vol_top: (POT_VOLUME * (1.0 - v)).max(POT_MIN),
        vol_bottom: (POT_VOLUME * v).max(POT_MIN),
    }
}

struct Pots {
    gain: ResId,
    bass: ResId,
    treble: ResId,
    vol_top: ResId,
    vol_bottom: ResId,
}

/// 回路を組む。オペアンプは利得 OPAMP_GAIN の電圧制御電圧源にする
fn build_circuit(knobs: JanRayKnobs) -> (Circuit, Pots) {
    use part::*;
    let p = pot_values(knobs);
    let mut c = Circuit::new();
    let input = c.node("input");
    let vref = c.node("vref");
    c.vsource(input, GND, Source::Input);
    c.vsource(vref, GND, Source::Dc(VBIAS));

    // 入力段
    let in_ac = c.node("in_ac");
    c.resistor(input, GND, R_IN_PD);
    c.capacitor(input, in_ac, C_IN);
    c.capacitor(in_ac, GND, C_IN_LP);
    c.resistor(in_ac, vref, R_IN_BIAS);

    // クリッピング段（U1A）
    let bass_bot = c.node("bass_bot");
    let bass_top = c.node("bass_top");
    let r3_trim = c.node("r3_trim");
    let inv1 = c.node("inv1");
    let gain_r5 = c.node("gain_r5");
    let out1 = c.node("out1");

    c.capacitor(bass_bot, vref, C_BASS);
    let bass = c.resistor(bass_bot, bass_top, p.bass);
    c.capacitor(bass_top, vref, C_CLIP_SHUNT);
    c.resistor(bass_top, r3_trim, R_TRIM_SER);
    c.resistor(r3_trim, inv1, R_TRIM);
    c.resistor(bass_top, inv1, R_SHUNT);

    c.resistor(inv1, gain_r5, R_GAIN_MIN);
    let gain = c.resistor(gain_r5, out1, p.gain);
    c.capacitor(inv1, out1, C_CLIP_FB);
    c.port(inv1, out1);
    c.vcvs(out1, GND, in_ac, inv1, OPAMP_GAIN);

    // トーン段（TREBLE）と第 2 増幅段（U1B）
    let treble_r6 = c.node("treble_r6");
    let tone_5 = c.node("tone_5");
    let inv2 = c.node("inv2");
    let out2 = c.node("out2");

    let treble = c.resistor(out1, treble_r6, p.treble);
    c.resistor(treble_r6, tone_5, R_TREBLE);
    c.capacitor(tone_5, GND, C_TREBLE);

    c.vcvs(out2, GND, tone_5, inv2, OPAMP_GAIN);
    c.resistor(inv2, vref, R_STAGE2_GND);
    c.resistor(inv2, out2, R_STAGE2_FB);
    c.capacitor(inv2, out2, C_STAGE2_FB);

    // 出力段（VOLUME）
    let c8_vol = c.node("c8_vol");
    let out = c.node("out");
    c.capacitor(out2, c8_vol, C_OUT);
    let vol_top = c.resistor(c8_vol, out, p.vol_top);
    let vol_bottom = c.resistor(out, GND, p.vol_bottom);
    c.output(out, GND);

    (
        c,
        Pots {
            gain,
            bass,
            treble,
            vol_top,
            vol_bottom,
        },
    )
}

/// 逆並列のクリップ用ダイオード（2 本直列どうしの組。電流 = Is (e^{v/(2nVt)} − e^{−v/(2nVt)})）
struct Diodes;

impl Devices for Diodes {
    fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]) {
        let nvt = DIODE_SERIES_N * VT;
        let x = (v[0] / nvt).clamp(-80.0, 80.0);
        let (a, b) = (x.exp(), (-x).exp());
        i[0] = DIODE_IS * (a - b);
        jac[0] = DIODE_IS * (a + b) / nvt;
    }

    fn step_limit(&self, _port: usize) -> f64 {
        // 2 本直列なので 1 本あたり 0.1V 相当の幅にする
        0.2
    }
}

/// 回路の本体。内部のサンプリング周波数で 1 サンプルずつ進める（SPICE との突き合わせに使う）
pub struct JanRayCore {
    dk: Dk<Diodes>,
    pots: Pots,
}

impl JanRayCore {
    pub fn new(knobs: JanRayKnobs, fs: f64) -> Self {
        let (circuit, pots) = build_circuit(knobs);
        Self {
            dk: Dk::new(circuit, Diodes, fs),
            pots,
        }
    }

    /// ポットの値を変えて行列を組み直す。ヒープを確保しない
    pub fn set_knobs(&mut self, k: JanRayKnobs) {
        let p = pot_values(k);
        self.dk.set_resistance(self.pots.gain, p.gain);
        self.dk.set_resistance(self.pots.bass, p.bass);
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
}

/// Jan Ray の部品（基本レートで入出力する）
pub struct JanRay {
    core: JanRayCore,
    up: Upsampler<JANRAY_FACTOR>,
    down: Downsampler<JANRAY_FACTOR>,
    hi_in: Vec<f64>,
    hi_out: Vec<f64>,
    target: JanRayKnobs,
    current: JanRayKnobs,
    pot_coef: f64,
    max_block: usize,
}

impl JanRay {
    /// base_rate: 基本サンプリング周波数。max_block: 一度に処理する基本レートのサンプル数の上限
    pub fn new(base_rate: f64, max_block: usize) -> Self {
        let knobs = JanRayKnobs::default();
        Self {
            core: JanRayCore::new(knobs, base_rate * JANRAY_FACTOR as f64),
            up: Upsampler::new(),
            down: Downsampler::new(),
            hi_in: vec![0.0; max_block * JANRAY_FACTOR],
            hi_out: vec![0.0; max_block * JANRAY_FACTOR],
            target: knobs,
            current: knobs,
            pot_coef: (-(REBUILD_EVERY as f64) / (POT_TAU * base_rate)).exp(),
            max_block,
        }
    }

    pub fn set_knobs(&mut self, knobs: JanRayKnobs) {
        self.target = knobs;
    }

    pub fn knobs(&self) -> JanRayKnobs {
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
        self.current = JanRayKnobs {
            volume: step(self.current.volume, self.target.volume),
            treble: step(self.current.treble, self.target.treble),
            bass: step(self.current.bass, self.target.bass),
            gain: step(self.current.gain, self.target.gain),
        };
        self.core.set_knobs(self.current);
    }

    /// input と output は同じ長さで max_block 以下であること。単位はボルト。ヒープを確保しない
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        assert!(input.len() == output.len() && input.len() <= self.max_block);
        let n = input.len();
        let nh = n * JANRAY_FACTOR;
        self.up.process(input, &mut self.hi_in[..nh]);
        self.core
            .set_eval_budget(EVAL_BUDGET_PER_SAMPLE * nh as u64);
        for start in (0..n).step_by(REBUILD_EVERY) {
            self.track_pots();
            let end = (start + REBUILD_EVERY).min(n);
            for j in start * JANRAY_FACTOR..end * JANRAY_FACTOR {
                self.hi_out[j] = self.core.step(self.hi_in[j]);
            }
        }
        self.down.process(&self.hi_out[..nh], &mut output[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実時間の何倍で回るか（`cargo test --release --lib bench_janray -- --ignored --nocapture`）
    #[test]
    #[ignore]
    fn bench_janray() {
        let mut jr = JanRay::new(48000.0, 128);
        jr.set_knobs(JanRayKnobs {
            volume: 0.5,
            treble: 0.5,
            bass: 0.5,
            gain: 1.0,
        });
        jr.jump_to_target();
        let x: Vec<f64> = (0..48000)
            .map(|t| 0.5 * (2.0 * std::f64::consts::PI * 196.0 * t as f64 / 48000.0).sin())
            .collect();
        let mut y = vec![0.0; 48000];
        let start = std::time::Instant::now();
        let secs = 5;
        for _ in 0..secs {
            for (xi, yi) in x.chunks(128).zip(y.chunks_mut(128)) {
                jr.process(xi, yi);
            }
        }
        let el = start.elapsed().as_secs_f64();
        eprintln!(
            "Jan Ray: 実時間の {:.1} 倍（未収束 {}）",
            secs as f64 / el,
            jr.newton_failures()
        );
    }

    #[test]
    fn is_silent_and_converges() {
        let mut jr = JanRay::new(48000.0, 256);
        let z = vec![0.0; 256];
        let mut o = vec![0.0; 256];
        for _ in 0..50 {
            jr.process(&z, &mut o);
        }
        assert!(o.iter().all(|v| v.abs() < 1e-6), "無音で直流が出ない");
        // 大きな入力でも解ける
        let x: Vec<f64> = (0..256).map(|t| 2.0 * (t as f64 * 0.05).sin()).collect();
        jr.set_knobs(JanRayKnobs {
            volume: 1.0,
            treble: 1.0,
            bass: 1.0,
            gain: 1.0,
        });
        for _ in 0..200 {
            jr.process(&x, &mut o);
        }
        assert_eq!(jr.newton_failures(), 0);
        assert!(o.iter().all(|v| v.is_finite() && v.abs() < 10.0));
    }
}
