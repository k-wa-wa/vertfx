//! オーディオインターフェースのバッファサイズの既定値・調整・バッファ回数（periods）。

/// 既定のオーディオインターフェースのバッファサイズ（サンプル数 @ 48kHz、約 2.7ms）
pub const DEFAULT_BUFFER_SIZE: u32 = 128;

/// ALSA バッファ回数（periods）の既定値・下限
pub const DEFAULT_PERIODS: u32 = 2;

/// 再生側の溜めに確保する最小の余裕（フレーム数 @ 48kHz、約 3.33ms）。
///
/// USB オーディオは 1ms（48 フレーム）単位でまとめて進むため、処理時間に加えて
/// 約 2.5ms 以上の残りを確保する目安として、実機（Pi 5 + XTONE）で途切れ 0 を確認した
/// `64 × 4`（余裕 192）と `32 × 6`（余裕 160）に合わせて 160 フレームとする。
pub const MIN_CUSHION_FRAMES: u32 = 160;

/// バッファサイズ（period フレーム数）に対して、`period + 160` フレーム以上になる
/// 最小のバッファ回数（periods）を返す。下限は `DEFAULT_PERIODS`（2）。
pub fn periods_for_buffer_size(period_size: u32) -> u32 {
    if period_size == 0 {
        return DEFAULT_PERIODS;
    }
    // `period_size + MIN_CUSHION_FRAMES` のオーバーフローを避けるため変形して計算する
    let periods = 1 + MIN_CUSHION_FRAMES.div_ceil(period_size);
    periods.max(DEFAULT_PERIODS)
}

/// `BufferSize` に対する要求バッファ回数（periods）を返す。
pub fn periods_for_resolved(buf: cpal::BufferSize) -> u32 {
    match buf {
        cpal::BufferSize::Fixed(n) => periods_for_buffer_size(n),
        cpal::BufferSize::Default => DEFAULT_PERIODS,
    }
}

/// 録音と再生の `BufferSize` から、両側で共通に使う要求バッファ回数（periods）を決める。
/// 片方だけ `Default`（範囲不明等）や大きい `period` に丸められた場合でも、
/// もう片方の余裕が足りなくならないよう大きい方の回数を採る。
pub fn shared_periods_for_pair(
    input_buf: Option<cpal::BufferSize>,
    output_buf: cpal::BufferSize,
) -> u32 {
    let out_periods = periods_for_resolved(output_buf);
    match input_buf {
        Some(in_buf) => periods_for_resolved(in_buf).max(out_periods),
        None => out_periods,
    }
}

/// 録音と再生で実際に使われた `period` が異なるとき、`(input, output)` を返す。
pub fn check_pair_period_mismatch(
    input_period: Option<u32>,
    output_period: Option<u32>,
) -> Option<(u32, u32)> {
    let (in_p, out_p) = (input_period?, output_period?);
    (in_p != out_p).then_some((in_p, out_p))
}

/// 要求した回数と実際の period・buffer に食い違いがあるとき、期待していた buffer フレーム数を返す。
pub fn check_buffer_mismatch(
    requested_periods: u32,
    actual_period: Option<u32>,
    actual_buffer: Option<u32>,
) -> Option<u32> {
    let (period, buffer) = (actual_period?, actual_buffer?);
    let expected = period.checked_mul(requested_periods)?;
    (buffer != expected).then_some(expected)
}

