//! BOSS DM-2 Analog Delay の回路モデル（`crates/vertfx-dsp/src/circuits/dm2.rs`）。
//!
//! 接続と部品定数は BOSS の純正回路図・Aion FX Amethyst・madbean Aquababy の 3 つで一致したものによる（出典と仮定は resources/gear/dm2/model.md）。
//! 構成:
//!   入力バッファ（Q1）→ プリエンファシス（IC1A）─┬─ 原音 ─────────────────────────────┬─→ ディエンファシス（IC1B）→ 出力
//!                                                └─→ コンプレッサー（NE570）→ 前段フィルタ（Q2） │
//!                                                      ↑   → BBD（MN3005、クロック MN3101）      │
//!                                                      │   → 後段フィルタ（Q3・Q4）              │
//!                                                      │   → エキスパンダー（NE570）─┬─ ECHO ────┘
//!                                                      └────────── INTENSITY ───────┘
//!
//! - 線形のフィルタ部は DK 法（`dk.rs`）で 4 倍オーバーサンプリング（192kHz）で解く。
//! - BBD はクロック周波数 `f_clk = 4096 / (2 * delay_sec)` でサンプル＆ホールドし、段数 4096（内部セル 2048）の遅延線と大入力の飽和を持つ。

use crate::core::oversample::{Downsampler, Upsampler};
use crate::solver::dk::{Circuit, Devices, Dk, GND, Source};

/// オーバーサンプリング倍率（最小遅延 20ms のクロック 102.4kHz を下回らない 192kHz を採る）
pub const DM2_FACTOR: usize = 4;
/// つまみのなめらか化の時定数（秒）
const POT_TAU: f64 = 0.03;
/// つまみを追従させる間隔（基本レートのサンプル数）
const TRACK_EVERY: usize = 32;

/// オペアンプ（uPC4558）の開ループ利得
pub const OPAMP_GAIN: f64 = 1e5;
/// 電源の半分のバイアス電圧
pub const VBIAS: f64 = 4.5;

/// MN3005 の段数と、2 相クロック 1 周期あたりのセル数（N / 2）
pub const BBD_STAGES: usize = 4096;
pub const BBD_CELLS: usize = BBD_STAGES / 2;
/// 実機の仕様上の遅延時間範囲（REPEAT RATE 最大=20ms、最小=300ms）
pub const MIN_DELAY_SEC: f64 = 0.020;
pub const MAX_DELAY_SEC: f64 = 0.300;
/// MN3005 の飽和レベル（V。15V 時 1.0Vrms@THD2.5% を 9V 電源へ換算した目安からの仮定。resources/gear/dm2/model.md）
pub const BBD_VSAT: f64 = 1.5;

/// NE570 の利得が 1 になる電圧（全波整流の平均、V）。データシートの R1 10k・R2 20k・R3 20k・I_B 140µA から
/// `R1 * R2 * I_B / (2 * R3) = 0.7V` になる
const COMP_VREF: f64 = 0.7;
/// 包絡線の下限（V）。これより小さい信号では利得を止める（推測。最大の利得は 0.7 / 0.02 = 31dB）
const COMP_VFLOOR: f64 = 0.02;
/// 整流の時定数（内部の 10k と 0.22µ）
const COMP_TAU: f64 = 10e3 * 0.22e-6;
/// コンプレッサーのオペアンプが振れる幅（V）。9V 電源で出力の中点が約 3V なので、下側はここで止まる
const COMP_SWING: f64 = 3.0;

/// 部品の定数（番号は Aion FX Amethyst の回路図による。値は BOSS の純正回路図と同じ）
pub mod part {
    /// 入力バッファ（Q1）: R1 10k、C2 47n、R2 470k、R3 10k
    pub const R_IN_SER: f64 = 10e3;
    pub const C_IN: f64 = 47e-9;
    pub const R_IN_BIAS: f64 = 470e3;
    pub const R_Q1_E: f64 = 10e3;

    /// プリエンファシス（IC1A）: C3 1µ → R5 47k と（C4 6.8n + R4 10k）の並列、帰還 R6 47k // C5 100p
    pub const C_PRE_CPL: f64 = 1e-6;
    pub const R_PRE_IN: f64 = 47e3;
    pub const R_PRE_HF: f64 = 10e3;
    pub const C_PRE_HF: f64 = 6.8e-9;
    pub const R_PRE_FB: f64 = 47e3;
    pub const C_PRE_FB: f64 = 100e-12;

