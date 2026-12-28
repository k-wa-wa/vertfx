//! オーディオインターフェースの録音。
//!
//! 専用のスレッドで録音のストリームを開き、全チャンネルを交互に並べてリングバッファに書く。
//! 読む側（`crate::realtime::rig::Capture`）は Rig へ渡し、入力ノードが自分のチャンネルを取り出す。

use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};

use vertfx_dsp::core::BASE_RATE;

use super::buffer::{log_stream_buffer, resolve_buffer_size};
use super::devices::{device_id, direct_id, openable};
use super::{FailureTx, StreamSide, report_stream_error};
use crate::control::engine::Shared;
use crate::realtime::rig::{Capture, MAX_CHANNELS};
use crate::realtime::{AUDIO_INPUT_RT_PRIORITY, RtThreadKind, apply_audio_thread_rt_with_priority};

/// 開いている録音のストリーム。落とすと止まる
pub struct CaptureStream {
    stop: Option<mpsc::Sender<()>>,
    join: Option<JoinHandle<()>>,
}

impl Drop for CaptureStream {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// id がそのまま一致する入力デバイスを探す
pub(super) fn find_input_exact(dev_id: &str) -> Option<cpal::Device> {
    cpal::default_host()
        .input_devices()
        .ok()?
        .find(|d| device_id(d).as_deref() == Some(dev_id))
}

/// 録音に使う入力デバイスを id で探す。共有ミキサーを指す id なら、同じ機器へ直接つなぐ PCM を優先する
pub fn find_input(dev_id: &str) -> Option<cpal::Device> {
    let direct = direct_id(dev_id)
        .and_then(|id| find_input_exact(&id))
        .filter(|d| {
            d.default_input_config()
                .is_ok_and(|c| openable(&c, d.supported_input_configs()))
        });
    direct.or_else(|| find_input_exact(dev_id))
}

/// 入力デバイスのチャンネル数（入力を持たなければ 0）
pub fn input_channels(dev_id: &str) -> usize {
    find_input(dev_id)
        .and_then(|d| d.default_input_config().ok())
        .map_or(0, |c| (c.channels() as usize).min(MAX_CHANNELS))
}

/// 入力デバイスで解決される `BufferSize`（入力を持たなければ `None`）
pub fn resolve_input_buffer_size(dev_id: &str, buffer_size: u32) -> Option<cpal::BufferSize> {
    let default = find_input(dev_id)?.default_input_config().ok()?;
    Some(resolve_buffer_size(default.buffer_size(), buffer_size))
}

/// 録音を始める。ストリーム、Rig へ渡す受け口、実際の period（取得できた場合）を返す
pub fn start_capture(
    shared: Arc<Shared>,
    dev_id: &str,
    buffer_size: u32,
    requested_periods: u32,
    epoch: u64,
    fail_tx: FailureTx,
) -> Result<(CaptureStream, Capture, Option<u32>)> {
    let dev_id = dev_id.to_string();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(Capture, Option<u32>)>>();
    // cpal の Stream は Send でない環境があるので、専用スレッドで持ち続ける
    let join = std::thread::Builder::new()
        .name("audio-input".into())
        .spawn(move || {
            match open_stream(
                shared,
                &dev_id,
                buffer_size,
                requested_periods,
                epoch,
                fail_tx,
            ) {
                Ok((stream, cap, actual_period)) => {
                    let _ = ready_tx.send(Ok((cap, actual_period)));
                    // 送り手が落ちる（CaptureStream が落ちる）まで待つ
                    let _ = stop_rx.recv();
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            }
        })?;
    match ready_rx.recv() {
        Ok(Ok((cap, actual_period))) => Ok((
            CaptureStream {
                stop: Some(stop_tx),
                join: Some(join),
            },
            cap,
            actual_period,
        )),
        Ok(Err(e)) => {
            let _ = join.join();
            Err(e)
        }
        Err(_) => Err(anyhow!("入力デバイスが応答していません")),
    }
}

fn open_stream(
    shared: Arc<Shared>,
    dev_id: &str,
    buffer_size: u32,
    requested_periods: u32,
    epoch: u64,
    fail_tx: FailureTx,
) -> Result<(cpal::Stream, Capture, Option<u32>)> {
    let device =
        find_input(dev_id).ok_or_else(|| anyhow!("入力デバイスが見つかりません: {dev_id}"))?;
    let default = device
        .default_input_config()
        .context("入力デバイスの既定設定を取得できません")?;
    let channels = default.channels() as usize;
    if channels == 0 || channels > MAX_CHANNELS {
        bail!("入力のチャンネル数（{channels}）は 1〜{MAX_CHANNELS} までしか対応していません");
    }
    let resolved_buf = resolve_buffer_size(default.buffer_size(), buffer_size);
    #[cfg(target_os = "linux")]
    cpal::platform::set_alsa_periods(requested_periods);
    let config = cpal::StreamConfig {
        channels: default.channels(),
        sample_rate: BASE_RATE,
        buffer_size: resolved_buf,
    };
    // 1 秒分
    let (prod, cons) = rtrb::RingBuffer::new(BASE_RATE as usize * channels);
    let stream = match default.sample_format() {
        cpal::SampleFormat::F32 => {
            build::<f32>(&device, config, channels, prod, shared, epoch, fail_tx)?
        }
        cpal::SampleFormat::I16 => {
            build::<i16>(&device, config, channels, prod, shared, epoch, fail_tx)?
        }
        cpal::SampleFormat::I32 => {
            build::<i32>(&device, config, channels, prod, shared, epoch, fail_tx)?
        }
        other => bail!("この入力デバイスの音声形式（{other}）には対応していません"),
    };
    stream.play()?;
    let actual_period = stream.buffer_size().ok();
    #[cfg(target_os = "linux")]
    let actual_buffer = stream.alsa_buffer_size();
    #[cfg(not(target_os = "linux"))]
    let actual_buffer = None;
    log_stream_buffer(
        "入力",
        device_id(&device).as_deref().unwrap_or(dev_id),
        BASE_RATE,
        channels,
        default.sample_format(),
        resolved_buf,
        requested_periods,
        actual_period,
        actual_buffer,
    );
    Ok((
        stream,
        Capture {
            ring: cons,
            channels,
        },
        actual_period,
    ))
}

pub(crate) fn error_callback(
    shared: Arc<Shared>,
    epoch: u64,
    fail_tx: FailureTx,
) -> impl Fn(cpal::Error) {
    move |e| report_stream_error(&e, StreamSide::Input, &shared.meters, epoch, &fail_tx)
}

/// 全チャンネルをそのままリングバッファに書く。いっぱいなら、フレームの途中で切らずに捨てる（読む側が止まっているとき）
fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    mut prod: rtrb::Producer<f32>,
    shared: Arc<Shared>,
    epoch: u64,
    fail_tx: FailureTx,
) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut rt_initialized = false;
    let err_fn = error_callback(shared.clone(), epoch, fail_tx);
    Ok(device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            if !rt_initialized {
                rt_initialized = true;
                apply_audio_thread_rt_with_priority(
                    &shared.rt_config,
                    &shared.audio_input_rt,
                    RtThreadKind::Input,
                    AUDIO_INPUT_RT_PRIORITY,
                );
            }
            let n = data.len().min(prod.slots() / channels * channels);
            if let Ok(mut chunk) = prod.write_chunk(n) {
                let (a, b) = chunk.as_mut_slices();
                for (d, s) in a.iter_mut().chain(b.iter_mut()).zip(data) {
                    *d = s.to_sample::<f32>();
                }
                chunk.commit_all();
            }
        },
        err_fn,
        None,
    )?)
}
