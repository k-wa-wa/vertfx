# vendor/cpal（vertfx 向け最小パッチ）

上流: `cpal 0.18.2`（crates.io）
ライセンス: Apache-2.0（同梱の `LICENSE` を参照）

## 変更点

1. `src/host/alsa/mod.rs`
   - 要求するバッファ回数（periods）を保持する `REQUESTED_PERIODS`（既定・下限とも `DEFAULT_PERIODS = 2`）と、`set_requested_periods` / `requested_periods` を追加。
   - `BufferSize::Fixed(period_size)` のときに `target_buffer_size` で `requested_periods() * period_size` を `set_buffer_size_near` に渡す。
     機器の上限 `max_buffer` を超える場合は、`DEFAULT_PERIODS * period_size <= max_buffer` であればエラーにせず `max_buffer` 以下の最大の `period_size` 倍数に切り下げる（実際に確保された値は呼び出し側でログに出す）。
   - `set_sw_params_from_format` で再生側の `start_threshold` を `playback_start_threshold(buffer_size, period_size)`（確定した溜め全体を `period_size` の倍数に切り下げた値）に合わせる。
     確定した `buffer` が `period` の倍数でない機器でも、端数のせいで再生が永久に始まらず無音になることを防ぐ。
     途切れ（xrun）後の `prepare()` 復帰でも同じ `start_threshold` が保たれる。
   - `StreamInner` に確定後の `buffer_size` を保存し、`Stream::buffer_size_frames()` で取得できるようにする。
2. `src/platform/mod.rs`（ALSA 向け `platform_impl` のみ）
   - `cpal::platform::set_alsa_periods(periods: u32)` を追加。
   - `cpal::platform::alsa_target_buffer_size` / `alsa_playback_start_threshold`（テスト検証用）を追加。
   - `cpal::platform::Stream::alsa_buffer_size(&self) -> Option<FrameCount>` を追加。

CoreAudio など ALSA 以外のバックエンドは一切変更していない。

## 理由

Raspberry Pi 5 + USB オーディオ（1 ms = 48 フレーム単位で進む）において、cpal 0.18.2 既定の 2 period 固定バッファでは実質の締め切りが period より短くなり、64 フレームや 32 フレームで音が途切れる。
また Implicit Feedback を使う USB 機器（例: XSONIC XTONE）では、録音側と再生側の periods をそろえて開く必要がある。
上流の cpal には periods や `start_threshold` を指定する API が無いため、最小差分で差し替えている。

## 外す条件

上流の cpal に ALSA のバッファ回数（periods）と `start_threshold` を指定する API が追加され、vertfx 側で同等の設定と実測値（`period`・`buffer`）の取得ができるようになったら、`vendor/cpal` とルート `Cargo.toml` の `[patch.crates-io]` を外す。