    /// 前段の 3 次 Sallen-Key（Q2）: 10k × 3、C12 6.8n（接地）・C13 82n（エミッタへ）・C14 330p（接地）
    pub const R_LPF: f64 = 10e3;
    pub const C_AA_1: f64 = 6.8e-9;
    pub const C_AA_FB: f64 = 82e-9;
    pub const C_AA_2: f64 = 330e-12;
    pub const R_E: f64 = 10e3;
    /// BBD への結合: C15 1µ、R14 100k
    pub const C_BBD_IN: f64 = 1e-6;
    pub const R_BBD_BIAS: f64 = 100e3;

    /// BBD の 2 つの出力を CANCEL 10k の中央で足したときの内部抵抗（5k // 5k）
    pub const R_BBD_OUT: f64 = 2.5e3;
    /// 後段の 3 次 Sallen-Key（Q3）: C19 2.2n（接地）・C20 33n（エミッタへ）・C21 1n（接地）
    pub const C_SK3_1: f64 = 2.2e-9;
    pub const C_SK3_FB: f64 = 33e-9;
    pub const C_SK3_2: f64 = 1e-9;
    /// 後段の 2 次 Sallen-Key（Q4）: C22 39n（エミッタへ）・C23 330p（接地）
    pub const C_SK4_FB: f64 = 39e-9;
    pub const C_SK4_2: f64 = 330e-12;
    /// エキスパンダーへの結合: C24 10µ と、NE570 の入力抵抗（20k // 10k）
    pub const C_EXP_IN: f64 = 10e-6;
    pub const R_EXP_IN: f64 = 20e3 * 10e3 / (20e3 + 10e3);
    /// エキスパンダーの後の結合: C27 1µ と、INTENSITY・ECHO のポット（50kB × 2 の並列）
    pub const C_EXP_OUT: f64 = 1e-6;
    pub const POT: f64 = 50e3;

    /// 帰還: INTENSITY のワイパー → C28 0.1µ → R27 22k → NE570 の加算点。原音側の入力は内部の 20k
    pub const C_FB: f64 = 0.1e-6;
    pub const R_FB: f64 = 22e3;
    pub const R_COMP_IN: f64 = 20e3;

    /// ディエンファシスとミックス（IC1B）: 原音 R29 47k・エコー R28 47k、
    /// 帰還 R31 47k // (R30 10k + C31 6.8n) // C30 100p
    pub const R_MIX: f64 = 47e3;
    pub const R_DE_FB: f64 = 47e3;
    pub const R_DE_HF: f64 = 10e3;
    pub const C_DE_HF: f64 = 6.8e-9;
    pub const C_DE_FB: f64 = 100e-12;
    /// 出力: C32 1µ、R32 470、R33 100k
    pub const C_OUT: f64 = 1e-6;
    pub const R_OUT_SER: f64 = 470.0;
    pub const R_OUT_PD: f64 = 100e3;
}

/// エミッタフォロワ 1 段の小信号の値（熱電圧 / エミッタ電流と、電流増幅率 × エミッタの負荷）。
/// 出力抵抗は Sallen-Key の山を大きく下げるので省けない
#[derive(Copy, Clone)]
struct Follower {
    r_out: f64,
    r_in: f64,
}

/// 2SC732TM-GR の電流増幅率（200〜400 のクラス）
const HFE: f64 = 350.0;
const VT: f64 = 0.02585;

/// ベースの直流電圧と、交流でのエミッタの負荷から求める
fn follower(v_base: f64, r_load: f64) -> Follower {
    let i_e = (v_base - 0.6) / part::R_E;
    Follower {
        r_out: VT / i_e,
        r_in: HFE * r_load,
    }
}

/// Q2: ベースは NE570 の出力（約 3.0V）
fn q2() -> Follower {
    follower(3.0, 9.1e3)
}
/// Q3: ベースは MN3005 の出力（約 6.5V）
fn q3() -> Follower {
    follower(6.5, 8.0e3)
}
/// Q4: ベースは Q3 のエミッタ（約 5.9V）。エキスパンダーの入力 6.7k が負荷に入る
fn q4() -> Follower {
    follower(5.9, 4.0e3)
}

