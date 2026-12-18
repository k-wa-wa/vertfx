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
  ペダルとアンプのつまみは上下にドラッグして調整する。操作中はつまみと現在値を拡大表示する。
  ペダルはフットスイッチで ON/OFF を切り替え、筐体の空き部分をタップして面板を開く。通常は機材の位置を固定する。
  左下の全体表示ボタンの上にある手のアイコンで配置モードを切り替える。機材を追加してもモードは変わらない。
  配置中はつまみやフットスイッチも含めて箱全体をドラッグできる。端子の配線はどちらのモードでも行える。
  アンプとキャビは箱のタップで ON/OFF、WAV の入力は再生/停止、ブラウザの出力は「この端末で聴く」が切り替わる。
  長押しでつまみなどの面板を開く。迷子になったら左下の「中心へ」で、置いた箱が全部見えるところへ戻る。
  右上の歯車の設定で「デバッグモード」を入れると、上のバーにリミッター・DSP 負荷・未収束、エフェクトの箱に処理負荷が出る（端末ごとに残る）。
- 入力: 入力の箱をいくつでも置ける。箱ごとに、サーバーに置いた WAV（ドライのギター音）のループ再生か、
  サーバーにつないだオーディオインターフェース（USB など）の入力チャンネルを選ぶ。
- 出力: 出力の箱をいくつでも置ける。箱ごとに、ブラウザへの配信（端末がどの出力を聴くか選ぶ）か、インターフェースの出力チャンネルを選ぶ。
- 最初は WAV の入力とブラウザの出力が 1 つずつ、つながずに置いてある。
- 置けるもの: BD-2（改造つき）、TS808（回路モデル、[resources/gear/ts808/model.md](resources/gear/ts808/model.md)）、Jan Ray（回路モデル、[resources/gear/janray/model.md](resources/gear/janray/model.md)）、AC Booster・RC Booster・BB Preamp（Xotic 3 兄弟の回路モデル、[resources/gear/xotic/model.md](resources/gear/xotic/model.md)）、Stella（推定回路モデル、[resources/gear/stella/model.md](resources/gear/stella/model.md)）、monica（推定回路モデル、[resources/gear/monica/model.md](resources/gear/monica/model.md)）、Zendrive（回路モデル、[resources/gear/zendrive/model.md](resources/gear/zendrive/model.md)）、Dumbloid Special（互換基板の回路モデル、[resources/gear/dumbloid/model.md](resources/gear/dumbloid/model.md)）、Octavia（回路モデル、[resources/gear/octavia/model.md](resources/gear/octavia/model.md)）、Big Muff π（全部品を交換できる回路モデル、[resources/gear/bigmuff/model.md](resources/gear/bigmuff/model.md)）、NAM の各モデル、回路モデル Deluxe（実験的）、IR の各キャビ、簡易キャビ（EQ）、リバーブ（zita-rev1）、スプリングリバーブ（ばねの物理モデル、[resources/gear/spring/model.md](resources/gear/spring/model.md)）、ディレイ、DM-2（BBD アナログディレイの回路モデル、[resources/gear/dm2/model.md](resources/gear/dm2/model.md)）。

回路のモデルと近似の説明は [resources/gear/bd2/model.md](resources/gear/bd2/model.md)（BD-2）と [resources/gear/deluxe/model.md](resources/gear/deluxe/model.md)（回路モデルのアンプ）、
NAM の扱いは [docs/nam.md](docs/nam.md) にある。

## 使い方

```bash
nix develop                    # faust・cargo・node が入った環境に入る
# resources/nams/ に NAM のモデル（.nam）を各自で置く（resources/nams/README.md）
./scripts/build.sh             # Web UI とサーバーをビルドする
./target/release/vertfx serve  # 0.0.0.0:8787 で待ち受ける
```

ブラウザで `http://<サーバーのアドレス>:8787/` を開き、入力と出力をケーブルでつなぎ、入力の箱をタップする。
再生が始まり、その端末で聴き始める（聴く出力は、出力の箱のタップで選び直せる）。

