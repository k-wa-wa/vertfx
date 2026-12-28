//! 音声エンジン: `GraphStore` と `Rig` をつなぐ。
//! `Engine::render` は音声スレッドから呼ばれる。ヒープ確保・ロック・I/O をしない。
//! 制御スレッドとは `Shared` の原子変数と、配線の命令の列だけでやりとりする。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vertfx_dsp::core::BASE_RATE;

use super::store::GraphStore;
use crate::realtime::rig::{Capture, Rig, RigMeters};
use crate::realtime::{AudioRtConfig, AudioRtStatus, Meters};

/// 制御スレッドと音声スレッドで共有する状態
pub struct Shared {
    /// 配線（ノード・ケーブル・つまみの値・音源）
    pub graph: GraphStore,
    pub meters: Meters,
    /// 音声スレッドのリアルタイム優先度・コア固定の設定
    pub rt_config: AudioRtConfig,
    /// エンジン構築時と状態配信だけが触る。音声処理中はロックしない。
    pub helper_error: Mutex<Option<String>>,
    /// 実行中に応答が途絶えた補助は、サービスを再起動するまで使わない。
    helper_disabled: AtomicBool,
    /// 音声出力スレッドのリアルタイム優先度・コア固定の適用結果
    pub audio_rt: AudioRtStatus,
    /// 音声入力（録音）スレッドのリアルタイム優先度・コア固定の適用結果
    pub audio_input_rt: AudioRtStatus,
}

impl Shared {
    pub fn new(graph: GraphStore) -> Self {
        Self::with_rt(graph, AudioRtConfig::default())
    }

    pub fn with_rt(graph: GraphStore, rt_config: AudioRtConfig) -> Self {
        Self {
            graph,
            meters: Meters::default(),
            rt_config,
            helper_error: Mutex::default(),
            helper_disabled: Default::default(),
            audio_rt: AudioRtStatus::default(),
            audio_input_rt: AudioRtStatus::default(),
        }
    }

    /// 旧エンジンを止めてから、新しい時計を起動する前に呼ぶ。
    /// 時計が別スレッドで配線を構築中に、同じ停止を再検知して開き直すのを防ぐ。
    pub(crate) fn disable_stalled_helper(&self) {
        if self.meters.helper_stalled.swap(false, Ordering::AcqRel) {
            self.helper_disabled.store(true, Ordering::Release);
        }
    }
}

pub struct Engine {
    shared: Arc<Shared>,
    rig: Rig,
}

impl Engine {
    /// 配線の部品を全部作る（回路モデルの空回しを含む）ので、音声スレッドを始める前に呼ぶ。
    /// capture はインターフェースの録音の受け口（インターフェースを使わないなら None）
    pub fn new(shared: Arc<Shared>, capture: Option<Capture>) -> Self {
        Self::with_block(shared, capture, 0)
    }

    /// デバイス既定（0）のときは最初の非空コールバックで遅れを確定する。
    pub fn with_block(shared: Arc<Shared>, capture: Option<Capture>, block: usize) -> Self {
        shared
            .graph
            .set_weight_block_size(block.min(crate::realtime::MAX_BLOCK));
        let rig = shared.graph.build_rig(capture);
        let mut engine = Self { shared, rig };
        if let Some(cpu) = engine.shared.rt_config.helper_cpu() {
            let cpu = cpu.to_owned();
            let config = engine.shared.rt_config.clone();
            engine.shared.meters.main_load.store(0.);
            engine.shared.meters.helper_load.store(0.);
            engine.shared.meters.wait_misses.store(0, Ordering::Relaxed);
            let result = if engine.shared.helper_disabled.load(Ordering::Acquire) {
                Err("補助スレッドの応答が途絶えたため、再起動まで補助を停止します。".into())
            } else {
                engine.enable_pipeline(block, move || config.setup_helper(&cpu))
            };
            if let Err(e) = &result {
                tracing::error!("2 コア化できないため 1 コアで処理する: {e}");
            }
            *engine.shared.helper_error.lock().unwrap() = result.err();
        }
        engine
    }

