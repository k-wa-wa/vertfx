//! Virtues Stella（推定回路）を DK 法（`dk.rs`）で解く。
//!
//! 実機の回路図は非公開のため、ProCo RAT（ElectroSmash の解析記事）を骨格とし、
//! 公開されている製品説明（「RAT 系を発展」「バイポーラトランジスタによるクリップと選別 LED の組み合わせ」
//! 「Volume・Gain・Treble・Bass の 4 つまみ」）に沿って構成した推定回路である（`docs/stella-model.md`）。
//! 入力段 → 非反転クリッピング増幅段（U1）→ BJT B-E 接合＋ LED の複合クリップ
//! → バッファ付きバクサンドール 2 バンド EQ（U2A・U2B）→ 出力バッファ → VOLUME を、
//! 一つの回路として 4 倍オーバーサンプリング（192kHz）で解く。

use super::deluxe::audio_taper;
use super::dk::{Circuit, Devices, Dk, GND, ResId, Source};
use super::oversample::{Downsampler, Upsampler};

/// オーバーサンプリング倍率
pub const STELLA_FACTOR: usize = 4;
/// ポットの値を追いかけて行列を組み直す間隔（基本レートのサンプル数）
const REBUILD_EVERY: usize = 32;
/// 素子を評価してよい回数（内部サンプルあたりの平均）
const EVAL_BUDGET_PER_SAMPLE: u64 = 6;
/// ポットのなめらか化の時定数（秒）
const POT_TAU: f64 = 0.03;
/// ポットの端の抵抗の下限（ワイパーの接触抵抗程度）
const POT_MIN: f64 = 10.0;

/// 現代的 JFET 入力オペアンプと推定し、スルーレート制限を入れない理想 VCVS 利得で近似する
pub const OPAMP_GAIN: f64 = 1e5;
/// 電源の半分のバイアス電圧
pub const VBIAS: f64 = 4.5;

/// 仮定したバイポーラトランジスタ B-E 接合（2SC1815 相当、コレクタ・ベース短絡のダイオード接続）
pub const BJT_IS: f64 = 1e-14;
pub const BJT_N: f64 = 1.0;
/// 仮定した赤色 LED（選別 LED クリップ、Vf ≒ 1.70V @ 1mA）
pub const LED_IS: f64 = 5e-18;
pub const LED_N: f64 = 2.0;
const VT: f64 = 0.025852;

/// 部品の定数（ProCo RAT 骨格＋推定クリップ部＋推定バクサンドール EQ）
pub mod part {
    /// 入力段（RAT 骨格）: R1 1M、C1 22n、R2 1M、R3 1k、C2 1n
    pub const R_IN_PD: f64 = 1e6;
    pub const C_IN: f64 = 22e-9;
    pub const R_IN_BIAS: f64 = 1e6;
    pub const R_IN_SER: f64 = 1e3;
    pub const C_IN_SHUNT: f64 = 1e-9;

    /// クリッピング増幅段（U1）: R4 47 + C5 2.2µ、R5 560 + C6 4.7µ、C4 100p、GAIN 100kA
    pub const R_SHUNT_HI: f64 = 47.0;
    pub const C_SHUNT_HI: f64 = 2.2e-6;
    pub const R_SHUNT_LO: f64 = 560.0;
    pub const C_SHUNT_LO: f64 = 4.7e-6;
    pub const C_FB: f64 = 100e-12;
    pub const POT_GAIN: f64 = 100e3;

    /// 複合クリップ段（推定）: C7 4.7µ、R6 1k、BJT ソフトニー側直列 R_BJT 1k、直流基準用リーク 100MΩ
    pub const C_CLIP: f64 = 4.7e-6;
    pub const R_CLIP: f64 = 1e3;
    pub const R_BJT: f64 = 1e3;
    pub const R_CLIP_LEAK: f64 = 100e6;

