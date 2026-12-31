//! Xotic の「3 兄弟」（AC Booster 初代・RC Booster 初代 V1・BB Preamp 初代）を、
//! 回路図の部品定数から DK 法（`dk.rs`）で解く。
//!
//! 参照資料と定数の突き合わせ・仮定・近似の詳細は `resources/gear/xotic/model.md` に記録する。
//! 入力バッファ（Q1）→ クリッピング段（IC1A）→［AC: LP / BB: TS 固定トーン＋プリ EQ 段］
//! → バクサンドール 2 バンド EQ → VOLUME → 出力バッファ（Q2）を、
//! 一つの回路として 4 倍オーバーサンプリング（192kHz）で解く。
//! 入力と出力の単位はボルト（ギターの出力電圧）である。

use crate::core::oversample::{Downsampler, Upsampler};
use crate::solver::dk::{Circuit, Devices, Dk, GND, ResId, Source};

/// オーバーサンプリング倍率
pub const XOTIC_FACTOR: usize = 4;
/// ポットの値を追いかけて行列を組み直す間隔（基本レートのサンプル数）
const REBUILD_EVERY: usize = 32;
/// 素子を評価してよい回数（内部サンプルあたりの平均）
const EVAL_BUDGET_PER_SAMPLE: u64 = 6;
/// ポットのなめらか化の時定数（秒）
const POT_TAU: f64 = 0.03;
/// ポットの端の抵抗の下限（ワイパーの接触抵抗程度）
const POT_MIN: f64 = 10.0;

/// オペアンプ（JRC4558 / JRC4557 相当）の開ループ利得。周波数特性と出力の振れ幅の上限は入れない
pub const OPAMP_GAIN: f64 = 1e5;
/// 9V 単電源のオペアンプ（JRC4558）が中点から上下に振れる幅（V）。出力の範囲を 1.2〜7.8V とみる
const OPAMP_SWING: f64 = 3.3;
/// 電源の半分のバイアス電圧
pub const VBIAS: f64 = 4.5;
/// クリップ用ダイオード（1N4148 / 1N914）。1N4148 の SPICE モデルの値
pub const DIODE_IS: f64 = 2.52e-9;
pub const DIODE_N: f64 = 1.752;
const VT: f64 = 0.025852;

/// Xotic 3 兄弟の変種
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum XoticVariant {
    /// AC Booster（初代 V1: 反転クリップ・非対称 2 対 1・LP 付き）
    AcBooster,
    /// RC Booster（初代 V1: 反転クリップ・対称 3 対 3・LP 無し）
    RcBooster,
    /// BB Preamp（初代 pre-2007 / BB-AT: 非反転クリップ・対称 1 対 1・TS 固定トーン＋プリ EQ 付き）
    BbPreamp,
}

impl XoticVariant {
    /// クリップ用ダイオードの直列本数（正方向, 逆方向）
    pub const fn diode_series(self) -> (u8, u8) {
        match self {
            Self::AcBooster => (2, 1),
            Self::RcBooster => (3, 3),
            Self::BbPreamp => (1, 1),
        }
    }

    /// 既定のつまみ（置いただけで素の音と極端に音量差が出ない値）
    pub const fn default_knobs(self) -> XoticKnobs {
        match self {
            Self::AcBooster => XoticKnobs {
                gain: 0.5,
                treble: 0.5,
                volume: 0.15,
                bass: 0.5,
            },
            Self::RcBooster => XoticKnobs {
                gain: 0.5,
                treble: 0.5,
                volume: 0.15,
                bass: 0.5,
            },
            Self::BbPreamp => XoticKnobs {
                gain: 0.5,
                treble: 0.5,
                volume: 0.2,
                bass: 0.5,
            },
        }
    }
}

/// 部品の定数（各資料から突き合わせた初代 V1 の値）
pub mod part {
    /// 共通: 入力プルダウン・Q1 エミッタ抵抗
    pub const R_IN_PD: f64 = 1e6;
    pub const R_Q1_E: f64 = 10e3;

    /// 共通: バクサンドール 2 バンド EQ（全 3 機種で同一）
    pub const R_BASS_ARM: f64 = 4.7e3;
    pub const C_BASS: f64 = 33e-9;
    pub const R_BASS_MID: f64 = 33e3;
    pub const C_TREB: f64 = 4.7e-9;
    pub const R_TREB_MID: f64 = 10e3;
    pub const POT_EQ: f64 = 50e3;

