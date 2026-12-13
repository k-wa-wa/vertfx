//! 固定のエフェクトチェーン:
//! 入力レベル → [BD-2 | バイパス]（クロスフェード）→ アンプ（OFF・NAM・回路モデルを選ぶ。切替をクロスフェード）
//! → キャビ（簡易 EQ か IR。ON/OFF・種類の切替をクロスフェード）→ マスター → リミッター
//! 入出力はデジタル値（フルスケール ±1.0）。BD-2 とアンプの中はボルトで扱う。

use std::sync::Arc;

use vertfx_dsp::circuits::bd2::Bd2;
use vertfx_dsp::circuits::deluxe::{Deluxe, DeluxeKnobs};
use vertfx_dsp::core::BASE_RATE;
use vertfx_dsp::core::convolver::{Convolver, Ir};
use vertfx_dsp::core::faust::cab::Cab;
use vertfx_dsp::nam::NamModel;

use super::params::{AmpKnob, PARAMS, SharedParams, Target};

/// デジタルのフルスケール 1.0 を何ボルトのギター信号とみなすか（入力レベル 0dB のとき）
pub const VOLTS_PER_FS: f64 = 1.0;
/// BD-2 の出力電圧をデジタルに戻すときの換算（このボルトがフルスケール 1.0）
pub const OUT_VOLTS_PER_FS: f64 = 1.0;
/// アンプのスピーカー端子の電圧をデジタルに戻すときの換算（このボルトがフルスケール 1.0）。
/// クリーンで 30V 前後、フルアップで 50〜75V のピークになる
pub const AMP_VOLTS_PER_FS: f64 = 100.0;
/// 起動時にアンプの電源・結合コンデンサを落ち着かせる時間
const AMP_PREROLL_SEC: f64 = 0.3;
/// バイパス・キャビ切替のクロスフェード時間
const XFADE_SEC: f64 = 0.01;
/// リミッターのしきい値（-1 dBFS）
const LIMIT: f64 = 0.891;
const LIMIT_RELEASE_SEC: f64 = 0.15;

fn db_to_lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// ブロックごとの計測値
#[derive(Copy, Clone, Debug, Default)]
pub struct BlockMeters {
    pub in_peak: f32,
    pub out_peak: f32,
    /// リミッターの最小ゲイン（1.0 = 効いていない）
    pub limiter_gain: f32,
    /// アンプの回路の解が収束しなかった回数（起動からの累計）
    pub amp_failures: u64,
}

/// アンプの段で選べるもの
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum AmpSel {
    Off,
    Nam(usize),
    Deluxe,
}

pub struct Chain {
    bd2: Bd2,
    amp: Box<Deluxe>,
    amp_knobs: DeluxeKnobs,
    nams: Vec<NamModel>,
    /// 今のアンプと、クロスフェードで消していく前のアンプ
    amp_cur: AmpSel,
    amp_prev: AmpSel,
    /// 0 → 1 で amp_prev から amp_cur へ移る
    amp_fade: f64,
    nam_in_gain: f64,
    nam_out_gain: f64,
    nam_x: Vec<f32>,
    nam_y: Vec<f32>,
    amp_prev_out: Vec<f64>,
    cab: Box<Cab>,
    /// IR の畳み込み（IR が 1 つも無ければ None）
    conv: Option<Convolver>,
    max_block: usize,
    dry: Vec<f64>,
    wet: Vec<f64>,
    mixed: Vec<f64>,
    amped: Vec<f64>,
    cabbed: Vec<f64>,
    convolved: Vec<f64>,
    applied: Vec<f64>,
    in_gain: f64,
    bypass_target: f64,
    cab_target: f64,
    master_target: f64,
    bypass_mix: f64,
    cab_mix: f64,
    /// 簡易 EQ（0）と IR（1）の混ぜ具合と、その目標
    ir_target: f64,
    ir_mix: f64,
    master: f64,
    ramp_step: f64,
    master_coef: f64,
    env: f64,
    release: f64,
}

