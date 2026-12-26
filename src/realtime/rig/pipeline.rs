//! 1 ブロック遅れの後半。配線の境界をまたぐ全出口と操作値を同じ位置に保存する。
//! 短い呼び出しが続いても、遅れは呼び出し回数によらず delay フレームである。

use super::{
    Body, LOOPS, MAX_CHANNELS, MAX_NODES, NodeShared, OutputBlock, Rig, RigMeters, SLOTS, Slot,
    Step, Topo, emit, run_effect, worker::Worker,
};
use std::sync::atomic::Ordering;
use std::time::Duration;

type Slots = [Option<Box<Slot>>];

// Pi 5 の演奏時の見積もりを相対値として使う。無音時の実測値で境界を動かさない。
pub(super) fn weight(kind: &str) -> usize {
    match kind {
        "stella" => 80,
        "dumbloid" => 55,
        "zendrive" => 35,
        k if k.starts_with("nam:") => 42,
        "delay" => 2,
        "reverb" | "spring" => 10,
        k if k.starts_with("ir:") => 5,
        _ => 20,
    }
}

fn active(topo: &Topo, slots: &Slots) -> u128 {
    let mut mask = 0;
    for step in &topo.steps {
        if let Some(slot) = &slots[step.slot as usize]
            && slot.weight > 0
            && !slot.shared.bypass.load(Ordering::Relaxed)
        {
            mask |= 1u128 << step.slot;
        }
    }
    mask
}

fn split(topo: &Topo, slots: &Slots, mask: u128, current: Option<usize>) -> usize {
    let cost = |s: &Step| {
        if mask & (1u128 << s.slot) == 0 {
            0
        } else {
            slots[s.slot as usize].as_ref().unwrap().weight
        }
    };
    let total: usize = topo.steps.iter().map(cost).sum();
    // SEND だけがつながる場合、最終使用が段 LOOPS とは限らない。
    let mut last = [0; SLOTS];
    for (i, s) in topo.steps.iter().enumerate() {
        last[s.slot as usize] = i;
    }
    let mut front = 0;
    let mut until = 0;
    let mut best = usize::MAX;
    let mut cut = 0;
    let mut previous = usize::MAX;
    for i in 0..=topo.steps.len() {
        let next = topo
            .steps
            .get(i)
            .and_then(|s| slots[s.slot as usize].as_ref());
        if until <= i && !matches!(next.map(|s| &s.body), Some(Body::Input(_))) {
            let peak = front.max(total - front);
            if current == Some(i) {
                previous = peak;
            }
            if peak < best {
                cut = i;
                best = peak;
            }
        }
        if matches!(next.map(|s| &s.body), Some(Body::Output(_))) {
            break;
        }
        if let Some(step) = topo.steps.get(i) {
            front += cost(step);
            until = until.max(last[step.slot as usize] + 1);
        }
    }
    if let Some(old) = current
        && previous <= best + total / 20
    {
        old
    } else {
        cut
    }
}

/// 操作値は区間の末尾に置く。後半が途中まで読んだ時点で前半が先頭を上書きしても残る。
pub(super) struct History {
    params: Vec<f64>,
    off: Vec<bool>,
    pub ports: Vec<i32>,
}

impl History {
    pub fn new(count: usize, max: usize) -> Self {
        Self {
            params: vec![0.; count * max],
            off: vec![false; max],
            ports: vec![0; max],
        }
    }
    fn save(&mut self, s: &NodeShared, at: usize) {
        for i in 0..s.len() {
            self.params[at * s.len() + i] = s.get(i);
        }
        self.off[at] = s.bypass.load(Ordering::Relaxed);
        self.ports[at] = s.port.load(Ordering::Relaxed);
    }
    pub fn get(&self, s: &NodeShared, at: Option<usize>, i: usize) -> f64 {
        at.map_or_else(|| s.get(i), |a| self.params[a * s.len() + i])
    }
    pub fn bypass(&self, s: &NodeShared, at: Option<usize>) -> bool {
        at.map_or_else(|| s.bypass.load(Ordering::Relaxed), |a| self.off[a])
    }
}

