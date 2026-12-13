//! BOSS DM-2 Analog Delay の回路モデル（`crates/vertfx-dsp/src/circuits/dm2.rs`）。
//!
//! BOSS DM-2 Service Notes（ET5214-510）と Aion FX Amethyst（DM-2 復刻）の部品定数による（出典と仮定は resources/gear/dm2/model.md）。
//! 構成:
//!   入力バッファ（Q1）─┬─ 原音（Dry）─────────────────────────────────────────┬─→ 出力（Dry + ECHO·Wet）
//!                      └─ 帰還加算 ─→ 前段フィルタ（IC1A・Q2）→ コンプレッサー（NE570）
//!                                      → BBD（MN3005: 4096段、クロック MN3101）→ 後段フィルタ（Q3・Q4・IC1B）
//!                                      → エキスパンダー（NE570）─┬─ 帰還（INTENSITY）
//!                                                                  └─ ECHO ─┘
//!
//! - 線形のフィルタ部（入力バッファ・前段 LPF・後段 Sallen-Key 再構成 LPF）は DK 法（`dk.rs`）で 4 倍オーバーサンプリング（192kHz）で解く。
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

/// NE570 コンパンダの基準電圧と包絡線時定数（R_rect=10k, C_rect=220n → 2.2ms）
const COMP_VREF: f64 = 0.4;
const COMP_VFLOOR: f64 = 0.04;
const COMP_TAU: f64 = 0.0022;

/// 帰還の最大倍率（50kB の INTENSITY が中央付近〜最大で自己発振へ入る実機の挙動に合わせる）
const MAX_FEEDBACK_GAIN: f64 = 1.45;

/// 部品の定数（BOSS DM-2 Service Notes / Aion FX Amethyst BOM）
pub mod part {
    /// 入力バッファ（Q1）: R1 10k、C2 47n、R2 470k、R3 10k
    pub const R_IN_SER: f64 = 10e3;
    pub const C_IN: f64 = 47e-9;
    pub const R_IN_BIAS: f64 = 470e3;
    pub const R_Q1_E: f64 = 10e3;

    /// 前段（IC1A + Q2）: C3 1µ、R4 47k、R5 47k、C4 6.8n（498Hz 1次 LPF）、
    /// R10 10k、C12 6.8n、R11 10k、C14 330p、R12 10k、C13 82n、R14 100k
    pub const C_WET_IN: f64 = 1e-6;
    pub const R_U1A_IN: f64 = 47e3;
    pub const R_U1A_FB: f64 = 47e3;
    pub const C_U1A_LP: f64 = 6.8e-9;
    pub const R_AA1: f64 = 10e3;
    pub const C_AA1: f64 = 6.8e-9;
    pub const R_AA2: f64 = 10e3;
    pub const C_AA2: f64 = 330e-12;
    pub const R_Q2_E: f64 = 10e3;
    pub const C_BBD_IN: f64 = 82e-9;
    pub const R_BBD_BIAS: f64 = 100e3;

    /// 後段の再構成フィルタ（Q3, Q4 Sallen-Key）: 10k × 2、33n + 2.2n / 39n + 1n
    pub const R_SK3_A: f64 = 10e3;
    pub const R_SK3_B: f64 = 10e3;
    pub const C_SK3_FB: f64 = 33e-9;
    pub const C_SK3_GND: f64 = 2.2e-9;
    pub const R_Q3_E: f64 = 10e3;

    pub const R_SK4_A: f64 = 10e3;
    pub const R_SK4_B: f64 = 10e3;
    pub const C_SK4_FB: f64 = 39e-9;
    pub const C_SK4_GND: f64 = 1e-9;
    pub const R_Q4_E: f64 = 10e3;

