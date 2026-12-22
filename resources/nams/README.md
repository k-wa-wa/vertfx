# NAM のモデル

Neural Amp Modeler（NAM）のモデル（`.nam`）をここに置く。
既定の A2 モデル 2 本（MIT）だけをリポジトリに同梱している。

## 同梱しているモデル

出典: https://github.com/tone-3000/nam-wasm （コミット `2e5c6e23be653bddaf1b9241a19d7e602207670c`）
ライセンス: MIT（Copyright (c) 2026 TONE3000。全文は同じディレクトリの `LICENSE`）

| ファイル名 | 元のファイル名 | 機材 | つまみの設定 | キャビの有無 | SHA256 |
| :-- | :-- | :-- | :-- | :-- | :-- |
| `marshall-jcm800.nam` | `library/models/jcm.nam` | Marshall JCM800 | 不明 | 不明 | `3b2f7abf8963f73bf9518b942707fffc5fdea8b54f1091b1c92e12419a7a10bf` |
| `fender-deluxe-reverb.nam` | `library/models/deluxe-a2.nam` | Fender Deluxe Reverb | 不明 | 不明 | `0ed18bf86d79a132c3d8682d96261dd7f78b7d8613412d3d623e9949c98bd8da` |

## 追加のモデル

同梱以外の `.nam` ファイルは `.gitignore` で無視しており、コミットしない。
TONE3000 のサイト（https://www.tone3000.com/）から落としたモデルは、利用規約（https://www.tone3000.com/terms）で再配布が禁じられているためコミットしない。

- TONE3000（https://www.tone3000.com/）: 公式のモデル置き場。ダウンロードにはアカウントが要る。API の規約で一括取得・キャッシュが禁じられているので、手で選んで落とす。
- pelennor2170/NAM_models（https://github.com/pelennor2170/NAM_models）: GitHub のモデル集（GPL-3.0、2023 年までの 263 個）。
  手元で試すのに、ここから Fender Twin Reverb・Marshall JCM2000（Clean・Crunch）を取って使っている。

## 読み込みのルール

- サーバーは起動時に `resources/nams/` の `.nam` を名前順にすべて読み込む（`--nams` か `VERTFX_NAMS` で場所を変えられる）。置いたら起動し直す。
- 使えるのは WaveNet（Standard・Lite・Feather・Nano などの A1 と、A2 の設定）、SlimmableContainer（A2。Full のみを使う）、LSTM である。
  FiLM・gating_mode（`"none"` 以外）・head1x1・slimmable などの拡張が有効なモデルは、警告を出して一覧から外す。
- 48kHz で学習したモデルだけを使う。それ以外のサンプリング周波数のものは、警告を出して外す。
  サンプリング周波数が書かれていない古いモデルは 48kHz とみなす。
- アンプだけを録ったモデル（DI）でも、キャビまで含めて録ったモデル（Full rig）でもよい。
  キャビまで含むモデルでは、UI でキャビネットを OFF にする。

入力の大きさは、モデルに `input_level_dbu`（フルスケールの正弦波の RMS が何 dBu か）が書かれていればそれに合わせる。
書かれていなければ 1V をフルスケールとする。どちらも UI の INPUT で足し引きできる。
出力の大きさは、読み込み時に試験信号で測り、アンプ OFF と同じ大きさにそろえる（docs/nam.md）。