/// 回路にエミッタフォロワを足す（ベース → 利得 1 → 出力抵抗 → エミッタ、R_E で接地）
fn add_follower(c: &mut Circuit, base: usize, emitter: usize, inner: usize, q: Follower) {
    c.resistor(base, GND, q.r_in);
    c.vcvs(inner, GND, base, GND, 1.0);
    c.resistor(inner, emitter, q.r_out);
    c.resistor(emitter, GND, part::R_E);
}

/// DM-2 のつまみ（0..1。実機の表記）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Dm2Knobs {
    /// 遅延速度（0 で 300ms / 最も遅い、1 で 20ms / 最も速い）
    pub repeat_rate: f64,
    /// エコー音量（0 で原音のみ、1 で最大）
    pub echo: f64,
    /// 繰り返し（0 で 1 回、上げるほど自己発振に近づく）
    pub intensity: f64,
}

impl Default for Dm2Knobs {
    fn default() -> Self {
        Self {
            repeat_rate: 0.35,
            echo: 0.5,
            intensity: 0.5,
        }
    }
}

/// 線形回路なので非線形素子は持たない
struct NoDevices;

impl Devices for NoDevices {
    fn eval(&self, _v: &[f64], _i: &mut [f64], _jac: &mut [f64]) {}
    fn step_limit(&self, _port: usize) -> f64 {
        1.0
    }
}

/// 入力バッファ（Q1）とプリエンファシス（IC1A、反転）を組む。出力は IC1A の出力（4.5V からの差）
fn build_input_stage() -> Circuit {
    use part::*;
    let mut c = Circuit::new();
    let input = c.node("input");
    let vb = c.node("vbias");
    let c2_in = c.node("c2_in");
    let q1_b = c.node("q1_b");
    let q1_e = c.node("q1_e");
    let pre_in = c.node("pre_in");
    let pre_hf = c.node("pre_hf");
    let u1a_m = c.node("u1a_m");
    let u1a_out = c.node("u1a_out");
    c.vsource(input, GND, Source::Input);
    c.vsource(vb, GND, Source::Dc(VBIAS));
    c.resistor(input, c2_in, R_IN_SER);
    c.capacitor(c2_in, q1_b, C_IN);
    c.resistor(q1_b, vb, R_IN_BIAS);
    c.vcvs(q1_e, GND, q1_b, GND, 1.0);
    c.resistor(q1_e, GND, R_Q1_E);

    c.capacitor(q1_e, pre_in, C_PRE_CPL);
    c.resistor(pre_in, u1a_m, R_PRE_IN);
    c.capacitor(pre_in, pre_hf, C_PRE_HF);
    c.resistor(pre_hf, u1a_m, R_PRE_HF);
    c.resistor(u1a_m, u1a_out, R_PRE_FB);
    c.capacitor(u1a_m, u1a_out, C_PRE_FB);
    c.vcvs(u1a_out, GND, vb, u1a_m, OPAMP_GAIN);
    c.output(u1a_out, vb);
    c
}

/// BBD 前段の 3 次 Sallen-Key（Q2）と、BBD への結合を組む
fn build_pre_filter() -> Circuit {
    use part::*;
    let mut c = Circuit::new();
    let comp = c.node("comp_out");
    let vb = c.node("vbias");
    let a = c.node("aa_1");
    let b = c.node("aa_2");
    let q2_b = c.node("q2_b");
    let q2_e = c.node("q2_e");
    let bbd_in = c.node("bbd_in");

    c.vsource(comp, vb, Source::Input);
    c.vsource(vb, GND, Source::Dc(VBIAS));
    c.resistor(comp, a, R_LPF);
    c.capacitor(a, GND, C_AA_1);
    c.resistor(a, b, R_LPF);
    c.capacitor(b, q2_e, C_AA_FB);
    c.resistor(b, q2_b, R_LPF);
    c.capacitor(q2_b, GND, C_AA_2);
    let q2_i = c.node("q2_i");
    add_follower(&mut c, q2_b, q2_e, q2_i, q2());
    c.capacitor(q2_e, bbd_in, C_BBD_IN);
    c.resistor(bbd_in, vb, R_BBD_BIAS);
    c.output(bbd_in, vb);
    c
}

