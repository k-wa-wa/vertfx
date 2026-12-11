//! BD-2 の DSP 全体: 8倍オーバーサンプリングで回す歪み部 (bd2_core.dsp) と、
//! 48kHz で回す後段 (bd2_post.dsp) をつなぐ。入出力の単位はボルト。

use super::oversample::{Downsampler, FACTOR, Upsampler};
use crate::faust::{ParamIndex, ParamMap, bd2_core::Bd2Core, bd2_post::Bd2Post};

/// 基本サンプリング周波数
pub const BASE_RATE: u32 = 48_000;
/// 歪み部のサンプリング周波数（gen/tonestack_dk.lib はこのレートで離散化してある）
pub const CORE_RATE: u32 = BASE_RATE * FACTOR as u32;

/// Faust 側のパラメータ。名前は .dsp の hslider の名前と一致させる
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Bd2Param {
    Gain,
    DiodeIs,
    DiodeN,
    JfetIdss,
    JfetVp,
    Tone,
    Level,
    ToneCapNf,
}

impl Bd2Param {
    pub const ALL: [Bd2Param; 8] = [
        Bd2Param::Gain,
        Bd2Param::DiodeIs,
        Bd2Param::DiodeN,
        Bd2Param::JfetIdss,
        Bd2Param::JfetVp,
        Bd2Param::Tone,
        Bd2Param::Level,
        Bd2Param::ToneCapNf,
    ];

    pub fn faust_name(self) -> &'static str {
        match self {
            Bd2Param::Gain => "gain",
            Bd2Param::DiodeIs => "diode_is",
            Bd2Param::DiodeN => "diode_n",
            Bd2Param::JfetIdss => "jfet_idss",
            Bd2Param::JfetVp => "jfet_vp",
            Bd2Param::Tone => "tone",
            Bd2Param::Level => "level",
            Bd2Param::ToneCapNf => "tone_cap_nf",
        }
    }

    fn in_core(self) -> bool {
        !matches!(self, Bd2Param::Tone | Bd2Param::Level | Bd2Param::ToneCapNf)
    }
}

pub struct Bd2 {
    core: Box<Bd2Core>,
    post: Box<Bd2Post>,
    up: Upsampler,
    down: Downsampler,
    index: [ParamIndex; Bd2Param::ALL.len()],
    max_block: usize,
    hi_in: Vec<f64>,
    hi_out: Vec<f64>,
    mid: Vec<f64>,
}

impl Bd2 {
    /// max_block: 一度に処理する基本レートのサンプル数の上限
    pub fn new(max_block: usize) -> Self {
        let mut core = Box::new(Bd2Core::new());
        core.init(CORE_RATE as i32);
        let mut post = Box::new(Bd2Post::new());
        post.init(BASE_RATE as i32);

        let mut core_map = ParamMap::default();
        Bd2Core::build_user_interface_static(&mut core_map);
        let mut post_map = ParamMap::default();
        Bd2Post::build_user_interface_static(&mut post_map);
        let index = Bd2Param::ALL.map(|p| {
            if p.in_core() {
                core_map.index(p.faust_name())
            } else {
                post_map.index(p.faust_name())
            }
        });

        let mut bd2 = Self {
            core,
            post,
            up: Upsampler::new(),
            down: Downsampler::new(),
            index,
            max_block,
            hi_in: vec![0.0; max_block * FACTOR],
            hi_out: vec![0.0; max_block * FACTOR],
            mid: vec![0.0; max_block],
        };
        bd2.preroll();
        bd2
    }

    /// 無音を流してコンデンサの充電とパラメータのなめらか化を落ち着かせる（起動時のドンという音を出さない）
    fn preroll(&mut self) {
        let silence = vec![0.0; self.max_block];
        let mut sink = vec![0.0; self.max_block];
        let blocks = (BASE_RATE as usize).div_ceil(self.max_block);
        for _ in 0..blocks {
            self.process(&silence, &mut sink);
        }
    }

    pub fn set(&mut self, p: Bd2Param, value: f64) {
        let idx = self.index[p as usize];
        if p.in_core() {
            self.core.set_param(idx, value);
        } else {
            self.post.set_param(idx, value);
        }
    }

    pub fn get(&self, p: Bd2Param) -> f64 {
        let idx = self.index[p as usize];
        let v = if p.in_core() {
            self.core.get_param(idx)
        } else {
            self.post.get_param(idx)
        };
        v.expect("param index")
    }

    /// input と output は同じ長さで、max_block 以下であること。ヒープを確保しない
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        assert!(input.len() == output.len() && input.len() <= self.max_block);
        let n = input.len();
        let nh = n * FACTOR;
        self.up.process(input, &mut self.hi_in[..nh]);
        self.core
            .compute(nh, &[&self.hi_in[..nh]], &mut [&mut self.hi_out[..nh]]);
        self.down.process(&self.hi_out[..nh], &mut self.mid[..n]);
        self.post
            .compute(n, &[&self.mid[..n]], &mut [&mut output[..n]]);
    }
}
