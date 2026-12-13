//! Electro-Harmonix Big Muff π を、回路図の部品定数から DK 法（`dk.rs`）で解く。
//!
//! 土台は ElectroSmash が解析した V3（1976〜77 年、赤と黒の筐体）である（出典と近似は resources/gear/bigmuff/model.md）。
//! 入力段（Q4）→ SUSTAIN → クリッピング段 2 つ（Q3・Q2。帰還に逆並列ダイオード）→ 受動トーン回路
//! → 出力段（Q1）→ VOLUME を、一つの非線形回路として 2 倍オーバーサンプリング（96kHz）で解く。
//! 入力と出力の単位はボルト（ギターの出力電圧）である。
//!
//! 抵抗とコンデンサはすべて交換できる（`BigMuffMods`）。抵抗は `set_resistance`、コンデンサは
//! `set_capacitance` で値を替えて行列を組み直すので、音を止めずにヒープも確保せずに替えられる。
//! 年代違い（V3 76#3・V1 Triangle・'73 Ram's Head・Green Russian）の定数も同じ表に持つ（`VARIANTS`）。

use std::ops::{Index, IndexMut};

use crate::core::oversample::{Downsampler, Upsampler};
use crate::solver::dk::{CapId, Circuit, Devices, Dk, GND, ResId, Source, VoltageLimiter};

/// オーバーサンプリング倍率
pub const BIGMUFF_FACTOR: usize = 2;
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
/// 熱電圧（27℃。ngspice の既定の温度に合わせる）
const VT: f64 = 0.025852;
/// 3 つのポット（SUSTAIN・TONE・VOLUME）は 100k の B カーブ（直線）
pub const POT: f64 = 100e3;
/// 出力の負荷（アンプの入力インピーダンス相当）
pub const R_LOAD: f64 = 1e6;

/// 半導体の定数。トランジスタは 2N5088、ダイオードは 1N914（どちらも LTspice の標準ライブラリの値）
pub mod semi {
    pub const BJT_IS: f64 = 5.911e-15;
    pub const BJT_BR: f64 = 1.271;
    pub const BJT_VAF: f64 = 62.37;
    /// 電流増幅率（hFE）の既定値。2N5088 の SPICE モデル（BF=1122 にベースの漏れ電流 ISE・NE が加わる）を
    /// 動作点の電流（0.2〜0.7mA）で見たときの実効値に合わせる（resources/gear/bigmuff/model.md）
    pub const BJT_BF: f64 = 500.0;
    pub const DIODE_IS: f64 = 2.52e-9;
    pub const DIODE_N: f64 = 1.752;
}

/// 部品の種類
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 抵抗（オーム）
    R,
    /// コンデンサ（ファラド）
    C,
}

macro_rules! parts {
    ($($name:ident: $kind:ident = [$v3:expr, $v3b:expr, $v1:expr, $rh:expr, $gr:expr];)*) => {
        /// 交換できる部品。番号は ElectroSmash と Big Muff Page の回路図の部品番号に合わせる
        /// （Q1〜Q4・D1〜D4 は出力側から数える EHX の基板の表記）
        #[derive(Copy, Clone, Debug, PartialEq, Eq)]
        pub enum Part { $($name),* }

        /// 部品の数
        pub const PART_COUNT: usize = [$(Part::$name),*].len();
        /// 部品の並び（`PartValues` の添字の順）
        pub const PARTS: [Part; PART_COUNT] = [$(Part::$name),*];

        impl Part {
            /// 部品番号（例: "R2"）
            pub const fn name(self) -> &'static str {
                match self { $(Part::$name => stringify!($name)),* }
            }
            pub const fn kind(self) -> Kind {
                match self { $(Part::$name => Kind::$kind),* }
            }
        }

        /// V3（ElectroSmash の部品表。製品の既定値）
        pub const V3: PartValues = PartValues([$($v3),*]);
        /// V3「76#3」（Big Muff Page。V3 で最も多い回路。コレクタ抵抗が 15k、C1 が 10µF）
        pub const V3_76_3: PartValues = PartValues([$($v3b),*]);
        /// V1 Triangle「67#1」（Big Muff Page。V1 で最も多い回路）
        pub const V1_TRIANGLE: PartValues = PartValues([$($v1),*]);
        /// V2 Ram's Head「Violet 1st Version 1973 #4」（Big Muff Page）
        pub const RAMS_HEAD_73: PartValues = PartValues([$($rh),*]);
        /// V7C Green Russian「Bubble Font」（Big Muff Page）
        pub const GREEN_RUSSIAN: PartValues = PartValues([$($gr),*]);
    };
}