/// BBD 後段の 3 次（Q3）と 2 次（Q4）の Sallen-Key、エキスパンダーへの結合を組む
fn build_post_filter() -> Circuit {
    use part::*;
    let mut c = Circuit::new();
    let bbd_out = c.node("bbd_out");
    let vb = c.node("vbias");
    let sk3_1 = c.node("sk3_1");
    let sk3_2 = c.node("sk3_2");
    let q3_b = c.node("q3_b");
    let q3_e = c.node("q3_e");
    let sk4 = c.node("sk4");
    let q4_b = c.node("q4_b");
    let q4_e = c.node("q4_e");
    let exp_in = c.node("exp_in");

    c.vsource(bbd_out, vb, Source::Input);
    c.vsource(vb, GND, Source::Dc(VBIAS));

    c.resistor(bbd_out, sk3_1, R_BBD_OUT + R_LPF);
    c.capacitor(sk3_1, GND, C_SK3_1);
    c.resistor(sk3_1, sk3_2, R_LPF);
    c.capacitor(sk3_2, q3_e, C_SK3_FB);
    c.resistor(sk3_2, q3_b, R_LPF);
    c.capacitor(q3_b, GND, C_SK3_2);
    let q3_i = c.node("q3_i");
    add_follower(&mut c, q3_b, q3_e, q3_i, q3());

    c.resistor(q3_e, sk4, R_LPF);
    c.capacitor(sk4, q4_e, C_SK4_FB);
    c.resistor(sk4, q4_b, R_LPF);
    c.capacitor(q4_b, GND, C_SK4_2);
    let q4_i = c.node("q4_i");
    add_follower(&mut c, q4_b, q4_e, q4_i, q4());

    c.capacitor(q4_e, exp_in, C_EXP_IN);
    c.resistor(exp_in, vb, R_EXP_IN);
    c.output(exp_in, vb);
    c
}

/// ミックスとディエンファシス（IC1B、反転）を組む。原音とエコーは同じ 47k で加算点に入るので、
/// 足した電圧を 1 つの入力として与える
fn build_output_stage() -> Circuit {
    use part::*;
    let mut c = Circuit::new();
    let mix = c.node("mix");
    let vb = c.node("vbias");
    let u1b_m = c.node("u1b_m");
    let de_hf = c.node("de_hf");
    let u1b_out = c.node("u1b_out");
    let c32_out = c.node("c32_out");
    let out = c.node("out");
    c.vsource(mix, vb, Source::Input);
    c.vsource(vb, GND, Source::Dc(VBIAS));
    c.resistor(mix, u1b_m, R_MIX);
    c.resistor(u1b_m, u1b_out, R_DE_FB);
    c.resistor(u1b_m, de_hf, R_DE_HF);
    c.capacitor(de_hf, u1b_out, C_DE_HF);
    c.capacitor(u1b_m, u1b_out, C_DE_FB);
    c.vcvs(u1b_out, GND, vb, u1b_m, OPAMP_GAIN);
    c.capacitor(u1b_out, c32_out, C_OUT);
    c.resistor(c32_out, out, R_OUT_SER);
    c.resistor(out, GND, R_OUT_PD);
    c.output(out, GND);
    c
}

/// 結合コンデンサ 1 個ぶんの 1 次ハイパス
#[derive(Default)]
struct Coupling {
    low: f64,
}

impl Coupling {
    #[inline]
    fn step(&mut self, x: f64, alpha: f64) -> f64 {
        self.low += alpha * (x - self.low);
        x - self.low
    }
}

/// BBD（MN3005: 4096 段 / 2048 セル）と 2 相クロック（MN3101）のモデル
struct Bbd {
    buckets: Vec<f64>,
    idx: usize,
    phase: f64,
    held: f64,
    prev_in: f64,
}

impl Bbd {
    fn new() -> Self {
        Self {
            buckets: vec![0.0; BBD_CELLS],
            idx: 0,
            phase: 0.0,
            held: 0.0,
            prev_in: 0.0,
        }
    }

    #[inline]
    fn saturate(v: f64) -> f64 {
        BBD_VSAT * (v / BBD_VSAT).tanh()
    }