    /// バクサンドール 2 バンド EQ（推定: 入力バッファ付き Xotic 型定数）
    pub const C_EQ_IN: f64 = 4.7e-6;
    pub const R_EQ_BIAS: f64 = 1e6;
    pub const R_BASS_ARM: f64 = 4.7e3;
    pub const C_BASS: f64 = 33e-9;
    pub const R_BASS_MID: f64 = 33e3;
    pub const C_TREB: f64 = 4.7e-9;
    pub const R_TREB_MID: f64 = 10e3;
    pub const POT_EQ: f64 = 50e3;

    /// 出力段: C9 22n、R8 1M、ソースフォロワ Q1（R9 10k）、C10 1µ、VOLUME 100kA
    pub const C_BUF_IN: f64 = 22e-9;
    pub const R_BUF_BIAS: f64 = 1e6;
    pub const R_SOURCE: f64 = 10e3;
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
            volume: 0.35,
            gain: 0.5,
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
    pub treble_in: f64,
    pub treble_fb: f64,
    pub vol_top: f64,
    pub vol_bottom: f64,
}

/// つまみからポットの抵抗を求める。SPICE との突き合わせでも同じ値を使う
pub fn pot_values(k: StellaKnobs) -> PotValues {
    use part::*;
    let g = audio_taper(k.gain);
    let t = k.treble.clamp(0.0, 1.0);
    let b = k.bass.clamp(0.0, 1.0);
    let v = audio_taper(k.volume);
    PotValues {
        gain: (POT_GAIN * g).max(POT_MIN),
        bass_in: (POT_EQ * (1.0 - b)).max(POT_MIN),
        bass_fb: (POT_EQ * b).max(POT_MIN),
        treble_in: (POT_EQ * (1.0 - t)).max(POT_MIN),
        treble_fb: (POT_EQ * t).max(POT_MIN),
        vol_top: (POT_VOLUME * (1.0 - v)).max(POT_MIN),
        vol_bottom: (POT_VOLUME * v).max(POT_MIN),
    }
}

struct Pots {
    gain: ResId,
    bass_in: ResId,
    bass_fb: ResId,
    treble_in: ResId,
    treble_fb: ResId,
    vol_top: ResId,
    vol_bottom: ResId,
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

    // 2. 非反転クリッピング増幅段（U1）
    let minus = c.node("u1_minus");
    let op_out = c.node("u1_out");
    let r4_c5 = c.node("r4_c5");
    let r5_c6 = c.node("r5_c6");
    c.vcvs(op_out, GND, plus, minus, OPAMP_GAIN);
    c.resistor(minus, r4_c5, R_SHUNT_HI);
    c.capacitor(r4_c5, GND, C_SHUNT_HI);
    c.resistor(minus, r5_c6, R_SHUNT_LO);
    c.capacitor(r5_c6, GND, C_SHUNT_LO);
    c.capacitor(minus, op_out, C_FB);
    let gain = c.resistor(minus, op_out, p.gain);

    // 3. BJT＋LED 複合クリップ段（port 0: BJT B-E 逆並列、port 1: LED 逆並列）
    let c7_r6 = c.node("c7_r6");
    let clip = c.node("clip");
    let bjt_n = c.node("bjt_n");
    c.capacitor(op_out, c7_r6, C_CLIP);
    c.resistor(c7_r6, clip, R_CLIP);
    // C_CLIP と C_EQ_IN に挟まれた節点が直流で浮かないようにするリーク抵抗
    c.resistor(clip, GND, R_CLIP_LEAK);
    c.resistor(clip, bjt_n, R_BJT);
    c.port(bjt_n, GND);
    c.port(clip, GND);

    // 4. バッファ付きバクサンドール 2 バンド EQ（U2A ボルテージフォロワ → U2B 反転 EQ）
    let eq_buf_in = c.node("eq_buf_in");
    let eq_in = c.node("eq_in");
    c.capacitor(clip, eq_buf_in, C_EQ_IN);
    c.resistor(eq_buf_in, vb, R_EQ_BIAS);
    c.vcvs(eq_in, GND, eq_buf_in, eq_in, OPAMP_GAIN);

    let bass_3 = c.node("bass_3");
    let bass_2 = c.node("bass_2");
    let bass_1 = c.node("bass_1");
    let treb_3 = c.node("treb_3");
    let treb_2 = c.node("treb_2");
    let treb_1 = c.node("treb_1");
    let eq_m = c.node("eq_minus");
    let eq_out = c.node("eq_out");

