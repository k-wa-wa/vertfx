//! チューナーの音程解析ループ（音声スレッドの外の専用スレッドで動く）。

use std::sync::Weak;
use std::time::{Duration, Instant};

use serde_json::json;
use vertfx_dsp::core::BASE_RATE;
use vertfx_dsp::tuner::Tuner;

use super::App;
use crate::realtime::rig::TunerSample;

/// チューナー表示中の更新間隔（25Hz）
const OPEN_INTERVAL: Duration = Duration::from_millis(40);
/// チューナーを閉じている間の確認間隔
const IDLE_INTERVAL: Duration = Duration::from_millis(100);
/// 音声スレッドから入力音が届かないまま「音なし」に戻すまでの時間
const STALE_TIMEOUT: Duration = Duration::from_millis(250);

struct WorkerState {
    tuner: Tuner,
    window: usize,
    raw: Vec<TunerSample>,
    buf: Vec<f32>,
    was_open: bool,
    last_signal: Instant,
    last_sent_detected: Option<bool>,
    last_slot: Option<u16>,
}

impl WorkerState {
    fn new(now: Instant) -> Self {
        let tuner = Tuner::new(f64::from(BASE_RATE));
        let window = tuner.window_samples();
        Self {
            tuner,
            window,
            raw: Vec::with_capacity(window),
            buf: Vec::with_capacity(window * 2),
            was_open: false,
            last_signal: now,
            last_sent_detected: None,
            last_slot: None,
        }
    }

    fn clear_audio(&mut self) {
        self.buf.clear();
        self.last_slot = None;
        self.tuner.reset();
    }

    fn step(&mut self, app: &App, now: Instant) -> Duration {
        let graph = &app.shared.graph;
        if !graph.tuner_open() {
            if self.was_open {
                self.was_open = false;
                self.last_sent_detected = None;
                self.clear_audio();
            }
            // 閉じている間に溜まった古い音を捨てる
            self.raw.clear();
            let _ = graph.take_tuner_samples(&mut self.raw);
            self.raw.clear();
            return IDLE_INTERVAL;
        }

        if !self.was_open {
            self.was_open = true;
            self.last_sent_detected = None;
            self.clear_audio();
            self.last_signal = now;
        }

        self.raw.clear();
        let got = graph.take_tuner_samples(&mut self.raw);
        if got > 0 {
            self.last_signal = now;
            for &s in &self.raw {
                // 入力ノードが切り替わったら、前の入力の波形を捨てて混ぜない
                if self.last_slot != Some(s.slot) {
                    self.buf.clear();
                    self.tuner.reset();
                    self.last_slot = Some(s.slot);
                }
                self.buf.push(s.value);
            }
        } else if now.saturating_duration_since(self.last_signal) >= STALE_TIMEOUT {
            self.clear_audio();
        }
        if self.buf.len() > self.window {
            let drop_n = self.buf.len() - self.window;
            self.buf.drain(..drop_n);
        }

        let pitch = self.tuner.detect(&self.buf);
        // 閉じる直前に解析し終わった古い結果を配らない
        if graph.tuner_open() && app.events_tx.receiver_count() > 0 {
            match pitch {
                Some(p) => {
                    let msg = json!({
                        "t": "tuner",
                        "detected": true,
                        "freq": p.freq,
                        "note": p.note,
                        "octave": p.octave,
                        "cents": p.cents,
                    });
                    let _ = app.events_tx.send(msg.to_string());
                    self.last_sent_detected = Some(true);
                }
                None if self.last_sent_detected != Some(false) => {
                    let _ = app
                        .events_tx
                        .send(json!({"t": "tuner", "detected": false}).to_string());
                    self.last_sent_detected = Some(false);
                }
                None => {}
            }
        }
        OPEN_INTERVAL
    }
}