    /// 1 内部サンプル（192kHz）進める。clock_hz は MN3101 のクロック周波数、fs は内部サンプリング周波数
    #[inline]
    fn step(&mut self, input: f64, clock_hz: f64, fs: f64) -> f64 {
        let step_phase = clock_hz / fs;
        let prev_phase = self.phase;
        let next_phase = prev_phase + step_phase;
        let out = if next_phase >= 1.0 {
            let alpha = ((1.0 - prev_phase) / step_phase).clamp(0.0, 1.0);
            let sample_at_edge = self.prev_in + alpha * (input - self.prev_in);
            let sat = Self::saturate(sample_at_edge);
            let old_held = self.held;
            let new_held = self.buckets[self.idx];
            self.buckets[self.idx] = sat;
            self.idx = (self.idx + 1) & (BBD_CELLS - 1);
            self.held = new_held;
            self.phase = next_phase - 1.0;
            // サンプル区間の途中でゼロ次ホールド値が切り替わる時間平均を取る
            alpha * old_held + (1.0 - alpha) * new_held
        } else {
            self.phase = next_phase;
            self.held
        };
        self.prev_in = input;
        out
    }
}

/// つまみから遅延時間（秒）とクロック周波数（Hz）を返す
///
/// 実機（BOSS DM-2）は REPEAT RATE を時計回りに回すほど速く（短く）なり、
/// 0 で 300ms（約 6.83kHz）、1 で 20ms（102.4kHz）になる。
pub fn delay_and_clock(repeat_rate: f64) -> (f64, f64) {
    let r = repeat_rate.clamp(0.0, 1.0);
    let delay_sec = MAX_DELAY_SEC - (MAX_DELAY_SEC - MIN_DELAY_SEC) * r;
    let clock_hz = BBD_STAGES as f64 / (2.0 * delay_sec);
    (delay_sec, clock_hz)
}

/// ECHO つまみから、エコーが原音に対して加わる割合を求める（ポットの出力抵抗が R28 47k と直列に入る）
fn echo_gain(k: f64) -> f64 {
    use part::*;
    let a = k.clamp(0.0, 1.0);
    a * R_MIX / (R_MIX + POT * a * (1.0 - a))
}

/// INTENSITY つまみから、帰還の利得（原音の入力 20k に対する比）と、C28 0.1µ を通る経路の抵抗を求める
fn feedback(k: f64) -> (f64, f64) {
    use part::*;
    let a = k.clamp(0.0, 1.0);
    let r = R_FB + POT * a * (1.0 - a);
    (a * R_COMP_IN / r, r)
}

/// DM-2 の回路本体（内部サンプリング周波数 192kHz で 1 サンプルずつ進める）
pub struct Dm2Core {
    fs: f64,
    input_stage: Dk<NoDevices>,
    pre_filter: Dk<NoDevices>,
    post_filter: Dk<NoDevices>,
    output_stage: Dk<NoDevices>,
    bbd: Bbd,
    knobs: Dm2Knobs,
    env_comp: f64,
    env_exp: f64,
    env_alpha: f64,
    exp_coupling: Coupling,
    exp_alpha: f64,
    fb_coupling: Coupling,
    fb_gain: f64,
    fb_alpha: f64,
    echo_gain: f64,
    clock_hz: f64,
    /// 1 サンプル前のエキスパンダーの出力（帰還に使う）
    v_exp: f64,
}

impl Dm2Core {
    pub fn new(knobs: Dm2Knobs, fs: f64) -> Self {
        use part::*;
        let mut core = Self {
            fs,
            input_stage: Dk::new(build_input_stage(), NoDevices, fs),
            pre_filter: Dk::new(build_pre_filter(), NoDevices, fs),
            post_filter: Dk::new(build_post_filter(), NoDevices, fs),
            output_stage: Dk::new(build_output_stage(), NoDevices, fs),
            bbd: Bbd::new(),
            knobs,
            env_comp: 0.0,
            env_exp: 0.0,
            env_alpha: 1.0 - (-1.0 / (COMP_TAU * fs)).exp(),
            exp_coupling: Coupling::default(),
            exp_alpha: 1.0 - (-1.0 / (C_EXP_OUT * POT / 2.0 * fs)).exp(),
            fb_coupling: Coupling::default(),
            fb_gain: 0.0,
            fb_alpha: 0.0,
            echo_gain: 0.0,
            clock_hz: 0.0,
            v_exp: 0.0,
        };
        core.set_knobs(knobs);
        core
    }

    pub fn set_knobs(&mut self, k: Dm2Knobs) {
        self.knobs = k;
        self.clock_hz = delay_and_clock(k.repeat_rate).1;
        self.echo_gain = echo_gain(k.echo);
        let (gain, r) = feedback(k.intensity);
        self.fb_gain = gain;
        self.fb_alpha = 1.0 - (-1.0 / (part::C_FB * r * self.fs)).exp();
    }