impl Chain {
    /// irs が空なら、キャビは簡易 EQ だけになる。nams は読み込んだ NAM（複製して使う）
    pub fn new(max_block: usize, irs: &[Arc<Ir>], nams: &[NamModel]) -> Self {
        let mut cab = Box::new(Cab::new());
        cab.init(BASE_RATE as i32);
        let fs = BASE_RATE as f64;
        let mut chain = Self {
            bd2: Bd2::new(max_block),
            amp: Box::new(Deluxe::new(fs, max_block)),
            amp_knobs: DeluxeKnobs::default(),
            nams: nams.to_vec(),
            amp_cur: AmpSel::Off,
            amp_prev: AmpSel::Off,
            amp_fade: 1.0,
            nam_in_gain: 1.0,
            nam_out_gain: 1.0,
            nam_x: vec![0.0; max_block],
            nam_y: vec![0.0; max_block],
            amp_prev_out: vec![0.0; max_block],
            cab,
            conv: if irs.is_empty() {
                None
            } else {
                Some(Convolver::new(irs.to_vec()).expect("IR があるので作れる"))
            },
            max_block,
            dry: vec![0.0; max_block],
            wet: vec![0.0; max_block],
            mixed: vec![0.0; max_block],
            amped: vec![0.0; max_block],
            cabbed: vec![0.0; max_block],
            convolved: vec![0.0; max_block],
            applied: vec![f64::NAN; PARAMS.len()],
            in_gain: 1.0,
            bypass_target: 0.0,
            cab_target: 1.0,
            master_target: 0.5,
            bypass_mix: 0.0,
            cab_mix: 1.0,
            ir_target: 0.0,
            ir_mix: 0.0,
            master: 0.5,
            ramp_step: 1.0 / (XFADE_SEC * fs),
            master_coef: (-1.0 / (0.02 * fs)).exp(),
            env: 0.0,
            release: (-1.0 / (LIMIT_RELEASE_SEC * fs)).exp(),
        };
        // 既定値を反映し、切替系は初めから目標値にしておく
        chain.apply_params(&SharedParams::new());
        chain.bypass_mix = chain.bypass_target;
        chain.amp_fade = 1.0;
        // つまみの値で動作点を落ち着かせてから使う
        chain.amp.preroll(AMP_PREROLL_SEC, fs);
        chain.cab_mix = chain.cab_target;
        chain.ir_mix = chain.ir_target;
        chain.master = chain.master_target;
        chain
    }

    pub fn max_block(&self) -> usize {
        self.max_block
    }

    /// 変わったパラメータだけ DSP に反映する。ヒープを確保しない
    pub fn apply_params(&mut self, params: &SharedParams) {
        for (i, spec) in PARAMS.iter().enumerate() {
            let v = params.get(i);
            if self.applied[i] == v {
                continue;
            }
            self.applied[i] = v;
            match spec.target {
                Target::Bd2(p) => self.bd2.set(p, v * spec.to_dsp),
                Target::InputDb => self.in_gain = db_to_lin(v),
                Target::Bypass => self.bypass_target = v,
                Target::AmpType => self.set_amp_type(v),
                Target::NamInputDb => self.nam_in_gain = db_to_lin(v),
                Target::NamOutputDb => self.nam_out_gain = db_to_lin(v),
                Target::Amp(k) => {
                    match k {
                        AmpKnob::Volume => self.amp_knobs.volume = v,
                        AmpKnob::Treble => self.amp_knobs.treble = v,
                        AmpKnob::Bass => self.amp_knobs.bass = v,
                    }
                    self.amp.set_knobs(self.amp_knobs);
                }
                Target::Cab => self.cab_target = v,
                Target::CabType => self.set_cab_type(v),
                Target::MasterDb => self.master_target = db_to_lin(v),
            }
        }
    }

    /// 0 は OFF、1..=N は NAM の番号 + 1、N + 1（以上）は回路モデル
    fn set_amp_type(&mut self, v: f64) {
        let t = v.round().max(0.0) as usize;
        let n = self.nams.len();
        let sel = match t {
            0 => AmpSel::Off,
            t if t <= n => AmpSel::Nam(t - 1),
            _ => AmpSel::Deluxe,
        };
        if sel == self.amp_cur {
            return;
        }
        // 切り替えの途中でまた切り替えたときは、途中の音を捨てて今の音から移る
        self.amp_prev = self.amp_cur;
        self.amp_cur = sel;
        self.amp_fade = 0.0;
        // NAM は落ち着いた状態から始める（前に使ったときの履歴を残さない）
        if let AmpSel::Nam(i) = sel {
            self.nams[i].reset();
        }
    }

    /// ボルトの入力 x を、選んだアンプで処理してデジタルの値（フルスケール 1.0）を y に書く
    fn run_amp(&mut self, sel: AmpSel, n: usize, which: AmpBuf) {
        let x = &self.mixed[..n];
        let y = match which {
            AmpBuf::Cur => &mut self.amped[..n],
            AmpBuf::Prev => &mut self.amp_prev_out[..n],
        };
        match sel {
            AmpSel::Off => y.copy_from_slice(x),
            AmpSel::Nam(i) => {
                let m = &mut self.nams[i];
                let g = self.nam_in_gain / m.volts_per_fs();
                for (a, b) in self.nam_x[..n].iter_mut().zip(x) {
                    *a = (b * g) as f32;
                }
                m.process(&self.nam_x[..n], &mut self.nam_y[..n]);
                let g = self.nam_out_gain * m.loudness_gain();
                for (a, b) in y.iter_mut().zip(&self.nam_y[..n]) {
                    *a = *b as f64 * g;
                }
            }
            AmpSel::Deluxe => {
                self.amp.process(x, y);
                for a in y.iter_mut() {
                    *a /= AMP_VOLTS_PER_FS;
                }
            }
        }
    }

