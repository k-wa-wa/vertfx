//! 音を作る時計と、オーディオインターフェースの選択。
//! どのインターフェースを使うかは、入出力の箱が選んだチャンネルから決まる（同時に使えるのは 1 台）。
//! - インターフェースなし（`none`）: 10ms ごとに起きるスレッドがエンジンを回す（サーバーの時計）
//! - インターフェースあり: そのデバイスの出力のコールバックでエンジンを回す（デバイスの時計）。
//!   入力を持つデバイスなら、同じデバイスから録音もする
//!
//! どちらでも、ブラウザ出力の音は出力ノードごとのリングバッファから 480 サンプルずつ取り出し、
//! WebSocket の購読者へ PCM (int16, 48kHz, モノラル) を配る。
//! インターフェースを切り替えるときは、今の時計を止めてから、新しいエンジンで次の時計を始める。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use bytes::Bytes;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use serde::Serialize;
use tokio::sync::broadcast;

use crate::dsp::bd2::BASE_RATE;
use crate::engine::{Engine, MAX_BLOCK, Shared};
use crate::graph::NO_INTERFACE;
use crate::input::{self, CaptureStream};
use crate::rig::MAX_CHANNELS;

const DEVICE_PREFIX: &str = "device:";
/// 既定のオーディオインターフェースのバッファサイズ（サンプル数 @ 48kHz、約 2.7ms）
pub const DEFAULT_BUFFER_SIZE: u32 = 128;
/// 設定できるバッファサイズの上限（`build` の作業バッファ長 `MAX_BLOCK * 8` に合わせる）
pub const MAX_BUFFER_SIZE: u32 = MAX_BLOCK as u32 * 8;
/// ブラウザへ送る1フレームのサンプル数（10ms）
pub const FRAME_SAMPLES: usize = 480;

