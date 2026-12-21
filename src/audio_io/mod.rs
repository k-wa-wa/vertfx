//! オーディオ I/O（cpal によるデバイス列挙・録音・再生・時計・バッファサイズ）。

pub mod buffer;
pub mod clock;
pub mod devices;
pub mod fake;
pub mod input;
pub mod output;

pub use buffer::{DEFAULT_BUFFER_SIZE, resolve_buffer_size};
pub use clock::{AudioPacket, AudioTx, FRAME_SAMPLES, distribute};
pub use devices::{DeviceInfo, list_devices};
pub use output::{AudioManager, FailureRx};

pub(crate) type FailureTx = tokio::sync::mpsc::Sender<(u64, String)>;

/// cpal のエラー種別ごとにログ出力と再接続通知を振り分ける
pub(super) fn report_stream_error(e: &cpal::Error, side: &str, epoch: u64, fail_tx: &FailureTx) {
    match e.kind() {
        cpal::ErrorKind::RealtimeDenied => {
            tracing::warn!(
                "{side}の音声スレッドをリアルタイム優先度に上げられない（通常優先度で続ける）: {e}"
            );
        }
        cpal::ErrorKind::Xrun => {
            tracing::warn!("{side}ストリームのアンダーラン/オーバーラン: {e}");
        }
        cpal::ErrorKind::DeviceChanged => {
            tracing::info!("{side}デバイスの経路が変わった: {e}");
        }
        _ => {
            let msg = format!("{side}デバイスでエラーが発生しました: {e}");
            tracing::warn!("{msg}");
            let _ = fail_tx.try_send((epoch, msg));
        }
    }
}
