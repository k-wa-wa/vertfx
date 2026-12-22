# NAM のモデル

Neural Amp Modeler（NAM）のモデル（`.nam`）をここに置く。モデルはリポジトリに入れず、配らない（作者ごとにライセンスが違うため）。
TONE3000 などで手に入れたものを、各自で置く。

- TONE3000（https://www.tone3000.com/）: 公式のモデル置き場。ダウンロードにはアカウントが要る。API の規約で一括取得・キャッシュが禁じられているので、手で選んで落とす。
- pelennor2170/NAM_models（https://github.com/pelennor2170/NAM_models）: GitHub のモデル集（GPL-3.0、2023 年までの 263 個）。
  手元で試すのに、ここから Fender Twin Reverb・Marshall JCM2000（Clean・Crunch）を取って使っている。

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
