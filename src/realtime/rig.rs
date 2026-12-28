//! 配線（グラフ）を音声スレッドで回す部分。
//!
//! 制御スレッド（`crate::control`）が部品を作り、処理の順番（`Topo`）を組み、命令の列（`Cmd`）で渡す。
//! 音声スレッドは命令を取り出して差し替えるだけで、ヒープを確保・解放しない。
//! 要らなくなった部品・順番は、ごみの列（`Trash`）で制御スレッドへ返して、そちらで解放する。
//!
//! 入力ノード（WAV の再生かインターフェースのチャンネル）・エフェクト・出力ノード（マスター・リミッター）を、
//! どれも同じ番号の並び（スロット）に置く。
//!
//! ループスイッチャーは、ループごとの SEND から出た音が外のペダルを通って RETURN に戻るので、
//! 1 回では計算できない。段（stage）に分け、外のペダルと交互に計算する（`Step`）。

mod pipeline;
pub mod weights;
mod worker;

use pipeline::{History, Pipeline};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;
use weights::{LoadStats, MIN_MEASURE_FRAMES, WARMUP_BLOCKS};

use vertfx_dsp::core::BASE_RATE;

use super::looper::LooperEngine;
use crate::assets::wav::Sample;
use crate::nodes::NodeDsp;
use crate::sync::AtomicF32;

/// 1 つのパッチに置けるノード（入出力を含む）の数の上限
pub const MAX_NODES: usize = 64;
/// 番号の場所の数。パッチを替えるときに、新旧の部品が同時に収まる分を持つ
pub const SLOTS: usize = MAX_NODES * 2;
/// ループスイッチャーのループの数
pub const LOOPS: usize = 4;
/// 命令・ごみの列の長さ
pub const QUEUE_LEN: usize = 1024;
/// インターフェースのチャンネル数の上限
pub const MAX_CHANNELS: usize = 32;
/// port の値: WAV（入力）・ブラウザ（出力）
pub const PORT_DEFAULT: i32 = -1;
/// ブラウザ出力のリングバッファの長さ（0.2 秒）
pub const BROWSER_RING: usize = 9600;
/// チューナーへ送る入力サンプル（どの入力ノード由来かを持ち、切替時に混ざるのを防ぐ）
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct TunerSample {
    pub slot: u16,
    pub value: f32,
}

/// チューナーの入力比較に使う平滑化エネルギーの時定数（秒）
const TUNER_ENV_SEC: f64 = 0.08;

/// チューナー入力のリングバッファの長さ（約 0.34 秒）
pub const TUNER_RING: usize = 16384;
/// バイパス・音量のなめらか化の時間
const XFADE_SEC: f64 = 0.01;
/// 配線の切り替えで出力を絞る時間
const DUCK_SEC: f64 = 0.005;
/// 再生・停止とループの継ぎ目のフェード時間
const PLAY_FADE_SEC: f64 = 0.005;
/// リミッターのしきい値（-1 dBFS）
const LIMIT: f64 = 0.891;
const LIMIT_RELEASE_SEC: f64 = 0.15;
/// インターフェースの入力をためておく量の上限（フレーム）。これを超えたら古い分を捨てて遅れを詰める
const INPUT_MAX_LAG: usize = 1024;

fn db_to_lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// WAV の入力ノードの再生の操作と状態
pub struct WavCtl {
    pub sample: AtomicUsize,
    /// 再生位置の移動要求（フレーム）。-1 は要求なし
    pub seek: AtomicI64,
    /// 今の再生位置（フレーム）
    pub position: AtomicU64,
}

impl WavCtl {
    fn new(sample: usize) -> Self {
        Self {
            sample: AtomicUsize::new(sample),
            seek: AtomicI64::new(-1),
            position: AtomicU64::new(0),
        }
    }
}

/// ノードの操作（制御スレッドが書き、音声スレッドがブロックごとに読む）と計測値
pub struct NodeShared {
    values: Vec<AtomicU64>,
    /// OFF。エフェクトは素通し、入力は無音（WAV はその位置で止まる）
    pub bypass: AtomicBool,
    /// 入出力の port（PORT_DEFAULT か、インターフェースのチャンネルの番号 0..）
    pub port: AtomicI32,
    pub wav: WavCtl,
    /// 処理時間の実時間に対する比（読んだら 0 に戻す最大値）
    pub load: AtomicF32,
    /// 入出力のピーク（読んだら 0 に戻す最大値）
    pub peak: AtomicF32,
    /// 出力のリミッターのゲイン（読んだら 1 に戻す最小値）
    pub limiter: AtomicF32,
}