/// デバイスが対応する範囲に収めた `BufferSize` を返す（`target` が 0 なら `Default`）
pub fn resolve_buffer_size(supported: &cpal::SupportedBufferSize, target: u32) -> cpal::BufferSize {
    if target == 0 {
        return cpal::BufferSize::Default;
    }
    match *supported {
        cpal::SupportedBufferSize::Range { min, max } => {
            let clamped = target.clamp(min, max);
            if clamped != target {
                tracing::info!(
                    "バッファサイズ {target} は対応範囲 {min}..={max} 外のため {clamped} に調整する"
                );
            }
            cpal::BufferSize::Fixed(clamped)
        }
        cpal::SupportedBufferSize::Unknown => {
            tracing::warn!(
                "バッファサイズの対応範囲が不明なため、要求値 {target} ではなく Default を使う"
            );
            cpal::BufferSize::Default
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct DeviceInfo {
    pub id: String,
    pub label: String,
    /// 入力・出力のチャンネル数
    pub inputs: usize,
    pub outputs: usize,
}

/// ブラウザ出力 1 つの 10ms 分の音
pub struct AudioPacket {
    /// 出力ノードの id
    pub out: String,
    pub bytes: Bytes,
}

pub type AudioTx = broadcast::Sender<Arc<AudioPacket>>;

/// 使えるオーディオインターフェースの一覧（サーバーの出力デバイス。入力のチャンネル数は同じ id の入力デバイスから取る）
pub fn list_devices() -> Vec<DeviceInfo> {
    let mut list = Vec::new();
    match cpal::default_host().output_devices() {
        Ok(devices) => {
            for d in devices {
                let Ok(id) = d.id() else { continue };
                let label = d
                    .description()
                    .map(|desc| desc.to_string())
                    .unwrap_or_else(|_| id.to_string());
                let outputs = d
                    .default_output_config()
                    .map_or(0, |c| (c.channels() as usize).min(MAX_CHANNELS));
                let id = id.to_string();
                list.push(DeviceInfo {
                    inputs: input::input_channels(&id),
                    outputs,
                    id: format!("{DEVICE_PREFIX}{id}"),
                    label,
                });
            }
        }
        Err(e) => tracing::warn!("出力デバイスを列挙できない: {e}"),
    }
    list
}

enum Running {
    Clock {
        stop: Arc<AtomicBool>,
        join: JoinHandle<()>,
    },
    Device {
        stop: mpsc::Sender<()>,
        join: JoinHandle<()>,
        dist_stop: Arc<AtomicBool>,
        dist: JoinHandle<()>,
        /// 録音（入力を持つデバイスのとき）。出力より後に止める
        _capture: Option<CaptureStream>,
    },
}

impl Running {
    fn stop(self) {
        match self {
            Running::Clock { stop, join } => {
                stop.store(true, Ordering::Relaxed);
                let _ = join.join();
            }
            Running::Device {
                stop,
                join,
                dist_stop,
                dist,
                _capture,
            } => {
                let _ = stop.send(());
                let _ = join.join();
                dist_stop.store(true, Ordering::Relaxed);
                let _ = dist.join();
                drop(_capture);
            }
        }
    }
}

struct State {
    id: String,
    channels_in: usize,
    channels_out: usize,
    buffer_size: u32,
    running: Option<Running>,
}

pub struct AudioManager {
    shared: Arc<Shared>,
    audio_tx: AudioTx,
    state: Mutex<State>,
}

impl AudioManager {
    pub fn new(shared: Arc<Shared>, audio_tx: AudioTx, buffer_size: u32) -> Self {
        Self {
            shared,
            audio_tx,
            state: Mutex::new(State {
                id: NO_INTERFACE.into(),
                channels_in: 0,
                channels_out: 0,
                buffer_size: buffer_size.min(MAX_BUFFER_SIZE),
                running: None,
            }),
        }
    }

    /// 今のインターフェースの id
    pub fn current(&self) -> String {
        self.state.lock().unwrap().id.clone()
    }

    /// 今のバッファサイズ（サンプル数。0 はデバイスの既定値）
    pub fn buffer_size(&self) -> u32 {
        self.state.lock().unwrap().buffer_size
    }

    /// 今のインターフェースの (入力, 出力) のチャンネル数
    pub fn channels(&self) -> (usize, usize) {
        let st = self.state.lock().unwrap();
        (st.channels_in, st.channels_out)
    }

    /// インターフェースを切り替える。開けなければ「なし」（サーバーの時計）で回し、エラーを返す
    pub fn select(&self, id: &str) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        let buffer_size = st.buffer_size;
        self.apply_selection(&mut st, id, buffer_size)
    }

    /// バッファサイズを変える。インターフェースを使用中なら開き直す（一瞬途切れる）
    pub fn set_buffer_size(&self, size: u32) -> Result<()> {
        let size = size.min(MAX_BUFFER_SIZE);
        let mut st = self.state.lock().unwrap();
        if st.buffer_size == size {
            return Ok(());
        }
        st.buffer_size = size;
        let id = st.id.clone();
        if id == NO_INTERFACE {
            return Ok(());
        }
        self.apply_selection(&mut st, &id, size)
    }

    fn apply_selection(&self, st: &mut State, id: &str, buffer_size: u32) -> Result<()> {
        if let Some(r) = st.running.take() {
            r.stop();
        }
        let r = if id == NO_INTERFACE {
            Ok(None)
        } else if let Some(dev) = id.strip_prefix(DEVICE_PREFIX) {
            self.start_device(dev, buffer_size).map(Some)
        } else {
            Err(anyhow!("知らないインターフェース: {id}"))
        };
        match r {
            Ok(Some((running, ch_in, ch_out))) => {
                *st = State {
                    id: id.to_string(),
                    channels_in: ch_in,
                    channels_out: ch_out,
                    buffer_size,
                    running: Some(running),
                };
                tracing::info!("インターフェース: {id}（入力 {ch_in}・出力 {ch_out} チャンネル）");
                Ok(())
            }
            Ok(None) => {
                *st = self.clock_state(buffer_size);
                tracing::info!("インターフェース: なし");
                Ok(())
            }
            Err(e) => {
                *st = self.clock_state(buffer_size);
                Err(e.context(format!("インターフェース {id} を開けない。なしにした")))
            }
        }
    }

    fn clock_state(&self, buffer_size: u32) -> State {
        let stop = Arc::new(AtomicBool::new(false));
        let shared = self.shared.clone();
        let tx = self.audio_tx.clone();
        let stop2 = stop.clone();
        let join = std::thread::Builder::new()
            .name("audio-clock".into())
            .spawn(move || clock_loop(shared, tx, stop2))
            .expect("spawn audio thread");
        State {
            id: NO_INTERFACE.into(),
            channels_in: 0,
            channels_out: 0,
            buffer_size,
            running: Some(Running::Clock { stop, join }),
        }
    }

    fn start_device(&self, dev_id: &str, buffer_size: u32) -> Result<(Running, usize, usize)> {
        // 入力を持つデバイスなら録音を先に始める
        let (capture, ch_in) = if input::input_channels(dev_id) > 0 {
            let (stream, cap) = input::start_capture(dev_id, buffer_size)?;
            let ch = cap.channels;
            (Some((stream, cap)), ch)
        } else {
            (None, 0)
        };
        let (capture_stream, cap) = match capture {
            Some((s, c)) => (Some(s), Some(c)),
            None => (None, None),
        };
        let shared = self.shared.clone();
        let dev = dev_id.to_string();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<usize>>();
        // cpal の Stream は Send でない環境があるので、専用スレッドで持ち続ける
        let join = std::thread::Builder::new()
            .name("audio-device".into())
            .spawn(move || match open_output(shared, &dev, cap, buffer_size) {
                Ok((stream, ch_out)) => {
                    let _ = ready_tx.send(Ok(ch_out));
                    let _ = stop_rx.recv();
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            })?;
        let ch_out = match ready_rx.recv() {
            Ok(Ok(ch)) => ch,
            Ok(Err(e)) => {
                let _ = join.join();
                return Err(e);
            }
            Err(_) => bail!("出力デバイスのスレッドが応答しない"),
        };
        // ブラウザ出力を配る係（デバイスの時計で作った音を 10ms ごとに取り出す）
        let dist_stop = Arc::new(AtomicBool::new(false));
        let (shared, tx, ds) = (
            self.shared.clone(),
            self.audio_tx.clone(),
            dist_stop.clone(),
        );
        let dist = std::thread::Builder::new()
            .name("audio-dist".into())
            .spawn(move || {
                while !ds.load(Ordering::Relaxed) {
                    distribute(&shared, &tx);
                    std::thread::sleep(Duration::from_millis(10));
                }
            })?;
        Ok((
            Running::Device {
                stop: stop_tx,
                join,
                dist_stop,
                dist,
                _capture: capture_stream,
            },
            ch_in,
            ch_out,
        ))
    }
}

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
fn clock_loop(shared: Arc<Shared>, tx: AudioTx, stop: Arc<AtomicBool>) {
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
        distribute(&shared, &tx);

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

fn open_output(
    shared: Arc<Shared>,
    dev_id: &str,
    capture: Option<crate::rig::Capture>,
    buffer_size: u32,
) -> Result<(cpal::Stream, usize)> {
    let host = cpal::default_host();
    let device = host
        .output_devices()?
        .find(|d| d.id().map(|id| id.to_string() == dev_id).unwrap_or(false))
        .ok_or_else(|| anyhow!("出力デバイスが見つからない: {dev_id}"))?;
    let default = device
        .default_output_config()
        .context("出力デバイスの既定設定を取れない")?;
    let channels = default.channels() as usize;
    if channels == 0 || channels > MAX_CHANNELS {
        bail!("出力のチャンネル数 {channels} は扱えない（1〜{MAX_CHANNELS}）");
    }
    let resolved_buf = resolve_buffer_size(default.buffer_size(), buffer_size);
    let config = cpal::StreamConfig {
        channels: default.channels(),
        sample_rate: BASE_RATE,
        buffer_size: resolved_buf,
    };
    let engine = Engine::new(shared.clone(), capture);
    let stream = match default.sample_format() {
        cpal::SampleFormat::F32 => build::<f32>(&device, config, channels, engine, shared)?,
        cpal::SampleFormat::I16 => build::<i16>(&device, config, channels, engine, shared)?,
        cpal::SampleFormat::I32 => build::<i32>(&device, config, channels, engine, shared)?,
        other => bail!("この出力デバイスのサンプル形式 {other} には対応していない"),
    };
    stream.play()?;
    tracing::info!(
        "出力ストリーム: {}Hz, {channels}ch, {:?}, buffer_size={resolved_buf:?}",
        BASE_RATE,
        default.sample_format()
    );
    Ok((stream, channels))
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    mut engine: Engine,
    shared: Arc<Shared>,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    // コールバックの中で確保しないよう、先に取っておく（長いコールバックは分けて回す）
    let mut buf = vec![0f32; MAX_BLOCK * 8 * channels];
    let err_fn = |e: cpal::Error| tracing::warn!("出力ストリームのエラー: {e}");
    Ok(device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            let t0 = Instant::now();
            let frames = data.len() / channels;
            let step = buf.len() / channels;
            let mut done = 0;
            while done < frames {
                let n = (frames - done).min(step);
                let b = &mut buf[..n * channels];
                b.fill(0.0);
                engine.render(n, Some((b, channels)));
                for (d, s) in data[done * channels..(done + n) * channels]
                    .iter_mut()
                    .zip(b.iter())
                {
                    *d = T::from_sample(*s);
                }
                done += n;
            }
            let load = t0.elapsed().as_secs_f32() / (frames.max(1) as f32 / BASE_RATE as f32);
            shared.meters.dsp_load.fetch_max(load);
        },
        err_fn,
        None,
    )?)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use tokio::sync::broadcast;

    use super::{AudioManager, MAX_BUFFER_SIZE, resolve_buffer_size};
    use crate::dsp::nodes::Resources;
    use crate::engine::{MAX_BLOCK, Shared};
    use crate::graph::GraphStore;
    use crate::wav::Sample;

    #[test]
    fn resolve_buffer_size_respects_range_and_zero() {
        let range = cpal::SupportedBufferSize::Range { min: 64, max: 512 };
        assert_eq!(
            resolve_buffer_size(&range, 128),
            cpal::BufferSize::Fixed(128)
        );
        assert_eq!(resolve_buffer_size(&range, 16), cpal::BufferSize::Fixed(64));
        assert_eq!(
            resolve_buffer_size(&range, 2048),
            cpal::BufferSize::Fixed(512)
        );
        assert_eq!(resolve_buffer_size(&range, 0), cpal::BufferSize::Default);
        assert_eq!(
            resolve_buffer_size(&cpal::SupportedBufferSize::Unknown, 128),
            cpal::BufferSize::Default
        );
    }

    #[test]
    fn audio_manager_updates_and_clamps_buffer_size() {
        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
        });
        let samples = Arc::new(vec![Arc::new(Sample {
            name: "s".into(),
            path: PathBuf::from("s"),
            frames: vec![0.0; 128],
            source_rate: 48000,
            source_channels: 1,
        })]);
        let graph = GraphStore::load(None, res, samples, MAX_BLOCK).unwrap();
        let shared = Arc::new(Shared::new(graph));
        let (tx, _) = broadcast::channel(4);
        let audio = AudioManager::new(shared, tx, 128);
        assert_eq!(audio.buffer_size(), 128);

        audio.set_buffer_size(64).unwrap();
        assert_eq!(audio.buffer_size(), 64);

        audio.set_buffer_size(99999).unwrap();
        assert_eq!(audio.buffer_size(), MAX_BUFFER_SIZE);
    }
}
