//! Fender Deluxe Reverb（AB763）の Normal チャンネルを、入力ジャックからスピーカーまで回路図どおりに解く。
//!
//! 回路の定数は AB763 の回路図（Rob Robinette の注釈付き版）による。
//! 前段 V1A（12AX7）→ トーンスタック（TREBLE / BASS、MID は 6.8k 固定）→ VOLUME → V1B（12AX7）
//! → ミキシング抵抗 → 位相反転 V6（12AT7 のロングテール）→ 出力管 6V6GT ×2（固定バイアスのプッシュプル）
//! → 出力トランス → スピーカー。スピーカーから位相反転のテイルへ 820Ω/47Ω の負帰還がかかる。
//! 整流管の電源は抵抗とコンデンサ・チョークで置き換え、音量に応じて電圧が下がる（サグ）。
//!
//! 全体を一つの非線形回路として、4 倍オーバーサンプリング（192kHz）で解く。
//! 入力はボルト（ギター・ペダルの出力電圧）、出力はスピーカー端子の電圧である。

use super::dk::{Circuit, Devices, Dk, GND, ResId, Source, VoltageLimiter};
use super::oversample::{Downsampler, Upsampler};
use super::tubes::{TUBE_6V6GT, TUBE_12AT7, TUBE_12AX7};

/// アンプを回すオーバーサンプリング倍率
pub const AMP_FACTOR: usize = 4;
/// ポットの値を追いかけて行列を組み直す間隔（基本レートのサンプル数）
const REBUILD_EVERY: usize = 32;
/// 素子を評価してよい回数（内部サンプルあたりの平均）。ブロックごとに補充する。
/// 通常は 1 サンプル 2〜3 回で収束する。強く歪ませて解けないときも、処理がこれ以上重くならない
const EVAL_BUDGET_PER_SAMPLE: u64 = 6;
/// ポットのなめらか化の時定数（秒）
const POT_TAU: f64 = 0.03;

/// ポートの並び（Devices::eval と合わせる）
mod port {
    pub const V1A_G: usize = 0;
    pub const V1A_P: usize = 1;
    pub const V1B_G: usize = 2;
    pub const V1B_P: usize = 3;
    pub const V6A_G: usize = 4;
    pub const V6A_P: usize = 5;
    pub const V6B_G: usize = 6;
    pub const V6B_P: usize = 7;
    pub const V7_G1: usize = 8;
    pub const V7_P: usize = 9;
    pub const V7_G2: usize = 10;
    pub const V8_G1: usize = 11;
    pub const V8_P: usize = 12;
    pub const V8_G2: usize = 13;
    pub const COUNT: usize = 14;
}

/// オーディオテーパー（A カーブ）の近似。回転角 0..1 → 抵抗の比 0..1
pub fn audio_taper(x: f64) -> f64 {
    (10f64.powf(2.0 * x.clamp(0.0, 1.0)) - 1.0) / 99.0
}

/// ポットの端の抵抗の下限（ワイパーの接触抵抗程度）
const POT_MIN: f64 = 10.0;

struct Tubes;

impl Devices for Tubes {
    fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]) {
        let n = port::COUNT;
        let mut triode = |g: usize, p: usize, t: super::tubes::TriodeOut| {
            i[g] = t.ig;
            i[p] = t.ip;
            jac[g * n + g] = t.dig_dvg;
            jac[p * n + g] = t.dip_dvg;
            jac[p * n + p] = t.dip_dvp;
        };
        use port::*;
        triode(V1A_G, V1A_P, TUBE_12AX7.eval(v[V1A_G], v[V1A_P]));
        triode(V1B_G, V1B_P, TUBE_12AX7.eval(v[V1B_G], v[V1B_P]));
        triode(V6A_G, V6A_P, TUBE_12AT7.eval(v[V6A_G], v[V6A_P]));
        triode(V6B_G, V6B_P, TUBE_12AT7.eval(v[V6B_G], v[V6B_P]));
        for (g1, p, g2) in [(V7_G1, V7_P, V7_G2), (V8_G1, V8_P, V8_G2)] {
            let o = TUBE_6V6GT.eval(v[g1], v[g2], v[p]);
            i[g1] = o.ig1;
            i[p] = o.ip;
            i[g2] = o.ig2;
            jac[g1 * n + g1] = o.dig1_dvg1;
            jac[p * n + g1] = o.dip_dvg1;
            jac[p * n + g2] = o.dip_dvg2;
            jac[p * n + p] = o.dip_dvp;
            jac[g2 * n + g1] = o.dig2_dvg1;
            jac[g2 * n + g2] = o.dig2_dvg2;
        }
    }

    fn step_limit(&self, port: usize) -> f64 {
        use port::*;
        // 1 回の更新で動かしてよい幅。実際の振れ幅（前段のグリッドは数ボルト、位相反転と出力管のグリッドは
        // 百ボルト以上、プレートは数百ボルト）に合わせる
        match port {
            V1A_G | V1B_G => 5.0,
            V6A_G | V6B_G => 20.0,
            V7_G1 | V8_G1 => 50.0,
            _ => 100.0,
        }
    }

    fn voltage_limiter(&self) -> Option<VoltageLimiter> {
        Some(limit_tube_voltage)
    }
}

