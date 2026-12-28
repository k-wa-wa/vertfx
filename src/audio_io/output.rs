//! 音を作る時計の切り替えと、オーディオインターフェースの出力。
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
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use vertfx_dsp::core::BASE_RATE;

use super::buffer::{
    check_pair_period_mismatch, log_stream_buffer, periods_for_resolved, resolve_buffer_size,
    shared_periods_for_pair,
};
use super::clock::{AudioTx, clock_loop, distribute};
use super::devices::{DEVICE_PREFIX, device_id, direct_id, openable};
use super::fake;
use super::input::{self, CaptureStream};
use super::{FailureTx, StreamSide, report_stream_error};
use crate::control::NO_INTERFACE;
use crate::control::engine::{Engine, Shared};
use crate::realtime::rig::{Capture, MAX_CHANNELS};
use crate::realtime::{MAX_BLOCK, MAX_BUFFER_SIZE, RtThreadKind, apply_audio_thread_rt};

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

pub type FailureRx = tokio::sync::mpsc::Receiver<(u64, String)>;

struct State {
    id: String,
    epoch: u64,
    channels_in: usize,
    channels_out: usize,
    buffer_size: u32,
    last_error: Option<String>,
    running: Option<Running>,
}

pub struct AudioManager {
    shared: Arc<Shared>,
    audio_tx: AudioTx,
    fail_tx: FailureTx,
    state: Mutex<State>,
}

impl AudioManager {
    pub fn new(shared: Arc<Shared>, audio_tx: AudioTx, buffer_size: u32) -> (Self, FailureRx) {
        let (fail_tx, fail_rx) = tokio::sync::mpsc::channel(16);
        let mgr = Self {
            shared,
            audio_tx,
            fail_tx,
            state: Mutex::new(State {
                id: NO_INTERFACE.into(),
                epoch: 0,
                channels_in: 0,
                channels_out: 0,
                buffer_size: buffer_size.min(MAX_BUFFER_SIZE),
                last_error: None,
                running: None,
            }),
        };
        (mgr, fail_rx)
    }

    /// 今のインターフェースの id
    pub fn current(&self) -> String {
        self.state.lock().unwrap().id.clone()
    }

    /// 直近のインターフェースエラー（開けた・なしへ戻したら None）
    pub fn last_error(&self) -> Option<String> {
        self.state.lock().unwrap().last_error.clone()
    }

    #[cfg(test)]
    pub(crate) fn stop_for_test(&self) {
        self.state.lock().unwrap().running.take().unwrap().stop();
    }

    #[cfg(test)]
    pub(crate) fn set_open_device_for_test(&self, id: &str) {
        let mut st = self.state.lock().unwrap();
        st.id = id.to_string();
    }

    #[cfg(test)]
    pub(crate) fn set_open_device_with_channels_for_test(
        &self,
        id: &str,
        channels_in: usize,
        channels_out: usize,
    ) {
        let mut st = self.state.lock().unwrap();
        st.id = id.to_string();
        st.channels_in = channels_in;
        st.channels_out = channels_out;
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

    /// 再生・録音ストリームが切断等の致命的エラーを起こしたときに「なし」へ戻す
    pub fn handle_stream_failure(&self, err_epoch: u64, msg: &str) -> bool {
        let mut st = self.state.lock().unwrap();
        if st.epoch != err_epoch || st.id == NO_INTERFACE {
            return false;
        }
        let dev_id = st.id.clone();
        tracing::warn!("インターフェース {dev_id} が切断またはエラーのため停止した: {msg}");
        if let Some(r) = st.running.take() {
            r.stop();
        }
        self.shared.disable_stalled_helper();
        st.epoch += 1;
        let epoch = st.epoch;
        let buffer_size = st.buffer_size;
        *st = self.clock_state(epoch, buffer_size, Some(msg.to_string()));
        true
    }

    /// 停止したエンジンを制御側から作り直す。「なし」の時計でも同じ経路を通す。
    pub(crate) fn recover_helper(&self) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        // デバイスの開き直しで復旧済みなら、もう一度止めない。
        if !self.shared.meters.helper_stalled.load(Ordering::Acquire) {
            return Ok(());
        }
        let id = st.id.clone();
        let size = st.buffer_size;
        let last_error = st.last_error.clone();
        self.apply_selection(&mut st, &id, size)?;
        if id == NO_INTERFACE {
            st.last_error = last_error;
        }
        Ok(())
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
        self.shared.disable_stalled_helper();
        st.epoch += 1;
        let epoch = st.epoch;
        let r = if id == NO_INTERFACE {
            Ok(None)
        } else if let Some(dev) = id.strip_prefix(DEVICE_PREFIX) {
            self.start_device(dev, buffer_size, epoch).map(Some)
        } else {
            Err(anyhow!("不明なインターフェースです: {id}"))
        };
        match r {
            Ok(Some((running, ch_in, ch_out))) => {
                *st = State {
                    id: id.to_string(),
                    epoch,
                    channels_in: ch_in,
                    channels_out: ch_out,
                    buffer_size,
                    last_error: None,
                    running: Some(running),
                };
                tracing::info!("インターフェース: {id}（入力 {ch_in}・出力 {ch_out} チャンネル）");
                Ok(())
            }
            Ok(None) => {
                *st = self.clock_state(epoch, buffer_size, None);
                tracing::info!("インターフェース: なし");
                Ok(())
            }
            Err(e) => {
                let err = e.context(format!("インターフェース {id} を開けません"));
                let msg = format!("{err:#}");
                *st = self.clock_state(epoch, buffer_size, Some(msg));
                Err(err)
            }
        }
    }

