//! 配線（グラフ）を音声スレッドで回す部分。
//!
//! 制御スレッド（`crate::graph`）が部品を作り、処理の順番（`Topo`）を組み、命令の列（`Cmd`）で渡す。
//! 音声スレッドは命令を取り出して差し替えるだけで、ヒープを確保・解放しない。
//! 要らなくなった部品・順番は、ごみの列（`Trash`）で制御スレッドへ返して、そちらで解放する。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use crate::dsp::bd2::BASE_RATE;
use crate::dsp::nodes::NodeDsp;
use crate::engine::AtomicF32;

/// 置けるノード（入出力を除く）の数の上限
pub const MAX_NODES: usize = 64;
/// 入力ノードを指す番号（Topo の inputs の中で使う）
pub const IN: u16 = u16::MAX;
/// 命令・ごみの列の長さ
pub const QUEUE_LEN: usize = 1024;
/// バイパス・音量のなめらか化の時間
const XFADE_SEC: f64 = 0.01;
/// 配線の切り替えで出力を絞る時間
const DUCK_SEC: f64 = 0.005;
/// リミッターのしきい値（-1 dBFS）
const LIMIT: f64 = 0.891;
const LIMIT_RELEASE_SEC: f64 = 0.15;
/// USB 入力をためておく量の上限。これを超えたら古い分を捨てて遅れを詰める
const INPUT_MAX_LAG: usize = 2048;

fn db_to_lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// ノードのつまみの値と ON/OFF（制御スレッドが書き、音声スレッドがブロックごとに読む）と、処理の重さ
pub struct NodeShared {
    values: Vec<AtomicU64>,
    pub bypass: AtomicBool,
    /// 処理時間の実時間に対する比（読んだら 0 に戻す最大値）
    pub load: AtomicF32,
}

impl NodeShared {
    pub fn new(values: &[f64], bypass: bool) -> Self {
        Self {
            values: values.iter().map(|v| AtomicU64::new(v.to_bits())).collect(),
            bypass: AtomicBool::new(bypass),
            load: AtomicF32::new(0.0),
        }
    }

    pub fn get(&self, i: usize) -> f64 {
        f64::from_bits(self.values[i].load(Ordering::Relaxed))
    }

