# vertfx

電子回路の物理モデルで動くギターエフェクトである。
いまは BOSS BD-2（Blues Driver）を WDF（Wave Digital Filter）で回路図から組み立てたものを持つ。
アンプは Neural Amp Modeler（NAM）のモデルを選んで使い、キャビネットは IR で鳴らす。
Fender Deluxe Reverb（AB763 Normal チャンネル）を DK 法の状態空間で組んだ回路モデルも、実験的なアンプとして選べる。
サーバーで DSP を回し、ブラウザ（iPhone の Safari など）から操作して音を聴く。

- 入力: サーバーに置いた WAV（ドライのギター音）をループ再生する。
- 出力: ブラウザへ PCM を配信して端末で鳴らす。または、サーバーにつないだオーディオデバイスから鳴らす。
- 操作: BD-2 の GAIN / TONE / LEVEL、改造（トーン回路の C15、ダイオード、JFET）、原音との A/B 切替、
  アンプの選択（OFF・NAM・回路モデル）とつまみ、キャビ（簡易 EQ か IR）の選択。
- 連結: 入力 → BD-2 → アンプ → キャビ → マスター → リミッター。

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

ブラウザで `http://<サーバーのアドレス>:8787/` を開き、「この端末で聴く」をタップしてから再生する。

- 待ち受けアドレスは `--listen`（環境変数 `VERTFX_LISTEN`）で変える。音源のディレクトリは `--samples`（`VERTFX_SAMPLES`）、IR のディレクトリは `--irs`（`VERTFX_IRS`）、NAM のディレクトリは `--nams`（`VERTFX_NAMS`）で変える。
- 認証は無い。信頼できるネットワーク（Tailscale など）の中だけで使う。
- サーバーのファイアウォールで TCP 8787 を通しておく。

## その他のコマンド

```bash
vertfx render in.wav out.wav --set gain=0.7 --set tone_cap_nf=68   # オフライン処理
vertfx bench --seconds 10                                          # 処理速度（実時間の何倍か）
vertfx params                                                      # パラメータの一覧
vertfx devices                                                     # 出し先の一覧
```

## 構成

| 場所 | 中身 |
| :-- | :-- |
| `dsp/` | 回路のモデル（Faust）。`build.rs` が `faust -lang rust` で Rust に変換する |
| `dsp/gen/` | `scripts/gen_networks.py` が生成する状態空間（固定トーンスタック＋クリッパー） |
| `src/dsp/` | オーバーサンプリング、BD-2 のつなぎ、NAM（`nam.rs`）、アンプの回路（`deluxe.rs`・`tubes.rs`・`dk.rs`）、IR の畳み込み、エフェクトチェーン |
| `src/engine.rs` | 音源の再生とチェーンを回すエンジン（音声スレッド側） |
| `src/output.rs` | 出し先（ブラウザ配信 / cpal のデバイス） |
| `src/server.rs` | HTTP・WebSocket（axum） |
| `web/` | 操作画面（React + TypeScript、Vite） |
| `samples/` | サンプル音源（WAV は取得スクリプトで置く） |
| `irs/` | キャビの IR（WAV は取得スクリプトで置く） |
| `nams/` | NAM のモデル（各自で置く。コミットしない） |
| `tests/fixtures/nam/` | NAM の計算が公式の実装と一致するかを確かめるモデルと参照の出力（MIT） |
| `docs/` | 仕様（`spec.md`）、回路モデルの説明（`bd2-model.md`・`deluxe-model.md`）、NAM の扱い（`nam.md`） |
