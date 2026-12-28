//! オーディオ I/O（cpal によるデバイス列挙・録音・再生・時計・バッファサイズ）。

use std::sync::atomic::Ordering;

use crate::realtime::Meters;

pub mod buffer;
pub mod clock;
pub mod devices;
pub mod fake;
pub mod input;
pub mod output;

pub use buffer::{
    DEFAULT_BUFFER_SIZE, DEFAULT_PERIODS, periods_for_buffer_size, resolve_buffer_size,
};
pub use clock::{AudioPacket, AudioTx, FRAME_SAMPLES, distribute};
pub use devices::{DeviceInfo, alsa_topology_signature, list_devices};
pub use output::{AudioManager, FailureRx};

pub(crate) type FailureTx = tokio::sync::mpsc::Sender<(u64, String)>;

#[derive(Clone, Copy)]
enum StreamSide {
    Input,
    Output,
}

/// cpal のエラー種別ごとにログ出力と再接続通知を振り分ける。
///
/// Linux では cpal の `realtime` 機能を外し（`audio_thread_priority` に `with_dbus` が入らず
/// 何もしないスタブになるため）、`crate::realtime::sched::apply_audio_thread_rt` で
/// `SCHED_FIFO` と CPU 固定を直接設定する。`RealtimeDenied` は将来のバックエンド互換のため残す。
fn report_stream_error(
    e: &cpal::Error,
    side: StreamSide,
    meters: &Meters,
    epoch: u64,
    fail_tx: &FailureTx,
) {
    let (side, xruns) = match side {
        StreamSide::Input => ("入力", &meters.input_xruns),
        StreamSide::Output => ("出力", &meters.output_xruns),
    };
    match e.kind() {
        cpal::ErrorKind::RealtimeDenied => {
            tracing::warn!(
                "{side}の音声スレッドをリアルタイム優先度に上げられない（通常優先度で続ける）: {e}"
            );
        }
        cpal::ErrorKind::Xrun => {
            // 音声スレッドでは数えるだけにし、警告は状態配信側でまとめて出す。
            xruns.fetch_add(1, Ordering::Relaxed);
        }
        cpal::ErrorKind::DeviceChanged => {
            tracing::info!("{side}デバイスの経路が変わった: {e}");
        }
        _ => {
            tracing::warn!("{side}ストリームのエラー: {e}");
            let _ = fail_tx.try_send((epoch, format!("{side}デバイスでエラーが発生しました: {e}")));
        }
    }
}
