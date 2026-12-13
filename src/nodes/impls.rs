//! 各製品と `vertfx-dsp` とのつなぎ（`NodeDsp` の実装）。

use vertfx_dsp::circuits::bd2::{Bd2, Bd2Param};
use vertfx_dsp::circuits::bigmuff::{BigMuff, BigMuffKnobs, BigMuffMods, PART_COUNT};
use vertfx_dsp::circuits::deluxe::{Deluxe, DeluxeKnobs};
use vertfx_dsp::circuits::dm2::{Dm2, Dm2Knobs};
use vertfx_dsp::circuits::dumbloid::{Dumbloid, DumbloidKnobs};
use vertfx_dsp::circuits::janray::{JanRay, JanRayKnobs};
use vertfx_dsp::circuits::monica::{Monica, MonicaKnobs};
use vertfx_dsp::circuits::octavia::{Octavia, OctaviaKnobs};
use vertfx_dsp::circuits::stella::{Stella, StellaKnobs};
use vertfx_dsp::circuits::ts808::{Ts808, Ts808Knobs};
use vertfx_dsp::circuits::xotic::{XoticKnobs, XoticPedal};
use vertfx_dsp::circuits::zendrive::{Zendrive, ZendriveKnobs};
use vertfx_dsp::core::convolver::Convolver;
use vertfx_dsp::core::faust::ParamIndex;
use vertfx_dsp::core::faust::cab::Cab;
use vertfx_dsp::core::faust::delay::Delay;
use vertfx_dsp::core::faust::reverb::Reverb;
use vertfx_dsp::nam::NamModel;
use vertfx_dsp::spring::{Spring, SpringKnobs};

use super::{AMP_VOLTS_PER_FS, NodeDsp};

fn db_to_lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

pub(crate) struct Bd2Node {
    pub(crate) bd2: Bd2,
}

impl NodeDsp for Bd2Node {
    fn set_param(&mut self, idx: usize, v: f64) {
        let (p, scale) = match idx {
            0 => (Bd2Param::Gain, 1.0),
            1 => (Bd2Param::Tone, 1.0),
            2 => (Bd2Param::Level, 1.0),
            3 => (Bd2Param::ToneCapNf, 1.0),
            4 => (Bd2Param::DiodeIs, 1.0),
            5 => (Bd2Param::DiodeN, 1.0),
            6 => (Bd2Param::JfetIdss, 1e-3),
            7 => (Bd2Param::JfetVp, 1.0),
            _ => return,
        };
        self.bd2.set(p, v * scale);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.bd2.process(input, output);
    }
}

pub(crate) struct NamNode {
    pub(crate) model: NamModel,
    pub(crate) in_gain: f64,
    pub(crate) out_gain: f64,
    pub(crate) x: Vec<f32>,
    pub(crate) y: Vec<f32>,
}

impl NodeDsp for NamNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.in_gain = db_to_lin(v),
            1 => self.out_gain = db_to_lin(v),
            _ => {}
        }
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        let n = input.len();
        let g = self.in_gain / self.model.volts_per_fs();
        for (a, b) in self.x[..n].iter_mut().zip(input) {
            *a = (b * g) as f32;
        }
        self.model.process(&self.x[..n], &mut self.y[..n]);
        let g = self.out_gain * self.model.loudness_gain();
        for (a, b) in output.iter_mut().zip(&self.y[..n]) {
            *a = *b as f64 * g;
        }
    }
}

pub(crate) struct DeluxeNode {
    pub(crate) amp: Box<Deluxe>,
    pub(crate) knobs: DeluxeKnobs,
}

impl NodeDsp for DeluxeNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.volume = v,
            1 => self.knobs.treble = v,
            2 => self.knobs.bass = v,
            _ => return,
        }
        self.amp.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.amp.process(input, output);
        for v in output.iter_mut() {
            *v /= AMP_VOLTS_PER_FS;
        }
    }

    fn failures(&self) -> u64 {
        self.amp.newton_failures()
    }
}

pub(crate) struct Ts808Node {
    pub(crate) ts: Box<Ts808>,
    pub(crate) knobs: Ts808Knobs,
}

impl NodeDsp for Ts808Node {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.drive = v,
            1 => self.knobs.tone = v,
            2 => self.knobs.level = v,
            _ => return,
        }
        self.ts.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.ts.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.ts.newton_failures()
    }
}

pub(crate) struct JanRayNode {
    pub(crate) jr: Box<JanRay>,
    pub(crate) knobs: JanRayKnobs,
}

impl NodeDsp for JanRayNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.volume = v,
            1 => self.knobs.treble = v,
            2 => self.knobs.bass = v,
            3 => self.knobs.gain = v,
            _ => return,
        }
        self.jr.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.jr.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.jr.newton_failures()
    }
}

pub(crate) struct XoticNode {
    pub(crate) pedal: Box<XoticPedal>,
    pub(crate) knobs: XoticKnobs,
}

impl NodeDsp for XoticNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.gain = v,
            1 => self.knobs.treble = v,
            2 => self.knobs.volume = v,
            3 => self.knobs.bass = v,
            _ => return,
        }
        self.pedal.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.pedal.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.pedal.newton_failures()
    }
}

pub(crate) struct StellaNode {
    pub(crate) st: Box<Stella>,
    pub(crate) knobs: StellaKnobs,
}

impl NodeDsp for StellaNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.volume = v,
            1 => self.knobs.gain = v,
            2 => self.knobs.treble = v,
            3 => self.knobs.bass = v,
            _ => return,
        }
        self.st.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.st.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.st.newton_failures()
    }
}