    /// 現在のクロック周波数（Hz）
    pub fn clock_hz(&self) -> f64 {
        self.clock_hz
    }

    #[inline]
    fn step_input(&mut self, u: f64) -> f64 {
        self.input_stage.step(u);
        self.input_stage.output(0)
    }

    #[inline]
    fn step_output(&mut self, mix: f64) -> f64 {
        self.output_stage.step(mix);
        self.output_stage.output(0)
    }

    /// BBD とコンパンダを利得 1 の素通しにして、エコーが通る線形のフィルタ部だけを解く。
    /// SPICE の小信号 AC 解析との突き合わせに使う
    pub fn step_linear_filters(&mut self, u: f64) -> f64 {
        let v_pre = self.step_input(u);
        self.pre_filter.step(v_pre);
        let v_bbd = self.pre_filter.output(0);
        self.post_filter.step(v_bbd);
        let v_post = self.post_filter.output(0);
        self.step_output(v_post)
    }

    /// 原音だけの経路を解く。SPICE の小信号 AC 解析との突き合わせに使う
    pub fn step_dry(&mut self, u: f64) -> f64 {
        let v_pre = self.step_input(u);
        self.step_output(v_pre)
    }

    /// 1 サンプル進めて出力電圧（原音＋エコー）を返す。ヒープを確保しない
    pub fn step(&mut self, u: f64) -> f64 {
        let v_pre = self.step_input(u);
        let v_echo = self.step_echo(v_pre);
        self.step_output(v_pre + self.echo_gain * v_echo)
    }

    /// 1 サンプル進め、原音を通さないエコー成分（wet）だけを返す（検証・測定用）
    pub fn step_wet_only(&mut self, u: f64) -> f64 {
        let v_pre = self.step_input(u);
        let v_echo = self.step_echo(v_pre);
        self.step_output(self.echo_gain * v_echo)
    }

    /// IC1A の出力から、エキスパンダーの出力（C27 の後）までを 1 サンプル進める
    #[inline]
    fn step_echo(&mut self, v_pre: f64) -> f64 {
        let v_fb = self.fb_gain * self.fb_coupling.step(self.v_exp, self.fb_alpha);

        // NE570 コンプレッサー（反転）。出力を整流して自分の利得を決める
        let g_comp = COMP_VREF / self.env_comp.max(COMP_VFLOOR);
        let v_comp = (-g_comp * (v_pre + v_fb)).clamp(-COMP_SWING, COMP_SWING);
        self.env_comp += self.env_alpha * (v_comp.abs() - self.env_comp);

        self.pre_filter.step(v_comp);
        let v_in = self.pre_filter.output(0);
        let v_bbd = self.bbd.step(v_in, self.clock_hz, self.fs);
        self.post_filter.step(v_bbd);
        let v_post = self.post_filter.output(0);

        // NE570 エキスパンダー（反転）。入力を整流して利得を決める
        self.env_exp += self.env_alpha * (v_post.abs() - self.env_exp);
        let g_exp = self.env_exp.max(COMP_VFLOOR) / COMP_VREF;
        self.v_exp = self.exp_coupling.step(-g_exp * v_post, self.exp_alpha);
        self.v_exp
    }
}

/// DM-2 の部品（基本レートで入出力する）
pub struct Dm2 {
    core: Dm2Core,
    up: Upsampler<DM2_FACTOR>,
    down: Downsampler<DM2_FACTOR>,
    hi_in: Vec<f64>,
    hi_out: Vec<f64>,
    target: Dm2Knobs,
    current: Dm2Knobs,
    pot_coef: f64,
    max_block: usize,
}

impl Dm2 {
    /// base_rate: 基本サンプリング周波数。max_block: 一度に処理する基本レートのサンプル数の上限
    pub fn new(base_rate: f64, max_block: usize) -> Self {
        let knobs = Dm2Knobs::default();
        Self {
            core: Dm2Core::new(knobs, base_rate * DM2_FACTOR as f64),
            up: Upsampler::new(),
            down: Downsampler::new(),
            hi_in: vec![0.0; max_block * DM2_FACTOR],
            hi_out: vec![0.0; max_block * DM2_FACTOR],
            target: knobs,
            current: knobs,
            pot_coef: (-(TRACK_EVERY as f64) / (POT_TAU * base_rate)).exp(),
            max_block,
        }
    }