/// 急峻な領域を一足で飛び越す更新だけを、その領域の反対側の縁に置く。
/// 次の反復ではそこから先へ進める。幅はニュートン反復用で、素子の電流式には入らない。
fn limit_tube_voltage(port: usize, v: f64, trial: f64) -> f64 {
    use port::*;
    let (knee, width) = match port {
        V7_P | V8_P => (TUBE_6V6GT.kvb, TUBE_6V6GT.kvb * 0.5),
        V6A_G | V6B_G => (TUBE_12AT7.grid.v0, 0.3),
        V7_G1 | V8_G1 => (TUBE_6V6GT.grid.v0, 0.3),
        V1A_G | V1B_G => (0.0, 0.3),
        _ => return trial,
    };
    if v < knee && trial > knee + width {
        knee + width
    } else if v > knee && trial < knee - width {
        knee - width
    } else {
        trial
    }
}

/// アンプのつまみ（0..1）
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct DeluxeKnobs {
    pub volume: f64,
    pub treble: f64,
    pub bass: f64,
}

impl Default for DeluxeKnobs {
    fn default() -> Self {
        Self {
            volume: 0.3,
            treble: 0.6,
            bass: 0.4,
        }
    }
}

struct Pots {
    treble_top: ResId,
    treble_bottom: ResId,
    bass: ResId,
    volume_top: ResId,
    volume_bottom: ResId,
}

/// つまみの位置からポットの各区間の抵抗を求める
/// （TREBLE の上・下、BASS、VOLUME の上・下）
fn pot_values(k: DeluxeKnobs) -> [f64; 5] {
    let t = audio_taper(k.treble);
    let v = audio_taper(k.volume);
    [
        (250e3 * (1.0 - t)).max(POT_MIN),
        (250e3 * t).max(POT_MIN),
        (250e3 * audio_taper(k.bass)).max(POT_MIN),
        (1e6 * (1.0 - v)).max(POT_MIN),
        (1e6 * v).max(POT_MIN),
    ]
}