    /// 後段バッファ・出力段（IC1B）: C27 1µ、R26 100k、R30 47k、R31 47k、C30 100p、C32 1µ、R32 470、R33 100k
    pub const C_POST_CPL: f64 = 1e-6;
    pub const R_POST_BIAS: f64 = 100e3;
    pub const R_U1B_IN: f64 = 47e3;
    pub const R_U1B_FB: f64 = 47e3;
    pub const C_U1B_COMP: f64 = 100e-12;
    pub const C_OUT: f64 = 1e-6;
    pub const R_OUT_SER: f64 = 470.0;
    pub const R_OUT_PD: f64 = 100e3;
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
            intensity: 0.35,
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

/// 入力バッファ（Q1）を組む。出力は Q1 エミッタの電圧（直流 4.5V が乗る）
fn build_input_buffer() -> Circuit {
    use part::*;
    let mut c = Circuit::new();
    let input = c.node("input");
    let vb = c.node("vbias");
    let c2_in = c.node("c2_in");
    let q1_b = c.node("q1_b");
    let q1_e = c.node("q1_e");
    c.vsource(input, GND, Source::Input);
    c.vsource(vb, GND, Source::Dc(VBIAS));
    c.resistor(input, c2_in, R_IN_SER);
    c.capacitor(c2_in, q1_b, C_IN);
    c.resistor(q1_b, vb, R_IN_BIAS);
    c.vcvs(q1_e, GND, q1_b, GND, 1.0);
    c.resistor(q1_e, GND, R_Q1_E);
    c.output(q1_e, vb);
    c
}

/// BBD 前段のフィルタ（C3 → IC1A 反転 1 次 LPF → Q2 2 次受動 LPF バッファ → C13）を組む
fn build_pre_filter() -> Circuit {
    use part::*;
    let mut c = Circuit::new();
    let wet_in = c.node("wet_in");
    let vb = c.node("vbias");
    let c3_out = c.node("c3_out");
    let u1a_m = c.node("u1a_m");
    let u1a_out = c.node("u1a_out");
    let aa1 = c.node("aa1");
    let q2_b = c.node("q2_b");
    let q2_e = c.node("q2_e");
    let bbd_in = c.node("bbd_in");

    c.vsource(wet_in, vb, Source::Input);
    c.vsource(vb, GND, Source::Dc(VBIAS));
    c.capacitor(wet_in, c3_out, C_WET_IN);
    c.resistor(c3_out, u1a_m, R_U1A_IN);
    c.resistor(u1a_m, u1a_out, R_U1A_FB);
    c.capacitor(u1a_m, u1a_out, C_U1A_LP);
    c.vcvs(u1a_out, GND, vb, u1a_m, OPAMP_GAIN);

    c.resistor(u1a_out, aa1, R_AA1);
    c.capacitor(aa1, GND, C_AA1);
    c.resistor(aa1, q2_b, R_AA2);
    c.capacitor(q2_b, GND, C_AA2);
    c.vcvs(q2_e, GND, q2_b, GND, 1.0);
    c.resistor(q2_e, GND, R_Q2_E);
    c.capacitor(q2_e, bbd_in, C_BBD_IN);
    c.resistor(bbd_in, vb, R_BBD_BIAS);
    c.output(bbd_in, vb);
    c
}

/// BBD 後段の再構成フィルタ（Q3, Q4 Sallen-Key → C27 → IC1B → 出力）を組む
fn build_post_filter() -> Circuit {
    use part::*;
    let mut c = Circuit::new();
    let bbd_out = c.node("bbd_out");
    let vb = c.node("vbias");
    let sk3_x = c.node("sk3_x");
    let q3_b = c.node("q3_b");
    let q3_e = c.node("q3_e");
    let sk4_x = c.node("sk4_x");
    let q4_b = c.node("q4_b");
    let q4_e = c.node("q4_e");
    let c27_out = c.node("c27_out");
    let u1b_m = c.node("u1b_m");
    let u1b_out = c.node("u1b_out");
    let c32_out = c.node("c32_out");
    let out = c.node("out");

    c.vsource(bbd_out, vb, Source::Input);
    c.vsource(vb, GND, Source::Dc(VBIAS));

    // Q3 Sallen-Key (10k, 10k, 33n, 2n2)
    c.resistor(bbd_out, sk3_x, R_SK3_A);
    c.capacitor(q3_e, sk3_x, C_SK3_FB);
    c.resistor(sk3_x, q3_b, R_SK3_B);
    c.capacitor(q3_b, GND, C_SK3_GND);
    c.vcvs(q3_e, GND, q3_b, GND, 1.0);
    c.resistor(q3_e, GND, R_Q3_E);

    // Q4 Sallen-Key (10k, 10k, 39n, 1n)
    c.resistor(q3_e, sk4_x, R_SK4_A);
    c.capacitor(q4_e, sk4_x, C_SK4_FB);
    c.resistor(sk4_x, q4_b, R_SK4_B);
    c.capacitor(q4_b, GND, C_SK4_GND);
    c.vcvs(q4_e, GND, q4_b, GND, 1.0);
    c.resistor(q4_e, GND, R_Q4_E);

    // C27 → IC1B 反転バッファ → C32 → R32 → R33
    c.capacitor(q4_e, c27_out, C_POST_CPL);
    c.resistor(c27_out, vb, R_POST_BIAS);
    c.resistor(c27_out, u1b_m, R_U1B_IN);
    c.resistor(u1b_m, u1b_out, R_U1B_FB);
    c.capacitor(u1b_m, u1b_out, C_U1B_COMP);
    c.vcvs(u1b_out, GND, vb, u1b_m, OPAMP_GAIN);

    c.capacitor(u1b_out, c32_out, C_OUT);
    c.resistor(c32_out, out, R_OUT_SER);
    c.resistor(out, GND, R_OUT_PD);
    c.output(out, GND);
    c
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

/// DM-2 の回路本体（内部サンプリング周波数 192kHz で 1 サンプルずつ進める）
pub struct Dm2Core {
    fs: f64,
    input_buf: Dk<NoDevices>,
    pre_filter: Dk<NoDevices>,
    post_filter: Dk<NoDevices>,
    bbd: Bbd,
    knobs: Dm2Knobs,
    env_comp: f64,
    env_exp: f64,
    env_alpha: f64,
    fb_sample: f64,
}

impl Dm2Core {
    pub fn new(knobs: Dm2Knobs, fs: f64) -> Self {
        Self {
            fs,
            input_buf: Dk::new(build_input_buffer(), NoDevices, fs),
            pre_filter: Dk::new(build_pre_filter(), NoDevices, fs),
            post_filter: Dk::new(build_post_filter(), NoDevices, fs),
            bbd: Bbd::new(),
            knobs,
            env_comp: COMP_VFLOOR,
            env_exp: (COMP_VREF * COMP_VFLOOR).sqrt(),
            env_alpha: 1.0 - (-1.0 / (COMP_TAU * fs)).exp(),
            fb_sample: 0.0,
        }
    }

    pub fn set_knobs(&mut self, k: Dm2Knobs) {
        self.knobs = k;
    }

    /// 現在のクロック周波数（Hz）
    pub fn clock_hz(&self) -> f64 {
        delay_and_clock(self.knobs.repeat_rate).1
    }

    /// BBD とコンパンダを通さず、線形のフィルタ部（入力バッファ → 前段 LPF → 後段 LPF）だけを解く。
    /// SPICE の小信号 AC 解析との突き合わせに使う
    pub fn step_linear_filters(&mut self, u: f64) -> f64 {
        self.input_buf.step(u);
        let v_dry = self.input_buf.output(0);
        self.pre_filter.step(v_dry);
        let v_pre = self.pre_filter.output(0);
        self.post_filter.step(v_pre);
        self.post_filter.output(0)
    }

    /// 1 サンプル進めて出力電圧（原音＋エコー）を返す。ヒープを確保しない
    pub fn step(&mut self, u: f64) -> f64 {
        self.input_buf.step(u);
        let v_dry = self.input_buf.output(0);
        let (v_dry_unused, v_wet) = self.step_wet_and_dry(v_dry);
        let _ = v_dry_unused;
        let echo_gain = self.knobs.echo.clamp(0.0, 1.0);
        v_dry + echo_gain * v_wet
    }

    /// 1 サンプル進め、原音を通さないエコー成分（wet）だけを返す（検証・測定用）
    pub fn step_wet_only(&mut self, u: f64) -> f64 {
        self.input_buf.step(u);
        let v_dry = self.input_buf.output(0);
        let (_, v_wet) = self.step_wet_and_dry(v_dry);
        self.knobs.echo.clamp(0.0, 1.0) * v_wet
    }

    #[inline]
    fn step_wet_and_dry(&mut self, v_dry: f64) -> (f64, f64) {
        let fb_gain = MAX_FEEDBACK_GAIN * self.knobs.intensity.clamp(0.0, 1.0);
        let wet_in = v_dry + fb_gain * self.fb_sample;
        self.pre_filter.step(wet_in);
        let v_pre = self.pre_filter.output(0);

        // NE570 コンプレッサー（2:1 圧縮）
        self.env_comp += self.env_alpha * (v_pre.abs() - self.env_comp);
        let g_comp = (COMP_VREF / self.env_comp.max(COMP_VFLOOR)).sqrt();
        let v_comp = v_pre * g_comp;

        // MN3005 BBD + MN3101 クロック
        let (_, clock_hz) = delay_and_clock(self.knobs.repeat_rate);
        let v_bbd = self.bbd.step(v_comp, clock_hz, self.fs);

        // 後段の再構成 LPF（Q3, Q4, IC1B）
        self.post_filter.step(v_bbd);
        let v_post = self.post_filter.output(0);

        // NE570 エキスパンダー（1:2 伸長。COMP_VFLOOR 以下でも g_comp * g_exp == 1 になるよう揃える）
        self.env_exp += self.env_alpha * (v_post.abs() - self.env_exp);
        let exp_floor = (COMP_VREF * COMP_VFLOOR).sqrt();
        let g_exp = self.env_exp.max(exp_floor) / COMP_VREF;
        let v_wet = v_post * g_exp;

        self.fb_sample = v_wet;
        (v_dry, v_wet)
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