    /// 比較試験では権限を必要としない初期化を渡す。
    pub fn enable_pipeline(
        &mut self,
        block: usize,
        init: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Result<(), String> {
        self.rig.enable_pipeline(block, init)
    }

    /// 音を作らない間に、制御スレッドからの命令だけを反映する
    pub fn settle(&mut self) {
        if !self.rig.settle() {
            self.shared
                .meters
                .helper_stalled
                .store(true, Ordering::Release);
        }
    }

    /// n フレームを 48kHz で処理する。ブラウザ出力の音は各出力ノードのリングバッファへ書く。
    /// dev_out はインターフェースへ出す音（フレームごとに channels 個が並ぶ。呼ぶ側で 0 にしておく）
    pub fn render(&mut self, n: usize, dev_out: Option<(&mut [f32], usize)>) {
        self.render_timed(n, dev_out);
    }

    /// 比較測定用に、補助の起床・実処理・主スレッドの完了待ちを含む計測値を返す。
    pub fn render_timed(
        &mut self,
        n: usize,
        mut dev_out: Option<(&mut [f32], usize)>,
    ) -> RigMeters {
        let start = Instant::now();
        let mut total = RigMeters::default();
        self.rig.set_capture_window(n);
        let mut done = 0;
        while done < n {
            let max = self.rig.max_block();
            let remaining = (n - done).min(max - done % max);
            let k = self.rig.block_limit(remaining);
            let out = dev_out
                .as_mut()
                .map(|(buf, ch)| (&mut buf[done * *ch..(done + k) * *ch], *ch));
            let m = self.rig.process_part(k, out, k == remaining);
            let meters = &self.shared.meters;
            total.wait_time += m.wait_time;
            total.wake_time += m.wake_time;
            total.helper_time += m.helper_time;
            total.amp_failures = m.amp_failures;
            total.input_underruns += m.input_underruns;
            if m.stalled {
                meters.helper_stalled.store(true, Ordering::Release);
                total.stalled = true;
                return total;
            }
            meters.amp_failures.store(m.amp_failures, Ordering::Relaxed);
            meters
                .input_underruns
                .fetch_add(m.input_underruns, Ordering::Relaxed);
            done += k;
        }
        record_load(&self.shared.meters, n, start.elapsed(), &total);
        total
    }
}

fn record_load(meters: &Meters, n: usize, elapsed: Duration, total: &RigMeters) {
    let deadline = Duration::from_secs_f64(n.max(1) as f64 / BASE_RATE as f64);
    let main = elapsed.saturating_sub(total.wait_time);
    meters
        .main_load
        .fetch_max((main.as_secs_f64() / deadline.as_secs_f64()) as f32);
    meters
        .helper_load
        .fetch_max((total.helper_time.as_secs_f64() / deadline.as_secs_f64()) as f32);
    if main <= deadline && elapsed > deadline {
        meters.wait_misses.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
impl Engine {
    pub(crate) fn with_helper_probe(
        shared: Arc<Shared>,
        run: impl FnMut() + Send + 'static,
    ) -> Self {
        let mut engine = Self {
            shared,
            rig: Rig::with_helper_probe(run),
        };
        // 最初の 1 ブロックは後半にまだ入力がない。
        engine.render(32, None);
        engine
    }
}

#[cfg(test)]
#[test]
fn wait_misses_count_only_deadlines_crossed_while_waiting() {
    // 48 フレームで締め切りは 1 ms。実行環境に左右されないよう時間を指定する。
    let meters = Meters::default();
    let total = RigMeters {
        wait_time: Duration::from_micros(200),
        ..RigMeters::default()
    };
    for (elapsed, expected) in [(1000, 0), (1100, 1), (1200, 2), (1201, 2)] {
        record_load(&meters, 48, Duration::from_micros(elapsed), &total);
        assert_eq!(meters.wait_misses.load(Ordering::Relaxed), expected);
    }
}

#[cfg(test)]
#[test]
fn looper_recovers_after_real_helper_stall_and_resets_loop() {
    use crate::control::library::FootAction;
    use crate::control::{GraphStore, LiveOp};
    use crate::nodes::Resources;
    use crate::realtime::MAX_BLOCK;

    let res = Arc::new(Resources {
        nams: vec![],
        nam_packs: vec![],
        irs: vec![],
    });
    let g = GraphStore::load(None, res, Arc::new(vec![]), MAX_BLOCK).unwrap();
    let lp = g.add_node("looper", 0.0, 0.0).unwrap();
    g.connect("n1", &lp).unwrap();
    g.connect(&lp, "n2").unwrap();
    g.live_op(LiveOp::LooperMode { on: true }).unwrap();
    let cfg = AudioRtConfig::new(None, None, Some("0".into())).unwrap();
    let sh = Arc::new(Shared::with_rt(g, cfg));

    // 1. 補助スレッドを実際に panic させて応答停止を発生させる
    let mut stalled_engine = Engine::with_helper_probe(sh.clone(), || panic!("補助停止を再現"));
    stalled_engine.render(32, None);
    assert!(sh.meters.helper_stalled.load(Ordering::Acquire));

    // 2. 制御スレッドの実際の復帰手順で 1 コアへ作り直す
    drop(stalled_engine);
    sh.disable_stalled_helper();
    assert!(!sh.meters.helper_stalled.load(Ordering::Acquire));
    let mut recovered = Engine::with_block(sh.clone(), None, 32);
    assert!(sh.helper_error.lock().unwrap().is_some());
    assert_eq!(sh.meters.helper_load.load(), 0.0);

    // 3. 作り直しで録音領域は空に戻り、ルーパーモードは維持されたまま新しく録音・再生できる
    assert_eq!(sh.graph.live_view()["looper_mode"], serde_json::json!(true));
    let before = sh.graph.take_meters();
    assert_eq!(before[&lp]["looper"]["loop_len"].as_f64().unwrap(), 0.0);
    assert!(
        before[&lp]["looper"]["tracks"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let now = Instant::now();
    sh.graph
        .run_action(&FootAction::LooperRec, None, now)
        .unwrap();
    for _ in 0..10 {
        let mut buf = [0.0f32; 32];
        recovered.render(32, Some((&mut buf, 1)));
    }
    sh.graph
        .run_action(&FootAction::LooperRec, None, now)
        .unwrap();
    let mut buf = [0.0f32; 32];
    recovered.render(32, Some((&mut buf, 1)));
    let after = sh.graph.take_meters();
    assert!(after[&lp]["looper"]["loop_len"].as_f64().unwrap() > 0.0);
    assert_eq!(after[&lp]["looper"]["tracks"].as_array().unwrap().len(), 1);
}