impl NodeShared {
    pub fn new(values: &[f64], bypass: bool, port: i32, sample: usize) -> Self {
        Self {
            values: values.iter().map(|v| AtomicU64::new(v.to_bits())).collect(),
            bypass: AtomicBool::new(bypass),
            port: AtomicI32::new(port),
            wav: WavCtl::new(sample),
            load: AtomicF32::new(0.0),
            peak: AtomicF32::new(0.0),
            limiter: AtomicF32::new(1.0),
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

/// 入力ノードの状態（音声スレッドだけが触る）
struct InputRt {
    sample_idx: usize,
    pos: usize,
    /// ON / OFF の切り替えのフェード（0 = OFF、1 = ON）
    on_gain: f64,
    /// チューナー入力選択用の平滑化エネルギー（RMS²）
    tuner_env: f64,
}

/// 出力ノードの状態
struct OutputRt {
    master: f64,
    env: f64,
    /// ON / OFF の切り替えのフェード（0 = OFF、1 = ON）
    on_gain: f64,
    /// ブラウザへ配る音（port がブラウザのときだけ書く）
    browser: rtrb::Producer<f32>,
}

/// ループスイッチャーの状態。
///
/// 段 s（0..=LOOPS）で次を計算する:
/// - 段 0: IN に入った音を、通り道（chain）に置く
/// - 段 1..=LOOPS: ループ s の RETURN に戻った音と通り道を、ループ s の ON / OFF で混ぜる
/// - 段 0..LOOPS: 通り道を、ループ s+1 の SEND へ出す（OFF なら無音）
/// - 段 LOOPS: 通り道を OUT へ出す
///
/// ON / OFF の切り替えは XFADE_SEC で混ぜる。SEND で使った混ぜ具合（mix_buf）を、同じブロックの RETURN で使う
struct SwitcherRt {
    chain: Vec<f64>,
    send: [Vec<f64>; LOOPS],
    mix: [f64; LOOPS],
    mix_buf: [Vec<f64>; LOOPS],
}

enum Body {
    Effect(Box<dyn NodeDsp>),
    Input(InputRt),
    Output(OutputRt),
    Switcher(Box<SwitcherRt>),
    Looper(Box<LooperEngine>),
}

/// 置かれたノード 1 つ
pub struct Slot {
    body: Body,
    shared: Arc<NodeShared>,
    applied: Vec<f64>,
    weight: usize,
    load_stats: Option<Arc<LoadStats>>,
    warmup_blocks: u16,
    history: History,
    /// 0 = 効いている、1 = バイパス
    bypass_mix: f64,
    /// バイパスのフェードが途中で終わっても、元のブロック末尾まで内部状態を進める。
    finish_block: bool,
    out: Vec<f64>,
}

impl Slot {
    fn with(body: Body, shared: Arc<NodeShared>, max_block: usize) -> Box<Self> {
        let bypass_mix = if shared.bypass.load(Ordering::Relaxed) {
            1.0
        } else {
            0.0
        };
        let applied = vec![f64::NAN; shared.len()];
        let mut s = Box::new(Self {
            weight: 0,
            load_stats: None,
            warmup_blocks: WARMUP_BLOCKS,
            history: History::new(shared.len(), max_block),
            body,
            shared,
            applied,
            bypass_mix,
            finish_block: false,
            out: vec![0.0; max_block],
        });
        s.apply_params(None);
        s
    }

    pub fn effect(
        dsp: Box<dyn NodeDsp>,
        shared: Arc<NodeShared>,
        max_block: usize,
        base_weight: usize,
        load_stats: Option<Arc<LoadStats>>,
    ) -> Box<Self> {
        let mut slot = Self::with(Body::Effect(dsp), shared, max_block);
        slot.weight = base_weight;
        slot.load_stats = load_stats;
        slot
    }

    /// 境界計算で参照する現在の重み（実測器があれば最新値、無ければ作成時の値）
    pub(super) fn current_weight(&self) -> usize {
        self.load_stats
            .as_ref()
            .map_or(self.weight, |stats| stats.weight())
    }

    pub fn input(shared: Arc<NodeShared>, max_block: usize) -> Box<Self> {
        let sample_idx = shared.wav.sample.load(Ordering::Relaxed);
        let on_gain = power_target(&shared);
        Self::with(
            Body::Input(InputRt {
                sample_idx,
                pos: 0,
                on_gain,
                tuner_env: 0.0,
            }),
            shared,
            max_block,
        )
    }

    /// ループスイッチャー。ループの ON / OFF は shared の値（0..LOOPS 番）から読む
    pub fn switcher(shared: Arc<NodeShared>, max_block: usize) -> Box<Self> {
        let mix = std::array::from_fn(|l| if shared.get(l) >= 0.5 { 1.0 } else { 0.0 });
        Self::with(
            Body::Switcher(Box::new(SwitcherRt {
                chain: vec![0.0; max_block],
                send: std::array::from_fn(|_| vec![0.0; max_block]),
                mix,
                mix_buf: std::array::from_fn(|_| vec![0.0; max_block]),
            })),
            shared,
            max_block,
        )
    }

    /// ルーパー。音量は shared の 0 番（dB）から読む
    pub fn looper(engine: LooperEngine, shared: Arc<NodeShared>, max_block: usize) -> Box<Self> {
        Self::with(Body::Looper(Box::new(engine)), shared, max_block)
    }

    /// 出口 buf の音（0 は OUT。スイッチャーの 1..=LOOPS はループの SEND）
    fn out_buf(&self, buf: u8) -> &[f64] {
        match (&self.body, buf) {
            (_, 0) => &self.out,
            (Body::Switcher(sw), b) if (b as usize) <= LOOPS => &sw.send[b as usize - 1],
            _ => &[],
        }
    }

    /// browser はブラウザへ配る音を書く先（読む側は制御スレッドの配る係が持つ）
    pub fn output(
        shared: Arc<NodeShared>,
        browser: rtrb::Producer<f32>,
        max_block: usize,
    ) -> Box<Self> {
        let master = db_to_lin(shared.get(0));
        let on_gain = power_target(&shared);
        Self::with(
            Body::Output(OutputRt {
                master,
                env: 0.0,
                on_gain,
                browser,
            }),
            shared,
            max_block,
        )
    }

    fn apply_params(&mut self, at: Option<usize>) {
        let Body::Effect(dsp) = &mut self.body else {
            return;
        };
        for i in 0..self.applied.len() {
            let v = self.history.get(&self.shared, at, i);
            if self.applied[i] != v {
                self.applied[i] = v;
                dsp.set_param(i, v);
            }
        }
    }
}

/// 計算の 1 歩。ノード 1 つ分（ループスイッチャーは段ごとに分かれる）
pub struct Step {
    pub slot: u16,
    /// ループスイッチャーの段（0..=LOOPS）。他のノードは 0
    pub stage: u8,
    /// 足し合わせて入れる音（ノードの番号と、その出口の番号。出口は Slot::out_buf を見る）
    pub inputs: Vec<(u16, u8)>,
}

/// 処理の順番。出力ノードまでつながっているノード（出力ノード自身を含む）と入力ノードを、上流から順に並べたもの
pub struct Topo {
    pub steps: Vec<Step>,
}

impl Topo {
    pub fn empty() -> Self {
        Self { steps: Vec::new() }
    }
}

pub enum Cmd {
    /// 番号の場所にノードを置く（空いている場所に限る）
    Install(u16, Box<Slot>),
    /// 番号の場所のノードを外す
    Remove(u16),
    /// 処理の順番を差し替える（出力を一度絞ってから）
    Topo(Box<Topo>),
    /// 番号の場所の部品（DSP）と重み計測先を差し替える（出力を一度絞ってから）
    SwapDsp(u16, Box<dyn NodeDsp>, usize, Option<Arc<LoadStats>>),
}

pub enum Trash {
    Slot(Box<Slot>),
    Topo(Box<Topo>),
    Dsp(Box<dyn NodeDsp>),
    LoadStats(Arc<LoadStats>),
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

/// インターフェースの録音の受け口（チャンネルを交互に並べたもの）
pub struct Capture {
    pub ring: rtrb::Consumer<f32>,
    pub channels: usize,
}

/// チューナーへ渡す状態と入力音の送り口
pub struct TunerSink {
    pub open: Arc<AtomicBool>,
    pub tx: rtrb::Producer<TunerSample>,
}

/// ブロックごとの計測値（全体）
#[derive(Copy, Clone, Debug, Default)]
pub struct RigMeters {
    pub amp_failures: u64,
    pub input_underruns: u64,
    pub wake_time: std::time::Duration,
    pub helper_time: std::time::Duration,
    pub wait_time: std::time::Duration,
    pub stalled: bool,
}

struct PendingSwap {
    slot: u16,
    dsp: Box<dyn NodeDsp>,
    base_weight: usize,
    load_stats: Option<Arc<LoadStats>>,
}

pub struct Rig {
    pipeline: Option<Pipeline>,
    slots: Vec<Option<Box<Slot>>>,
    topo: Box<Topo>,
    pending: Option<Box<Topo>>,
    pending_swap: Option<PendingSwap>,
    cmd: rtrb::Consumer<Cmd>,
    trash: rtrb::Producer<Trash>,
    samples: Arc<Vec<Arc<Sample>>>,
    capture: Option<Capture>,
    /// 出力に掛ける音量ブースト（倍率。制御スレッドが書く）
    boost: Arc<AtomicF32>,
    /// チューナーが開いているか（開いている間は出力をミュートし、入力音を渡す）
    tuner: Arc<AtomicBool>,
    tuner_tx: rtrb::Producer<TunerSample>,
    tuner_buf: Vec<f64>,
    tuner_in: Vec<TunerSample>,
    tuner_gain: f64,
    tuner_env_coef: f64,
    tuner_last_slot: Option<u16>,
    /// 録音から取り出したこのブロックの入力（フレームごとにチャンネルが並ぶ）
    dev_in: Vec<f32>,
    dev_in_channels: usize,
    /// 最初の有効な録音ブロックで起動中の溜まりを落としたか
    capture_primed: bool,
    /// `Engine::render` が 1 コールバックで処理する残りのフレーム数（0 なら `n` を使う）
    capture_window: usize,
    sum: Vec<f64>,
    duck_buf: Vec<f64>,
    max_block: usize,
    duck: f64,
    duck_step: f64,
    play_fade_step: f64,
    play_fade_len: usize,
}

impl Rig {
    /// 制御スレッドで作る。slots は番号ごとのノード（SLOTS 個）。boost は出力に掛ける倍率
    pub fn new(
        slots: Vec<Option<Box<Slot>>>,
        topo: Box<Topo>,
        samples: Arc<Vec<Arc<Sample>>>,
        capture: Option<Capture>,
        boost: Arc<AtomicF32>,
        tuner: TunerSink,
        max_block: usize,
    ) -> (Self, Link) {
        assert_eq!(slots.len(), SLOTS);
        let (cmd_tx, cmd_rx) = rtrb::RingBuffer::new(QUEUE_LEN);
        let (trash_tx, trash_rx) = rtrb::RingBuffer::new(QUEUE_LEN);
        let fs = BASE_RATE as f64;
        let tuner_gain = if tuner.open.load(Ordering::Relaxed) {
            0.0
        } else {
            1.0
        };
        let rig = Self {
            pipeline: None,
            slots,
            topo,
            pending: None,
            pending_swap: None,
            cmd: cmd_rx,
            trash: trash_tx,
            samples,
            capture,
            boost,
            tuner: tuner.open,
            tuner_tx: tuner.tx,
            tuner_buf: vec![tuner_gain; max_block],
            tuner_in: vec![TunerSample::default(); max_block],
            tuner_gain,
            tuner_env_coef: (-1.0 / (TUNER_ENV_SEC * fs)).exp(),
            tuner_last_slot: None,
            dev_in: vec![0.0; max_block * MAX_CHANNELS],
            dev_in_channels: 0,
            capture_primed: false,
            capture_window: 0,
            sum: vec![0.0; max_block],
            duck_buf: vec![1.0; max_block],
            max_block,
            duck: 1.0,
            duck_step: 1.0 / (DUCK_SEC * fs),
            play_fade_step: 1.0 / (PLAY_FADE_SEC * fs),
            play_fade_len: (PLAY_FADE_SEC * fs) as usize,
        };
        (
            rig,
            Link {
                cmd: cmd_tx,
                trash: trash_rx,
            },
        )
    }

    pub(crate) fn enable_pipeline(
        &mut self,
        block: usize,
        init: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Result<(), String> {
        self.pipeline = Some(Pipeline::new(self, block, init)?);
        Ok(())
    }

    pub(crate) fn block_limit(&mut self, n: usize) -> usize {
        let n = n.min(self.max_block);
        self.pipeline.as_mut().map_or(n, |p| p.limit(n))
    }

    pub fn max_block(&self) -> usize {
        self.max_block
    }

    /// `Engine::render` が複数ブロックに分けて回す前に残りの要求フレーム数を伝える
    pub(crate) fn set_capture_window(&mut self, frames: usize) {
        self.capture_window = frames;
    }

    fn throw(&mut self, t: Trash) {
        // ごみの列が詰まっていたら、音声スレッドで解放しないよう手放す（制御スレッドが長く止まったときだけ起きる）
        if let Err(rtrb::PushError::Full(t)) = self.trash.push(t) {
            std::mem::forget(t);
        }
    }

    fn has_pending(&self) -> bool {
        self.pending.is_some() || self.pending_swap.is_some()
    }

    /// 命令を取り出して反映する。順番・部品の差し替えを待っている間は、後ろの命令を取り出さない
    fn take_commands(&mut self) {
        while !self.has_pending() {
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
                Cmd::SwapDsp(i, dsp, base_weight, load_stats) => {
                    self.pending_swap = Some(PendingSwap {
                        slot: i,
                        dsp,
                        base_weight,
                        load_stats,
                    });
                }
            }
        }
    }

    fn apply_change(&mut self) {
        if let Some(swap) = self.pending_swap.take() {
            let (discarded, discarded_stats) = match self
                .slots
                .get_mut(swap.slot as usize)
                .and_then(Option::as_mut)
            {
                Some(slot) => {
                    let old = match &mut slot.body {
                        Body::Effect(old_dsp) => std::mem::replace(old_dsp, swap.dsp),
                        _ => swap.dsp,
                    };
                    slot.weight = swap.base_weight;
                    let old_stats = std::mem::replace(&mut slot.load_stats, swap.load_stats);
                    slot.warmup_blocks = WARMUP_BLOCKS;
                    slot.applied.fill(f64::NAN);
                    slot.apply_params(None);
                    (old, old_stats)
                }
                None => (swap.dsp, swap.load_stats),
            };
            self.throw(Trash::Dsp(discarded));
            if let Some(stats) = discarded_stats {
                self.throw(Trash::LoadStats(stats));
            }
        }
        if let Some(t) = self.pending.take() {
            let old = std::mem::replace(&mut self.topo, t);
            self.throw(Trash::Topo(old));
        }
        if let Some(p) = self.pipeline.as_mut() {
            p.reset(&self.topo, &self.slots);
        }
    }

    fn collect_change(&mut self, m: &mut RigMeters) {
        if let Some(mut pipeline) = self.pipeline.take() {
            let change = pipeline.collect_change(self, m);
            self.pipeline = Some(pipeline);
            if change {
                self.apply_change();
            }
        }
    }

    /// 音を作っていない間に、たまった命令を絞りを待たずに反映する。
    /// 呼ばないと、聴いている人がいない間の配線やパッチの切り替えで命令の列が詰まる
    pub fn settle(&mut self) -> bool {
        let mut m = RigMeters::default();
        self.collect_change(&mut m);
        if m.stalled {
            return false;
        }
        loop {
            self.take_commands();
            if !self.has_pending() {
                return true;
            }
            self.apply_change();
        }
    }

    /// n フレームを処理する。dev_out はインターフェースへ出す音（フレームごとにチャンネルが並ぶ）で、
    /// 出力ノードの音を足し込む（呼ぶ側で 0 にしておく）。ヒープを確保しない
    pub fn process(&mut self, n: usize, dev_out: Option<(&mut [f32], usize)>) -> RigMeters {
        self.process_part(n, dev_out, true)
    }

    /// 2 コアの遅延バッファの端で分割しても、1 コアと同じ位置でブロックを終える。
    pub(crate) fn process_part(
        &mut self,
        n: usize,
        dev_out: Option<(&mut [f32], usize)>,
        last: bool,
    ) -> RigMeters {
        assert!(n <= self.max_block);
        let mut m = RigMeters::default();
        self.collect_change(&mut m);
        if m.stalled {
            return m;
        }
        self.take_commands();
        m.input_underruns = self.read_capture(n);

        // 配線の切り替えで絞る量
        let mut pipeline = self.pipeline.take();
        let repartition = pipeline
            .as_mut()
            .is_some_and(|p| p.reconsider(&self.topo, &self.slots));
        let duck_target = if self.has_pending() || repartition {
            0.0
        } else if pipeline.as_ref().is_some_and(Pipeline::priming) {
            // 新しい境界に音をためている間は、無音のまま絞りを戻さない。
            self.duck
        } else {
            1.0
        };
        for d in &mut self.duck_buf[..n] {
            self.duck = step_toward(self.duck, duck_target, self.duck_step);
            *d = self.duck;
        }
        let mut dev_out = dev_out;
        let channels = dev_out.as_ref().map_or(0, |(_, ch)| *ch);
        if let Some(p) = pipeline.as_mut() {
            p.start(self, n, channels);
        }
        // チューナーで絞る量（開閉時はノイズを防ぐためフェードする）
        let tuner_open = self.tuner.load(Ordering::Relaxed);
        let tuner_target = if tuner_open { 0.0 } else { 1.0 };
        for t in &mut self.tuner_buf[..n] {
            self.tuner_gain = step_toward(self.tuner_gain, tuner_target, self.play_fade_step);
            *t = self.tuner_gain;
        }
        let mut tuner_best_energy = -1.0f64;
        let mut tuner_best_slot: Option<u16> = None;

        for k in 0..self.topo.steps.len() {
            let step = &self.topo.steps[k];
            let slot_id = step.slot;
            let i = slot_id as usize;
            sum_into(&mut self.sum[..n], &step.inputs, &self.slots);
            let Some(slot) = self.slots[i].as_mut() else {
                continue;
            };
            match &mut slot.body {
                Body::Input(rt) => {
                    let port = slot.shared.port.load(Ordering::Relaxed);
                    let gain = db_to_lin(slot.shared.get(0));
                    let target = power_target(&slot.shared);
                    let out = &mut slot.out[..n];
                    if port < 0 {
                        play_wav(
                            rt,
                            &slot.shared.wav,
                            &self.samples,
                            out,
                            target,
                            self.play_fade_step,
                            self.play_fade_len,
                        );
                    } else if (port as usize) < self.dev_in_channels {
                        let ch = self.dev_in_channels;
                        for (j, o) in out.iter_mut().enumerate() {
                            rt.on_gain = step_toward(rt.on_gain, target, self.play_fade_step);
                            *o = self.dev_in[j * ch + port as usize] as f64 * rt.on_gain;
                        }
                    } else {
                        out.fill(0.0);
                    }
                    let mut peak = 0f64;
                    let is_on = !slot.shared.bypass.load(Ordering::Relaxed);
                    let mut env = rt.tuner_env;
                    for o in out.iter_mut() {
                        *o *= gain;
                        peak = peak.max(o.abs());
                        let e = *o * *o;
                        env = e + (env - e) * self.tuner_env_coef;
                    }
                    rt.tuner_env = if is_on { env } else { 0.0 };
                    slot.shared.peak.fetch_max(peak as f32);
                    if tuner_open && is_on {
                        // 音量が近い入力同士で頻繁に切り替わらないよう、直前の入力に余裕を持たせる
                        let score = if self.tuner_last_slot == Some(slot_id) {
                            rt.tuner_env * 1.4
                        } else {
                            rt.tuner_env
                        };
                        if score > tuner_best_energy {
                            tuner_best_energy = score;
                            tuner_best_slot = Some(slot_id);
                            for (d, &s) in self.tuner_in[..n].iter_mut().zip(out.iter()) {
                                *d = TunerSample {
                                    slot: slot_id,
                                    value: s as f32,
                                };
                            }
                        }
                    }
                }
                Body::Output(_) => {
                    emit(
                        slot,
                        &self.sum[..n],
                        None,
                        &mut dev_out,
                        &OutputBlock {
                            duck: &self.duck_buf[..n],
                            tuner: &self.tuner_buf[..n],
                            boost: self.boost.load(),
                            discard: false,
                            prime: false,
                        },
                    );
                }
                _ => run_effect(slot, step.stage, &self.sum[..n], None, last),
            }
        }
        if let Some(p) = pipeline.as_mut() {
            let change = last && self.duck <= 0.0 && (self.has_pending() || repartition);
            p.finish(self, dev_out, &mut m, change, last);
            if m.stalled {
                self.pipeline = pipeline;
                return m;
            }
        }
        self.pipeline = pipeline;
        for s in self.slots.iter().flatten() {
            if let Body::Effect(dsp) = &s.body {
                m.amp_failures += dsp.failures();
            }
        }

        if tuner_open {
            self.tuner_last_slot = tuner_best_slot;
            if tuner_best_slot.is_some() {
                let k = n.min(self.tuner_tx.slots());
                if let Ok(mut c) = self.tuner_tx.write_chunk(k) {
                    let (a, b) = c.as_mut_slices();
                    for (d, &s) in a.iter_mut().chain(b.iter_mut()).zip(&self.tuner_in[..k]) {
                        *d = s;
                    }
                    c.commit_all();
                }
            }
        } else {
            self.tuner_last_slot = None;
        }

        // 絞りきったら順番や部品を差し替える（次のブロックから戻していく）
        if self.pipeline.is_none() && last && self.duck <= 0.0 && self.has_pending() {
            self.apply_change();
        }
        m
    }

    /// インターフェースの録音から n フレーム取り出す。足りなかったサンプル数を返す
    fn read_capture(&mut self, n: usize) -> u64 {
        let Some(cap) = self.capture.as_mut() else {
            self.dev_in_channels = 0;
            return 0;
        };
        let ch = cap.channels.clamp(1, MAX_CHANNELS);
        self.dev_in_channels = ch;
        let window = self.capture_window.max(n);
        self.capture_window = self.capture_window.saturating_sub(n);

        let want = n * ch;
        let keep_base = window * ch;
        let avail = cap.ring.slots() / ch * ch;
        // コールバック同士のわずかな位相ずれを吸収するだけの余裕を残し、起動中の溜まりや遅延増大は捨てる
        let target_lag = n.clamp(64, 256) * ch;
        let max_lag = (n * 3).clamp(256, INPUT_MAX_LAG) * ch;
        let should_trim = if !self.capture_primed {
            if avail >= keep_base {
                self.capture_primed = true;
            }
            avail > keep_base + target_lag
        } else {
            avail > keep_base + max_lag
        };
        if should_trim {
            let drop = (avail - keep_base - target_lag) / ch * ch;
            if let Ok(c) = cap.ring.read_chunk(drop) {
                c.commit_all();
            }
        }
        let take = (cap.ring.slots() / ch * ch).min(want);
        let mut k = 0;
        if let Ok(c) = cap.ring.read_chunk(take) {
            let (a, b) = c.as_slices();
            for v in a.iter().chain(b) {
                self.dev_in[k] = *v;
                k += 1;
            }
            c.commit_all();
        }
        self.dev_in[k..want].fill(0.0);
        ((want - k) / ch) as u64
    }
}

fn run_effect(slot: &mut Slot, stage: u8, sum: &[f64], at: Option<usize>, last: bool) {
    let n = sum.len();
    let fs = BASE_RATE as f64;
    let ramp_step = 1.0 / (XFADE_SEC * fs);
    if let Body::Switcher(sw) = &mut slot.body {
        run_switcher(
            sw,
            &slot.history,
            &slot.shared,
            at,
            stage as usize,
            sum,
            &mut slot.out[..n],
        );
        return;
    }
    if let Body::Looper(lp) = &mut slot.body {
        let level = db_to_lin(slot.history.get(&slot.shared, at, 0));
        lp.process(sum, &mut slot.out[..n], level);
        return;
    }
    if matches!(slot.body, Body::Effect(_)) {
        slot.apply_params(at);
        let target = if slot.history.bypass(&slot.shared, at) {
            1.0
        } else {
            0.0
        };
        if !slot.finish_block && slot.bypass_mix >= 1.0 && target >= 1.0 {
            // OFF の間は計算しない
            slot.out[..n].copy_from_slice(sum);
            return;
        }
        let Body::Effect(dsp) = &mut slot.body else {
            unreachable!()
        };
        slot.finish_block = !last;
        // バイパス遷移中や端数ブロック・作成直後・無音は実測上書きの統計を汚さないよう記録しない。
        let steady_on = slot.bypass_mix <= 0.0 && target <= 0.0 && n >= MIN_MEASURE_FRAMES;
        let input_peak = if steady_on {
            sum.iter().fold(0.0f64, |acc, &x| acc.max(x.abs()))
        } else {
            0.0
        };
        let t0 = Instant::now();
        dsp.process(sum, &mut slot.out[..n]);
        let load = t0.elapsed().as_secs_f64() * fs / n.max(1) as f64;
        slot.shared.load.fetch_max(load as f32);
        if steady_on && input_peak >= weights::MIN_SIGNAL_PEAK {
            if slot.warmup_blocks > 0 {
                slot.warmup_blocks -= 1;
            } else if let Some(stats) = &slot.load_stats {
                stats.record(load, n, input_peak);
            }
        }
        if slot.bypass_mix > 0.0 || target > 0.0 {
            for (j, &x) in sum.iter().enumerate() {
                slot.bypass_mix = step_toward(slot.bypass_mix, target, ramp_step);
                slot.out[j] = slot.out[j] * (1.0 - slot.bypass_mix) + x * slot.bypass_mix;
            }
        }
    }
}

struct OutputBlock<'a> {
    duck: &'a [f64],
    tuner: &'a [f64],
    boost: f32,
    discard: bool,
    prime: bool,
}

fn emit(
    slot: &mut Slot,
    sum: &[f64],
    at: Option<usize>,
    dev_out: &mut Option<(&mut [f32], usize)>,
    block: &OutputBlock<'_>,
) {
    let n = sum.len();
    let fs = BASE_RATE as f64;
    let master_coef = (-1.0 / (0.02 * fs)).exp();
    let release = (-1.0 / (LIMIT_RELEASE_SEC * fs)).exp();
    let fade_step = 1.0 / (PLAY_FADE_SEC * fs);
    let Body::Output(rt) = &mut slot.body else {
        unreachable!()
    };
    let port = at.map_or_else(
        || slot.shared.port.load(Ordering::Relaxed),
        |i| slot.history.ports[i],
    );
    if block.prime {
        slot.out[..n].fill(0.0);
    } else {
        let master_target =
            db_to_lin(slot.history.get(&slot.shared, at, 0)) * f64::from(block.boost);
        let on_target = if slot.history.bypass(&slot.shared, at) {
            0.0
        } else {
            1.0
        };
        let mut peak = 0f32;
        let mut lim = 1f32;
        for (j, &input) in sum.iter().enumerate() {
            rt.master = master_target + (rt.master - master_target) * master_coef;
            rt.on_gain = step_toward(rt.on_gain, on_target, fade_step);
            let x = input * rt.master * rt.on_gain;
            // ピークのエンベロープ（即座に上がり、ゆっくり下がる）でゲインを決める
            rt.env = x.abs().max(rt.env * release);
            let g = if rt.env > LIMIT { LIMIT / rt.env } else { 1.0 };
            let y = (x * g * block.duck[j] * block.tuner[j]).clamp(-1.0, 1.0);
            lim = lim.min(g as f32);
            peak = peak.max(y.abs() as f32);
            slot.out[j] = y;
        }
        slot.shared.peak.fetch_max(peak);
        if lim < slot.shared.limiter.load() {
            slot.shared.limiter.store(lim);
        }
    }
    if block.discard {
        return;
    }
    if port < 0 {
        // ブラウザへ。配る係が遅れていっぱいなら捨てる
        let k = n.min(rt.browser.slots());
        if let Ok(mut c) = rt.browser.write_chunk(k) {
            let (a, b) = c.as_mut_slices();
            for (d, s) in a.iter_mut().chain(b.iter_mut()).zip(&slot.out[..k]) {
                *d = *s as f32;
            }
            c.commit_all();
        }
    } else if let Some((buf, ch)) = dev_out.as_mut()
        && (port as usize) < *ch
    {
        let ch = *ch;
        for j in 0..n {
            let d = &mut buf[j * ch + port as usize];
            *d = (*d + slot.out[j] as f32).clamp(-1.0, 1.0);
        }
    }
}

/// 入出力ノードの ON / OFF のフェードの行き先
fn power_target(shared: &NodeShared) -> f64 {
    if shared.bypass.load(Ordering::Relaxed) {
        0.0
    } else {
        1.0
    }
}

/// WAV の音源をループ再生して out に書く（入力のゲインは呼ぶ側で掛ける）
fn play_wav(
    rt: &mut InputRt,
    ctl: &WavCtl,
    samples: &[Arc<Sample>],
    out: &mut [f64],
    target: f64,
    fade_step: f64,
    fade_len: usize,
) {
    let idx = ctl.sample.load(Ordering::Relaxed);
    if idx != rt.sample_idx {
        rt.sample_idx = idx;
        rt.pos = 0;
    }
    let seek = ctl.seek.swap(-1, Ordering::Relaxed);
    let Some(sample) = samples.get(rt.sample_idx).filter(|s| !s.frames.is_empty()) else {
        out.fill(0.0);
        return;
    };
    let frames = &sample.frames;
    let last = frames.len() - 1;
    if seek >= 0 {
        rt.pos = (seek as usize).min(last);
    }
    for x in out.iter_mut() {
        rt.on_gain = step_toward(rt.on_gain, target, fade_step);
        if rt.on_gain > 0.0 {
            // ループの継ぎ目でプツッと鳴らないよう、端の数ミリ秒をフェードする
            let edge = rt.pos.min(last - rt.pos);
            let edge_gain = if edge < fade_len {
                edge as f64 / fade_len as f64
            } else {
                1.0
            };
            *x = frames[rt.pos] as f64 * rt.on_gain * edge_gain;
            rt.pos = if rt.pos >= last { 0 } else { rt.pos + 1 };
        } else {
            *x = 0.0;
        }
    }
    ctl.position.store(rt.pos as u64, Ordering::Relaxed);
}

fn sum_into(sum: &mut [f64], from: &[(u16, u8)], slots: &[Option<Box<Slot>>]) {
    sum.fill(0.0);
    for &(s, buf) in from {
        let Some(slot) = slots[s as usize].as_ref() else {
            continue;
        };
        for (a, b) in sum.iter_mut().zip(slot.out_buf(buf)) {
            *a += b;
        }
    }
}

/// ループスイッチャーの段 stage を計算する（SwitcherRt の説明のとおり）。input はその段に入る音
fn run_switcher(
    sw: &mut SwitcherRt,
    history: &History,
    shared: &NodeShared,
    at: Option<usize>,
    stage: usize,
    input: &[f64],
    out: &mut [f64],
) {
    let n = input.len();
    let ramp_step = 1.0 / (XFADE_SEC * BASE_RATE as f64);
    if stage == 0 {
        sw.chain[..n].copy_from_slice(input);
    } else {
        // ループ stage の RETURN
        let mix = &sw.mix_buf[stage - 1][..n];
        for ((c, &r), &m) in sw.chain[..n].iter_mut().zip(input).zip(mix) {
            *c = *c * (1.0 - m) + r * m;
        }
    }
    if stage < LOOPS {
        // ループ stage + 1 の SEND
        let target = if history.get(shared, at, stage) >= 0.5 {
            1.0
        } else {
            0.0
        };
        let mut m = sw.mix[stage];
        for j in 0..n {
            m = step_toward(m, target, ramp_step);
            sw.mix_buf[stage][j] = m;
            sw.send[stage][j] = sw.chain[j] * m;
        }
        sw.mix[stage] = m;
    } else {
        out[..n].copy_from_slice(&sw.chain[..n]);
    }
}

fn step_toward(cur: f64, target: f64, step: f64) -> f64 {
    if cur < target {
        (cur + step).min(target)
    } else {
        (cur - step).max(target)
    }
}