pub(crate) struct MonicaNode {
    pub(crate) mn: Box<Monica>,
    pub(crate) knobs: MonicaKnobs,
}

impl NodeDsp for MonicaNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.volume = v,
            1 => self.knobs.tone = v,
            2 => self.knobs.gain = v,
            3 => self.knobs.low_boost = v,
            _ => return,
        }
        self.mn.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.mn.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.mn.newton_failures()
    }
}

pub(crate) struct ZendriveNode {
    pub(crate) zd: Box<Zendrive>,
    pub(crate) knobs: ZendriveKnobs,
}

impl NodeDsp for ZendriveNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.volume = v,
            1 => self.knobs.gain = v,
            2 => self.knobs.tone = v,
            3 => self.knobs.voice = v,
            _ => return,
        }
        self.zd.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.zd.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.zd.newton_failures()
    }
}

pub(crate) struct DumbloidNode {
    pub(crate) dm: Box<Dumbloid>,
    pub(crate) knobs: DumbloidKnobs,
}

impl NodeDsp for DumbloidNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.volume = v,
            1 => self.knobs.drive = v,
            2 => self.knobs.tone = v,
            3 => self.knobs.accent = v,
            4 => self.knobs.jazz = v >= 0.5,
            _ => return,
        }
        self.dm.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.dm.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.dm.newton_failures()
    }
}

pub(crate) struct OctaviaNode {
    pub(crate) oct: Box<Octavia>,
    pub(crate) knobs: OctaviaKnobs,
}

impl NodeDsp for OctaviaNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.boost = v,
            1 => self.knobs.volume = v,
            _ => return,
        }
        self.oct.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.oct.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.oct.newton_failures()
    }
}

pub(crate) struct BigMuffNode {
    pub(crate) bm: Box<BigMuff>,
    pub(crate) knobs: BigMuffKnobs,
    pub(crate) mods: BigMuffMods,
    /// 部品パラメータ（3 番から）の単位を SI に直す倍率（作るときに BIGMUFF_PARAMS の単位から求める）
    pub(crate) part_scale: [f64; PART_COUNT],
}

impl NodeDsp for BigMuffNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        const SEMI: usize = 3 + PART_COUNT;
        match idx {
            0 => self.knobs.volume = v,
            1 => self.knobs.tone = v,
            2 => self.knobs.sustain = v,
            i if (3..SEMI).contains(&i) => self.mods.parts.0[i - 3] = v * self.part_scale[i - 3],
            i if i == SEMI => self.mods.diode_is = v,
            i if i == SEMI + 1 => self.mods.diode_n = v,
            i if i == SEMI + 2 => self.mods.hfe = v,
            _ => return,
        }
        self.bm.set_knobs(self.knobs);
        self.bm.set_mods(self.mods);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.bm.process(input, output);
    }

    fn failures(&self) -> u64 {
        self.bm.newton_failures()
    }
}

pub(crate) struct IrNode {
    pub(crate) conv: Convolver,
}

impl NodeDsp for IrNode {
    fn set_param(&mut self, _: usize, _: f64) {}
    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.conv.process(input, output);
    }
}

pub(crate) struct CabEqNode {
    pub(crate) cab: Box<Cab>,
}

impl NodeDsp for CabEqNode {
    fn set_param(&mut self, _: usize, _: f64) {}
    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.cab.compute(input.len(), &[input], &mut [output]);
    }
}

pub(crate) struct ReverbNode {
    pub(crate) dsp: Box<Reverb>,
    /// REVERB_PARAMS の並びに対応する Faust のつまみ
    pub(crate) idx: [ParamIndex; 3],
}

impl NodeDsp for ReverbNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        if let Some(p) = self.idx.get(idx) {
            self.dsp.set_param(*p, v);
        }
    }
    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.dsp.compute(input.len(), &[input], &mut [output]);
    }
}

pub(crate) struct SpringNode {
    pub(crate) dsp: Box<Spring>,
    pub(crate) knobs: SpringKnobs,
}

impl NodeDsp for SpringNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.dwell = v,
            1 => self.knobs.mix = v,
            2 => self.knobs.tone = v,
            _ => return,
        }
        self.dsp.set_knobs(self.knobs);
    }
    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.dsp.process(input, output);
    }
}

pub(crate) struct DelayNode {
    pub(crate) dsp: Box<Delay>,
    /// DELAY_PARAMS の並びに対応する Faust のつまみ
    pub(crate) idx: [ParamIndex; 4],
}

impl NodeDsp for DelayNode {
    fn set_param(&mut self, idx: usize, v: f64) {
        let Some(p) = self.idx.get(idx) else { return };
        // 繰り返しは 0〜1 のつまみを 0〜0.95 にする（1 にすると止まらなくなる）
        let v = if idx == 1 { v * 0.95 } else { v };
        self.dsp.set_param(*p, v);
    }
    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.dsp.compute(input.len(), &[input], &mut [output]);
    }
}

pub(crate) struct Dm2Node {
    pub(crate) dm2: Box<Dm2>,
    pub(crate) knobs: Dm2Knobs,
}

impl NodeDsp for Dm2Node {
    fn set_param(&mut self, idx: usize, v: f64) {
        match idx {
            0 => self.knobs.repeat_rate = v,
            1 => self.knobs.echo = v,
            2 => self.knobs.intensity = v,
            _ => return,
        }
        self.dm2.set_knobs(self.knobs);
    }

    fn process(&mut self, input: &[f64], output: &mut [f64]) {
        self.dm2.process(input, output);
    }
}