fn index(slot: u16, port: u8) -> usize {
    slot as usize * (LOOPS + 1) + port as usize
}

pub(super) struct Batch {
    steps: Vec<Step>,
    slots: Vec<Option<Box<Slot>>>,
    sum: Vec<f64>,
    // 出口ごとに 1 本。複数の枝が同じ信号を読む場合も 1 回だけコピーする。
    edges: Vec<(u16, u8)>,
    signals: Vec<Vec<f64>>,
    ends: Vec<usize>,
    last: Vec<bool>,
    boost: Vec<f32>,
    tuner: Vec<f64>,
    duck: Vec<f64>,
    device: Vec<f32>,
    channels: usize,
    pos: usize,
    n: usize,
    prime: bool,
    pub elapsed: Duration,
}

impl Batch {
    fn new(max: usize) -> Self {
        Self {
            steps: Vec::with_capacity(MAX_NODES * (LOOPS + 1)),
            slots: (0..SLOTS).map(|_| None).collect(),
            sum: vec![0.; max],
            edges: Vec::with_capacity(MAX_NODES * (LOOPS + 1)),
            signals: vec![vec![0.; max]; SLOTS * (LOOPS + 1)],
            ends: vec![0; max],
            last: vec![false; max],
            boost: vec![0.; max],
            tuner: vec![0.; max],
            duck: vec![0.; max],
            device: vec![0.; max * MAX_CHANNELS],
            channels: 0,
            pos: 0,
            n: 0,
            prime: true,
            elapsed: Duration::ZERO,
        }
    }

    fn take(&mut self, rig: &mut Rig, cut: usize) {
        self.steps.extend(rig.topo.steps.drain(cut..));
        for s in &self.steps {
            if s.stage == 0 {
                let i = s.slot as usize;
                self.slots[i] = rig.slots[i].take();
            }
        }
    }

    fn restore(&mut self, rig: &mut Rig) {
        for s in &self.steps {
            if s.stage == 0 {
                let i = s.slot as usize;
                rig.slots[i] = self.slots[i].take();
            }
        }
        rig.topo.steps.append(&mut self.steps);
    }

    pub fn run(&mut self) {
        self.device[..self.n * self.channels].fill(0.);
        self.process(self.pos, self.pos + self.n, false);
    }

    fn process(&mut self, start: usize, end: usize, discard: bool) {
        let mut pos = start;
        while pos < end {
            // 読み出しが過去の操作の境をまたぐなら、区間ごとにその時点の値で処理する。
            let at = (!self.prime).then(|| self.ends[pos] - 1);
            let n = at.map_or(end, |a| end.min(a + 1)) - pos;
            let offset = pos - start;
            let sum = &mut self.sum[..n];
            for step in &self.steps {
                if !self.prime {
                    sum.fill(0.);
                    for &(src, port) in &step.inputs {
                        let samples = match &self.slots[src as usize] {
                            Some(slot) => slot.out_buf(port),
                            None => &self.signals[index(src, port)][pos..pos + n],
                        };
                        for (a, b) in sum.iter_mut().zip(samples) {
                            *a += b;
                        }
                    }
                }
                let Some(slot) = &mut self.slots[step.slot as usize] else {
                    continue;
                };
                if matches!(slot.body, Body::Output(_)) {
                    let mut device =
                        Some((&mut self.device[offset * self.channels..], self.channels));
                    emit(
                        slot,
                        sum,
                        at,
                        &mut device,
                        &OutputBlock {
                            duck: &self.duck[offset..offset + n],
                            tuner: &self.tuner[pos..pos + n],
                            boost: self.boost[pos],
                            discard,
                            prime: self.prime,
                        },
                    );
                } else if !self.prime {
                    let last = at.is_some_and(|a| a + 1 == pos + n && self.last[a]);
                    run_effect(slot, step.stage, sum, at, last);
                }
            }
            pos += n;
        }
    }

