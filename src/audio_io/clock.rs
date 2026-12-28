//! サーバーの時計（インターフェースなし）と、ブラウザ出力の配信。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::sync::broadcast;
use vertfx_dsp::core::BASE_RATE;

use crate::control::engine::{Engine, Shared};
use crate::realtime::{RtThreadKind, apply_audio_thread_rt};

/// ブラウザへ送る1フレームのサンプル数（10ms）
pub const FRAME_SAMPLES: usize = 480;

/// パッチを切り替えた後も、前のブラウザ出力から配り続ける時間
const TAP_LINGER: Duration = Duration::from_millis(200);

/// ブラウザ出力 1 つの 10ms 分の音
pub struct AudioPacket {
    /// 出力ノードの id
    pub out: String,
    /// 出力ノードを作ったときのパッチの世代（パッチを切り替えるたびに増える）
    pub epoch: u64,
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
                    epoch: t.epoch,
                    bytes: Bytes::from(bytes),
                }));
            }
            c.commit_all();
            t.seq = t.seq.wrapping_add(1);
        }
    }
    // 前のパッチの出力は、絞り終わりまで配ってから外す
    taps.retain(|t| t.retired.is_none_or(|at| at.elapsed() < TAP_LINGER));
}

/// インターフェースなし: 実時間に合わせて 10ms ごとに音を作って配る
pub(super) fn clock_loop(shared: &Arc<Shared>, tx: &AudioTx, stop: &AtomicBool) {
    let mut engine = Engine::with_block(shared.clone(), None, FRAME_SAMPLES);
    // 配線の構築と回路モデルの空回しを終えてから FIFO に上げる
    apply_audio_thread_rt(&shared.rt_config, &shared.audio_rt, RtThreadKind::Clock);
    let frame_dur = Duration::from_secs_f64(FRAME_SAMPLES as f64 / BASE_RATE as f64);
    let mut deadline = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        if tx.receiver_count() == 0 && !shared.graph.wav_on() {
            // 聴いている人がいなくても、ON の WAV は流し続ける。鳴らすものも無ければ DSP を回さない
            engine.settle();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::wav::Sample;
    use crate::control::GraphStore;
    use crate::nodes::Resources;

    const IN: &str = "n1";

    #[test]
    fn wav_advances_without_listeners_only_while_on() {
        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
            nam_packs: vec![],
        });
        let samples = Arc::new(vec![Arc::new(Sample {
            name: "a".into(),
            path: "a".into(),
            frames: vec![0.1; BASE_RATE as usize * 60],
            source_rate: 48000,
            source_channels: 1,
        })]);
        let graph = GraphStore::load(None, res, samples, FRAME_SAMPLES).unwrap();
        let shared = Arc::new(Shared::new(graph));
        let (tx, _) = broadcast::channel(4);
        let stop = AtomicBool::new(false);
        let pos = || shared.graph.take_meters()[IN]["position"].as_f64().unwrap();
        std::thread::scope(|s| {
            s.spawn(|| clock_loop(&shared, &tx, &stop));
            std::thread::sleep(Duration::from_millis(150));
            let off = pos();
            shared.graph.set_bypass(IN, false).unwrap();
            let limit = Instant::now() + Duration::from_secs(5);
            while pos() < 0.1 && Instant::now() < limit {
                std::thread::sleep(Duration::from_millis(10));
            }
            let on = pos();
            stop.store(true, Ordering::Relaxed);
            assert_eq!(off, 0.0, "OFF なのに進んだ");
            assert!(on >= 0.1, "聴いている人がいないと進まない: {on}");
        });
    }
}