/// 回路の定数。値は AB763 の回路図による（注記のあるものは推定）。
/// ポットは knobs の位置で作る（直流の動作点をこの値で解くので、後から変えると初期状態が食い違う）
fn build_circuit(knobs: DeluxeKnobs) -> (Circuit, Pots) {
    let [tr_top, tr_bottom, bass_r, vol_top, vol_bottom] = pot_values(knobs);
    let mut c = Circuit::new();
    let input = c.node("input");
    let g1 = c.node("v1a_grid");
    let k1 = c.node("v1a_cathode");
    let p1 = c.node("v1a_plate");
    let ts_top = c.node("treble_top");
    let ts_x = c.node("slope");
    let ts_y = c.node("treble_bottom");
    let ts_z = c.node("mid");
    let tw = c.node("treble_wiper");
    let g2 = c.node("v1b_grid");
    let k2 = c.node("v1b_cathode");
    let p2 = c.node("v1b_plate");
    let c2 = c.node("v1b_coupled");
    let mix = c.node("mix");
    let g6a = c.node("v6a_grid");
    let g6b = c.node("v6b_grid");
    let k6 = c.node("pi_cathode");
    let tl = c.node("pi_tail");
    let nfb = c.node("nfb");
    let p6a = c.node("v6a_plate");
    let p6b = c.node("v6b_plate");
    let g7l = c.node("v7_grid_leak");
    let g7 = c.node("v7_grid");
    let g8l = c.node("v8_grid_leak");
    let g8 = c.node("v8_grid");
    let p7 = c.node("v7_plate");
    let p8 = c.node("v8_plate");
    let s7 = c.node("v7_screen");
    let s8 = c.node("v8_screen");
    let raw = c.node("rectifier");
    let b1 = c.node("b+1");
    let choke = c.node("choke");
    let b2 = c.node("b+2");
    let b3 = c.node("b+3");
    let b4 = c.node("b+4");
    let bias = c.node("bias");
    let spk = c.node("speaker");
    let vc = c.node("voice_coil");
    let mot = c.node("motional");

    // 入力: High ジャック。1M で接地し、68k ×2 の並列（34k）でグリッドへ
    c.vsource(input, GND, Source::Input);
    c.resistor(input, GND, 1e6);
    c.resistor(input, g1, 34e3);
    // V1A: 12AX7、プレート 100k、カソード 1.5k と 25µF。グリッド・プレート間の容量（ミラー効果）
    c.port(g1, k1);
    c.port(p1, k1);
    c.capacitor(g1, p1, 2.4e-12);
    c.resistor(k1, GND, 1.5e3);
    c.capacitor(k1, GND, 25e-6);
    c.resistor(p1, b4, 100e3);
    // トーンスタック: TREBLE 250pF、SLOPE 100k、BASS 0.1µF、MID 0.047µF と 6.8k、
    // TREBLE 250k(A)、BASS 250k(A、可変抵抗として)、VOLUME 1M(A)
    c.capacitor(p1, ts_top, 250e-12);
    c.resistor(p1, ts_x, 100e3);
    c.capacitor(ts_x, ts_y, 0.1e-6);
    c.capacitor(ts_x, ts_z, 0.047e-6);
    let treble_top = c.resistor(ts_top, tw, tr_top);
    let treble_bottom = c.resistor(tw, ts_y, tr_bottom);
    let bass = c.resistor(ts_y, ts_z, bass_r);
    c.resistor(ts_z, GND, 6.8e3);
    let volume_top = c.resistor(tw, g2, vol_top);
    let volume_bottom = c.resistor(g2, GND, vol_bottom);
    // V1B: 12AX7、プレート 100k。カソードの 820Ω と 25µF は Vibrato チャンネルの V2B と共用なので、
    // 鳴らしていない V2B のアイドル電流（約 0.8mA、推定）を電流源で足す
    c.port(g2, k2);
    c.port(p2, k2);
    c.capacitor(g2, p2, 2.4e-12);
    c.resistor(k2, GND, 820.0);
    c.capacitor(k2, GND, 25e-6);
    c.isource(GND, k2, Source::Dc(0.8e-3));
    c.resistor(p2, b4, 100e3);
    // ミキシング: 0.047µF → 220k → 合流点。Vibrato 側の 220k は V4B の出力インピーダンス（約 38k、推定）を
    // 介して交流的に接地とみなす
    c.capacitor(p2, c2, 0.047e-6);
    c.resistor(c2, mix, 220e3);
    c.resistor(mix, GND, 220e3 + 38e3);
    // 位相反転: 12AT7 のロングテール。結合 0.001µF、グリッドリーク 1M ×2、カソード 470Ω、テイル 22k、
    // V6B のグリッドは 0.1µF で帰還点へ交流的に接地、プレート 82k / 100k
    c.capacitor(mix, g6a, 0.001e-6);
    c.resistor(g6a, tl, 1e6);
    c.resistor(g6b, tl, 1e6);
    c.capacitor(g6b, nfb, 0.1e-6);
    c.port(g6a, k6);
    c.port(p6a, k6);
    c.port(g6b, k6);
    c.port(p6b, k6);
    c.resistor(k6, tl, 470.0);
    c.resistor(tl, nfb, 22e3);
    c.resistor(p6a, b3, 82e3);
    c.resistor(p6b, b3, 100e3);
    // 負帰還: スピーカー端子 → 820Ω → 帰還点 → 47Ω → 接地
    c.resistor(spk, nfb, 820.0);
    c.resistor(nfb, GND, 47.0);
    // 出力管のグリッド: 結合 0.1µF、グリッドリーク 220k を -35V のバイアスへ、グリッドストッパー 1.5k
    c.vsource(bias, GND, Source::Dc(-35.0));
    for (p, gl, g) in [(p6a, g7l, g7), (p6b, g8l, g8)] {
        c.capacitor(p, gl, 0.1e-6);
        c.resistor(gl, bias, 220e3);
        c.resistor(gl, g, 1.5e3);
    }
    // 6V6GT ×2: カソード接地、スクリーン 470Ω で B+2 へ
    for (g, p, s) in [(g7, p7, s7), (g8, p8, s8)] {
        c.port(g, GND);
        c.port(p, GND);
        c.port(s, GND);
        c.resistor(s, b2, 470.0);
    }
    // 出力トランス: プレート間 6.6k : 8Ω。センタータップは B+1。
    // 一次インダクタンスはプレート間 12H（推定）を、片側の巻線（1/4）に置く
    let half = (6600.0f64 / 8.0).sqrt() / 2.0;
    c.transformer(&[(p7, b1, half), (b1, p8, half), (spk, GND, 1.0)]);
    c.inductor(p7, b1, 12.0 / 4.0);
    // 一次巻線の容量（プレート間 300pF、推定）と、6V6 のプレート・カソード間容量（5.1pF、Koren のライブラリ）。
    // これが無いと、片側の管が切れたときにプレート電圧が 1 サンプルで際限なく跳べてしまう
    c.capacitor(p7, p8, 300e-12);
    c.capacitor(p7, GND, 5.1e-12);
    c.capacitor(p8, GND, 5.1e-12);
    // スピーカー（12 インチ 8Ω、推定の値）: Re 6.5Ω、ボイスコイルのインダクタンス 0.5mH（損失 20Ω を並列）、
    // 共振 90Hz（Qms 4、Qes 0.8）を並列 RLC で表す
    let (re, fs, qms, qes) = (6.5, 90.0, 4.0, 0.8);
    let ces = qes / (2.0 * std::f64::consts::PI * fs * re);
    let les = 1.0 / ((2.0 * std::f64::consts::PI * fs).powi(2) * ces);
    c.resistor(spk, vc, re);
    c.inductor(vc, mot, 0.5e-3);
    c.resistor(vc, mot, 20.0);
    c.resistor(mot, GND, re * qms / qes);
    c.inductor(mot, GND, les);
    c.capacitor(mot, GND, ces);
    // 電源: GZ34 の整流は、無負荷 445V の電源と内部抵抗 300Ω（推定）で置き換える。
    // B+1 に 16µF ×2、チョーク（4H・250Ω、推定）、B+2 16µF、10k、B+3 16µF、10k、B+4 16µF。
    // 模型にしていない回路（リバーブ・トレモロ・Vibrato チャンネル）の負荷は抵抗で置く（推定）
    c.vsource(raw, GND, Source::Dc(445.0));
    c.resistor(raw, b1, 300.0);
    c.capacitor(b1, GND, 32e-6);
    c.inductor(b1, choke, 4.0);
    c.resistor(choke, b2, 250.0);
    c.capacitor(b2, GND, 16e-6);
    c.resistor(b2, GND, 60e3);
    c.resistor(b2, b3, 10e3);
    c.capacitor(b3, GND, 16e-6);
    c.resistor(b3, GND, 200e3);
    c.resistor(b3, b4, 10e3);
    c.capacitor(b4, GND, 16e-6);
    c.resistor(b4, GND, 100e3);

    c.output(spk, GND);
    debug_assert_eq!(c.ports(), port::COUNT);
    (
        c,
        Pots {
            treble_top,
            treble_bottom,
            bass,
            volume_top,
            volume_bottom,
        },
    )
}

