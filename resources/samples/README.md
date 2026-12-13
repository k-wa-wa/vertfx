# サンプル音源

ギターのドライ（DI）録音である。CC0 の 4 本（`riff1.wav`〜`riff4.wav`）はリポジトリに同梱している（検証・再取得には `scripts/fetch_samples.sh` を使う）。

| ファイル | 元のファイル | 内容（作者の説明） | 形式 |
| :-- | :-- | :-- | :-- |
| `riff1.wav` | `Riff 1.wav` | G メジャー、明るいジャングル、開放弦 | 44.1kHz / 24bit / モノラル / 16.8 秒 |
| `riff2.wav` | `Riff 2.wav` | E7#9、ファンク、強め | 44.1kHz / 24bit / モノラル / 12.3 秒 |
| `riff3.wav` | `Riff 3.wav` | E メジャー、やさしい | 44.1kHz / 24bit / モノラル / 15.9 秒 |
| `riff4.wav` | `Riff 4.wav` | コードとメロディ | 44.1kHz / 24bit / モノラル / 10.4 秒 |

- 出典: https://github.com/danieljfarrell/dry-guitar-samples （コミット `cd4e940e13eebb378c193d3313754a74f34ff817`）
- 作者: Daniel Farrell
- ライセンス: CC0 1.0 Universal（パブリックドメイン相当。リポジトリの `LICENSE` による）
- 録音: Focusrite Scarlett Solo に直接入力したもの（作者の README による）

サーバーは起動時に `resources/samples/` の WAV をすべて読み込み、48kHz・モノラルに変換して使う。
自分の WAV を足すときは、ここに置いてサーバーを起動し直す。
