//! オーディオインターフェースのバッファサイズの既定値・調整。

/// 既定のオーディオインターフェースのバッファサイズ（サンプル数 @ 48kHz、約 2.7ms）
pub const DEFAULT_BUFFER_SIZE: u32 = 128;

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
