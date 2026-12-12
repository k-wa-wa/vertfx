# vertfx

電子回路の物理モデルで動くギターエフェクトである。
いまは BOSS BD-2（Blues Driver）を WDF（Wave Digital Filter）で回路図から組み立てたものを持つ。
アンプは Neural Amp Modeler（NAM）のモデルを選んで使い、キャビネットは IR で鳴らす。
Fender Deluxe Reverb（AB763 Normal チャンネル）を DK 法の状態空間で組んだ回路モデルも、実験的なアンプとして選べる。
サーバーで DSP を回し、ブラウザ（iPad・iPhone の Safari など）から操作して音を聴く。

- 画面: エフェクトを床に自由に置き、パッチケーブルでつなぐキャンバスである。決まった順番は無い（[docs/graph.md](docs/graph.md)）。
  「＋」からジャンル（入出力・歪み・アンプ・キャビネット・空間系・ルーティング）と製品を選んで置く。
  歪みと空間系は実物に寄せたペダル、アンプはコンボアンプ、キャビはスピーカーキャビネットの箱になり、つまみの位置が見える。
  ルーティングの「ループスイッチャー」は 4 つのループを持つ。ループごとの SEND と RETURN（上の辺の端子）の間にペダルを挟み、
  下のフットスイッチを踏んだループだけ通す（いくつでも同時に入れられる）。
  箱をタップすると、エフェクトは ON/OFF、WAV の入力は再生/停止、ブラウザの出力は「この端末で聴く」が切り替わる（スイッチャーはフットスイッチで切り替える）。
  長押しでつまみなどの面板を開く。迷子になったら左下の「中心へ」で、置いた箱が全部見えるところへ戻る。
  右上の歯車の設定で「デバッグモード」を入れると、上のバーにリミッター・DSP 負荷・未収束、エフェクトの箱に処理負荷が出る（端末ごとに残る）。
- 入力: 入力の箱をいくつでも置ける。箱ごとに、サーバーに置いた WAV（ドライのギター音）のループ再生か、
  サーバーにつないだオーディオインターフェース（USB など）の入力チャンネルを選ぶ。
- 出力: 出力の箱をいくつでも置ける。箱ごとに、ブラウザへの配信（端末がどの出力を聴くか選ぶ）か、インターフェースの出力チャンネルを選ぶ。
- 最初は WAV の入力とブラウザの出力が 1 つずつ、つながずに置いてある。
- 置けるもの: BD-2（改造つき）、TS808（回路モデル、[docs/ts808-model.md](docs/ts808-model.md)）、Jan Ray（回路モデル、[docs/janray-model.md](docs/janray-model.md)）、AC Booster・RC Booster・BB Preamp（Xotic 3 兄弟の回路モデル、[docs/xotic-model.md](docs/xotic-model.md)）、Stella（推定回路モデル、[docs/stella-model.md](docs/stella-model.md)）、monica（推定回路モデル、[docs/monica-model.md](docs/monica-model.md)）、NAM の各モデル、回路モデル Deluxe（実験的）、IR の各キャビ、簡易キャビ（EQ）、リバーブ（zita-rev1）、ディレイ。
- 置けるもの: BD-2（改造つき）、TS808（回路モデル、[docs/ts808-model.md](docs/ts808-model.md)）、Jan Ray（回路モデル、[docs/janray-model.md](docs/janray-model.md)）、AC Booster・RC Booster・BB Preamp（Xotic 3 兄弟の回路モデル、[docs/xotic-model.md](docs/xotic-model.md)）、Stella（推定回路モデル、[docs/stella-model.md](docs/stella-model.md)）、Zendrive（回路モデル、[docs/zendrive-model.md](docs/zendrive-model.md)）、NAM の各モデル、回路モデル Deluxe（実験的）、IR の各キャビ、簡易キャビ（EQ）、リバーブ（zita-rev1）、ディレイ。
- 置けるもの: BD-2（改造つき）、TS808（回路モデル、[docs/ts808-model.md](docs/ts808-model.md)）、Jan Ray（回路モデル、[docs/janray-model.md](docs/janray-model.md)）、AC Booster・RC Booster・BB Preamp（Xotic 3 兄弟の回路モデル、[docs/xotic-model.md](docs/xotic-model.md)）、Stella（推定回路モデル、[docs/stella-model.md](docs/stella-model.md)）、NAM の各モデル、回路モデル Deluxe（実験的）、IR の各キャビ、簡易キャビ（EQ）、リバーブ（zita-rev1）、ディレイ、DM-2（BBD アナログディレイの回路モデル、[docs/dm2-model.md](docs/dm2-model.md)）。
- 置けるもの: BD-2（改造つき）、TS808（回路モデル、[docs/ts808-model.md](docs/ts808-model.md)）、Jan Ray（回路モデル、[docs/janray-model.md](docs/janray-model.md)）、AC Booster・RC Booster・BB Preamp（Xotic 3 兄弟の回路モデル、[docs/xotic-model.md](docs/xotic-model.md)）、Stella（推定回路モデル、[docs/stella-model.md](docs/stella-model.md)）、Octavia（回路モデル、[docs/octavia-model.md](docs/octavia-model.md)）、NAM の各モデル、回路モデル Deluxe（実験的）、IR の各キャビ、簡易キャビ（EQ）、リバーブ（zita-rev1）、ディレイ。

