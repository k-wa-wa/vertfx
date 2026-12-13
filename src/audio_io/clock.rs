//! サーバーの時計（インターフェースなし）と、ブラウザ出力の配信。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::sync::broadcast;
use vertfx_dsp::core::BASE_RATE;

use crate::control::engine::{Engine, Shared};

/// ブラウザへ送る1フレームのサンプル数（10ms）
pub const FRAME_SAMPLES: usize = 480;

/// ブラウザ出力 1 つの 10ms 分の音
pub struct AudioPacket {
    /// 出力ノードの id
    pub out: String,
    pub bytes: Bytes,
}

pub type AudioTx = broadcast::Sender<Arc<AudioPacket>>;

/// ブラウザ出力のリングバッファから 480 サンプルずつ取り出して配る。聴いている人がいなくても読み捨てる
pub fn distribute(shared: &Shared, tx: &AudioTx) {
    let mut taps = shared.graph.taps();
    let listening = tx.receiver_count() > 0;
    for t in taps.iter_mut() {
        while t.ring.slots() >= FRAME_SAMPLES {
            let Ok(c) = t.ring.read_chunk(FRAME_SAMPLES) else {
                break;
            };
            if listening {
                let mut bytes = Vec::with_capacity(4 + FRAME_SAMPLES * 2);
                bytes.extend_from_slice(&t.seq.to_le_bytes());
                let (a, b) = c.as_slices();
                for s in a.iter().chain(b) {
                    let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
                let _ = tx.send(Arc::new(AudioPacket {
                    out: t.id.clone(),
                    bytes: Bytes::from(bytes),
                }));
            }
            c.commit_all();
            t.seq = t.seq.wrapping_add(1);
        }
    }
}

/// インターフェースなし: 実時間に合わせて 10ms ごとに音を作って配る
pub(super) fn clock_loop(shared: &Arc<Shared>, tx: &AudioTx, stop: &AtomicBool) {
    let mut engine = Engine::new(shared.clone(), None);
    let frame_dur = Duration::from_secs_f64(FRAME_SAMPLES as f64 / BASE_RATE as f64);
    let mut deadline = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        if tx.receiver_count() == 0 {
            // 聴いている人がいなければ DSP を回さない（出せる先が無い）
            std::thread::sleep(Duration::from_millis(20));
            deadline = Instant::now();
            continue;
        }
        let t0 = Instant::now();
        engine.render(FRAME_SAMPLES, None);
        let load = t0.elapsed().as_secs_f32() / frame_dur.as_secs_f32();
        shared.meters.dsp_load.fetch_max(load);
        distribute(shared, tx);

        deadline += frame_dur;
        let now = Instant::now();
        if deadline > now {
            std::thread::sleep(deadline - now);
        } else if now - deadline > Duration::from_millis(200) {
            // 大きく遅れたら追いつこうとせず、今を基準にし直す
            tracing::warn!("ブラウザ向けの音の生成が {:?} 遅れた", now - deadline);
            deadline = now;
        }
    }
}
