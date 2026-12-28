# vertfx

ペダルの回路を物理モデルで再現し、抵抗やコンデンサまで弄れるギター用マルチプロセッサーである。
床にエフェクターを広げる感覚で、自由に並べてルーティングできる。

## 使い方

```bash
nix develop                    # faust・cargo・node が入った環境に入る
./scripts/build.sh             # Web UI とサーバーをビルドする
./target/release/vertfx serve  # http://<サーバーのアドレス>:8787/ で開く（認証は無い。信頼できるネットワークだけで使う）
./target/release/vertfx serve --help  # 待ち受けアドレス・音源・IR・NAM の場所などの指定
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
| `crates/vertfx-dsp/` | 信号処理の専用クレート（`core/` 共通定数・オーバーサンプリング・IR 畳み込み・Faust 取り込み、`solver/` DK 法、`circuits/` 各回路モデル、`nam.rs`・`spring.rs`） |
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
| `resources/nams/` | NAM のモデル（MIT の A2 モデル 2 本を `bundled/` に同梱。追加のモデルは `VERTFX_STATE_DIR/nams/` に置く） |
| `tests/fixtures/nam/` | NAM の計算が公式の実装と一致するかを確かめるモデルと参照の出力（MIT） |
| `docs/` | 仕様（`spec.md`）、自由配線（`graph.md`）、NAM の扱い（`nam.md`）。機材ごとの記録は `resources/gear/*/model.md` |
