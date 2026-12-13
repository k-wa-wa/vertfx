//! オーディオ I/O（cpal によるデバイス列挙・録音・再生・時計・バッファサイズ）。

pub mod buffer;
pub mod clock;
pub mod devices;
pub mod input;
pub mod output;

pub use buffer::{DEFAULT_BUFFER_SIZE, MAX_BUFFER_SIZE, resolve_buffer_size};
pub use clock::{AudioPacket, AudioTx, FRAME_SAMPLES, distribute};
pub use devices::{DeviceInfo, list_devices};
pub use output::AudioManager;
