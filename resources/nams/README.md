# NAM のモデル

既定の A2 モデル 2 本（MIT）は `bundled/` に同梱している。
追加用の Neural Amp Modeler（NAM）のモデル（`.nam`）は `VERTFX_STATE_DIR/nams/`（開発時の既定は `.vertfx-state/nams/`、Pi では `/var/lib/vertfx/nams/`）に置く。

## 同梱しているモデル（`bundled/`）

出典: https://github.com/tone-3000/nam-wasm （コミット `2e5c6e23be653bddaf1b9241a19d7e602207670c`）
ライセンス: MIT（Copyright (c) 2026 TONE3000。全文は `bundled/LICENSE`）

| ファイル名 | 元のファイル名 | 機材 | つまみの設定 | キャビの有無 | SHA256 |
| :-- | :-- | :-- | :-- | :-- | :-- |
| `marshall-jcm800.nam` | `library/models/jcm.nam` | Marshall JCM800 | 不明 | 無しと判断 | `3b2f7abf8963f73bf9518b942707fffc5fdea8b54f1091b1c92e12419a7a10bf` |
| `fender-deluxe-reverb.nam` | `library/models/deluxe-a2.nam` | Fender Deluxe Reverb | 不明 | 無しと判断 | `0ed18bf86d79a132c3d8682d96261dd7f78b7d8613412d3d623e9949c98bd8da` |

キャビの有無は出典に書かれていない。小さい正弦波で測ると、5kHz から 10kHz で 2〜5dB しか落ちない（キャビ込みの録音では 25〜30dB 落ちる）ため、無しと判断した。
後ろにキャビネット（IR）をつないで使う。

### クリーンチャンネル

同梱の 2 本は、1 つの箱の CHANNEL で CLEAN と LEAD を切り替えられる。LEAD は元のモデルそのままである。
CLEAN は、同じモデルに入力を下げて渡す（`src/assets/mod.rs` の `BUNDLED_CLEAN_TRIM_DB`。Fender は -42dB、Marshall は -54dB）。
再配布できるライセンス（MIT など）のクリーンなモデルが見つからなかったため、ギターの音量を絞るのと同じ考え方で作った。実機のクリーンな設定を録ったものではない。
VoLum（MIT）の Marshall JVM210H も同じ方法で試したが、4kHz より上が強すぎたため使わない。

## 追加のモデル

追加用の `.nam` ファイルは `VERTFX_STATE_DIR/nams/`（開発時の既定は `.vertfx-state/nams/`）に置き、コミットしない。
TONE3000 のサイト（https://www.tone3000.com/）から落としたモデルは、利用規約（https://www.tone3000.com/terms）で再配布が禁じられているためコミットしない。

- TONE3000（https://www.tone3000.com/）: 公式のモデル置き場。ダウンロードにはアカウントが要る。API の規約で一括取得・キャッシュが禁じられているので、手で選んで落とす。
- pelennor2170/NAM_models（https://github.com/pelennor2170/NAM_models）: GitHub のモデル集（GPL-3.0、2023 年までの 263 個）。
  手元で試すのに、ここから Fender Twin Reverb・Marshall JCM2000（Clean・Crunch）を取って使っている。

## 読み込みのルール

- サーバー（および `render` / `bench`）は起動時に `resources/nams/bundled/`（`--bundled-nams` / `VERTFX_BUNDLED_NAMS`）と `VERTFX_STATE_DIR/nams/`（`--state-dir` / `VERTFX_STATE_DIR`、開発時の既定は `.vertfx-state/nams/`）の 2 か所から `.nam` を読み込む（同梱の名前順 → 追加用の名前順）。置いたら起動し直す。
- 複数の `.nam` を含む TONE3000 等の ZIP は、Web UI の「機材を追加」→「ZIP を追加」（`POST /api/nam-packs`）から再起動せずに追加できる。展開先は追加用ディレクトリ配下の `packs/<id>/` である（`docs/graph.md`）。
- 同梱用の置き場が無い、`.nam` が 1 本も無い、または読めない・48kHz でないモデルがある場合は起動エラーにする。
- 追加用の置き場が無い、または読めない・48kHz でないモデルがある場合は、警告を出して一覧から外す。
- 同じ名前のモデルが両方にある場合は同梱を使い、追加側は警告して外す。
- 使えるのは WaveNet（Standard・Lite・Feather・Nano などの A1 と、A2 の設定）、SlimmableContainer（A2。Full のみを使う）、LSTM である。
  FiLM・gating_mode（`"none"` 以外）・head1x1・slimmable などの拡張が有効なモデルは、追加用なら警告して外し、同梱用なら起動エラーにする。
- 48kHz で学習したモデルだけを使う。サンプリング周波数が書かれていない古いモデルは 48kHz とみなす。
- アンプだけを録ったモデル（DI）でも、キャビまで含めて録ったモデル（Full rig）でもよい。
  キャビまで含むモデルでは、UI でキャビネットを OFF にする。

入力の大きさは、モデルに `input_level_dbu`（フルスケールの正弦波の RMS が何 dBu か）が書かれていればそれに合わせる。
書かれていなければ 1V をフルスケールとする。どちらも UI の INPUT で足し引きできる。
出力の大きさは、読み込み時に試験信号で測り、アンプ OFF と同じ大きさにそろえる（docs/nam.md）。