    /// 共通: 出力段（VOLUME 100kB と Q2 エミッタフォロワ）
    pub const POT_VOLUME: f64 = 100e3;
    pub const C_Q2_IN: f64 = 100e-9;
    pub const R_Q2_BIAS: f64 = 470e3;
    pub const R_Q2_E: f64 = 10e3;
    pub const C_OUT: f64 = 10e-6;
    pub const R_OUT_SER: f64 = 470.0;
    pub const R_OUT_PD: f64 = 100e3;

    /// AC / RC 共通の入力・クリップ周り
    pub const R_ACRC_IN: f64 = 10e3;
    pub const R_ACRC_BIAS: f64 = 1e6;
    pub const R_ACRC_FB_MIN: f64 = 47e3;
    pub const C_ACRC_FB: f64 = 150e-12;
    pub const C_ACRC_VOL_IN: f64 = 1e-6;

    /// AC Booster 初代固有
    pub const C_AC_IN: f64 = 20e-9;
    pub const C_AC_CLIP: f64 = 100e-9;
    pub const R_AC_CLIP: f64 = 10e3;
    pub const POT_AC_GAIN: f64 = 500e3;
    pub const R_AC_LP: f64 = 1e3;
    pub const C_AC_LP: f64 = 100e-9;

    /// RC Booster 初代 V1 固有
    pub const C_RC_IN: f64 = 47e-9;
    pub const C_RC_CLIP: f64 = 1e-6;
    pub const R_RC_CLIP: f64 = 22e3;
    pub const POT_RC_GAIN: f64 = 250e3;

    /// BB Preamp 初代固有
    pub const R_BB_IN: f64 = 1e3;
    pub const C_BB_IN: f64 = 22e-9;
    pub const R_BB_BIAS: f64 = 470e3;
    pub const C_BB_CLIP_IN: f64 = 1e-6;
    pub const R_BB_CLIP_BIAS: f64 = 10e3;
    pub const C_BB_SHUNT: f64 = 47e-9;
    pub const R_BB_SHUNT: f64 = 4.7e3;
    pub const R_BB_FB_MIN: f64 = 10e3;
    pub const POT_BB_GAIN: f64 = 1e6;
    pub const C_BB_FB: f64 = 47e-12;
    /// TS808 固定トーン段（IC1B）
    pub const R_BB_LP: f64 = 1e3;
    pub const C_BB_LP: f64 = 220e-9;
    pub const R_BB_TS_BIAS: f64 = 10e3;
    pub const R_BB_TS_FB: f64 = 1e3;
    pub const R_BB_TS_LOW: f64 = 1e3;
    pub const R_BB_TS_HIGH: f64 = 18e3;
    pub const C_BB_TS_WIPER: f64 = 220e-9;
    pub const R_BB_TS_WIPER: f64 = 220.0;
    /// プリ EQ 反転段（IC2A）: C7(1µ) と C8(100n) の直列合成、R13(1k)+R15(10k) の直列合成。
    /// R14(47k) は VOLUME B と並列に入る
    pub const C_BB_PRE_EQ: f64 = 1e-6 * 100e-9 / (1e-6 + 100e-9);
    pub const R_BB_PRE_SER: f64 = 1e3 + 10e3;
    pub const R_BB_PRE_PAR: f64 = 47e3;
    pub const R_BB_PRE_FB: f64 = 47e3;
    pub const C_BB_PRE_FB: f64 = 150e-12;
    pub const C_BB_VOL_IN: f64 = 10e-6;
}

/// Xotic 3 兄弟のつまみ（0..1、すべて B カーブ = リニア）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct XoticKnobs {
    pub gain: f64,
    pub treble: f64,
    pub volume: f64,
    pub bass: f64,
}

impl Default for XoticKnobs {
    fn default() -> Self {
        XoticVariant::AcBooster.default_knobs()
    }
}

/// ポットを分けた抵抗の値（オーム）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PotValues {
    pub gain: f64,
    /// BASS の入力側（つまみ 1 で最小になり低域ブースト）と出力側
    pub bass_in: f64,
    pub bass_fb: f64,
    /// TREBLE の入力側（つまみ 1 で最小になり高域ブースト）と出力側
    pub treble_in: f64,
    pub treble_fb: f64,
    /// VOLUME A（出力段）の上側・下側
    pub vol_top: f64,
    pub vol_bottom: f64,
    /// BB Preamp 専用の 2 連 VOLUME B（プリ EQ 段、つまみ 1 で最小になり利得増）
    pub pre_vol: f64,
}