// 値の並び: [V3, V3 76#3, V1 Triangle, '73 Ram's Head, Green Russian]（出典は resources/gear/bigmuff/model.md）
parts! {
    // 入力段（Q4）
    R2: R = [39e3, 39e3, 33e3, 33e3, 39e3];
    C1: C = [1e-6, 10e-6, 0.1e-6, 0.1e-6, 0.1e-6];
    R14: R = [47e3, 47e3, 100e3, 100e3, 100e3];
    R9: R = [470e3, 470e3, 470e3, 470e3, 470e3];
    C10: C = [470e-12, 470e-12, 500e-12, 470e-12, 470e-12];
    R13: R = [10e3, 15e3, 10e3, 12e3, 12e3];
    R22: R = [100.0, 100.0, 100.0, 100.0, 390.0];
    C4: C = [1e-6, 1e-6, 0.1e-6, 0.1e-6, 0.1e-6];
    R23: R = [1e3, 1e3, 820.0, 560.0, 1e3];
    // 1 段目のクリッピング段（Q3・D3/D4）
    C5: C = [100e-9, 100e-9, 100e-9, 100e-9, 100e-9];
    R19: R = [10e3, 10e3, 8.2e3, 8.2e3, 10e3];
    R20: R = [100e3, 100e3, 100e3, 100e3, 100e3];
    R17: R = [470e3, 470e3, 470e3, 470e3, 470e3];
    C12: C = [470e-12, 470e-12, 500e-12, 470e-12, 470e-12];
    C6: C = [1e-6, 1e-6, 0.1e-6, 0.1e-6, 47e-9];
    R18: R = [10e3, 15e3, 10e3, 12e3, 12e3];
    R21: R = [150.0, 150.0, 100.0, 100.0, 390.0];
    // 2 段目のクリッピング段（Q2・D1/D2）
    C13: C = [100e-9, 100e-9, 100e-9, 100e-9, 100e-9];
    R12: R = [10e3, 10e3, 8.2e3, 8.2e3, 10e3];
    R16: R = [100e3, 100e3, 100e3, 100e3, 100e3];
    R15: R = [470e3, 470e3, 470e3, 470e3, 470e3];
    C11: C = [470e-12, 470e-12, 500e-12, 470e-12, 470e-12];
    C7: C = [1e-6, 1e-6, 0.1e-6, 0.1e-6, 47e-9];
    R11: R = [10e3, 15e3, 15e3, 12e3, 12e3];
    R10: R = [150.0, 150.0, 100.0, 100.0, 390.0];
    // トーン回路
    R8: R = [39e3, 39e3, 33e3, 33e3, 20e3];
    C8: C = [10e-9, 10e-9, 10e-9, 10e-9, 10e-9];
    R5: R = [22e3, 22e3, 33e3, 33e3, 22e3];
    C9: C = [4e-9, 4e-9, 4e-9, 4e-9, 3.9e-9];
    // 出力段（Q1）
    C3: C = [100e-9, 100e-9, 100e-9, 100e-9, 100e-9];
    R7: R = [430e3, 430e3, 390e3, 470e3, 470e3];
    R3: R = [100e3, 100e3, 100e3, 100e3, 100e3];
    R6: R = [15e3, 15e3, 12e3, 12e3, 10e3];
    R4: R = [3.3e3, 3.3e3, 2.7e3, 2.7e3, 2.7e3];
    C2: C = [100e-9, 100e-9, 100e-9, 100e-9, 100e-9];
}

/// 年代違いの定数の組（名前と値）
pub const VARIANTS: [(&str, PartValues); 5] = [
    ("V3（ElectroSmash）", V3),
    ("V3 76#3", V3_76_3),
    ("V1 Triangle", V1_TRIANGLE),
    ("'73 Ram's Head", RAMS_HEAD_73),
    ("Green Russian", GREEN_RUSSIAN),
];

