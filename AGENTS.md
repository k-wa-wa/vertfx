# AGENTS.md

vertfx で作業するエージェント向けのルールである。

## 環境

- すべてのコマンドは `nix develop` の中で実行する（faust・cargo・node・python(sympy/numpy/scipy) が入る）。
- サーバーは atelier（x86_64-linux）で動かす。開発機の M1 Mac と、本番に予定している Raspberry Pi 5（aarch64-linux）でもビルドできるようにしておく（flake の対象システム）。

## コマンド

| 目的 | コマンド |
| :-- | :-- |
| サンプル音源の取得 | `./scripts/fetch_samples.sh` |
| 全体のビルド | `./scripts/build.sh` |
| Web UI だけビルド | `npm --prefix web run build` |
| テスト | `cargo test --release`（DSP のテストは release でないと遅い） |
| 静的検査 | `cargo clippy --release --all-targets` と `npm --prefix web run typecheck` |
| 整形 | `cargo fmt` |
| 状態空間の再生成 | `python3 scripts/gen_networks.py --check` |
| 起動 | `./target/release/vertfx serve` |

- `cargo build` は `web/dist/index.html` が無いと止まる（UI をバイナリに埋め込むため）。先に UI をビルドする。

## ルール

- DSP の原本は `dsp/*.dsp` である。Faust が生成した Rust はコミットしない（`build.rs` が毎回生成する）。
- `dsp/gen/` は `scripts/gen_networks.py` の生成物である。手で編集せず、スクリプトを直して生成し直す。
- 384kHz で回す部分（`bd2_core.dsp`）では `ma.SR` を使わない（192kHz で頭打ちになる）。`common.lib` の `SR` / `K` を使う。
- 音声スレッドで呼ばれる処理（`Engine::render` から下）では、ヒープ確保・ロック・I/O をしない。`tests/no_alloc.rs` で確かめている。
- 回路の定数や近似を変えたら、`docs/bd2-model.md` を合わせて直す。参照した資料と、近似した理由を必ず残す。
- サンプル音源はライセンスが確かなもの（CC0 など）だけを使い、出典を `samples/README.md` に書く。WAV はコミットしない。
- 文書とコメントは日本語の、である・する調で書く。