/// つまみからポットの抵抗を求める。SPICE との突き合わせでも同じ値を使う
pub fn pot_values(variant: XoticVariant, k: XoticKnobs) -> PotValues {
    use part::*;
    let g = k.gain.clamp(0.0, 1.0);
    let t = k.treble.clamp(0.0, 1.0);
    let v = k.volume.clamp(0.0, 1.0);
    let b = k.bass.clamp(0.0, 1.0);
    let gain_pot = match variant {
        XoticVariant::AcBooster => POT_AC_GAIN,
        XoticVariant::RcBooster => POT_RC_GAIN,
        XoticVariant::BbPreamp => POT_BB_GAIN,
    };
    PotValues {
        gain: (gain_pot * g).max(POT_MIN),
        bass_in: (POT_EQ * (1.0 - b)).max(POT_MIN),
        bass_fb: (POT_EQ * b).max(POT_MIN),
        treble_in: (POT_EQ * (1.0 - t)).max(POT_MIN),
        treble_fb: (POT_EQ * t).max(POT_MIN),
        vol_top: (POT_VOLUME * (1.0 - v)).max(POT_MIN),
        vol_bottom: (POT_VOLUME * v).max(POT_MIN),
        pre_vol: (POT_VOLUME * (1.0 - v)).max(POT_MIN),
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
    pre_vol: Option<ResId>,
}

/// 回路を組む。オペアンプは利得 OPAMP_GAIN の VCVS、Q1・Q2 エミッタフォロワは利得 1 のバッファにする
fn build_circuit(variant: XoticVariant, knobs: XoticKnobs) -> (Circuit, Pots) {
    use part::*;
    let p = pot_values(variant, knobs);
    let mut c = Circuit::new();
    let input = c.node("input");
    let vb = c.node("vbias");
    c.vsource(input, GND, Source::Input);
    c.vsource(vb, GND, Source::Dc(VBIAS));

    // 1. 入力バッファ（Q1 エミッタフォロワ）
    let (r_in, c_in, r_bias) = match variant {
        XoticVariant::AcBooster => (R_ACRC_IN, C_AC_IN, R_ACRC_BIAS),
        XoticVariant::RcBooster => (R_ACRC_IN, C_RC_IN, R_ACRC_BIAS),
        XoticVariant::BbPreamp => (R_BB_IN, C_BB_IN, R_BB_BIAS),
    };
    let n_r_in = c.node("r_in");
    let q1_base = c.node("q1_base");
    let q1_em = c.node("q1_emitter");
    c.resistor(input, GND, R_IN_PD);
    c.resistor(input, n_r_in, r_in);
    c.capacitor(n_r_in, q1_base, c_in);
    c.resistor(q1_base, vb, r_bias);
    c.vcvs(q1_em, GND, q1_base, GND, 1.0);
    c.resistor(q1_em, GND, R_Q1_E);

    // 2. クリッピング段（IC1A）＋ 3. プリ EQ / フィルタ段
    let gain;
    let mut pre_vol = None;
    let eq_in;

    match variant {
        XoticVariant::AcBooster | XoticVariant::RcBooster => {
            let (c_clip, r_clip) = if variant == XoticVariant::AcBooster {
                (C_AC_CLIP, R_AC_CLIP)
            } else {
                (C_RC_CLIP, R_RC_CLIP)
            };
            let n_c6 = c.node("c6");
            let m1 = c.node("ic1a_minus");
            let clip = c.node("ic1a_out");
            let fb_leg = c.node("fb_leg");
            c.capacitor(q1_em, n_c6, c_clip);
            c.resistor(n_c6, m1, r_clip);
            c.vcvs(clip, GND, vb, m1, OPAMP_GAIN);
            c.capacitor(clip, m1, C_ACRC_FB);
            c.port(m1, clip);
            c.resistor(m1, fb_leg, R_ACRC_FB_MIN);
            gain = c.resistor(fb_leg, clip, p.gain);

            if variant == XoticVariant::AcBooster {
                let lp = c.node("lp");
                c.resistor(clip, lp, R_AC_LP);
                c.capacitor(lp, GND, C_AC_LP);
                eq_in = lp;
            } else {
                eq_in = clip;
            }
        }
        XoticVariant::BbPreamp => {
            // 非反転クリッピング段（IC1A）
            let p1 = c.node("ic1a_plus");
            let m1 = c.node("ic1a_minus");
            let clip = c.node("ic1a_out");
            let shunt_leg = c.node("shunt_leg");
            let fb_leg = c.node("fb_leg");
            c.capacitor(q1_em, p1, C_BB_CLIP_IN);
            c.resistor(p1, vb, R_BB_CLIP_BIAS);
            c.vcvs(clip, GND, p1, m1, OPAMP_GAIN);
            c.capacitor(m1, shunt_leg, C_BB_SHUNT);
            c.resistor(shunt_leg, vb, R_BB_SHUNT);
            c.resistor(m1, fb_leg, R_BB_FB_MIN);
            gain = c.resistor(fb_leg, clip, p.gain);
            c.capacitor(clip, m1, C_BB_FB);
            c.port(m1, clip);

            // 固定トーン段（IC1B: TS808 の TONE 約 5% 固定）
            let p2 = c.node("ic1b_plus");
            let m2 = c.node("ic1b_minus");
            let ts_out = c.node("ic1b_out");
            let tw = c.node("ts_wiper");
            let tw_c = c.node("ts_wiper_c");
            c.resistor(clip, p2, R_BB_LP);
            c.capacitor(p2, GND, C_BB_LP);
            c.resistor(p2, vb, R_BB_TS_BIAS);
            c.vcvs(ts_out, GND, p2, m2, OPAMP_GAIN);
            c.resistor(ts_out, m2, R_BB_TS_FB);
            c.resistor(p2, tw, R_BB_TS_LOW);
            c.resistor(tw, m2, R_BB_TS_HIGH);
            c.capacitor(tw, tw_c, C_BB_TS_WIPER);
            c.resistor(tw_c, GND, R_BB_TS_WIPER);

            // プリ EQ 反転増幅段（IC2A: 2 連 VOLUME B）
            let pre_c = c.node("pre_c");
            let pre_r = c.node("pre_r");
            let m3 = c.node("ic2a_minus");
            let out3 = c.node("ic2a_out");
            c.capacitor(ts_out, pre_c, C_BB_PRE_EQ);
            c.resistor(pre_c, pre_r, R_BB_PRE_SER);
            c.resistor(pre_r, m3, R_BB_PRE_PAR);
            pre_vol = Some(c.resistor(pre_r, m3, p.pre_vol));
            c.vcvs(out3, GND, vb, m3, OPAMP_GAIN);
            c.resistor(m3, out3, R_BB_PRE_FB);
            c.capacitor(m3, out3, C_BB_PRE_FB);
            eq_in = out3;
        }
    }

    // 4. バクサンドール 2 バンド EQ（全 3 機種共通）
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

    // 5. VOLUME と出力バッファ（Q2 エミッタフォロワ）
    let (c_vol_in, vol_ref) = match variant {
        XoticVariant::AcBooster | XoticVariant::RcBooster => (C_ACRC_VOL_IN, vb),
        XoticVariant::BbPreamp => (C_BB_VOL_IN, GND),
    };
    let vol_in = c.node("vol_in");
    let vol_w = c.node("vol_wiper");
    let q2_base = c.node("q2_base");
    let q2_em = c.node("q2_emitter");
    let c_out = c.node("c_out");
    let out = c.node("out");

    c.capacitor(eq_out, vol_in, c_vol_in);
    let vol_top = c.resistor(vol_in, vol_w, p.vol_top);
    let vol_bottom = c.resistor(vol_w, vol_ref, p.vol_bottom);
    c.capacitor(vol_w, q2_base, C_Q2_IN);
    c.resistor(q2_base, vb, R_Q2_BIAS);
    c.vcvs(q2_em, GND, q2_base, GND, 1.0);
    c.resistor(q2_em, GND, R_Q2_E);
    c.capacitor(q2_em, c_out, C_OUT);
    c.resistor(c_out, out, R_OUT_SER);
    c.resistor(out, GND, R_OUT_PD);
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
            pre_vol,
        },
    )
}