回路のモデルと近似の説明は [docs/bd2-model.md](docs/bd2-model.md)（BD-2）と [docs/deluxe-model.md](docs/deluxe-model.md)（回路モデルのアンプ）、
NAM の扱いは [docs/nam.md](docs/nam.md) にある。

## 使い方

```bash
nix develop                    # faust・cargo・node が入った環境に入る
./scripts/fetch_samples.sh     # サンプル音源（CC0）を取得する
./scripts/fetch_irs.sh         # キャビの IR（CC0）を取得する
# nams/ に NAM のモデル（.nam）を各自で置く（nams/README.md）
./scripts/build.sh             # Web UI とサーバーをビルドする
./target/release/vertfx serve  # 0.0.0.0:8787 で待ち受ける
```

ブラウザで `http://<サーバーのアドレス>:8787/` を開き、入力と出力をケーブルでつなぎ、入力の箱をタップする。
再生が始まり、その端末で聴き始める（聴く出力は、出力の箱のタップで選び直せる）。

- 待ち受けアドレスは `--listen`（環境変数 `VERTFX_LISTEN`）で変える。音源のディレクトリは `--samples`（`VERTFX_SAMPLES`）、IR のディレクトリは `--irs`（`VERTFX_IRS`）、NAM のディレクトリは `--nams`（`VERTFX_NAMS`）、配線を保存するファイルは `--graph`（`VERTFX_GRAPH`、既定 `graph.json`）で変える。
- オーディオインターフェースは、入力・出力の箱の面板でチャンネルを選ぶと使い始める（同時に使えるのは 1 台）。一覧はサーバーの起動時に作るので、後から挿したら起動し直す。
- 認証は無い。信頼できるネットワーク（Tailscale など）の中だけで使う。
- サーバーのファイアウォールで TCP 8787 を通しておく。

## その他のコマンド

```bash
vertfx render in.wav out.wav --set gain=0.7 --set tone_cap_nf=68   # オフライン処理（固定の連結 BD-2 → アンプ → キャビ）
vertfx bench --seconds 10                                          # 処理速度（実時間の何倍か）
vertfx params                                                      # パラメータの一覧
vertfx devices                                                     # オーディオインターフェースの一覧
```

## 構成