pub struct Deluxe {
    dk: Dk<Tubes>,
    pots: Pots,
    up: Upsampler<AMP_FACTOR>,
    down: Downsampler<AMP_FACTOR>,
    hi_in: Vec<f64>,
    hi_out: Vec<f64>,
    target: DeluxeKnobs,
    current: DeluxeKnobs,
    pot_coef: f64,
    max_block: usize,
}

impl Deluxe {
    /// base_rate: 基本サンプリング周波数。max_block: 一度に処理する基本レートのサンプル数の上限
    pub fn new(base_rate: f64, max_block: usize) -> Self {
        let knobs = DeluxeKnobs::default();
        let (circuit, pots) = build_circuit(knobs);
        let dk = Dk::new(circuit, Tubes, base_rate * AMP_FACTOR as f64);
        Self {
            dk,
            pots,
            up: Upsampler::new(),
            down: Downsampler::new(),
            hi_in: vec![0.0; max_block * AMP_FACTOR],
            hi_out: vec![0.0; max_block * AMP_FACTOR],
            target: knobs,
            current: knobs,
            pot_coef: (-(REBUILD_EVERY as f64) / (POT_TAU * base_rate)).exp(),
            max_block,
        }
    }

    pub fn set_knobs(&mut self, knobs: DeluxeKnobs) {
        self.target = knobs;
    }