/// クリップ用ダイオード（正方向 n_pos 本直列・逆方向 n_neg 本直列の逆並列）
struct Diodes {
    n_pos: u8,
    n_neg: u8,
}

impl Devices for Diodes {
    fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]) {
        let nvt_pos = self.n_pos as f64 * DIODE_N * VT;
        let nvt_neg = self.n_neg as f64 * DIODE_N * VT;
        let xp = (v[0] / nvt_pos).clamp(-80.0, 80.0);
        let xn = (-v[0] / nvt_neg).clamp(-80.0, 80.0);
        let (ap, an) = (xp.exp(), xn.exp());
        i[0] = DIODE_IS * (ap - an);
        jac[0] = DIODE_IS * (ap / nvt_pos + an / nvt_neg);
    }

    fn step_limit(&self, _port: usize) -> f64 {
        0.1 * self.n_pos.min(self.n_neg) as f64
    }
}

/// 回路の本体。内部のサンプリング周波数で 1 サンプルずつ進める（SPICE との突き合わせに使う）
pub struct XoticCore {
    variant: XoticVariant,
    dk: Dk<Diodes>,
    pots: Pots,
}

impl XoticCore {
    pub fn new(variant: XoticVariant, knobs: XoticKnobs, fs: f64) -> Self {
        let (circuit, pots) = build_circuit(variant, knobs);
        let (n_pos, n_neg) = variant.diode_series();
        Self {
            variant,
            dk: Dk::new(circuit, Diodes { n_pos, n_neg }, fs),
            pots,
        }
    }

