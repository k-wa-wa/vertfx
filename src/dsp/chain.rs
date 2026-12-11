//! 固定のエフェクトチェーン:
//! 入力レベル → [BD-2 | バイパス]（クロスフェード）→ [アンプ | スルー]（クロスフェード）
//! → キャビ（簡易 EQ か IR。ON/OFF・種類の切替をクロスフェード）→ マスター → リミッター
//! 入出力はデジタル値（フルスケール ±1.0）。BD-2 とアンプの中はボルトで扱う。

use std::sync::Arc;

use super::bd2::{BASE_RATE, Bd2};
use super::convolver::{Convolver, Ir};
use super::deluxe::{Deluxe, DeluxeKnobs};
use crate::faust::cab::Cab;
use crate::params::{AmpKnob, PARAMS, SharedParams, Target};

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

pub struct Chain {
    bd2: Bd2,
    amp: Box<Deluxe>,
    amp_knobs: DeluxeKnobs,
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
    amp_target: f64,
    amp_mix: f64,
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
    /// irs が空なら、キャビは簡易 EQ だけになる
    pub fn new(max_block: usize, irs: &[Arc<Ir>]) -> Self {
        let mut cab = Box::new(Cab::new());
        cab.init(BASE_RATE as i32);
        let fs = BASE_RATE as f64;
        let mut chain = Self {
            bd2: Bd2::new(max_block),
            amp: Box::new(Deluxe::new(fs, max_block)),
            amp_knobs: DeluxeKnobs::default(),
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
            amp_target: 1.0,
            amp_mix: 1.0,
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
        chain.amp_mix = chain.amp_target;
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
                Target::AmpOn => self.amp_target = v,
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

        // アンプ。OFF に切り替え終わったら計算しない（戻したときは止めたときの状態から続く）
        if self.amp_target > 0.0 || self.amp_mix > 0.0 {
            self.amp.process(&self.mixed[..n], &mut self.amped[..n]);
            for i in 0..n {
                self.amp_mix = step_toward(self.amp_mix, self.amp_target, self.ramp_step);
                let a = self.amped[i] / AMP_VOLTS_PER_FS;
                self.mixed[i] = a * self.amp_mix + self.mixed[i] * (1.0 - self.amp_mix);
            }
        }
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

fn step_toward(cur: f64, target: f64, step: f64) -> f64 {
    if cur < target {
        (cur + step).min(target)
    } else {
        (cur - step).max(target)
    }
}