    fn clock_state(&self, epoch: u64, buffer_size: u32, last_error: Option<String>) -> State {
        let stop = Arc::new(AtomicBool::new(false));
        let shared = self.shared.clone();
        let tx = self.audio_tx.clone();
        let stop2 = stop.clone();
        let join = std::thread::Builder::new()
            .name("audio-clock".into())
            .spawn(move || clock_loop(&shared, &tx, &stop2))
            .expect("spawn audio thread");
        State {
            id: NO_INTERFACE.into(),
            epoch,
            channels_in: 0,
            channels_out: 0,
            buffer_size,
            last_error,
            running: Some(Running::Clock { stop, join }),
        }
    }

    fn start_device(
        &self,
        dev_id: &str,
        buffer_size: u32,
        epoch: u64,
    ) -> Result<(Running, usize, usize)> {
        if fake::enabled()? {
            let f = fake::start(self.shared.clone(), dev_id, buffer_size)?;
            return Ok((self.run_device(f.stop, f.join, None)?, f.inputs, f.outputs));
        }
        // 録音・再生それぞれの BufferSize を先に解決し、大きい方の periods を両側でそろえて使う。
        // 片方だけ Default や大きい period に丸められても、もう片方の余裕が削られないようにする。
        let has_input = input::input_channels(dev_id) > 0;
        let in_buf = has_input
            .then(|| input::resolve_input_buffer_size(dev_id, buffer_size))
            .flatten();
        let out_buf = resolve_output_buffer_size(dev_id, buffer_size);
        let shared_periods = out_buf.map(|ob| shared_periods_for_pair(in_buf, ob));

        // 入力を持つデバイスなら録音を先に始める。
        let (capture, ch_in, input_period) = if has_input {
            let req_periods = shared_periods
                .or_else(|| in_buf.map(periods_for_resolved))
                .unwrap_or_else(|| periods_for_resolved(cpal::BufferSize::Fixed(buffer_size)));
            let (stream, cap, act_period) = input::start_capture(
                self.shared.clone(),
                dev_id,
                buffer_size,
                req_periods,
                epoch,
                self.fail_tx.clone(),
            )?;
            let ch = cap.channels;
            (Some((stream, cap)), ch, act_period)
        } else {
            (None, 0, None)
        };
        let (capture_stream, cap) = match capture {
            Some((s, c)) => (Some(s), Some(c)),
            None => (None, None),
        };
        let shared = self.shared.clone();
        let dev = dev_id.to_string();
        let fail_tx = self.fail_tx.clone();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(usize, Option<u32>)>>();
        // cpal の Stream は Send でない環境があるので、専用スレッドで持ち続ける
        let join = std::thread::Builder::new()
            .name("audio-device".into())
            .spawn(move || {
                match open_output(
                    shared,
                    &dev,
                    cap,
                    buffer_size,
                    shared_periods,
                    epoch,
                    fail_tx,
                ) {
                    Ok((stream, ch_out, out_period)) => {
                        let _ = ready_tx.send(Ok((ch_out, out_period)));
                        let _ = stop_rx.recv();
                        drop(stream);
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                }
            })?;
        let (ch_out, output_period) = match ready_rx.recv() {
            Ok(Ok(res)) => res,
            Ok(Err(e)) => {
                let _ = join.join();
                return Err(e);
            }
            Err(_) => bail!("出力デバイスが応答していません"),
        };
        if let Some((in_p, out_p)) = check_pair_period_mismatch(input_period, output_period) {
            tracing::warn!(
                "録音と再生で実際の period が異なる（入力 {in_p} フレーム・出力 {out_p} フレーム）"
            );
        }
        Ok((
            self.run_device(stop_tx, join, capture_stream)?,
            ch_in,
            ch_out,
        ))
    }

    /// ブラウザ出力を配る係（デバイスの時計で作った音を 10ms ごとに取り出す）を足して、動作中のデバイスにまとめる
    fn run_device(
        &self,
        stop: mpsc::Sender<()>,
        join: JoinHandle<()>,
        capture: Option<CaptureStream>,
    ) -> Result<Running> {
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
        Ok(Running::Device {
            stop,
            join,
            dist_stop,
            dist,
            _capture: capture,
        })
    }
}

/// 再生に使う出力デバイスを id で探す。共有ミキサーを指す id なら、同じ機器へ直接つなぐ PCM を優先する
fn find_output(dev_id: &str) -> Result<Option<cpal::Device>> {
    let exact = |want: &str| -> Result<Option<cpal::Device>> {
        Ok(cpal::default_host()
            .output_devices()?
            .find(|d| device_id(d).as_deref() == Some(want)))
    };
    if let Some(direct) = direct_id(dev_id)
        && let Some(d) = exact(&direct)?
        && d.default_output_config()
            .is_ok_and(|c| openable(&c, d.supported_output_configs()))
    {
        return Ok(Some(d));
    }
    exact(dev_id)
}

/// 出力デバイスで解決される `BufferSize`（取得できなければ `None`）
fn resolve_output_buffer_size(dev_id: &str, buffer_size: u32) -> Option<cpal::BufferSize> {
    let default = find_output(dev_id).ok()??.default_output_config().ok()?;
    Some(resolve_buffer_size(default.buffer_size(), buffer_size))
}

fn open_output(
    shared: Arc<Shared>,
    dev_id: &str,
    capture: Option<Capture>,
    buffer_size: u32,
    forced_periods: Option<u32>,
    epoch: u64,
    fail_tx: FailureTx,
) -> Result<(cpal::Stream, usize, Option<u32>)> {
    let device =
        find_output(dev_id)?.ok_or_else(|| anyhow!("出力デバイスが見つかりません: {dev_id}"))?;
    let default = device
        .default_output_config()
        .context("出力デバイスの既定設定を取得できません")?;
    let channels = default.channels() as usize;
    if channels == 0 || channels > MAX_CHANNELS {
        bail!("出力のチャンネル数（{channels}）は 1〜{MAX_CHANNELS} までしか対応していません");
    }
    let resolved_buf = resolve_buffer_size(default.buffer_size(), buffer_size);
    let requested_periods = forced_periods.unwrap_or_else(|| periods_for_resolved(resolved_buf));
    #[cfg(target_os = "linux")]
    cpal::platform::set_alsa_periods(requested_periods);
    let config = cpal::StreamConfig {
        channels: default.channels(),
        sample_rate: BASE_RATE,
        buffer_size: resolved_buf,
    };
    let block = match resolved_buf {
        cpal::BufferSize::Fixed(n) => n as usize,
        cpal::BufferSize::Default => 0,
    };
    let engine = Engine::with_block(shared.clone(), capture, block);
    let stream = match default.sample_format() {
        cpal::SampleFormat::F32 => {
            build::<f32>(&device, config, channels, engine, shared, epoch, fail_tx)?
        }
        cpal::SampleFormat::I16 => {
            build::<i16>(&device, config, channels, engine, shared, epoch, fail_tx)?
        }
        cpal::SampleFormat::I32 => {
            build::<i32>(&device, config, channels, engine, shared, epoch, fail_tx)?
        }
        other => bail!("この出力デバイスの音声形式（{other}）には対応していません"),
    };
    stream.play()?;
    let actual_period = stream.buffer_size().ok();
    #[cfg(target_os = "linux")]
    let actual_buffer = stream.alsa_buffer_size();
    #[cfg(not(target_os = "linux"))]
    let actual_buffer = None;
    log_stream_buffer(
        "出力",
        device_id(&device).as_deref().unwrap_or(dev_id),
        BASE_RATE,
        channels,
        default.sample_format(),
        resolved_buf,
        requested_periods,
        actual_period,
        actual_buffer,
    );
    Ok((stream, channels, actual_period))
}

pub(crate) fn error_callback(
    shared: Arc<Shared>,
    epoch: u64,
    fail_tx: FailureTx,
) -> impl Fn(cpal::Error) {
    move |e| report_stream_error(&e, StreamSide::Output, &shared.meters, epoch, &fail_tx)
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    mut engine: Engine,
    shared: Arc<Shared>,
    epoch: u64,
    fail_tx: FailureTx,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    // コールバックの中で確保しないよう、先に取っておく（長いコールバックは分けて回す）
    let mut buf = vec![0f32; MAX_BLOCK * 8 * channels];
    let mut rt_initialized = false;
    let err_fn = error_callback(shared.clone(), epoch, fail_tx);
    Ok(device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            if !rt_initialized {
                rt_initialized = true;
                apply_audio_thread_rt(&shared.rt_config, &shared.audio_rt, RtThreadKind::Device);
            }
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

    use super::AudioManager;
    use crate::assets::wav::Sample;
    use crate::control::{GraphStore, Shared};
    use crate::nodes::Resources;
    use crate::realtime::{MAX_BLOCK, MAX_BUFFER_SIZE};

    #[test]
    fn audio_manager_updates_and_clamps_buffer_size() {
        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
            nam_packs: vec![],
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
        let (audio, _fail_rx) = AudioManager::new(shared, tx, 128);
        assert_eq!(audio.buffer_size(), 128);

        audio.set_buffer_size(64).unwrap();
        assert_eq!(audio.buffer_size(), 64);

        audio.set_buffer_size(99999).unwrap();
        assert_eq!(audio.buffer_size(), MAX_BUFFER_SIZE);
    }

    #[test]
    fn failed_selection_records_error_and_falls_back_to_none() {
        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
            nam_packs: vec![],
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
        let (audio, _fail_rx) = AudioManager::new(shared, tx, 128);

        let err = audio.select("device:missing-interface").unwrap_err();
        assert!(err.to_string().contains("開けません"));
        assert_eq!(audio.current(), "none");
        assert!(audio.last_error().is_some());

        audio.select("none").unwrap();
        assert_eq!(audio.current(), "none");
        assert!(audio.last_error().is_none());
    }

    #[test]
    fn helper_failure_reopens_clock_once_and_keeps_processing_commands() {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};
        let graph = GraphStore::load(
            None,
            Arc::new(Resources {
                nams: vec![],
                irs: vec![],
                nam_packs: vec![],
            }),
            Arc::new(vec![Arc::new(Sample {
                name: "s".into(),
                path: "s".into(),
                frames: vec![0.1; 48000],
                source_rate: 48000,
                source_channels: 1,
            })]),
            MAX_BLOCK,
        )
        .unwrap();
        let config =
            crate::realtime::AudioRtConfig::new(None, None, Some("invalid".into())).unwrap();
        let shared = Arc::new(Shared::with_rt(graph, config));
        let (tx, _) = broadcast::channel(4);
        let (audio, _) = AudioManager::new(shared.clone(), tx, 128);
        audio.select("none").unwrap();
        let wait = |ready: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !ready() {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait(&|| shared.audio_rt.generation() > 0);
        let before = shared.audio_rt.generation();
        shared.meters.helper_stalled.store(true, Ordering::Release);
        audio.recover_helper().unwrap();
        wait(&|| shared.audio_rt.generation() > before);
        assert!(
            shared
                .helper_error
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .contains("応答")
        );
        let epoch = audio.state.lock().unwrap().epoch;
        audio.recover_helper().unwrap();
        assert_eq!(audio.state.lock().unwrap().epoch, epoch);
        assert_eq!(audio.buffer_size(), 128);
        shared.graph.connect("n1", "n2").unwrap();
        shared.graph.set_bypass("n1", false).unwrap();
        wait(&|| {
            shared.graph.take_meters()["n2"]["peak_db"]
                .as_f64()
                .unwrap()
                > -60.
        });
        audio.stop_for_test();
    }

    #[test]
    fn handle_stream_failure_falls_back_to_none_and_ignores_stale_gen() {
        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
            nam_packs: vec![],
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
        let (audio, _fail_rx) = AudioManager::new(shared, tx, 128);

        {
            let mut st = audio.state.lock().unwrap();
            *st = audio.clock_state(7, 128, None);
            st.id = "device:dummy".into();
        }
        assert!(!audio.handle_stream_failure(6, "stale"));
        assert_eq!(audio.current(), "device:dummy");

        assert!(audio.handle_stream_failure(7, "unplugged"));
        assert_eq!(audio.current(), "none");
        assert_eq!(audio.last_error().as_deref(), Some("unplugged"));
        // 同じ世代に対する 2 回目の通知は無視する
        assert!(!audio.handle_stream_failure(7, "unplugged again"));
    }
}