    /// ポットの値を変えて行列を組み直す。ヒープを確保しない
    pub fn set_knobs(&mut self, k: XoticKnobs) {
        let p = pot_values(self.variant, k);
        self.dk.set_resistance(self.pots.gain, p.gain);
        self.dk.set_resistance(self.pots.bass_in, p.bass_in);
        self.dk.set_resistance(self.pots.bass_fb, p.bass_fb);
        self.dk.set_resistance(self.pots.treble_in, p.treble_in);
        self.dk.set_resistance(self.pots.treble_fb, p.treble_fb);
        self.dk.set_resistance(self.pots.vol_top, p.vol_top);
        self.dk.set_resistance(self.pots.vol_bottom, p.vol_bottom);
        if let Some(pre) = self.pots.pre_vol {
            self.dk.set_resistance(pre, p.pre_vol);
        }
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

    /// EQ 段のオペアンプ（IC2B）が 9V 電源で頭打ちになるぶん、出力電圧を抑える。BB Preamp だけに使う。
    /// EQ 段より後ろは VOLUME の分圧だけとみなせるので、出力の側で切っても同じ形になる。
    /// 段の中の帰還やコンデンサへの影響は入らない（差は resources/gear/xotic/model.md）
    pub fn limit_to_supply(&self, y: f64, volume: f64) -> f64 {
        match self.variant {
            XoticVariant::BbPreamp => {
                let max = OPAMP_SWING * volume;
                y.clamp(-max, max)
            }
            XoticVariant::AcBooster | XoticVariant::RcBooster => y,
        }
    }

    /// ニュートン法が収束しなかったサンプル数の累計
    pub fn newton_failures(&self) -> u64 {
        self.dk.newton_failures
    }
}

/// Xotic 3 兄弟の部品（基本レートで入出力する）
pub struct XoticPedal {
    core: XoticCore,
    up: Upsampler<XOTIC_FACTOR>,
    down: Downsampler<XOTIC_FACTOR>,
    hi_in: Vec<f64>,
    hi_out: Vec<f64>,
    target: XoticKnobs,
    current: XoticKnobs,
    pot_coef: f64,
    max_block: usize,
}

impl XoticPedal {
    /// base_rate: 基本サンプリング周波数。max_block: 一度に処理する基本レートのサンプル数の上限
    pub fn new(variant: XoticVariant, base_rate: f64, max_block: usize) -> Self {
        let knobs = variant.default_knobs();
        Self {
            core: XoticCore::new(variant, knobs, base_rate * XOTIC_FACTOR as f64),
            up: Upsampler::new(),
            down: Downsampler::new(),
            hi_in: vec![0.0; max_block * XOTIC_FACTOR],
            hi_out: vec![0.0; max_block * XOTIC_FACTOR],
            target: knobs,
            current: knobs,
            pot_coef: (-(REBUILD_EVERY as f64) / (POT_TAU * base_rate)).exp(),
            max_block,
        }
    }

    pub fn set_knobs(&mut self, knobs: XoticKnobs) {
        self.target = knobs;
    }

    pub fn knobs(&self) -> XoticKnobs {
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
        self.current = XoticKnobs {
            gain: step(self.current.gain, self.target.gain),
            treble: step(self.current.treble, self.target.treble),
            volume: step(self.current.volume, self.target.volume),
            bass: step(self.current.bass, self.target.bass),
        };
        self.core.set_knobs(self.current);
    }