    fn save(&mut self, rig: &Rig, delay: usize) {
        let end = self.pos + self.n;
        let range = self.pos..end;
        for &(src, port) in &self.edges {
            let data = &mut self.signals[index(src, port)][range.clone()];
            if let Some(s) = &rig.slots[src as usize] {
                data.copy_from_slice(&s.out_buf(port)[..self.n]);
            } else {
                data.fill(0.);
            }
        }
        for step in &self.steps {
            if step.stage == 0
                && let Some(s) = &mut self.slots[step.slot as usize]
            {
                s.history.save(&s.shared, end - 1);
            }
        }
        self.ends[range.clone()].fill(end);
        self.boost[range.clone()].fill(rig.boost.load());
        self.tuner[range].copy_from_slice(&rig.tuner_buf[..self.n]);
        self.pos = end;
        if end == delay {
            self.pos = 0;
            self.prime = false;
        }
    }
}

pub(super) struct Pipeline {
    worker: Worker,
    batch: Option<Box<Batch>>,
    delay: usize,
    cut: usize,
    next: usize,
    mask: u128,
}

impl Pipeline {
    pub fn new(
        rig: &Rig,
        delay: usize,
        init: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Result<Self, String> {
        let mut p = Self {
            worker: Worker::start(init)?,
            batch: Some(Box::new(Batch::new(rig.max_block))),
            delay: delay.min(rig.max_block),
            cut: 0,
            next: 0,
            mask: 0,
        };
        p.reset(&rig.topo, &rig.slots);
        Ok(p)
    }

    pub fn priming(&self) -> bool {
        self.batch.as_ref().is_some_and(|b| b.prime)
    }

    pub fn stalled(&self) -> bool {
        self.batch.is_none()
    }

    pub fn limit(&mut self, n: usize) -> usize {
        if self.delay == 0 {
            self.delay = n;
        }
        self.batch.as_ref().map_or(n, |b| n.min(self.delay - b.pos))
    }

    pub fn reset(&mut self, topo: &Topo, slots: &Slots) {
        self.mask = active(topo, slots);
        self.cut = split(topo, slots, self.mask, None);
        self.next = self.cut;
        let b = self.batch.as_mut().unwrap();
        b.pos = 0;
        b.prime = true;
        b.edges.clear();
        let mut front = [false; SLOTS];
        let mut saved = [false; SLOTS * (LOOPS + 1)];
        for step in &topo.steps[..self.cut] {
            front[step.slot as usize] = true;
        }
        for s in &topo.steps[self.cut..] {
            for &(src, port) in &s.inputs {
                let i = index(src, port);
                if front[src as usize] && !saved[i] {
                    saved[i] = true;
                    b.edges.push((src, port));
                }
            }
        }
    }

    pub fn reconsider(&mut self, topo: &Topo, slots: &Slots) -> bool {
        let mask = active(topo, slots);
        if mask != self.mask {
            self.mask = mask;
            self.next = split(topo, slots, mask, Some(self.cut));
        }
        self.next != self.cut
    }

    pub fn start(&mut self, rig: &mut Rig, n: usize, channels: usize) {
        let mut b = self.batch.take().unwrap();
        b.take(rig, self.cut);
        b.channels = channels;
        b.n = n;
        b.duck[..n].copy_from_slice(&rig.duck_buf[..n]);
        self.worker.dispatch(b);
    }

    pub fn finish(
        &mut self,
        rig: &mut Rig,
        out: Option<(&mut [f32], usize)>,
        m: &mut RigMeters,
        change: bool,
        last: bool,
    ) {
        let Some((mut b, wait)) = self.worker.collect() else {
            m.stalled = true;
            return;
        };
        m.wait_time = wait;
        m.helper_time = b.elapsed;
        if let Some((dest, _)) = out {
            for (d, s) in dest.iter_mut().zip(&b.device) {
                *d = (*d + *s).clamp(-1., 1.);
            }
        }
        b.last[b.pos + b.n - 1] = last;
        b.save(rig, self.delay);
        if change {
            // 旧配線の最後の入力も 1 度だけ処理してから部品を移す。絞り切ったので送り先には書かない。
            if !b.prime {
                b.process(b.pos, self.delay, true);
            }
            b.prime = false;
            b.process(0, b.pos, true);
        }
        b.restore(rig);
        self.batch = Some(b);
    }
}