/// 部品ごとの値（SI 単位。抵抗はオーム、コンデンサはファラド）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PartValues(pub [f64; PART_COUNT]);

impl Index<Part> for PartValues {
    type Output = f64;
    fn index(&self, p: Part) -> &f64 {
        &self.0[p as usize]
    }
}

impl IndexMut<Part> for PartValues {
    fn index_mut(&mut self, p: Part) -> &mut f64 {
        &mut self.0[p as usize]
    }
}

/// 交換した部品と半導体の定数
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct BigMuffMods {
    pub parts: PartValues,
    /// クリップ用ダイオード（D1〜D4 の 4 本とも）の飽和電流と放出係数
    pub diode_is: f64,
    pub diode_n: f64,
    /// トランジスタ（Q1〜Q4 の 4 本とも）の電流増幅率
    pub hfe: f64,
}

impl Default for BigMuffMods {
    fn default() -> Self {
        Self {
            parts: V3,
            diode_is: semi::DIODE_IS,
            diode_n: semi::DIODE_N,
            hfe: semi::BJT_BF,
        }
    }
}

/// Big Muff のつまみ（0..1）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct BigMuffKnobs {
    pub volume: f64,
    pub tone: f64,
    pub sustain: f64,
}

impl Default for BigMuffKnobs {
    fn default() -> Self {
        Self {
            volume: 0.5,
            tone: 0.5,
            sustain: 0.5,
        }
    }
}

/// ポットを分けた抵抗の値（オーム）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PotValues {
    /// SUSTAIN の上側（入力段の C4 側の端からワイパーまで）と下側（ワイパーから R23 側の端まで）
    pub sus_top: f64,
    pub sus_bottom: f64,
    /// TONE の高域側（C9・R5 の端からワイパーまで）と低域側（ワイパーから R8・C8 の端まで）
    pub tone_hp: f64,
    pub tone_lp: f64,
    /// VOLUME の上側と下側
    pub vol_top: f64,
    pub vol_bottom: f64,
}

/// つまみからポットの抵抗を求める。SPICE との突き合わせでも同じ値を使う
pub fn pot_values(k: BigMuffKnobs) -> PotValues {
    let s = k.sustain.clamp(0.0, 1.0);
    let t = k.tone.clamp(0.0, 1.0);
    let v = k.volume.clamp(0.0, 1.0);
    PotValues {
        // SUSTAIN を 1 にするとワイパーが入力段側の端（信号が最も大きい）
        sus_top: (POT * (1.0 - s)).max(POT_MIN),
        sus_bottom: (POT * s).max(POT_MIN),
        // TONE を 0 にするとワイパーが低域側（R8・C8 のローパス）、1 で高域側（C9・R5 のハイパス）
        tone_hp: (POT * (1.0 - t)).max(POT_MIN),
        tone_lp: (POT * t).max(POT_MIN),
        vol_top: (POT * (1.0 - v)).max(POT_MIN),
        vol_bottom: (POT * v).max(POT_MIN),
    }
}

/// 回路の中の部品の番号（値を替えるときに使う）
#[derive(Copy, Clone, Debug)]
enum Handle {
    R(ResId),
    C(CapId),
}

struct Ids {
    sus_top: ResId,
    sus_bottom: ResId,
    tone_hp: ResId,
    tone_lp: ResId,
    vol_top: ResId,
    vol_bottom: ResId,
    parts: [Handle; PART_COUNT],
}

/// ポート番号（Devices::eval と合わせる）。BJT は (B, E) と (B, C) の 2 ポートにして、
/// 各ポートが一つの PN 接合になるようにする
mod port {
    pub const Q4_BE: usize = 0;
    pub const Q4_BC: usize = 1;
    pub const Q3_BE: usize = 2;
    pub const Q3_BC: usize = 3;
    pub const Q2_BE: usize = 4;
    pub const Q2_BC: usize = 5;
    pub const Q1_BE: usize = 6;
    pub const Q1_BC: usize = 7;
    /// 逆並列のダイオードの組（D3/D4 と D1/D2）
    pub const D34: usize = 8;
    pub const D12: usize = 9;
    pub const COUNT: usize = 10;
}

