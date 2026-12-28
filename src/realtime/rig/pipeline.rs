//! 1 ブロック遅れの後半。配線の境界をまたぐ全出口と操作値を同じ位置に保存する。
//! 短い呼び出しが続いても、遅れは呼び出し回数によらず delay フレームである。

use super::{
    Body, LOOPS, MAX_CHANNELS, MAX_NODES, NodeShared, OutputBlock, Rig, RigMeters, SLOTS, Slot,
    Step, Topo, emit, run_effect, worker::Worker,
};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

type Slots = [Option<Box<Slot>>];

fn active(topo: &Topo, slots: &Slots) -> u128 {
    let mut mask = 0;
    for step in &topo.steps {
        if let Some(slot) = &slots[step.slot as usize]
            && slot.current_weight() > 0
            && !slot.shared.bypass.load(Ordering::Relaxed)
        {
            mask |= 1u128 << step.slot;
        }
    }
    mask
}

fn split(topo: &Topo, slots: &Slots, mask: u128, current: Option<usize>) -> usize {
    // 計算途中で制御スレッドが実測重みを更新しても total と front が食い違わないよう、1 回だけ写す。
    let mut weights = [0usize; SLOTS];
    for step in &topo.steps {
        let i = step.slot as usize;
        if mask & (1u128 << step.slot) != 0
            && let Some(slot) = &slots[i]
        {
            weights[i] = slot.current_weight();
        }
    }
    let cost = |s: &Step| weights[s.slot as usize];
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
    // 切り替え時だけ、旧配線の未処理区間を古い順に消化する。
    drain: Option<usize>,
    pub sent: Instant,
    pub wake: Duration,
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
            drain: None,
            sent: Instant::now(),
            wake: Duration::ZERO,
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
        if let Some(delay) = self.drain.take() {
            if !self.prime {
                self.process(self.pos, delay, true);
            }
            self.prime = false;
            self.process(0, self.pos, true);
            return;
        }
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

    /// 切り替え時だけ、次の呼び出しの先頭で旧後半の所有権を回収する。
    pub fn collect_change(&mut self, rig: &mut Rig, m: &mut RigMeters) -> bool {
        if self.batch.is_some() {
            return false;
        }
        let Some((mut b, wait)) = self.worker.collect() else {
            m.stalled = true;
            return false;
        };
        m.wait_time += wait;
        m.wake_time += b.wake;
        m.helper_time += b.elapsed;
        b.restore(rig);
        self.batch = Some(b);
        true
    }

    pub fn limit(&mut self, n: usize) -> usize {
        if self.delay == 0 {
            self.delay = n;
        }
        n.min(self.delay - self.batch.as_ref().map_or(0, |b| b.pos))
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
        m.wait_time += wait;
        m.wake_time += b.wake;
        m.helper_time += b.elapsed;
        if let Some((dest, _)) = out {
            for (d, s) in dest.iter_mut().zip(&b.device) {
                *d = (*d + *s).clamp(-1., 1.);
            }
        }
        b.last[b.pos + b.n - 1] = last;
        b.save(rig, self.delay);
        if change {
            // 絞り切ったら直ちに補助に渡し、次のコールバックまでの時間を使う。
            // 差し替えを済ませるまでは命令を取り出さない。
            // 回収前は後半の Slot が Rig にない。未収束の累計が一時的に減るのを防ぐ。
            for s in b.slots.iter().flatten() {
                if let Body::Effect(dsp) = &s.body {
                    m.amp_failures += dsp.failures();
                }
            }
            b.drain = Some(self.delay);
            self.worker.dispatch(b);
            return;
        }
        b.restore(rig);
        self.batch = Some(b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::{Missing, NodeDsp};
    use crate::realtime::TunerSink;
    use crate::realtime::rig::weights::{self, LoadStats};
    use std::sync::{Arc, mpsc};
    use vertfx_dsp::nam::NamProfile;

    fn step(slot: u16, stage: u8) -> Step {
        Step {
            slot,
            stage,
            inputs: vec![],
        }
    }

    fn effect_with_weight(weight: usize, dsp: impl NodeDsp + 'static) -> Box<Slot> {
        Slot::effect(
            Box::new(dsp),
            Arc::new(NodeShared::new(&[], false, -1, 0)),
            32,
            weight,
            None,
        )
    }

    fn effect_with_weight_and_stats(
        weight: usize,
        dsp: impl NodeDsp + 'static,
    ) -> (Box<Slot>, Arc<LoadStats>) {
        let stats = Arc::new(LoadStats::new(weight));
        let slot = Slot::effect(
            Box::new(dsp),
            Arc::new(NodeShared::new(&[], false, -1, 0)),
            32,
            weight,
            Some(stats.clone()),
        );
        (slot, stats)
    }

    fn rig_weighted(items: &[Option<usize>]) -> Rig {
        let mut slots: Vec<_> = (0..SLOTS).map(|_| None).collect();
        let mut topo = Topo::empty();
        for (i, item) in items.iter().enumerate() {
            slots[i] = Some(match item {
                None => Slot::switcher(Arc::new(NodeShared::new(&[1.; LOOPS], false, -1, 0)), 32),
                Some(w) => effect_with_weight(*w, Missing),
            });
            topo.steps.push(step(i as u16, 0));
        }
        Rig::new(
            slots,
            Box::new(topo),
            Arc::default(),
            None,
            Arc::default(),
            TunerSink {
                open: Arc::default(),
                tx: rtrb::RingBuffer::new(32).0,
            },
            32,
        )
        .0
    }

    fn table_weight(kind: &str) -> usize {
        if kind.starts_with("nam:") || kind.starts_with("nampack:") {
            weights::nam_profile_weight(NamProfile::WaveNetA2).weight
        } else {
            weights::base_weight(kind).unwrap_or_else(|| panic!("テスト用の未知機材: {kind}"))
        }
    }

    #[test]
    fn scene_cut_tracks_only_enabled_effects() {
        // stella(80), zendrive(35), dumbloid(55), nam(42), reverb(10), delay(2) に相当する固定値
        let mut r = rig_weighted(&[Some(80), Some(35), Some(55), Some(42), Some(10), Some(2)]);
        let off = |i: usize, v| {
            r.slots[i]
                .as_ref()
                .unwrap()
                .shared
                .bypass
                .store(v, Ordering::Relaxed);
        };
        off(0, true);
        let mut p = Pipeline::new(&r, 32, || Ok(())).unwrap();
        assert_eq!(p.cut, 3);
        r.slots[3].as_ref().unwrap().shared.load.store(1.);
        assert!(!p.reconsider(&r.topo, &r.slots));
        off(0, false);
        off(1, true);
        off(2, true);
        // シーン 2 から替える場合、境界を動かしても OFF の 2 台が移るだけである。
        assert!(!p.reconsider(&r.topo, &r.slots));
        assert_eq!(p.next, 3);
        p.reset(&r.topo, &r.slots);
        assert_eq!(p.cut, 1);
        off(0, true);
        off(1, false);
        off(2, false);
        assert!(p.reconsider(&r.topo, &r.slots));
        assert_eq!(p.next, 3);
        for i in 0..6 {
            off(i, true);
        }
        assert!(!p.reconsider(&r.topo, &r.slots));
        r.topo.steps.truncate(3);
        off(1, false);
        off(2, false);
        p.reset(&r.topo, &r.slots);
        assert_eq!(p.cut, 2, "Dumbloid 単独を後半に回す");
    }

    #[test]
    fn five_percent_does_not_move_the_cut() {
        // 35 + 5 + 20 + 20 + 20。境界を 1 から 2 へ動かすと重い側が 65 から 60 になる。
        let r = rig_weighted(&[Some(35), Some(5), Some(20), Some(20), Some(20)]);
        let mask = active(&r.topo, &r.slots);
        assert_eq!(split(&r.topo, &r.slots, mask, None), 2);
        assert_eq!(split(&r.topo, &r.slots, mask, Some(1)), 1);
    }

    /// BD-2 を軽く見積もると、NAM 2 台のうち前の 1 台まで主コアに載り、2 コアの偏りが大きくなる
    #[test]
    fn bd2_runs_apart_from_two_nams() {
        let r = rig_weighted(&[
            Some(table_weight("bd2")),
            Some(table_weight("nampack:x")),
            Some(table_weight("nam:y")),
        ]);
        let mask = active(&r.topo, &r.slots);
        assert_eq!(split(&r.topo, &r.slots, mask, None), 1);
        // BD-2 を後から ON にしたときも、NAM の間の境界に留まらない
        assert_eq!(split(&r.topo, &r.slots, mask, Some(2)), 1);
    }

    #[test]
    fn never_splits_between_switcher_stages() {
        let mut r = rig_weighted(&[Some(20), None, Some(20), Some(20), Some(20)]);
        r.topo.steps.insert(4, step(1, 1));
        let cut = split(&r.topo, &r.slots, active(&r.topo, &r.slots), None);
        assert!(matches!(cut, 1 | 5));
    }

    struct Probe<F>(F);

    impl<F: FnMut() + Send> NodeDsp for Probe<F> {
        fn set_param(&mut self, _: usize, _: f64) {}
        fn process(&mut self, _: &[f64], _: &mut [f64]) {
            (self.0)();
        }
    }

    impl Rig {
        /// 後半だけに試験用の処理を置き、実際の往復キューを通す。
        pub(crate) fn with_helper_probe(run: impl FnMut() + Send + 'static) -> Self {
            let mut r = rig_weighted(&[Some(2)]);
            r.slots[0] = Some(effect_with_weight(2, Probe(run)));
            r.enable_pipeline(32, || Ok(())).unwrap();
            r
        }
    }

    fn job(run: impl FnMut() + Send + 'static) -> Box<Batch> {
        let mut b = Box::new(Batch::new(32));
        b.slots[0] = Some(effect_with_weight(2, Probe(run)));
        b.steps.push(step(0, 0));
        b.prime = false;
        b.ends.fill(32);
        b.n = 32;
        b
    }

    #[test]
    fn panic_ends_the_wait() {
        let mut w = Worker::start(|| Ok(())).unwrap();
        w.dispatch(job(|| panic!("補助の異常終了を再現")));
        assert!(w.collect().is_none());
    }

    #[test]
    fn process_pause_does_not_disable_helper_or_hide_elapsed_time() {
        let (release, gate) = mpsc::channel();
        let mut w = Worker::start(|| Ok(())).unwrap();
        w.dispatch(job(move || gate.recv().unwrap()));
        // 待ちの途中で両スレッドを 150 ms 止め、主スレッドから先に再開する。
        let pause = Duration::from_millis(150);
        let mut calls = 0;
        let (_, waited) = w
            .collect_with_clock(|| {
                calls += 1;
                if calls == 3 {
                    release.send(()).unwrap();
                }
                Instant::now() + if calls == 1 { Duration::ZERO } else { pause }
            })
            .unwrap();
        assert!(waited >= pause);
        w.dispatch(job(|| {}));
        assert!(w.collect().is_some());
    }

    #[test]
    fn timeout_does_not_join_a_blocked_helper() {
        let (release, gate) = mpsc::channel::<()>();
        let (done, finished) = mpsc::channel();
        let mut w = Worker::start(|| Ok(())).unwrap();
        w.dispatch(job(move || {
            let _ = gate.recv();
        }));
        let start = Instant::now();
        std::thread::spawn(move || {
            assert!(w.collect().is_none());
            drop(w);
            done.send(start.elapsed()).unwrap();
        });
        let elapsed = finished.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(elapsed >= Duration::from_millis(100));
        drop(release);
    }

    #[test]
    fn drain_runs_on_helper_and_is_reclaimed_before_rewiring() {
        let mut r = rig_weighted(&[Some(35), Some(55)]);
        let (tx, rx) = mpsc::channel();
        r.slots[1] = Some(effect_with_weight(
            55,
            Probe(move || tx.send(std::thread::current().id()).unwrap()),
        ));
        r.enable_pipeline(32, || Ok(())).unwrap();
        r.duck = 0.;
        r.pending = Some(Box::new(Topo::empty()));
        assert!(!r.process(32, None).stalled);
        assert_ne!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            std::thread::current().id()
        );
        assert!(r.settle());
        assert!(r.topo.steps.is_empty());
        assert!(r.slots[1].is_some());
    }

    #[test]
    fn measured_weight_change_applies_only_on_toggle_or_reset() {
        let mut slots: Vec<_> = (0..SLOTS).map(|_| None).collect();
        let mut topo = Topo::empty();
        // 初期は 20 + 35 + 55 + 2。境界は 2（前半 55 / 後半 57）
        let (s0, stats0) = effect_with_weight_and_stats(20, Missing);
        let (s1, _stats1) = effect_with_weight_and_stats(35, Missing);
        let (s2, _stats2) = effect_with_weight_and_stats(55, Missing);
        let (s3, _stats3) = effect_with_weight_and_stats(2, Missing);
        slots[0] = Some(s0);
        slots[1] = Some(s1);
        slots[2] = Some(s2);
        slots[3] = Some(s3);
        for i in 0..4 {
            topo.steps.push(step(i, 0));
        }
        let r = Rig::new(
            slots,
            Box::new(topo),
            Arc::default(),
            None,
            Arc::default(),
            TunerSink {
                open: Arc::default(),
                tx: rtrb::RingBuffer::new(32).0,
            },
            32,
        )
        .0;
        let mut p = Pipeline::new(&r, 32, || Ok(())).unwrap();
        assert_eq!(p.cut, 2);

        // 実測重みが大きく変わっても、ON / OFF の mask が同じ間は境界を動かさない
        stats0.set_weight_for_test(95);
        assert!(!p.reconsider(&r.topo, &r.slots));
        assert_eq!(p.cut, 2);
        assert_eq!(p.next, 2);

        // ON / OFF（mask 変化）が起きたときに初めて新しい重みで境界が動く
        // ここでは delay(2) を OFF にしても ts808(95) + zendrive(35) vs dumbloid(55) なので境界が 1 に移る
        r.slots[3]
            .as_ref()
            .unwrap()
            .shared
            .bypass
            .store(true, Ordering::Relaxed);
        assert!(p.reconsider(&r.topo, &r.slots));
        assert_eq!(p.next, 1);

        // 配線・パッチの切り替え（reset）でも新しい重みで境界が決まる
        r.slots[3]
            .as_ref()
            .unwrap()
            .shared
            .bypass
            .store(false, Ordering::Relaxed);
        p.reset(&r.topo, &r.slots);
        assert_eq!(p.cut, 1);
    }
}
