//! チューナーの音程解析ループ（音声スレッドの外の専用スレッドで動く）。

use std::sync::Weak;
use std::time::{Duration, Instant};

use serde_json::json;
use vertfx_dsp::core::BASE_RATE;
use vertfx_dsp::tuner::Tuner;

use super::App;

/// チューナー表示中の更新間隔（25Hz）
const OPEN_INTERVAL: Duration = Duration::from_millis(40);
/// チューナーを閉じている間の確認間隔
const IDLE_INTERVAL: Duration = Duration::from_millis(100);
/// 音声スレッドから入力音が届かないまま「音なし」に戻すまでの時間
const STALE_TIMEOUT: Duration = Duration::from_millis(250);

pub(super) fn run(app: &Weak<App>) {
    let mut tuner = Tuner::new(f64::from(BASE_RATE));
    let window = tuner.window_samples();
    let mut buf = Vec::with_capacity(window * 2);
    let mut was_open = false;
    let mut last_signal = Instant::now();
    let mut last_sent_detected: Option<bool> = None;

    loop {
        let Some(app) = app.upgrade() else {
            return;
        };
        let graph = &app.shared.graph;
        if !graph.tuner_open() {
            if was_open {
                was_open = false;
                last_sent_detected = None;
                buf.clear();
                tuner.reset();
            }
            // 閉じている間に溜まった古い音を捨てる
            buf.clear();
            let _ = graph.take_tuner_samples(&mut buf);
            buf.clear();
            drop(app);
            std::thread::sleep(IDLE_INTERVAL);
            continue;
        }

        if !was_open {
            was_open = true;
            last_sent_detected = None;
            buf.clear();
            tuner.reset();
            last_signal = Instant::now();
        }

        let got = graph.take_tuner_samples(&mut buf);
        if got > 0 {
            last_signal = Instant::now();
        } else if last_signal.elapsed() >= STALE_TIMEOUT {
            buf.clear();
            tuner.reset();
        }
        if buf.len() > window {
            let drop_n = buf.len() - window;
            buf.drain(..drop_n);
        }

        let pitch = tuner.detect(&buf);
        if app.events_tx.receiver_count() > 0 {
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
                    last_sent_detected = Some(true);
                }
                None if last_sent_detected != Some(false) => {
                    let _ = app
                        .events_tx
                        .send(json!({"t": "tuner", "detected": false}).to_string());
                    last_sent_detected = Some(false);
                }
                None => {}
            }
        }
        drop(app);
        std::thread::sleep(OPEN_INTERVAL);
    }
}