/// ストリーム起動時に実際の period・buffer をログへ出し、要求した回数と違う場合は警告する。
#[allow(clippy::too_many_arguments)]
pub fn log_stream_buffer(
    side: &str,
    label: &str,
    rate: u32,
    channels: usize,
    format: cpal::SampleFormat,
    requested: cpal::BufferSize,
    requested_periods: u32,
    actual_period: Option<u32>,
    actual_buffer: Option<u32>,
) {
    let fmt_opt = |v: Option<u32>| v.map_or_else(|| "不明".to_string(), |n| n.to_string());
    tracing::info!(
        "{side}ストリーム: {label}, {rate}Hz, {channels}ch, {format:?}, buffer_size={requested:?}, period={}, buffer={}（要求 periods={requested_periods}）",
        fmt_opt(actual_period),
        fmt_opt(actual_buffer),
    );
    if let (cpal::BufferSize::Fixed(req_period), Some(act_period)) = (requested, actual_period)
        && act_period != req_period
    {
        tracing::warn!(
            "{side}ストリーム: 要求した period={req_period} フレームに対し、実際は period={act_period} フレームになった"
        );
    }
    if let Some(expected_buf) =
        check_buffer_mismatch(requested_periods, actual_period, actual_buffer)
    {
        let act_period = actual_period.unwrap_or(0);
        let act_buf = actual_buffer.unwrap_or(0);
        tracing::warn!(
            "{side}ストリーム: 要求した溜め {requested_periods} 回（{expected_buf} フレーム）を受け付けず、実際は period={act_period}・buffer={act_buf} フレームになった"
        );
    }
}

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
    use super::{
        check_buffer_mismatch, check_pair_period_mismatch, periods_for_buffer_size,
        resolve_buffer_size, shared_periods_for_pair,
    };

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
    fn periods_for_buffer_size_keeps_cushion_and_floor() {
        assert_eq!(periods_for_buffer_size(32), 6);
        assert_eq!(periods_for_buffer_size(64), 4);
        assert_eq!(periods_for_buffer_size(128), 3);
        assert_eq!(periods_for_buffer_size(256), 2);
        assert_eq!(periods_for_buffer_size(512), 2);
        // 小さすぎる値（0 は下限 2、正の小さい値は 160 フレーム以上の余裕を確保）
        assert_eq!(periods_for_buffer_size(0), 2);
        assert_eq!(periods_for_buffer_size(16), 11);
        assert_eq!(periods_for_buffer_size(1), 161);
        // 大きすぎる値（下限 2 でオーバーフローしない）
        assert_eq!(periods_for_buffer_size(1024), 2);
        assert_eq!(periods_for_buffer_size(u32::MAX), 2);
    }

    #[test]
    fn shared_periods_for_pair_uses_larger_period_count() {
        // 同じサイズならそのまま
        assert_eq!(
            shared_periods_for_pair(
                Some(cpal::BufferSize::Fixed(64)),
                cpal::BufferSize::Fixed(64)
            ),
            4
        );
        // 録音側が大きく丸められても、再生側 64 の余裕（4 回）を削らない
        assert_eq!(
            shared_periods_for_pair(
                Some(cpal::BufferSize::Fixed(256)),
                cpal::BufferSize::Fixed(64)
            ),
            4
        );
        // 録音側が Default でも、再生側 64 の余裕（4 回）を保つ
        assert_eq!(
            shared_periods_for_pair(Some(cpal::BufferSize::Default), cpal::BufferSize::Fixed(64)),
            4
        );
        // 録音側の方が小さい場合は大きい方（6 回）にそろえる
        assert_eq!(
            shared_periods_for_pair(
                Some(cpal::BufferSize::Fixed(32)),
                cpal::BufferSize::Fixed(64)
            ),
            6
        );
        // 出力専用
        assert_eq!(
            shared_periods_for_pair(None, cpal::BufferSize::Fixed(128)),
            3
        );
        assert_eq!(check_pair_period_mismatch(Some(64), Some(64)), None);
        assert_eq!(
            check_pair_period_mismatch(Some(256), Some(64)),
            Some((256, 64))
        );
        assert_eq!(check_pair_period_mismatch(None, Some(64)), None);
    }

    #[test]
    fn check_buffer_mismatch_detects_driver_fallback() {
        assert_eq!(check_buffer_mismatch(4, Some(64), Some(256)), None);
        assert_eq!(check_buffer_mismatch(4, Some(64), Some(128)), Some(256));
        assert_eq!(check_buffer_mismatch(6, Some(32), Some(160)), Some(192));
        assert_eq!(check_buffer_mismatch(4, Some(64), None), None);
        assert_eq!(check_buffer_mismatch(4, None, Some(256)), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn alsa_target_buffer_and_start_threshold_stay_period_aligned() {
        use cpal::platform::{alsa_playback_start_threshold, alsa_target_buffer_size};

        assert_eq!(alsa_target_buffer_size(64, 4, None), Some(256));
        assert_eq!(alsa_target_buffer_size(32, 6, Some(256)), Some(192));
        // 上限が period の倍数でないときは、下位の period 倍数へ切り下げる
        assert_eq!(alsa_target_buffer_size(64, 4, Some(200)), Some(192));
        assert_eq!(alsa_target_buffer_size(64, 4, Some(128)), Some(128));
        // 下限（2 period）未満の上限では開けない
        assert_eq!(alsa_target_buffer_size(64, 4, Some(100)), None);
        assert_eq!(alsa_target_buffer_size(0, 4, None), None);
        assert_eq!(alsa_target_buffer_size(64, 1, None), Some(128));

        // 溜め全体を満たして開始する（2 period の 128 ではない）
        assert_eq!(alsa_playback_start_threshold(256, 64), 256);
        assert_eq!(alsa_playback_start_threshold(192, 32), 192);
        // 確定した buffer が period の倍数でない場合は period 倍数へ切り下げて無音を防ぐ
        assert_eq!(alsa_playback_start_threshold(256, 48), 240);
        assert_eq!(alsa_playback_start_threshold(200, 64), 192);
        // 異常値（buffer < period）でも buffer を超えない
        assert_eq!(alsa_playback_start_threshold(32, 64), 32);
        assert_eq!(alsa_playback_start_threshold(0, 64), 0);
        assert_eq!(alsa_playback_start_threshold(256, 0), 0);
    }
}
