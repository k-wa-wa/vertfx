//! 固定のエフェクトチェーン:
//! 入力レベル → [BD-2 | バイパス]（クロスフェード）→ アンプ（OFF・NAM を選ぶ。切替をクロスフェード）
//! → キャビ（IR。ON/OFF・種類の切替をクロスフェード）→ マスター → リミッター
//! 入出力はデジタル値（フルスケール ±1.0）。BD-2 の中はボルトで扱う。

use std::sync::Arc;

use vertfx_dsp::circuits::bd2::Bd2;
use vertfx_dsp::core::BASE_RATE;
use vertfx_dsp::core::convolver::{Convolver, Ir};
use vertfx_dsp::nam::NamModel;

use super::params::{PARAMS, SharedParams, Target};

/// `Chain::apply_params` が返すエラー（ヒープを確保しない）
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ChainError {
    /// `amp_type` が 0（OFF）でも読み込んだ NAM の番号（1..=count）でもない
    AmpTypeOutOfRange { index: usize, count: usize },
    /// IR が 1 つも無いのにキャビネットが ON になっている
    NoIr,
    /// キャビネットが ON のとき、`cab_type` が読み込んだ IR の本数の範囲外になっている
    CabTypeOutOfRange { index: usize, count: usize },
}

impl std::fmt::Display for ChainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AmpTypeOutOfRange { index, count } => write!(
                f,
                "amp_type={index} は読み込んだ NAM の範囲外である（0..={count} を指定する）"
            ),
            Self::NoIr => write!(
                f,
                "IR が無いためキャビネットを有効にできない（--set cab=0 でオフにするか、scripts/fetch_irs.sh で IR を取得できる）"
            ),
            Self::CabTypeOutOfRange { index, count } => write!(
                f,
                "cab_type={index} は読み込んだ IR の範囲外である（0..{count} を指定する）"
            ),
        }
    }
}

impl std::error::Error for ChainError {}

/// デジタルのフルスケール 1.0 を何ボルトのギター信号とみなすか（入力レベル 0dB のとき）
pub const VOLTS_PER_FS: f64 = 1.0;
/// BD-2 の出力電圧をデジタルに戻すときの換算（このボルトがフルスケール 1.0）
pub const OUT_VOLTS_PER_FS: f64 = 1.0;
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
}

/// アンプの段で選べるもの
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum AmpSel {
    Off,
    Nam(usize),
}

pub struct Chain {
    bd2: Bd2,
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
    /// IR の畳み込み（IR が 1 つも無ければ None）
    conv: Option<Convolver>,
    max_block: usize,
    dry: Vec<f64>,
    wet: Vec<f64>,
    mixed: Vec<f64>,
    amped: Vec<f64>,
    cabbed: Vec<f64>,
    applied: Vec<f64>,
    in_gain: f64,
    bypass_target: f64,
    cab_target: f64,
    master_target: f64,
    bypass_mix: f64,
    cab_mix: f64,
    master: f64,
    ramp_step: f64,
    master_coef: f64,
    env: f64,
    release: f64,
}

impl Chain {
    /// irs が空のとき、cab を ON にして `apply_params` を呼ぶと `Err(ChainError::NoIr)` になる。
    /// nams は読み込んだ NAM（複製して使う）
    pub fn new(max_block: usize, irs: &[Arc<Ir>], nams: &[NamModel]) -> Self {
        let fs = BASE_RATE as f64;
        let conv = if irs.is_empty() {
            None
        } else {
            Some(Convolver::new(irs.to_vec()).expect("IR があるので作れる"))
        };
        let has_ir = conv.is_some();
        let mut chain = Self {
            bd2: Bd2::new(max_block),
            nams: nams.to_vec(),
            amp_cur: AmpSel::Off,
            amp_prev: AmpSel::Off,
            amp_fade: 1.0,
            nam_in_gain: 1.0,
            nam_out_gain: 1.0,
            nam_x: vec![0.0; max_block],
            nam_y: vec![0.0; max_block],
            amp_prev_out: vec![0.0; max_block],
            conv,
            max_block,
            dry: vec![0.0; max_block],
            wet: vec![0.0; max_block],
            mixed: vec![0.0; max_block],
            amped: vec![0.0; max_block],
            cabbed: vec![0.0; max_block],
            applied: vec![f64::NAN; PARAMS.len()],
            in_gain: 1.0,
            bypass_target: 0.0,
            cab_target: if has_ir { 1.0 } else { 0.0 },
            master_target: 0.5,
            bypass_mix: 0.0,
            cab_mix: if has_ir { 1.0 } else { 0.0 },
            master: 0.5,
            ramp_step: 1.0 / (XFADE_SEC * fs),
            master_coef: (-1.0 / (0.02 * fs)).exp(),
            env: 0.0,
            release: (-1.0 / (LIMIT_RELEASE_SEC * fs)).exp(),
        };
        // 既定値を反映し、切替系は初めから目標値にしておく（IR が無いときは cab を OFF から始める）
        let defaults = SharedParams::new();
        if !has_ir && let Some(i) = PARAMS.iter().position(|spec| spec.target == Target::Cab) {
            defaults.set(i, 0.0);
        }
        chain
            .apply_params(&defaults)
            .expect("初期パラメータは整合している");
        chain.bypass_mix = chain.bypass_target;
        chain.amp_fade = 1.0;
        chain.cab_mix = chain.cab_target;
        chain.master = chain.master_target;
        chain
    }