- 待ち受けアドレスは `--listen`（環境変数 `VERTFX_LISTEN`、ポート `0` で空きポート）で変える。音源のディレクトリは `--samples`（`VERTFX_SAMPLES`）、IR のディレクトリは `--irs`（`VERTFX_IRS`）、NAM のディレクトリは `--nams`（`VERTFX_NAMS`）、配線を保存するファイルは `--graph`（`VERTFX_GRAPH`、既定 `graph.json`）、オーディオインターフェースのバッファサイズは `--buffer-size`（`VERTFX_BUFFER_SIZE`、画面の設定でも変更でき、未指定時は配線ファイルの値または `128` サンプル・`0` でデバイスの既定値）で変える。
- オーディオインターフェースは、入力・出力の箱の面板でチャンネルを選ぶと使い始める（同時に使えるのは 1 台）。一覧はサーバーの起動時に作るので、後から挿したら起動し直す。
- 認証は無い。信頼できるネットワーク（Tailscale など）の中だけで使う。
- サーバーのファイアウォールで TCP 8787 を通しておく。

### ワークツリーごとの開発環境（ホットリロード + ポート自動選択）

複数のワークツリーで同時に UI を確認するときは `./scripts/dev.sh` を使う。`8787`〜`8797` から空いているポートを 1 つ選んで Vite を公開し、`vertfx serve` は `127.0.0.1` の空きポートへ繋ぐ。開く URL（`http://192.168.5.252:<ポート>/`、ホストは `VERTFX_DEV_LAN_HOST` で変更可）が表示され、開発中のブラウザタブのタイトルにブランチ名が付く。`Ctrl+C` で両方止まる。

```bash
./scripts/dev.sh                    # 8787〜8797 の空きポートで起動する
./scripts/dev.sh --wifi-fake ap     # Wi-Fi 設定画面を擬似 AP モードで確認する（ap / client）
./scripts/dev.sh --system-fake      # システム設定画面を擬似モードで確認する（SSH・OS 更新を擬似実行）
VERTFX_WIFI_FAKE=client VERTFX_SYSTEM_FAKE=1 ./scripts/dev.sh
```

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
| `dsp/` | 全モデルで共通の Faust ライブラリ（`common.lib`）と、`scripts/gen_networks.py` が生成する状態空間（`dsp/gen/`） |
| `resources/gear/` | 機材ごとのディレクトリ（`gear.toml`・`model.md`・`*.cir`・`schematic.tsx`・`face.css`・`*.dsp`）。ルートの `build.rs` が `gear.toml` からカタログを生成し、`crates/vertfx-dsp/build.rs` が `*.dsp` を `faust -lang rust` で Rust に変換する |
| `crates/vertfx-dsp/` | 信号処理の専用クレート（`core/` 共通定数・オーバーサンプリング・IR 畳み込み・Faust 取り込み、`solver/` DK 法・真空管、`circuits/` 各回路モデル、`nam.rs`・`spring.rs`） |
| `src/assets/` | WAV 音源・キャビ IR・NAM モデルの読み込み |
| `src/nodes/` | 配線に置ける部品（`NodeDsp`）・`ParamSpec`・製品カタログ・製品ごとのつなぎ |
| `src/realtime/` | 音声スレッドで回す部分（ヒープ確保禁止: `rig.rs`、`Meters`、`MAX_BLOCK`） |
| `src/control/` | 配線の管理（制御スレッド）と `Engine` |
| `src/audio_io/` | オーディオインターフェースの一覧・録音・再生・時計・バッファサイズ |
| `src/server/` | HTTP・WebSocket（axum）と UI との取り決め |
| `src/offline/` | `render`・`bench`・`tests/dsp.rs` 専用の固定チェーン |
| `src/app/`・`src/main.rs` | CLI（clap）と各サブコマンドの組み立て |
| `web/` | 操作画面（React + TypeScript、Vite） |
| `.agents/skills/` | エージェント向けの手順（`pedal-add`: 回路図からペダルを作る、`pedal-refine`: 推定ペダルを新しい証拠で直す） |
| `resources/samples/` | サンプル音源（CC0 の既定 4 本を同梱。再取得・検証は `scripts/fetch_samples.sh`） |
| `resources/irs/` | キャビの IR（CC0 の既定 2 本を同梱。再取得・検証は `scripts/fetch_irs.sh`） |
| `resources/nams/` | NAM のモデル（各自で置く。コミットしない） |
| `tests/fixtures/nam/` | NAM の計算が公式の実装と一致するかを確かめるモデルと参照の出力（MIT） |
| `docs/` | 仕様（`spec.md`）、自由配線（`graph.md`）、NAM の扱い（`nam.md`）。機材ごとの記録は `resources/gear/*/model.md` |