/// 回路を組む。トランジスタ 4 本とダイオードの組 2 つを非線形のポートにする
fn build_circuit(knobs: BigMuffKnobs, mods: &BigMuffMods) -> (Circuit, Ids) {
    use Part::*;
    let p = pot_values(knobs);
    let v = &mods.parts;
    let mut c = Circuit::new();
    let mut handles = [None; PART_COUNT];
    let mut r = |c: &mut Circuit, part: Part, a, b| {
        debug_assert_eq!(part.kind(), Kind::R);
        handles[part as usize] = Some(Handle::R(c.resistor(a, b, v[part])));
    };
    let input = c.node("input");
    let vcc = c.node("vcc");
    c.vsource(input, GND, Source::Input);
    c.vsource(vcc, GND, Source::Dc(VCC));

    // 入力段（Q4）: R2 → C1 → ベース。帰還は R9 と C10、バイアスは R14
    let n_r2 = c.node("r2_c1");
    let b4 = c.node("q4_b");
    let c4 = c.node("q4_c");
    let e4 = c.node("q4_e");
    r(&mut c, R2, input, n_r2);
    let h_c1 = c.capacitor(n_r2, b4, v[C1]);
    r(&mut c, R14, b4, GND);
    r(&mut c, R9, b4, c4);
    let h_c10 = c.capacitor(b4, c4, v[C10]);
    r(&mut c, R13, c4, vcc);
    r(&mut c, R22, e4, GND);
    c.port(b4, e4);
    c.port(b4, c4);

    // SUSTAIN: C4 → ポット → R23 → 接地。ワイパーから C5 → R19 でクリッピング段へ
    let sus_top_n = c.node("sustain_top");
    let sus_w = c.node("sustain_wiper");
    let sus_bot_n = c.node("sustain_bottom");
    let h_c4 = c.capacitor(c4, sus_top_n, v[C4]);
    let sus_top = c.resistor(sus_top_n, sus_w, p.sus_top);
    let sus_bottom = c.resistor(sus_w, sus_bot_n, p.sus_bottom);
    r(&mut c, R23, sus_bot_n, GND);

    // 1 段目のクリッピング段（Q3）: 帰還は R17・C12 と、C6 → 逆並列ダイオード D3/D4
    let n_c5 = c.node("c5_r19");
    let b3 = c.node("q3_b");
    let c3 = c.node("q3_c");
    let e3 = c.node("q3_e");
    let d34 = c.node("c6_d34");
    let h_c5 = c.capacitor(sus_w, n_c5, v[C5]);
    r(&mut c, R19, n_c5, b3);
    r(&mut c, R20, b3, GND);
    r(&mut c, R17, b3, c3);
    let h_c12 = c.capacitor(b3, c3, v[C12]);
    let h_c6 = c.capacitor(b3, d34, v[C6]);
    r(&mut c, R18, c3, vcc);
    r(&mut c, R21, e3, GND);
    c.port(b3, e3);
    c.port(b3, c3);

    // 2 段目のクリッピング段（Q2）: 帰還は R15・C11 と、C7 → 逆並列ダイオード D1/D2
    let n_c13 = c.node("c13_r12");
    let b2 = c.node("q2_b");
    let c2 = c.node("q2_c");
    let e2 = c.node("q2_e");
    let d12 = c.node("c7_d12");
    let h_c13 = c.capacitor(c3, n_c13, v[C13]);
    r(&mut c, R12, n_c13, b2);
    r(&mut c, R16, b2, GND);
    r(&mut c, R15, b2, c2);
    let h_c11 = c.capacitor(b2, c2, v[C11]);
    let h_c7 = c.capacitor(b2, d12, v[C7]);
    r(&mut c, R11, c2, vcc);
    r(&mut c, R10, e2, GND);
    c.port(b2, e2);
    c.port(b2, c2);

    // トーン回路: R8 → C8 のローパスと、C9 → R5 のハイパスを TONE で混ぜる
    let lp = c.node("tone_lp");
    let hp = c.node("tone_hp");
    let tone_w = c.node("tone_wiper");
    r(&mut c, R8, c2, lp);
    let h_c8 = c.capacitor(lp, GND, v[C8]);
    let h_c9 = c.capacitor(c2, hp, v[C9]);
    r(&mut c, R5, hp, GND);
    let tone_hp = c.resistor(hp, tone_w, p.tone_hp);
    let tone_lp = c.resistor(tone_w, lp, p.tone_lp);

    // 出力段（Q1）: C3 → ベース（R7・R3 の分圧でバイアス）。帰還の無いエミッタ接地
    let b1 = c.node("q1_b");
    let c1 = c.node("q1_c");
    let e1 = c.node("q1_e");
    let h_c3 = c.capacitor(tone_w, b1, v[C3]);
    r(&mut c, R7, b1, vcc);
    r(&mut c, R3, b1, GND);
    r(&mut c, R6, c1, vcc);
    r(&mut c, R4, e1, GND);
    c.port(b1, e1);
    c.port(b1, c1);

    // ダイオードの組（ポート 8・9）。ngspice が各ダイオードに並列に入れる GMIN（2 本で 2 GMIN）は
    // 線形の抵抗として置く（直流では C6・C7 が開放になり、この節点が浮くため）
    c.port(d34, c3);
    c.port(d12, c2);
    c.resistor(d34, c3, 0.5 / GMIN);
    c.resistor(d12, c2, 0.5 / GMIN);

    // VOLUME と負荷
    let vol_top_n = c.node("volume_top");
    let out = c.node("out");
    let h_c2 = c.capacitor(c1, vol_top_n, v[C2]);
    let vol_top = c.resistor(vol_top_n, out, p.vol_top);
    let vol_bottom = c.resistor(out, GND, p.vol_bottom);
    c.resistor(out, GND, R_LOAD);
    c.output(out, GND);

    for (part, h) in [
        (C1, h_c1),
        (C10, h_c10),
        (C4, h_c4),
        (C5, h_c5),
        (C12, h_c12),
        (C6, h_c6),
        (C13, h_c13),
        (C11, h_c11),
        (C7, h_c7),
        (C8, h_c8),
        (C9, h_c9),
        (C3, h_c3),
        (C2, h_c2),
    ] {
        debug_assert_eq!(part.kind(), Kind::C);
        handles[part as usize] = Some(Handle::C(h));
    }
    let parts = handles.map(|h| h.expect("すべての部品を回路に置く"));
    debug_assert_eq!(c.ports(), port::COUNT);
    (
        c,
        Ids {
            sus_top,
            sus_bottom,
            tone_hp,
            tone_lp,
            vol_top,
            vol_bottom,
            parts,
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

/// ngspice が接合ごとに並列に入れる微小なコンダクタンス
const GMIN: f64 = 1e-12;

/// Gummel-Poon の簡略形（ISE・IKF・容量なし。ngspice の BJT と同じ式）の NPN の電流とヤコビアン。
/// ポート p0 = (B, E)、p1 = (B, C)
#[inline]
#[allow(clippy::too_many_arguments)]
fn eval_bjt(vbe: f64, vbc: f64, bf: f64, p0: usize, p1: usize, i: &mut [f64], jac: &mut [f64]) {
    use semi::*;
    let n = port::COUNT;
    let (ef, def) = exp_smooth(vbe / VT);
    let (er, der) = exp_smooth(vbc / VT);
    let i_f = BJT_IS * (ef - 1.0);
    let i_r = BJT_IS * (er - 1.0);
    let gf = BJT_IS * def / VT;
    let gr = BJT_IS * der / VT;
    // Early 効果: 輸送電流 = (If − Ir)(1 − Vbc/VAF)（ngspice の qb = 1 / (1 − Vbc/VAF)）
    let q_raw = 1.0 - vbc / BJT_VAF;
    let (q, dq) = if q_raw > 0.1 {
        (q_raw, -1.0 / BJT_VAF)
    } else {
        (0.1, 0.0)
    };
    let it = (i_f - i_r) * q;
    let d_it_dbe = gf * q;
    let d_it_dbc = -gr * q + (i_f - i_r) * dq;
    // (B, E) を流れるのはエミッタ電流、(B, C) を流れるのはコレクタ電流の逆向き
    i[p0] = it + i_f / bf + GMIN * vbe;
    i[p1] = -it + i_r / BJT_BR + GMIN * vbc;
    jac[p0 * n + p0] = d_it_dbe + gf / bf + GMIN;
    jac[p0 * n + p1] = d_it_dbc;
    jac[p1 * n + p0] = -d_it_dbe;
    jac[p1 * n + p1] = -d_it_dbc + gr / BJT_BR + GMIN;
}

/// SPICE の pnjlim による PN 接合電圧の試行値の制限
#[inline]
fn pnjlim(v_old: f64, v_new: f64, vt: f64, vcrit: f64) -> f64 {
    if v_new > vcrit && (v_new - v_old) > 2.0 * vt {
        let floor = vcrit - 2.0 * vt;
        if v_old >= floor {
            v_old + vt * (1.0 + (v_new - v_old) / vt).ln()
        } else {
            floor
        }
    } else {
        v_new
    }
}

/// ポートごとの試行電圧の制限。ダイオードの組は両向きに導通するので、向きをそろえて制限する。
/// 交換したダイオード・トランジスタの定数ではなく既定の定数で求めた Vcrit を使う（収束を助けるだけで、解は変わらない）
fn limit_voltage(port: usize, v: f64, trial: f64) -> f64 {
    use port::*;
    // Vt ln(Vt / (√2 Is))
    const BJT_VCRIT: f64 = 0.7436;
    const D_NVT: f64 = semi::DIODE_N * VT;
    // n Vt ln(n Vt / (√2 Is))
    const D_VCRIT: f64 = 0.7409;
    match port {
        D34 | D12 => {
            if trial >= 0.0 {
                pnjlim(v.max(0.0), trial, D_NVT, D_VCRIT)
            } else {
                -pnjlim((-v).max(0.0), -trial, D_NVT, D_VCRIT)
            }
        }
        _ => pnjlim(v, trial, VT, BJT_VCRIT),
    }
}

/// 非線形の素子（トランジスタ 4 本とダイオードの組 2 つ）。交換できる定数を持つ
struct BigMuffDevices {
    hfe: f64,
    diode_is: f64,
    diode_nvt: f64,
}

impl BigMuffDevices {
    fn new(m: &BigMuffMods) -> Self {
        Self {
            hfe: m.hfe,
            diode_is: m.diode_is,
            diode_nvt: m.diode_n * VT,
        }
    }
}

impl Devices for BigMuffDevices {
    fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]) {
        use port::*;
        let bf = self.hfe;
        eval_bjt(v[Q4_BE], v[Q4_BC], bf, Q4_BE, Q4_BC, i, jac);
        eval_bjt(v[Q3_BE], v[Q3_BC], bf, Q3_BE, Q3_BC, i, jac);
        eval_bjt(v[Q2_BE], v[Q2_BC], bf, Q2_BE, Q2_BC, i, jac);
        eval_bjt(v[Q1_BE], v[Q1_BC], bf, Q1_BE, Q1_BC, i, jac);
        // 逆並列のダイオード: Is (e^{v/nVt} − e^{−v/nVt})（GMIN は回路の抵抗として置いてある）
        let nvt = self.diode_nvt;
        for d in [D34, D12] {
            let (a, da) = exp_smooth(v[d] / nvt);
            let (b, db) = exp_smooth(-v[d] / nvt);
            i[d] = self.diode_is * (a - b);
            jac[d * COUNT + d] = self.diode_is * (da + db) / nvt;
        }
    }

    fn step_limit(&self, port: usize) -> f64 {
        use port::*;
        match port {
            D34 | D12 => 0.1,
            _ => 0.05,
        }
    }

    fn voltage_limiter(&self) -> Option<VoltageLimiter> {
        Some(limit_voltage)
    }
}

/// 回路の本体。内部のサンプリング周波数で 1 サンプルずつ進める（SPICE との突き合わせに使う）
pub struct BigMuffCore {
    dk: Dk<BigMuffDevices>,
    ids: Ids,
    mods: BigMuffMods,
}

impl BigMuffCore {
    pub fn new(knobs: BigMuffKnobs, mods: BigMuffMods, fs: f64) -> Self {
        let (circuit, ids) = build_circuit(knobs, &mods);
        Self {
            dk: Dk::new(circuit, BigMuffDevices::new(&mods), fs),
            ids,
            mods,
        }
    }

    /// ポットの値を変えて行列を組み直す。ヒープを確保しない
    pub fn set_knobs(&mut self, k: BigMuffKnobs) {
        self.put_knobs(k);
        self.dk.rebuild();
    }

    fn put_knobs(&mut self, k: BigMuffKnobs) {
        let p = pot_values(k);
        let ids = &self.ids;
        self.dk.set_resistance(ids.sus_top, p.sus_top);
        self.dk.set_resistance(ids.sus_bottom, p.sus_bottom);
        self.dk.set_resistance(ids.tone_hp, p.tone_hp);
        self.dk.set_resistance(ids.tone_lp, p.tone_lp);
        self.dk.set_resistance(ids.vol_top, p.vol_top);
        self.dk.set_resistance(ids.vol_bottom, p.vol_bottom);
    }

    /// 部品を交換する（変わった部品だけ値を替え、行列を組み直す）。ヒープを確保しない
    pub fn set_mods(&mut self, m: BigMuffMods) {
        if m == self.mods {
            return;
        }
        for (k, &part) in PARTS.iter().enumerate() {
            let (old, new) = (self.mods.parts[part], m.parts[part]);
            if old == new {
                continue;
            }
            match self.ids.parts[k] {
                Handle::R(id) => self.dk.set_resistance(id, new),
                Handle::C(id) => self.dk.set_capacitance(id, new),
            }
        }
        self.dk.devices = BigMuffDevices::new(&m);
        self.mods = m;
        self.dk.rebuild();
    }

    pub fn set_eval_budget(&mut self, n: u64) {
        self.dk.set_eval_budget(n);
    }

    /// ニュートン法の打ち切りの幅を変える（小信号の突き合わせ用。`Dk::set_newton_tol`）
    pub fn set_newton_tol(&mut self, volts: f64) {
        self.dk.set_newton_tol(volts);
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

/// Big Muff の部品（基本レートで入出力する）
pub struct BigMuff {
    core: BigMuffCore,
    up: Upsampler<BIGMUFF_FACTOR>,
    down: Downsampler<BIGMUFF_FACTOR>,
    hi_in: Vec<f64>,
    hi_out: Vec<f64>,
    target: BigMuffKnobs,
    current: BigMuffKnobs,
    mods: BigMuffMods,
    pot_coef: f64,
    max_block: usize,
}

impl BigMuff {
    /// base_rate: 基本サンプリング周波数。max_block: 一度に処理する基本レートのサンプル数の上限
    pub fn new(base_rate: f64, max_block: usize) -> Self {
        let knobs = BigMuffKnobs::default();
        let mods = BigMuffMods::default();
        Self {
            core: BigMuffCore::new(knobs, mods, base_rate * BIGMUFF_FACTOR as f64),
            up: Upsampler::new(),
            down: Downsampler::new(),
            hi_in: vec![0.0; max_block * BIGMUFF_FACTOR],
            hi_out: vec![0.0; max_block * BIGMUFF_FACTOR],
            target: knobs,
            current: knobs,
            mods,
            pot_coef: (-(REBUILD_EVERY as f64) / (POT_TAU * base_rate)).exp(),
            max_block,
        }
    }

    pub fn set_knobs(&mut self, knobs: BigMuffKnobs) {
        self.target = knobs;
    }

    pub fn knobs(&self) -> BigMuffKnobs {
        self.target
    }

    /// 部品の交換。次の process の頭で反映する（なめらか化はしない）
    pub fn set_mods(&mut self, mods: BigMuffMods) {
        self.mods = mods;
    }

    pub fn mods(&self) -> BigMuffMods {
        self.mods
    }

    /// ニュートン法が収束しなかったサンプル数の累計
    pub fn newton_failures(&self) -> u64 {
        self.core.newton_failures()
    }

    /// つまみと部品を置いたまま、なめらか化を飛ばして今の値にする（作った直後に使う）
    pub fn jump_to_target(&mut self) {
        self.current = self.target;
        self.core.put_knobs(self.current);
        self.core.set_mods(self.mods);
        self.core.dk.rebuild();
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
        self.current = BigMuffKnobs {
            volume: step(self.current.volume, self.target.volume),
            tone: step(self.current.tone, self.target.tone),
            sustain: step(self.current.sustain, self.target.sustain),
        };
        self.core.set_knobs(self.current);
    }

    /// input と output は同じ長さで max_block 以下であること。単位はボルト。ヒープを確保しない
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        assert!(input.len() == output.len() && input.len() <= self.max_block);
        let n = input.len();
        let nh = n * BIGMUFF_FACTOR;
        self.up.process(input, &mut self.hi_in[..nh]);
        self.core
            .set_eval_budget(EVAL_BUDGET_PER_SAMPLE * nh as u64);
        self.core.set_mods(self.mods);
        for start in (0..n).step_by(REBUILD_EVERY) {
            self.track_pots();
            let end = (start + REBUILD_EVERY).min(n);
            for j in start * BIGMUFF_FACTOR..end * BIGMUFF_FACTOR {
                self.hi_out[j] = self.core.step(self.hi_in[j]);
            }
        }
        self.down.process(&self.hi_out[..nh], &mut output[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(amp: f64, f: f64, n: usize) -> Vec<f64> {
        (0..n)
            .map(|t| amp * (2.0 * std::f64::consts::PI * f * t as f64 / 48000.0).sin())
            .collect()
    }

    /// 実時間の何倍で回るか（`cargo test --release -p vertfx-dsp --lib bench_bigmuff -- --ignored --nocapture`）
    #[test]
    #[ignore]
    fn bench_bigmuff() {
        let mut bm = BigMuff::new(48000.0, 128);
        bm.set_knobs(BigMuffKnobs {
            volume: 0.5,
            tone: 0.5,
            sustain: 1.0,
        });
        bm.jump_to_target();
        let x = sine(0.2, 196.0, 48000);
        let mut y = vec![0.0; 48000];
        let start = std::time::Instant::now();
        let secs = 5;
        for _ in 0..secs {
            for (xi, yi) in x.chunks(128).zip(y.chunks_mut(128)) {
                bm.process(xi, yi);
            }
        }
        let el = start.elapsed().as_secs_f64();
        eprintln!(
            "Big Muff: 実時間の {:.1} 倍（未収束 {}）",
            secs as f64 / el,
            bm.newton_failures()
        );
    }

    #[test]
    fn is_silent_and_converges() {
        let mut bm = BigMuff::new(48000.0, 256);
        let z = vec![0.0; 256];
        let mut o = vec![0.0; 256];
        for _ in 0..50 {
            bm.process(&z, &mut o);
        }
        assert!(o.iter().all(|v| v.abs() < 1e-6), "無音で直流が出ない");
        // 大きな入力でも解ける
        let x = sine(2.0, 110.0, 256);
        bm.set_knobs(BigMuffKnobs {
            volume: 1.0,
            tone: 1.0,
            sustain: 1.0,
        });
        for _ in 0..200 {
            bm.process(&x, &mut o);
        }
        assert_eq!(bm.newton_failures(), 0);
        assert!(o.iter().all(|v| v.is_finite() && v.abs() < 10.0));
    }

    /// 年代違いの定数に替えても、演奏中に解ける（コンデンサも替わる）
    #[test]
    fn variants_swap_while_playing() {
        let mut bm = BigMuff::new(48000.0, 128);
        bm.set_knobs(BigMuffKnobs {
            volume: 0.7,
            tone: 0.5,
            sustain: 0.8,
        });
        bm.jump_to_target();
        let x = sine(0.3, 196.0, 128);
        let mut o = vec![0.0; 128];
        for (_, parts) in VARIANTS.iter().chain(VARIANTS.iter().rev()) {
            bm.set_mods(BigMuffMods {
                parts: *parts,
                ..BigMuffMods::default()
            });
            for _ in 0..40 {
                bm.process(&x, &mut o);
            }
            assert!(o.iter().all(|v| v.is_finite() && v.abs() < 10.0));
        }
        assert_eq!(bm.newton_failures(), 0);
    }

    /// 年代違いの表は、部品の数と種類（抵抗・コンデンサ）の桁がそろっている
    #[test]
    fn variant_values_have_sane_ranges() {
        for (name, v) in VARIANTS {
            for p in PARTS {
                let x = v[p];
                let ok = match p.kind() {
                    Kind::R => (10.0..=1e7).contains(&x),
                    Kind::C => (1e-12..=1e-4).contains(&x),
                };
                assert!(ok, "{name} {} = {x}", p.name());
            }
        }
    }
}