    pub fn max_block(&self) -> usize {
        self.max_block
    }

    /// 変わったパラメータだけ DSP に反映する。ヒープを確保しない。
    /// `amp_type` が範囲外のとき、または IR が無いのにキャビネットが ON のときや
    /// `cab_type` が範囲外のときは、何も反映せず `Err` を返す。
    pub fn apply_params(&mut self, params: &SharedParams) -> Result<(), ChainError> {
        let mut amp_type = 0usize;
        let mut cab_on = false;
        let mut cab_type = 0usize;
        for (i, spec) in PARAMS.iter().enumerate() {
            match spec.target {
                Target::AmpType => amp_type = params.get(i).round().max(0.0) as usize,
                Target::Cab => cab_on = params.get(i) >= 0.5,
                Target::CabType => cab_type = params.get(i).round().max(0.0) as usize,
                _ => {}
            }
        }
        if amp_type > self.nams.len() {
            return Err(ChainError::AmpTypeOutOfRange {
                index: amp_type,
                count: self.nams.len(),
            });
        }
        if cab_on {
            let Some(conv) = &self.conv else {
                return Err(ChainError::NoIr);
            };
            if cab_type >= conv.len() {
                return Err(ChainError::CabTypeOutOfRange {
                    index: cab_type,
                    count: conv.len(),
                });
            }
        }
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
                Target::Cab => self.cab_target = v,
                Target::CabType => self.set_cab_type(v),
                Target::MasterDb => self.master_target = db_to_lin(v),
            }
        }
        Ok(())
    }

    /// 0 は OFF、1..=N は NAM の番号 + 1。範囲外のときは呼び出し前の検証で弾く
    fn set_amp_type(&mut self, v: f64) {
        let t = v.round().max(0.0) as usize;
        let sel = match t {
            0 => AmpSel::Off,
            t => {
                debug_assert!(t <= self.nams.len(), "amp_type={t} は範囲外");
                AmpSel::Nam(t - 1)
            }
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
        }
    }

    /// 0 以降は IR の番号。範囲外のときは呼び出し前の検証で弾く（OFF 中は触らない）
    fn set_cab_type(&mut self, v: f64) {
        let t = v.round().max(0.0) as usize;
        if let Some(conv) = &mut self.conv
            && t < conv.len()
        {
            conv.select(t);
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

        // アンプ。選んでいないものは計算しない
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

        if let Some(conv) = &mut self.conv {
            conv.process(&self.mixed[..n], &mut self.cabbed[..n]);
        } else {
            debug_assert!(
                self.cab_target == 0.0 && self.cab_mix == 0.0,
                "IR が無いのにキャビネットが ON になっている"
            );
        }

        #[allow(clippy::needless_range_loop)] // 複数のバッファを同じ添字で読む
        for i in 0..n {
            self.cab_mix = step_toward(self.cab_mix, self.cab_target, self.ramp_step);
            self.master =
                self.master_target + (self.master - self.master_target) * self.master_coef;
            let cab_out = if self.conv.is_some() {
                self.cabbed[i] * self.cab_mix + self.mixed[i] * (1.0 - self.cab_mix)
            } else {
                self.mixed[i]
            };
            let x = cab_out * self.master;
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
