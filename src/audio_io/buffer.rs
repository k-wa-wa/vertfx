//! オーディオインターフェースのバッファサイズの既定値・上限・調整。

use crate::realtime::MAX_BLOCK;

/// 既定のオーディオインターフェースのバッファサイズ（サンプル数 @ 48kHz、約 2.7ms）
pub const DEFAULT_BUFFER_SIZE: u32 = 128;
/// 設定できるバッファサイズの上限（`output::build` の作業バッファ長 `MAX_BLOCK * 8` に合わせる）
pub const MAX_BUFFER_SIZE: u32 = MAX_BLOCK as u32 * 8;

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

#[cfg(test)]
mod tests {
    use super::resolve_buffer_size;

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
}