    pub fn set(&self, i: usize, v: f64) {
        self.values[i].store(v.to_bits(), Ordering::Relaxed);
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

/// 置かれたエフェクト 1 つ
pub struct Slot {
    dsp: Box<dyn NodeDsp>,
    shared: Arc<NodeShared>,
    applied: Vec<f64>,
    /// 0 = 効いている、1 = バイパス
    bypass_mix: f64,
    out: Vec<f64>,
}

impl Slot {
    pub fn new(dsp: Box<dyn NodeDsp>, shared: Arc<NodeShared>, max_block: usize) -> Box<Self> {
        let bypass_mix = if shared.bypass.load(Ordering::Relaxed) {
            1.0
        } else {
            0.0
        };
        let applied = vec![f64::NAN; shared.len()];
        let mut s = Box::new(Self {
            dsp,
            shared,
            applied,
            bypass_mix,
            out: vec![0.0; max_block],
        });
        s.apply_params();
        s
    }

    fn apply_params(&mut self) {
        for i in 0..self.applied.len() {
            let v = self.shared.get(i);
            if self.applied[i] != v {
                self.applied[i] = v;
                self.dsp.set_param(i, v);
            }
        }
    }
}

/// 処理の順番。order は出力ノードまでつながっているノードを、上流から順に並べたもの
pub struct Topo {
    pub order: Vec<u16>,
    /// ノードの番号ごとの、入力につながっているもの（IN か ノードの番号）
    pub inputs: Vec<Vec<u16>>,
    /// 出力ノードの入力につながっているもの
    pub out_inputs: Vec<u16>,
}

impl Topo {
    pub fn empty() -> Self {
        Self {
            order: Vec::new(),
            inputs: vec![Vec::new(); MAX_NODES],
            out_inputs: Vec::new(),
        }
    }
}

pub enum Cmd {
    /// 番号の場所にノードを置く（空いている場所に限る）
    Install(u16, Box<Slot>),
    /// 番号の場所のノードを外す
    Remove(u16),
    /// 処理の順番を差し替える（出力を一度絞ってから）
    Topo(Box<Topo>),
    /// USB 入力の受け口を差し替える（None は外す）
    Input(Option<rtrb::Consumer<f32>>),
}

pub enum Trash {
    Slot(Box<Slot>),
    Topo(Box<Topo>),
    Input(rtrb::Consumer<f32>),
}

/// 制御スレッドが持つ、走っている Rig への口
pub struct Link {
    pub cmd: rtrb::Producer<Cmd>,
    pub trash: rtrb::Consumer<Trash>,
}

impl Link {
    /// たまったごみを解放する
    pub fn drain(&mut self) {
        while self.trash.pop().is_ok() {}
    }
}

/// ブロックごとの計測値
#[derive(Copy, Clone, Debug, Default)]
pub struct RigMeters {
    pub in_peak: f32,
    pub out_peak: f32,
    pub limiter_gain: f32,
    pub amp_failures: u64,
    pub input_underruns: u64,
}

pub struct Rig {
    slots: Vec<Option<Box<Slot>>>,
    topo: Box<Topo>,
    pending: Option<Box<Topo>>,
    cmd: rtrb::Consumer<Cmd>,
    trash: rtrb::Producer<Trash>,
    input_ring: Option<rtrb::Consumer<f32>>,
    in_shared: Arc<NodeShared>,
    out_shared: Arc<NodeShared>,
    /// 入力ノードの出力
    src: Vec<f64>,
    sum: Vec<f64>,
    max_block: usize,
    duck: f64,
    duck_step: f64,
    ramp_step: f64,
    master: f64,
    master_coef: f64,
    env: f64,
    release: f64,
}

impl Rig {
    /// 制御スレッドで作る。slots は番号ごとの部品（MAX_NODES 個）
    pub fn new(
        slots: Vec<Option<Box<Slot>>>,
        topo: Box<Topo>,
        in_shared: Arc<NodeShared>,
        out_shared: Arc<NodeShared>,
        input_ring: Option<rtrb::Consumer<f32>>,
        max_block: usize,
    ) -> (Self, Link) {
        assert_eq!(slots.len(), MAX_NODES);
        let (cmd_tx, cmd_rx) = rtrb::RingBuffer::new(QUEUE_LEN);
        let (trash_tx, trash_rx) = rtrb::RingBuffer::new(QUEUE_LEN);
        let fs = BASE_RATE as f64;
        let master = db_to_lin(out_shared.get(0));
        let rig = Self {
            slots,
            topo,
            pending: None,
            cmd: cmd_rx,
            trash: trash_tx,
            input_ring,
            in_shared,
            out_shared,
            src: vec![0.0; max_block],
            sum: vec![0.0; max_block],
            max_block,
            duck: 1.0,
            duck_step: 1.0 / (DUCK_SEC * fs),
            ramp_step: 1.0 / (XFADE_SEC * fs),
            master,
            master_coef: (-1.0 / (0.02 * fs)).exp(),
            env: 0.0,
            release: (-1.0 / (LIMIT_RELEASE_SEC * fs)).exp(),
        };
        (
            rig,
            Link {
                cmd: cmd_tx,
                trash: trash_rx,
            },
        )
    }

    fn throw(&mut self, t: Trash) {
        // ごみの列が詰まっていたら、音声スレッドで解放しないよう手放す（制御スレッドが長く止まったときだけ起きる）
        if let Err(rtrb::PushError::Full(t)) = self.trash.push(t) {
            std::mem::forget(t);
        }
    }

    /// 命令を取り出して反映する。順番の差し替えを待っている間は、後ろの命令を取り出さない
    fn take_commands(&mut self) {
        while self.pending.is_none() {
            let Ok(c) = self.cmd.pop() else { break };
            match c {
                Cmd::Install(i, s) => {
                    if let Some(old) = self.slots[i as usize].replace(s) {
                        self.throw(Trash::Slot(old));
                    }
                }
                Cmd::Remove(i) => {
                    if let Some(old) = self.slots[i as usize].take() {
                        self.throw(Trash::Slot(old));
                    }
                }
                Cmd::Topo(t) => self.pending = Some(t),
                Cmd::Input(r) => {
                    if let Some(old) = std::mem::replace(&mut self.input_ring, r) {
                        self.throw(Trash::Input(old));
                    }
                }
            }
        }
    }

    /// wav が Some なら WAV の音を、None なら USB 入力を使う。out は max_block 以下。ヒープを確保しない
    pub fn process(&mut self, wav: Option<&[f32]>, out: &mut [f32]) -> RigMeters {
        let n = out.len();
        assert!(n <= self.max_block);
        self.take_commands();
        let mut m = RigMeters {
            limiter_gain: 1.0,
            ..Default::default()
        };

        // 入力ノード
        let in_gain = db_to_lin(self.in_shared.get(0));
        match wav {
            Some(w) => {
                for (d, x) in self.src[..n].iter_mut().zip(w) {
                    *d = *x as f64;
                }
            }
            None => m.input_underruns = self.read_input(n),
        }
        for d in &mut self.src[..n] {
            *d *= in_gain;
            m.in_peak = m.in_peak.max(d.abs() as f32);
        }

        // エフェクト
        let fs = BASE_RATE as f64;
        for k in 0..self.topo.order.len() {
            let i = self.topo.order[k] as usize;
            sum_into(
                &mut self.sum[..n],
                &self.topo.inputs[i],
                &self.src,
                &self.slots,
            );
            let Some(slot) = self.slots[i].as_mut() else {
                continue;
            };
            slot.apply_params();
            let target = if slot.shared.bypass.load(Ordering::Relaxed) {
                1.0
            } else {
                0.0
            };
            if slot.bypass_mix >= 1.0 && target >= 1.0 {
                // OFF の間は計算しない
                slot.out[..n].copy_from_slice(&self.sum[..n]);
                continue;
            }
            let t0 = Instant::now();
            slot.dsp.process(&self.sum[..n], &mut slot.out[..n]);
            let load = t0.elapsed().as_secs_f64() * fs / n.max(1) as f64;
            slot.shared.load.fetch_max(load as f32);
            if slot.bypass_mix > 0.0 || target > 0.0 {
                for j in 0..n {
                    slot.bypass_mix = step_toward(slot.bypass_mix, target, self.ramp_step);
                    slot.out[j] =
                        slot.out[j] * (1.0 - slot.bypass_mix) + self.sum[j] * slot.bypass_mix;
                }
            }
        }
        for s in self.slots.iter().flatten() {
            m.amp_failures += s.dsp.failures();
        }

        // 出力ノード
        sum_into(
            &mut self.sum[..n],
            &self.topo.out_inputs,
            &self.src,
            &self.slots,
        );
        let master_target = db_to_lin(self.out_shared.get(0));
        let duck_target = if self.pending.is_some() { 0.0 } else { 1.0 };
        for (o, x) in out.iter_mut().zip(&self.sum[..n]) {
            self.master = master_target + (self.master - master_target) * self.master_coef;
            self.duck = step_toward(self.duck, duck_target, self.duck_step);
            let x = x * self.master;
            // ピークのエンベロープ（即座に上がり、ゆっくり下がる）でゲインを決める
            self.env = x.abs().max(self.env * self.release);
            let g = if self.env > LIMIT {
                LIMIT / self.env
            } else {
                1.0
            };
            let y = (x * g * self.duck).clamp(-1.0, 1.0);
            m.limiter_gain = m.limiter_gain.min(g as f32);
            m.out_peak = m.out_peak.max(y.abs() as f32);
            *o = y as f32;
        }

        // 絞りきったら順番を差し替える（次のブロックから戻していく）
        if self.duck <= 0.0
            && let Some(t) = self.pending.take()
        {
            let old = std::mem::replace(&mut self.topo, t);
            self.throw(Trash::Topo(old));
        }
        m
    }

    /// USB 入力から n サンプル読む。足りなかったサンプル数を返す
    fn read_input(&mut self, n: usize) -> u64 {
        let Some(ring) = self.input_ring.as_mut() else {
            self.src[..n].fill(0.0);
            return 0;
        };
        let avail = ring.slots();
        if avail > n + INPUT_MAX_LAG {
            // たまりすぎたら古い分を捨てる（入力と出力の時計のずれで遅れが伸びないように）
            if let Ok(c) = ring.read_chunk(avail - n - INPUT_MAX_LAG / 2) {
                c.commit_all();
            }
        }
        let take = ring.slots().min(n);
        let mut k = 0;
        if let Ok(c) = ring.read_chunk(take) {
            let (a, b) = c.as_slices();
            for v in a.iter().chain(b) {
                self.src[k] = *v as f64;
                k += 1;
            }
            c.commit_all();
        }
        self.src[k..n].fill(0.0);
        (n - k) as u64
    }
}

fn sum_into(sum: &mut [f64], from: &[u16], src: &[f64], slots: &[Option<Box<Slot>>]) {
    let n = sum.len();
    sum.fill(0.0);
    for &s in from {
        let buf: &[f64] = if s == IN {
            &src[..n]
        } else {
            match slots[s as usize].as_ref() {
                Some(slot) => &slot.out[..n],
                None => continue,
            }
        };
        for (a, b) in sum.iter_mut().zip(buf) {
            *a += b;
        }
    }
}

fn step_toward(cur: f64, target: f64, step: f64) -> f64 {
    if cur < target {
        (cur + step).min(target)
    } else {
        (cur - step).max(target)
    }
}