    /// 0 は簡易 EQ、1 以降は IR の番号 + 1。IR が無い・範囲外のときは簡易 EQ / 最後の IR になる
    fn set_cab_type(&mut self, v: f64) {
        let t = v.round().max(0.0) as usize;
        match &mut self.conv {
            Some(conv) if t >= 1 => {
                conv.select(t - 1);
                self.ir_target = 1.0;
            }
            _ => self.ir_target = 0.0,
        }
    }

    /// input と output は同じ長さで max_block 以下であること。ヒープを確保しない
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) -> BlockMeters {
        assert!(input.len() == output.len() && input.len() <= self.max_block);
        let n = input.len();
        let mut meters = BlockMeters {
            limiter_gain: 1.0,
            ..Default::default()
        };

        for (d, x) in self.dry[..n].iter_mut().zip(input) {
            *d = *x as f64 * self.in_gain;
            meters.in_peak = meters.in_peak.max(d.abs() as f32);
        }
        for (w, d) in self.wet[..n].iter_mut().zip(&self.dry[..n]) {
            *w = d * VOLTS_PER_FS;
        }
        // Bd2::process は入力と出力に別のバッファを要るので mixed を一時的に使う
        self.bd2.process(&self.wet[..n], &mut self.mixed[..n]);
        for i in 0..n {
            self.bypass_mix = step_toward(self.bypass_mix, self.bypass_target, self.ramp_step);
            let wet = self.mixed[i] / OUT_VOLTS_PER_FS;
            self.mixed[i] = wet * (1.0 - self.bypass_mix) + self.dry[i] * self.bypass_mix;
        }

        // アンプ。選んでいないものは計算しない（回路モデルは、戻したときに止めたときの状態から続く）
        self.run_amp(self.amp_cur, n, AmpBuf::Cur);
        if self.amp_fade < 1.0 {
            self.run_amp(self.amp_prev, n, AmpBuf::Prev);
            for i in 0..n {
                self.amp_fade = step_toward(self.amp_fade, 1.0, self.ramp_step);
                self.amped[i] =
                    self.amped[i] * self.amp_fade + self.amp_prev_out[i] * (1.0 - self.amp_fade);
            }
        }
        self.mixed[..n].copy_from_slice(&self.amped[..n]);
        meters.amp_failures = self.amp.newton_failures();

        self.cab
            .compute(n, &[&self.mixed[..n]], &mut [&mut self.cabbed[..n]]);
        if let Some(conv) = &mut self.conv {
            conv.process(&self.mixed[..n], &mut self.convolved[..n]);
            for i in 0..n {
                self.ir_mix = step_toward(self.ir_mix, self.ir_target, self.ramp_step);
                self.cabbed[i] =
                    self.cabbed[i] * (1.0 - self.ir_mix) + self.convolved[i] * self.ir_mix;
            }
        }

        #[allow(clippy::needless_range_loop)] // 複数のバッファを同じ添字で読む
        for i in 0..n {
            self.cab_mix = step_toward(self.cab_mix, self.cab_target, self.ramp_step);
            self.master =
                self.master_target + (self.master - self.master_target) * self.master_coef;
            let x = (self.cabbed[i] * self.cab_mix + self.mixed[i] * (1.0 - self.cab_mix))
                * self.master;
            // ピークのエンベロープ（即座に上がり、ゆっくり下がる）でゲインを決める
            self.env = x.abs().max(self.env * self.release);
            let g = if self.env > LIMIT {
                LIMIT / self.env
            } else {
                1.0
            };
            let y = (x * g).clamp(-1.0, 1.0);
            meters.limiter_gain = meters.limiter_gain.min(g as f32);
            meters.out_peak = meters.out_peak.max(y.abs() as f32);
            output[i] = y as f32;
        }
        meters
    }
}

#[derive(Copy, Clone)]
enum AmpBuf {
    Cur,
    Prev,
}

fn step_toward(cur: f64, target: f64, step: f64) -> f64 {
    if cur < target {
        (cur + step).min(target)
    } else {
        (cur - step).max(target)
    }
}
