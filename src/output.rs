//! 音の出し先。
//! - ブラウザ: 10ms ごとに音を作り、WebSocket の購読者へ PCM (int16, 48kHz, モノラル) を配る
//! - サーバーのデバイス: cpal のコールバックでエンジンを回す
//!
//! 出し先を切り替えるときは、今の出し先を止めてから、新しいエンジンで次の出し先を始める。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use bytes::Bytes;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde::Serialize;
use tokio::sync::broadcast;

use crate::dsp::bd2::BASE_RATE;
use crate::engine::{Engine, MAX_BLOCK, Shared};

pub const BROWSER_ID: &str = "browser";
const CPAL_PREFIX: &str = "device:";
/// ブラウザへ送る1フレームのサンプル数（10ms）
pub const FRAME_SAMPLES: usize = 480;

#[derive(Clone, Debug, Serialize)]
pub struct OutputInfo {
    pub id: String,
    pub label: String,
}

/// 選べる出し先の一覧（ブラウザ＋サーバーの出力デバイス）
pub fn list_outputs() -> Vec<OutputInfo> {
    let mut list = vec![OutputInfo {
        id: BROWSER_ID.into(),
        label: "ブラウザ（この端末で再生）".into(),
    }];
    match cpal::default_host().output_devices() {
        Ok(devices) => {
            for d in devices {
                let Ok(id) = d.id() else { continue };
                let label = d
                    .description()
                    .map(|desc| desc.to_string())
                    .unwrap_or_else(|_| id.to_string());
                list.push(OutputInfo {
                    id: format!("{CPAL_PREFIX}{id}"),
                    label: format!("サーバー: {label}"),
                });
            }
        }
        Err(e) => tracing::warn!("出力デバイスを列挙できない: {e}"),
    }
    list
}

enum Running {
    Browser {
        stop: Arc<AtomicBool>,
        join: JoinHandle<()>,
    },
    Device {
        stop: mpsc::Sender<()>,
        join: JoinHandle<()>,
    },
}

impl Running {
    fn stop(self) {
        match self {
            Running::Browser { stop, join } => {
                stop.store(true, Ordering::Relaxed);
                let _ = join.join();
            }
            Running::Device { stop, join } => {
                let _ = stop.send(());
                let _ = join.join();
            }
        }
    }
}

pub struct OutputManager {
    shared: Arc<Shared>,
    audio_tx: broadcast::Sender<Bytes>,
    state: Mutex<(String, Option<Running>)>,
}

impl OutputManager {
    pub fn new(shared: Arc<Shared>, audio_tx: broadcast::Sender<Bytes>) -> Self {
        Self {
            shared,
            audio_tx,
            state: Mutex::new((String::new(), None)),
        }
    }

    pub fn current(&self) -> String {
        self.state.lock().unwrap().0.clone()
    }

    /// 出し先を切り替える。失敗したら元の出し先には戻さず、エラーを返す（無音のまま気づけるようにする）
    pub fn select(&self, id: &str) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        if st.0 == id && st.1.is_some() {
            return Ok(());
        }
        if let Some(r) = st.1.take() {
            r.stop();
        }
        st.0 = id.to_string();
        let running = if id == BROWSER_ID {
            self.start_browser()
        } else if let Some(dev) = id.strip_prefix(CPAL_PREFIX) {
            self.start_device(dev)?
        } else {
            bail!("知らない出し先: {id}");
        };
        st.1 = Some(running);
        tracing::info!("出し先: {id}");
        Ok(())
    }

    fn start_browser(&self) -> Running {
        let stop = Arc::new(AtomicBool::new(false));
        let shared = self.shared.clone();
        let tx = self.audio_tx.clone();
        let stop2 = stop.clone();
        let join = std::thread::Builder::new()
            .name("audio-browser".into())
            .spawn(move || browser_loop(shared, tx, stop2))
            .expect("spawn audio thread");
        Running::Browser { stop, join }
    }

    fn start_device(&self, dev_id: &str) -> Result<Running> {
        let shared = self.shared.clone();
        let dev_id = dev_id.to_string();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        // cpal の Stream は Send でない環境があるので、専用スレッドで持ち続ける
        let join = std::thread::Builder::new()
            .name("audio-device".into())
            .spawn(move || match open_device_stream(shared, &dev_id) {
                Ok(stream) => {
                    let _ = ready_tx.send(Ok(()));
                    let _ = stop_rx.recv();
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            })?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Running::Device {
                stop: stop_tx,
                join,
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => Err(anyhow!("出力デバイスのスレッドが応答しない")),
        }
    }
}

/// ブラウザ向け: 実時間に合わせて 10ms ごとにフレームを作って配る
fn browser_loop(shared: Arc<Shared>, tx: broadcast::Sender<Bytes>, stop: Arc<AtomicBool>) {
    let mut engine = Engine::new(shared.clone());
    let frame_dur = Duration::from_secs_f64(FRAME_SAMPLES as f64 / BASE_RATE as f64);
    let mut buf = vec![0f32; FRAME_SAMPLES];
    let mut seq: u32 = 0;
    let mut deadline = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        if tx.receiver_count() == 0 {
            // 聴いている人がいなければ DSP を回さない
            std::thread::sleep(Duration::from_millis(20));
            deadline = Instant::now();
            continue;
        }
        let t0 = Instant::now();
        engine.render(&mut buf);
        let load = t0.elapsed().as_secs_f32() / frame_dur.as_secs_f32();
        shared.meters.dsp_load.fetch_max(load);

        let mut bytes = Vec::with_capacity(4 + FRAME_SAMPLES * 2);
        bytes.extend_from_slice(&seq.to_le_bytes());
        for s in &buf {
            let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let _ = tx.send(Bytes::from(bytes));
        seq = seq.wrapping_add(1);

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

fn open_device_stream(shared: Arc<Shared>, dev_id: &str) -> Result<cpal::Stream> {
    let host = cpal::default_host();
    let device = host
        .output_devices()?
        .find(|d| d.id().map(|id| id.to_string() == dev_id).unwrap_or(false))
        .ok_or_else(|| anyhow!("出力デバイスが見つからない: {dev_id}"))?;
    let default = device
        .default_output_config()
        .context("出力デバイスの既定設定を取れない")?;
    let channels = default.channels() as usize;
    let config = cpal::StreamConfig {
        channels: default.channels(),
        sample_rate: BASE_RATE,
        buffer_size: cpal::BufferSize::Default,
    };
    let mut engine = Engine::new(shared.clone());
    let mut mono = vec![0f32; MAX_BLOCK * 16];
    let err_fn = |e: cpal::Error| tracing::warn!("出力ストリームのエラー: {e}");
    let stream = match default.sample_format() {
        cpal::SampleFormat::F32 => device.build_output_stream(
            config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                let t0 = Instant::now();
                let frames = data.len() / channels;
                let mut done = 0;
                while done < frames {
                    let n = (frames - done).min(mono.len());
                    engine.render(&mut mono[..n]);
                    for (i, s) in mono[..n].iter().enumerate() {
                        for c in 0..channels {
                            data[(done + i) * channels + c] = *s;
                        }
                    }
                    done += n;
                }
                let load = t0.elapsed().as_secs_f32() / (frames as f32 / BASE_RATE as f32);
                shared.meters.dsp_load.fetch_max(load);
            },
            err_fn,
            None,
        )?,
        other => bail!("このデバイスのサンプル形式 {other} には対応していない（f32 のみ）"),
    };
    stream.play()?;
    Ok(stream)
}