| 場所 | 中身 |
| :-- | :-- |
| `dsp/` | 回路のモデル（Faust）。`build.rs` が `faust -lang rust` で Rust に変換する |
| `dsp/gen/` | `scripts/gen_networks.py` が生成する状態空間（固定トーンスタック＋クリッパー） |
| `src/dsp/` | オーバーサンプリング、BD-2 のつなぎ、NAM（`nam.rs`）、アンプの回路（`deluxe.rs`・`tubes.rs`・`dk.rs`）、TS808（`ts808.rs`）、Jan Ray（`janray.rs`）、Xotic 3 兄弟（`xotic.rs`）、Stella 推定回路（`stella.rs`）、monica 推定回路（`monica.rs`）、IR の畳み込み、エフェクトチェーン |
| `src/dsp/` | オーバーサンプリング、BD-2 のつなぎ、NAM（`nam.rs`）、アンプの回路（`deluxe.rs`・`tubes.rs`・`dk.rs`）、TS808（`ts808.rs`）、Jan Ray（`janray.rs`）、Xotic 3 兄弟（`xotic.rs`）、Stella 推定回路（`stella.rs`）、Zendrive（`zendrive.rs`）、IR の畳み込み、エフェクトチェーン |
| `src/dsp/` | オーバーサンプリング、BD-2 のつなぎ、NAM（`nam.rs`）、アンプの回路（`deluxe.rs`・`tubes.rs`・`dk.rs`）、TS808（`ts808.rs`）、Jan Ray（`janray.rs`）、Xotic 3 兄弟（`xotic.rs`）、Stella 推定回路（`stella.rs`）、DM-2（`dm2.rs`）、IR の畳み込み、エフェクトチェーン |
| `src/dsp/` | オーバーサンプリング、BD-2 のつなぎ、NAM（`nam.rs`）、アンプの回路（`deluxe.rs`・`tubes.rs`・`dk.rs`）、TS808（`ts808.rs`）、Jan Ray（`janray.rs`）、Xotic 3 兄弟（`xotic.rs`）、Stella 推定回路（`stella.rs`）、Octavia（`octavia.rs`）、IR の畳み込み、エフェクトチェーン |
| `src/engine.rs` | 入力（音源の再生か USB 入力）と配線を回すエンジン（音声スレッド側） |
| `src/graph.rs`・`src/rig.rs` | 配線の管理（制御スレッド）と、配線を音声スレッドで回す部分 |
| `src/dsp/nodes.rs` | 配線に置ける部品（ノード）と製品の一覧 |
| `src/input.rs` | オーディオインターフェースの録音 |
| `src/output.rs` | 音を作る時計（サーバーの時計か、インターフェースのコールバック）と、ブラウザ出力の配信 |
| `src/server.rs` | HTTP・WebSocket（axum） |
| `web/` | 操作画面（React + TypeScript、Vite） |
| `spice/` | 回路モデルと突き合わせる SPICE の参照回路（`tests/spice_*.rs` が ngspice で解く） |
| `.agents/skills/` | エージェント向けの手順（`circuit-pedal`: 回路図からペダルを作る） |
| `samples/` | サンプル音源（WAV は取得スクリプトで置く） |
| `irs/` | キャビの IR（WAV は取得スクリプトで置く） |
| `nams/` | NAM のモデル（各自で置く。コミットしない） |
| `tests/fixtures/nam/` | NAM の計算が公式の実装と一致するかを確かめるモデルと参照の出力（MIT） |
| `docs/` | 仕様（`spec.md`）、自由配線（`graph.md`）、回路モデルの説明（`bd2-model.md`・`deluxe-model.md`・`ts808-model.md`・`janray-model.md`・`xotic-model.md`・`stella-model.md`・`monica-model.md`）、NAM の扱い（`nam.md`） |
| `docs/` | 仕様（`spec.md`）、自由配線（`graph.md`）、回路モデルの説明（`bd2-model.md`・`deluxe-model.md`・`ts808-model.md`・`janray-model.md`・`xotic-model.md`・`stella-model.md`・`zendrive-model.md`）、NAM の扱い（`nam.md`） |
| `docs/` | 仕様（`spec.md`）、自由配線（`graph.md`）、回路モデルの説明（`bd2-model.md`・`deluxe-model.md`・`ts808-model.md`・`janray-model.md`・`xotic-model.md`・`stella-model.md`・`dm2-model.md`）、NAM の扱い（`nam.md`） |
| `docs/` | 仕様（`spec.md`）、自由配線（`graph.md`）、回路モデルの説明（`bd2-model.md`・`deluxe-model.md`・`ts808-model.md`・`janray-model.md`・`xotic-model.md`・`stella-model.md`・`octavia-model.md`）、NAM の扱い（`nam.md`） |