    c.resistor(eq_in, bass_3, R_BASS_ARM);
    let bass_in = c.resistor(bass_3, bass_2, p.bass_in);
    let bass_fb = c.resistor(bass_2, bass_1, p.bass_fb);
    c.resistor(bass_1, eq_out, R_BASS_ARM);
    c.capacitor(bass_3, bass_2, C_BASS);
    c.capacitor(bass_2, bass_1, C_BASS);
    c.resistor(bass_2, eq_m, R_BASS_MID);

    c.capacitor(eq_in, treb_3, C_TREB);
    let treble_in = c.resistor(treb_3, treb_2, p.treble_in);
    let treble_fb = c.resistor(treb_2, treb_1, p.treble_fb);
    c.capacitor(treb_1, eq_out, C_TREB);
    c.resistor(treb_2, eq_m, R_TREB_MID);

    c.vcvs(eq_out, GND, vb, eq_m, OPAMP_GAIN);

    // 5. 出力バッファ＋VOLUME
    let q1_g = c.node("q1_gate");
    let q1_s = c.node("q1_source");
    let vol_in = c.node("vol_in");
    let out = c.node("out");
    c.capacitor(eq_out, q1_g, C_BUF_IN);
    c.resistor(q1_g, GND, R_BUF_BIAS);
    c.vcvs(q1_s, GND, q1_g, GND, 1.0);
    c.resistor(q1_s, GND, R_SOURCE);
    c.capacitor(q1_s, vol_in, C_OUT);
    let vol_top = c.resistor(vol_in, out, p.vol_top);
    let vol_bottom = c.resistor(out, GND, p.vol_bottom);
    c.output(out, GND);

    (
        c,
        Pots {
            gain,
            bass_in,
            bass_fb,
            treble_in,
            treble_fb,
            vol_top,
            vol_bottom,
        },
    )
}

/// 逆並列 BJT B-E（port 0）と逆並列 LED（port 1）
struct ClipDevices;

impl Devices for ClipDevices {
    fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]) {
        // port 0: ダイオード接続 BJT B-E 逆並列
        let nvt_bjt = BJT_N * VT;
        let xb = (v[0] / nvt_bjt).clamp(-80.0, 80.0);
        let (ab, bb) = (xb.exp(), (-xb).exp());
        i[0] = BJT_IS * (ab - bb);
        jac[0] = BJT_IS * (ab + bb) / nvt_bjt;

        // port 1: 赤色 LED 逆並列（2×2 ヤコビアンの対角要素 [3]）
        let nvt_led = LED_N * VT;
        let xl = (v[1] / nvt_led).clamp(-80.0, 80.0);
        let (al, bl) = (xl.exp(), (-xl).exp());
        i[1] = LED_IS * (al - bl);
        jac[3] = LED_IS * (al + bl) / nvt_led;
    }

    fn step_limit(&self, port: usize) -> f64 {
        if port == 0 { 0.06 } else { 0.12 }
    }
}

/// 回路の本体。内部のサンプリング周波数で 1 サンプルずつ進める（SPICE との突き合わせに使う）
pub struct StellaCore {
    dk: Dk<ClipDevices>,
    pots: Pots,
}

impl StellaCore {
    pub fn new(knobs: StellaKnobs, fs: f64) -> Self {
        let (circuit, pots) = build_circuit(knobs);
        Self {
            dk: Dk::new(circuit, ClipDevices, fs),
            pots,
        }
    }

    /// ポットの値を変えて行列を組み直す。ヒープを確保しない
    pub fn set_knobs(&mut self, k: StellaKnobs) {
        let p = pot_values(k);
        self.dk.set_resistance(self.pots.gain, p.gain);
        self.dk.set_resistance(self.pots.bass_in, p.bass_in);
        self.dk.set_resistance(self.pots.bass_fb, p.bass_fb);
        self.dk.set_resistance(self.pots.treble_in, p.treble_in);
        self.dk.set_resistance(self.pots.treble_fb, p.treble_fb);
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
            st.newton_failures()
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
