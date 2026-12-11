//! 入力の選択: WAV（サーバーの音源のループ再生）か、サーバーにつないだオーディオインターフェース（USB など）。
//!
//! デバイスを選ぶと、専用のスレッドで録音のストリームを開き、1 チャンネル目をリングバッファに書く。
//! 読む側（rtrb の Consumer）は Rig へ渡す。エンジンを作り直すときは、ストリームも開き直して新しい受け口を渡す。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::thread::JoinHandle;

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use serde::Serialize;

use crate::dsp::bd2::BASE_RATE;

pub const WAV_ID: &str = "wav";
const DEVICE_PREFIX: &str = "device:";
/// リングバッファの長さ（1 秒）
const RING_LEN: usize = BASE_RATE as usize;

#[derive(Clone, Debug, Serialize)]
pub struct InputInfo {
    pub id: String,
    pub label: String,
}

/// 選べる入力の一覧（WAV ＋ サーバーの入力デバイス）
pub fn list_inputs() -> Vec<InputInfo> {
    let mut list = vec![InputInfo {
        id: WAV_ID.into(),
        label: "WAV（サーバーの音源）".into(),
    }];
    match cpal::default_host().input_devices() {
        Ok(devices) => {
            for d in devices {
                let Ok(id) = d.id() else { continue };
                let label = d
                    .description()
                    .map(|desc| desc.to_string())
                    .unwrap_or_else(|_| id.to_string());
                list.push(InputInfo {
                    id: format!("{DEVICE_PREFIX}{id}"),
                    label: format!("サーバー: {label}"),
                });
            }
        }
        Err(e) => tracing::warn!("入力デバイスを列挙できない: {e}"),
    }
    list
}

struct Running {
    stop: mpsc::Sender<()>,
    join: JoinHandle<()>,
}

impl Running {
    fn stop(self) {
        let _ = self.stop.send(());
        let _ = self.join.join();
    }
}

pub struct InputManager {
    /// 今の入力の id と、開いているストリーム
    state: Mutex<(String, Option<Running>)>,
    /// デバイスから入れているか（エンジンが WAV を読むかどうかの切り替えに使う）
    device: AtomicBool,
}

impl Default for InputManager {
    fn default() -> Self {
        Self {
            state: Mutex::new((WAV_ID.to_string(), None)),
            device: AtomicBool::new(false),
        }
    }
}

impl InputManager {
    pub fn current(&self) -> String {
        self.state.lock().unwrap().0.clone()
    }

    pub fn is_device(&self) -> bool {
        self.device.load(Ordering::Relaxed)
    }

    /// 入力を切り替える。デバイスなら録音を始め、Rig へ渡す受け口を返す。
    /// 失敗したら WAV に戻さず、エラーを返す（無音のまま気づけるようにする）
    pub fn select(&self, id: &str) -> Result<Option<rtrb::Consumer<f32>>> {
        let mut st = self.state.lock().unwrap();
        if let Some(r) = st.1.take() {
            r.stop();
        }
        st.0 = id.to_string();
        if id == WAV_ID {
            self.device.store(false, Ordering::Relaxed);
            return Ok(None);
        }
        let Some(dev) = id.strip_prefix(DEVICE_PREFIX) else {
            bail!("知らない入力: {id}");
        };
        self.device.store(true, Ordering::Relaxed);
        let (running, ring) = start(dev)?;
        st.1 = Some(running);
        tracing::info!("入力: {id}");
        Ok(Some(ring))
    }

    /// エンジンを作り直すときに呼ぶ。デバイスから入れていれば、開き直して新しい受け口を返す
    pub fn reattach(&self) -> Option<rtrb::Consumer<f32>> {
        if !self.is_device() {
            return None;
        }
        let id = self.current();
        match self.select(&id) {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("入力デバイスを開き直せない: {e:#}");
                None
            }
        }
    }
}

fn start(dev_id: &str) -> Result<(Running, rtrb::Consumer<f32>)> {
    let dev_id = dev_id.to_string();
    let (prod, cons) = rtrb::RingBuffer::new(RING_LEN);
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
    // cpal の Stream は Send でない環境があるので、専用スレッドで持ち続ける
    let join = std::thread::Builder::new()
        .name("audio-input".into())
        .spawn(move || match open_stream(&dev_id, prod) {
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
        Ok(Ok(())) => Ok((
            Running {
                stop: stop_tx,
                join,
            },
            cons,
        )),
        Ok(Err(e)) => {
            let _ = join.join();
            Err(e)
        }
        Err(_) => Err(anyhow!("入力デバイスのスレッドが応答しない")),
    }
}

fn open_stream(dev_id: &str, prod: rtrb::Producer<f32>) -> Result<cpal::Stream> {
    let host = cpal::default_host();
    let device = host
        .input_devices()?
        .find(|d| d.id().map(|id| id.to_string() == dev_id).unwrap_or(false))
        .ok_or_else(|| anyhow!("入力デバイスが見つからない: {dev_id}"))?;
    let default = device
        .default_input_config()
        .context("入力デバイスの既定設定を取れない")?;
    let config = cpal::StreamConfig {
        channels: default.channels(),
        sample_rate: BASE_RATE,
        buffer_size: cpal::BufferSize::Default,
    };
    let channels = default.channels() as usize;
    let stream = match default.sample_format() {
        cpal::SampleFormat::F32 => build::<f32>(&device, config, channels, prod)?,
        cpal::SampleFormat::I16 => build::<i16>(&device, config, channels, prod)?,
        cpal::SampleFormat::I32 => build::<i32>(&device, config, channels, prod)?,
        other => bail!("この入力デバイスのサンプル形式 {other} には対応していない"),
    };
    stream.play()?;
    Ok(stream)
}

/// 1 チャンネル目だけをリングバッファに書く。いっぱいなら捨てる（読む側が止まっているとき）
fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    mut prod: rtrb::Producer<f32>,
) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let err_fn = |e: cpal::Error| tracing::warn!("入力ストリームのエラー: {e}");
    Ok(device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let frames = data.len() / channels.max(1);
            let n = frames.min(prod.slots());
            if let Ok(mut chunk) = prod.write_chunk(n) {
                let (a, b) = chunk.as_mut_slices();
                for (k, v) in a.iter_mut().chain(b.iter_mut()).enumerate() {
                    *v = data[k * channels].to_sample::<f32>();
                }
                chunk.commit_all();
            }
        },
        err_fn,
        None,
    )?)
}