    pub fn set_knobs(&mut self, knobs: Dm2Knobs) {
        self.target = knobs;
    }

    pub fn knobs(&self) -> Dm2Knobs {
        self.target
    }

    /// つまみを置いたまま、なめらか化を飛ばして今の値にする（作った直後やテストで使う）
    pub fn jump_to_target(&mut self) {
        self.current = self.target;
        self.core.set_knobs(self.current);
    }

    fn track_pots(&mut self) {
        if self.current == self.target {
            return;
        }
        let c = self.pot_coef;
        let step = |cur: f64, tgt: f64| {
            let v = tgt + (cur - tgt) * c;
            if (v - tgt).abs() < 1e-5 { tgt } else { v }
        };
        self.current = Dm2Knobs {
            repeat_rate: step(self.current.repeat_rate, self.target.repeat_rate),
            echo: step(self.current.echo, self.target.echo),
            intensity: step(self.current.intensity, self.target.intensity),
        };
        self.core.set_knobs(self.current);
    }

    /// input と output は同じ長さで max_block 以下であること。単位はボルト。ヒープを確保しない
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        assert!(input.len() == output.len() && input.len() <= self.max_block);
        let n = input.len();
        let nh = n * DM2_FACTOR;
        self.up.process(input, &mut self.hi_in[..nh]);
        for start in (0..n).step_by(TRACK_EVERY) {
            self.track_pots();
            let end = (start + TRACK_EVERY).min(n);
            for j in start * DM2_FACTOR..end * DM2_FACTOR {
                self.hi_out[j] = self.core.step(self.hi_in[j]);
            }
        }
        self.down.process(&self.hi_out[..nh], &mut output[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実時間の何倍で回るか（`cargo test --release --lib bench_dm2 -- --ignored --nocapture`）
    #[test]
    #[ignore]
    fn bench_dm2() {
        let mut dm2 = Dm2::new(48000.0, 128);
        dm2.set_knobs(Dm2Knobs {
            repeat_rate: 0.35,
            echo: 0.7,
            intensity: 0.6,
        });
        dm2.jump_to_target();
        let x: Vec<f64> = (0..48000)
            .map(|t| 0.3 * (2.0 * std::f64::consts::PI * 196.0 * t as f64 / 48000.0).sin())
            .collect();
        let mut y = vec![0.0; 48000];
        let start = std::time::Instant::now();
        let secs = 5;
        for _ in 0..secs {
            for (xi, yi) in x.chunks(128).zip(y.chunks_mut(128)) {
                dm2.process(xi, yi);
            }
        }
        let el = start.elapsed().as_secs_f64();
        eprintln!("DM-2: 実時間の {:.1} 倍", secs as f64 / el);
    }

    #[test]
    fn delay_follows_clock_and_stages() {
        let (d_max, clk_min) = delay_and_clock(0.0);
        let (d_min, clk_max) = delay_and_clock(1.0);
        assert!((d_max - 0.300).abs() < 1e-12);
        assert!((d_min - 0.020).abs() < 1e-12);
        assert!((d_max - BBD_STAGES as f64 / (2.0 * clk_min)).abs() < 1e-12);
        assert!((d_min - BBD_STAGES as f64 / (2.0 * clk_max)).abs() < 1e-12);
        assert!((clk_min - 6_826.666_666_7).abs() < 1e-4);
        assert!((clk_max - 102_400.0).abs() < 1e-6);
    }

    #[test]
    fn self_oscillation_stays_bounded_by_bbd_saturation() {
        let mut dm2 = Dm2::new(48000.0, 256);
        dm2.set_knobs(Dm2Knobs {
            repeat_rate: 0.8,
            echo: 1.0,
            intensity: 1.0,
        });
        dm2.jump_to_target();
        let mut x = vec![0.0; 256];
        let mut o = vec![0.0; 256];
        x[0] = 0.5;
        let mut peak = 0.0f64;
        for block in 0..500 {
            dm2.process(&x, &mut o);
            if block == 0 {
                x[0] = 0.0;
            }
            for &v in &o {
                assert!(v.is_finite(), "発散した");
                peak = peak.max(v.abs());
            }
        }
        assert!(peak > 0.3 && peak < 4.0, "自己発振の飽和が範囲外: {peak}");
    }
}
