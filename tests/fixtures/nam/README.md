# NAM のテスト用データ

`crates/vertfx-dsp/src/nam.rs` のテストが、公式の実装と同じ出力になるかを確かめるのに使う。

| ファイル | 中身 |
| :-- | :-- |
| `wavenet.nam`・`lstm.nam`・`wavenet_a1_standard.nam` | NeuralAmpModelerCore の `example_models/` にあるモデル（極小の WaveNet、極小の LSTM、標準サイズの WaveNet） |
| `A2.nam` | NeuralAmpModelerCore の `example_models/A2.nam`（`SlimmableContainer`、Lite と Full を含む A2 モデル） |
| `in.wav` | テスト用の入力（48kHz、0.2 秒、110Hz・330Hz・1760Hz の和に減衰をかけたもの） |
| `out_*.wav` | 公式の実装の `tools/render` で `in.wav` を処理した出力（`out_A2_full.wav` は既定の Full、`out_A2_lite.wav` は `--slim 0.0` の Lite） |

- 出典: https://github.com/sdatkinson/NeuralAmpModelerCore
  - `wavenet.nam`・`lstm.nam`・`wavenet_a1_standard.nam`・`in.wav`・`out_wavenet*.wav`・`out_lstm.wav`: コミット `c52bc01c510fefeb466b674a6f4441719f690177`
  - `A2.nam`・`out_A2_full.wav`・`out_A2_lite.wav`: コミット `98e6836298529c130241c3a54fc990a2c841f3ec`
- ライセンス: MIT（下に全文を写す）

```
MIT License

Copyright (c) 2023 Steven Atkinson

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