pub(super) fn run(app: &Weak<App>) {
    let mut worker = WorkerState::new(Instant::now());
    loop {
        let Some(app) = app.upgrade() else {
            return;
        };
        let wait = worker.step(&app, Instant::now());
        drop(app);
        std::thread::sleep(wait);
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;
    use std::path::PathBuf;
    use std::sync::Arc;

    use serde_json::Value;

    use super::*;
    use crate::assets::wav::Sample;
    use crate::control::GraphStore;
    use crate::nodes::Resources;
    use crate::realtime::MAX_BLOCK;
    use crate::server::tests::test_app_with;

    fn sine_samples(freq: f64, len: usize, amp: f64) -> Vec<f32> {
        (0..len)
            .map(|i| (amp * (TAU * freq * i as f64 / f64::from(BASE_RATE)).sin()) as f32)
            .collect()
    }

    fn make_app(samples: Vec<Sample>) -> App {
        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
            nam_packs: vec![],
        });
        let samples = Arc::new(samples.into_iter().map(Arc::new).collect());
        let g = GraphStore::load(None, res, samples, MAX_BLOCK).unwrap();
        test_app_with(g)
    }

    fn drain_events(rx: &mut tokio::sync::broadcast::Receiver<String>) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok(s) = rx.try_recv() {
            out.push(serde_json::from_str(&s).unwrap());
        }
        out
    }

    #[test]
    fn emits_detected_pitch_deduplicates_silence_and_handles_stale_and_reopen() {
        let app = make_app(vec![Sample {
            name: "a2".into(),
            path: PathBuf::from("a2"),
            frames: sine_samples(110.0, 9600, 0.3),
            source_rate: BASE_RATE,
            source_channels: 1,
        }]);
        let mut rig = app.shared.graph.build_rig(None);
        let mut rx = app.events_tx.subscribe();
        let t0 = Instant::now();
        let mut worker = WorkerState::new(t0);

        // 閉じている間は何も送らず、待機間隔は IDLE_INTERVAL
        assert_eq!(worker.step(&app, t0), IDLE_INTERVAL);
        assert!(drain_events(&mut rx).is_empty());

        // 開いた直後の未検出は 1 回だけ送り、同じ未検出は連投しない
        app.shared.graph.set_tuner(true);
        assert_eq!(worker.step(&app, t0), OPEN_INTERVAL);
        assert_eq!(
            drain_events(&mut rx),
            vec![json!({"t": "tuner", "detected": false})]
        );
        assert_eq!(
            worker.step(&app, t0 + Duration::from_millis(40)),
            OPEN_INTERVAL
        );
        assert!(drain_events(&mut rx).is_empty());

        // 入力が ON になって波形が届くと音程イベントを配る
        app.shared.graph.set_bypass("n1", false).unwrap();
        for _ in 0..10 {
            rig.process(512, None);
        }
        worker.step(&app, t0 + Duration::from_millis(80));
        let evs = drain_events(&mut rx);
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0]["t"], "tuner");
        assert_eq!(evs[0]["detected"], true);
        assert_eq!(evs[0]["note"], "A");
        assert_eq!(evs[0]["octave"], 2);
        assert!(evs[0]["cents"].as_f64().unwrap().abs() < 1.5);

        // 入力が 250ms 途絶えると未検出へ戻る
        worker.step(&app, t0 + Duration::from_millis(340));
        assert_eq!(
            drain_events(&mut rx),
            vec![json!({"t": "tuner", "detected": false})]
        );

        // 閉じてから再び開いたときは古い波形を捨てて未検出から始める
        for _ in 0..10 {
            rig.process(512, None);
        }
        app.shared.graph.set_tuner(false);
        worker.step(&app, t0 + Duration::from_millis(400));
        assert!(drain_events(&mut rx).is_empty());
        app.shared.graph.set_tuner(true);
        worker.step(&app, t0 + Duration::from_millis(500));
        assert_eq!(
            drain_events(&mut rx),
            vec![json!({"t": "tuner", "detected": false})]
        );
    }

    #[test]
    fn switching_input_slot_clears_previous_waveform() {
        let app = make_app(vec![
            Sample {
                name: "b1".into(),
                path: PathBuf::from("b1"),
                frames: sine_samples(61.7354, 16000, 0.35),
                source_rate: BASE_RATE,
                source_channels: 1,
            },
            Sample {
                name: "e4".into(),
                path: PathBuf::from("e4"),
                frames: sine_samples(329.6276, 16000, 0.5),
                source_rate: BASE_RATE,
                source_channels: 1,
            },
        ]);
        let in2 = app.shared.graph.add_node("input", 0.0, 0.0).unwrap();
        app.shared.graph.set_sample(&in2, 1).unwrap();
        let mut rig = app.shared.graph.build_rig(None);
        let mut rx = app.events_tx.subscribe();
        let t0 = Instant::now();
        let mut worker = WorkerState::new(t0);

        app.shared.graph.set_tuner(true);
        app.shared.graph.set_bypass("n1", false).unwrap();
        for _ in 0..16 {
            rig.process(256, None);
        }
        worker.step(&app, t0);
        let evs = drain_events(&mut rx);
        assert_eq!(evs[0]["note"], "B");
        assert_eq!(evs[0]["octave"], 1);

        // 大きい別の入力（E4）を ON にすると古い B1 波形を捨てて E4 だけを使う
        app.shared.graph.set_bypass(&in2, false).unwrap();
        for _ in 0..64 {
            rig.process(256, None);
        }
        worker.step(&app, t0 + Duration::from_millis(40));
        let evs = drain_events(&mut rx);
        assert_eq!(evs[0]["note"], "E");
        assert_eq!(evs[0]["octave"], 4);
        assert!(evs[0]["cents"].as_f64().unwrap().abs() < 1.5);
    }
}