    /// input と output は同じ長さで max_block 以下であること。単位はボルト。ヒープを確保しない
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        assert!(input.len() == output.len() && input.len() <= self.max_block);
        let n = input.len();
        let nh = n * XOTIC_FACTOR;
        self.up.process(input, &mut self.hi_in[..nh]);
        self.core
            .set_eval_budget(EVAL_BUDGET_PER_SAMPLE * nh as u64);
        for start in (0..n).step_by(REBUILD_EVERY) {
            self.track_pots();
            let end = (start + REBUILD_EVERY).min(n);
            for j in start * XOTIC_FACTOR..end * XOTIC_FACTOR {
                let y = self.core.step(self.hi_in[j]);
                self.hi_out[j] = self.core.limit_to_supply(y, self.current.volume);
            }
        }
        self.down.process(&self.hi_out[..nh], &mut output[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bench_variant(name: &str, variant: XoticVariant) {
        let mut pedal = XoticPedal::new(variant, 48000.0, 128);
        pedal.set_knobs(XoticKnobs {
            gain: 1.0,
            treble: 0.5,
            volume: 0.5,
            bass: 0.5,
        });
        pedal.jump_to_target();
        let x: Vec<f64> = (0..48000)
            .map(|t| 0.5 * (2.0 * std::f64::consts::PI * 196.0 * t as f64 / 48000.0).sin())
            .collect();
        let mut y = vec![0.0; 48000];
        let start = std::time::Instant::now();
        let secs = 5;
        for _ in 0..secs {
            for (xi, yi) in x.chunks(128).zip(y.chunks_mut(128)) {
                pedal.process(xi, yi);
            }
        }
        let el = start.elapsed().as_secs_f64();
        eprintln!(
            "{name}: 実時間の {:.1} 倍（未収束 {}）",
            secs as f64 / el,
            pedal.newton_failures()
        );
    }

    /// 実時間の何倍で回るか（`cargo test --release --lib bench_xotic -- --ignored --nocapture`）
    #[test]
    #[ignore]
    fn bench_xotic() {
        bench_variant("AC Booster", XoticVariant::AcBooster);
        bench_variant("RC Booster", XoticVariant::RcBooster);
        bench_variant("BB Preamp", XoticVariant::BbPreamp);
    }

    #[test]
    fn is_silent_and_converges() {
        for variant in [
            XoticVariant::AcBooster,
            XoticVariant::RcBooster,
            XoticVariant::BbPreamp,
        ] {
            let mut pedal = XoticPedal::new(variant, 48000.0, 256);
            let z = vec![0.0; 256];
            let mut o = vec![0.0; 256];
            for _ in 0..50 {
                pedal.process(&z, &mut o);
            }
            assert!(
                o.iter().all(|v| v.abs() < 1e-6),
                "{variant:?}: 無音で直流が出ない"
            );
            // 大きな入力でも解ける
            let x: Vec<f64> = (0..256).map(|t| 2.0 * (t as f64 * 0.05).sin()).collect();
            pedal.set_knobs(XoticKnobs {
                gain: 1.0,
                treble: 1.0,
                volume: 1.0,
                bass: 1.0,
            });
            for _ in 0..200 {
                pedal.process(&x, &mut o);
            }
            assert_eq!(pedal.newton_failures(), 0, "{variant:?}: 未収束がある");
            assert!(o.iter().all(|v| v.is_finite() && v.abs() < 15.0));
        }
    }

    #[test]
    fn default_knobs_have_reasonable_output_level() {
        // 典型的なギターのピッキング出力（0.06 Vrms, 440Hz）で極端な音量差が出ないこと
        let amp = 0.06 * std::f64::consts::SQRT_2;
        let x: Vec<f64> = (0..4800)
            .map(|t| amp * (2.0 * std::f64::consts::PI * 440.0 * t as f64 / 48000.0).sin())
            .collect();
        for variant in [
            XoticVariant::AcBooster,
            XoticVariant::RcBooster,
            XoticVariant::BbPreamp,
        ] {
            let mut pedal = XoticPedal::new(variant, 48000.0, 256);
            let mut y = vec![0.0; 4800];
            for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
                pedal.process(xi, yi);
            }
            let rms = |s: &[f64]| (s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt();
            let ratio_db = 20.0 * (rms(&y[2400..]) / rms(&x[2400..])).log10();
            eprintln!("{variant:?} 既定つまみの音量差: {ratio_db:+.1} dB");
            assert!(
                ratio_db.abs() < 6.0,
                "{variant:?}: 既定つまみの音量が極端 ({ratio_db:+.1} dB)"
            );
        }
    }
}