    pub fn knobs(&self) -> DeluxeKnobs {
        self.target
    }

    /// ニュートン法が収束しなかったサンプル数の累計
    pub fn newton_failures(&self) -> u64 {
        self.dk.newton_failures
    }

    pub fn newton_iters(&self) -> u64 {
        self.dk.newton_iters
    }

    pub fn newton_factors(&self) -> u64 {
        self.dk.newton_factors
    }

    pub fn continuations(&self) -> u64 {
        self.dk.continuations
    }

    fn apply_pots(&mut self) {
        let vals = pot_values(self.current);
        let ids = [
            self.pots.treble_top,
            self.pots.treble_bottom,
            self.pots.bass,
            self.pots.volume_top,
            self.pots.volume_bottom,
        ];
        for (id, v) in ids.into_iter().zip(vals) {
            self.dk.set_resistance(id, v);
        }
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
        self.current = DeluxeKnobs {
            volume: step(self.current.volume, self.target.volume),
            treble: step(self.current.treble, self.target.treble),
            bass: step(self.current.bass, self.target.bass),
        };
        self.apply_pots();
        self.dk.rebuild();
    }

    /// 起動直後の状態を落ち着かせる（直流の動作点から始めるので短くてよい）
    pub fn preroll(&mut self, seconds: f64, base_rate: f64) {
        let silence = vec![0.0; self.max_block];
        let mut sink = vec![0.0; self.max_block];
        let blocks = ((seconds * base_rate) as usize).div_ceil(self.max_block);
        for _ in 0..blocks {
            self.process(&silence, &mut sink);
        }
    }

    /// input と output は同じ長さで max_block 以下であること。単位はボルト。ヒープを確保しない
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        assert!(input.len() == output.len() && input.len() <= self.max_block);
        let n = input.len();
        let nh = n * AMP_FACTOR;
        self.up.process(input, &mut self.hi_in[..nh]);
        // 立て直しは重いので、ブロックあたりの回数を抑えて実時間に収める
        self.dk.set_eval_budget(EVAL_BUDGET_PER_SAMPLE * nh as u64);
        for start in (0..n).step_by(REBUILD_EVERY) {
            self.track_pots();
            let end = (start + REBUILD_EVERY).min(n);
            for j in start * AMP_FACTOR..end * AMP_FACTOR {
                self.dk.step(self.hi_in[j]);
                self.hi_out[j] = self.dk.output(0);
            }
        }
        self.down.process(&self.hi_out[..nh], &mut output[..n]);
    }

    /// 直前のサンプルのポートの電圧（試験・調整用）
    pub fn port_voltage(&self, q: usize) -> f64 {
        self.dk.port_voltage(q)
    }

    pub fn port_current(&self, q: usize) -> f64 {
        self.dk.port_current(q)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dc_operating_point_is_near_schematic() {
        let amp = Deluxe::new(48000.0, 256);
        let v = |q| amp.port_voltage(q);
        let i = |q| amp.port_current(q);
        // 回路図の電圧（±20%）: V1A プレート 180V・カソード 1.3V、V1B プレート 180V、
        // 位相反転のプレート 170V / 180V、出力管のプレート 415V（グリッド -35V）
        let checks = [
            ("V1A Vpk", v(port::V1A_P), 180.0 - 1.3),
            ("V1A Vgk", v(port::V1A_G), -1.3),
            ("V1B Vpk", v(port::V1B_P), 180.0 - 1.3),
            ("V6A Vpk", v(port::V6A_P), 170.0 - 77.0),
            ("V6B Vpk", v(port::V6B_P), 180.0 - 77.0),
            ("V7 Vp", v(port::V7_P), 415.0),
            ("V7 Vg1", v(port::V7_G1), -35.0),
            ("V8 Vp", v(port::V8_P), 415.0),
        ];
        for (name, got, want) in checks {
            eprintln!("{name}: {got:.2} (回路図 {want})");
        }
        for (name, got, want) in checks {
            assert!(
                (got - want).abs() <= 0.25 * want.abs(),
                "{name}: {got} vs {want}"
            );
        }
        let ip7 = i(port::V7_P);
        eprintln!("6V6 アイドル電流 {:.1}mA", ip7 * 1e3);
        assert!(ip7 > 15e-3 && ip7 < 50e-3, "{ip7}");
    }
}
