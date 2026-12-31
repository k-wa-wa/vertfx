# AGENTS.md

vertfx で作業するエージェント向けのルールである。

## 環境

- すべてのコマンドは `nix develop` の中で実行する（faust・cargo・node・python(sympy/numpy/scipy)・ngspice が入る）。
- サーバーは atelier（x86_64-linux）で動かす。開発機の M1 Mac と、本番に予定している Raspberry Pi 5（aarch64-linux）でもビルドできるようにしておく（flake の対象システム）。

## コマンド

| 目的 | コマンド |
| :-- | :-- |
| サンプル音源の再取得・検証 | `./scripts/fetch_samples.sh` |
| キャビの IR の再取得・検証 | `./scripts/fetch_irs.sh` |
| NAM の速さ（標準 WaveNet の単体） | `cargo test --release -p vertfx-dsp --lib bench_standard -- --ignored --nocapture` |
| TS808 と SPICE の突き合わせ（表を出す） | `cargo test --release -p vertfx-dsp --test spice_ts808 -- --nocapture` |
| TS808 の速さ | `cargo test --release -p vertfx-dsp --lib bench_ts808 -- --ignored --nocapture` |
| スプリングリバーブの速さ | `cargo test --release -p vertfx-dsp --lib bench_spring -- --ignored --nocapture` |
| monica と SPICE の突き合わせ | `cargo test --release -p vertfx-dsp --test spice_monica -- --nocapture` |
| monica の速さ | `cargo test --release -p vertfx-dsp --lib bench_monica -- --ignored --nocapture` |
| Stella と SPICE の突き合わせ（表を出す） | `cargo test --release -p vertfx-dsp --test spice_stella -- --nocapture` |
| Stella の速さ | `cargo test --release -p vertfx-dsp --lib bench_stella -- --ignored --nocapture` |
| 実機を録った NAM と回路の比較（stella・monica・ts808・bd2・bbpreamp・bigmuff・zendrive。Big Muff の年代は `bigmuff-gr` などで選ぶ） | `cargo run --release -p vertfx-dsp --example nam_compare -- <id> <モデル.nam>` |
| つまみ違いの NAM をまとめて回路と比較 | `cargo run --release -p vertfx-dsp --example nam_compare -- <id> <つまみ=値,…,level=組:モデル.nam>…` |
| BD-2 の後段と SPICE の突き合わせ（表を出す） | `cargo test --release -p vertfx-dsp --test spice_bd2 -- --nocapture` |
| Zendrive と SPICE の突き合わせ（表を出す） | `cargo test --release -p vertfx-dsp --test spice_zendrive -- --nocapture` |
| Zendrive の速さ | `cargo test --release -p vertfx-dsp --lib bench_zendrive -- --ignored --nocapture` |
| DM-2 と SPICE の突き合わせ（表を出す） | `cargo test --release -p vertfx-dsp --test spice_dm2 -- --nocapture` |
| DM-2 の速さ | `cargo test --release -p vertfx-dsp --lib bench_dm2 -- --ignored --nocapture` |
| Octavia と SPICE の突き合わせ（表を出す） | `cargo test --release -p vertfx-dsp --test spice_octavia -- --nocapture` |
| Octavia の速さ | `cargo test --release -p vertfx-dsp --lib bench_octavia -- --ignored --nocapture` |
| Dumbloid と SPICE の突き合わせ（表を出す） | `cargo test --release -p vertfx-dsp --test spice_dumbloid -- --nocapture` |
| Dumbloid の速さ | `cargo test --release -p vertfx-dsp --lib bench_dumbloid -- --ignored --nocapture` |
| Big Muff と SPICE の突き合わせ（表を出す） | `cargo test --release -p vertfx-dsp --test spice_bigmuff -- --nocapture` |
| Big Muff の速さ | `cargo test --release -p vertfx-dsp --lib bench_bigmuff -- --ignored --nocapture` |
| ルーパーの速さ（多トラック） | `cargo test --release --lib bench_looper -- --ignored --nocapture` |
| 全機材を 32 フレームで実測（2 コア分割の重み表用） | `./target/release/vertfx measure-weights`（`--only bd2,ts808` で絞り込み、`--cpu 2` でコア固定） |
| LTspice の回路図から接続を読み起こす | `python3 scripts/asc_netlist.py <回路図.asc>` |
| 全体のビルド | `./scripts/build.sh` |
| Web UI だけビルド | `npm --prefix web run build` |
| Web UI の i18n 型生成 | `npm --prefix web run i18n:types` |
| Web UI の i18n 検証 | `npm --prefix web run i18n:verify` |
| Web UI のアイコン生成 | `./scripts/gen_icons.sh` |
| Storybook 起動 | `npm --prefix web run storybook` |
| Storybook ビルド | `npm --prefix web run build-storybook` |
| Storybook 用カタログ JSON 再生成 | `./scripts/gen_catalog.sh` |
| Storybook 撮影・比較・ギャラリー生成 | `./scripts/storybook-gallery.sh`（`single` / `capture` / `compare` / `build-gallery`） |
| ケースの図面の検査と STL の書き出し | `nix develop .#cad -c ./scripts/build_enclosure.sh` |
| ケースの 3D ビューをブラウザーで見る | `nix develop .#cad -c ./scripts/view_enclosure.py` |
| K8s マニフェスト検査 | `./k8s/lint.sh` |
| テスト | `cargo test --release --workspace`（DSP のテストは release でないと遅い） |
| 静的検査 | `cargo clippy --release --workspace --all-targets -- -D warnings` と `npm --prefix web run typecheck` |
| 整形 | `cargo fmt` |
| まとめて検査（CI と同じ） | `./scripts/check.sh` |
| Nix パッケージのビルド | `nix build .#vertfx` |
| Pi 5 用 SD イメージのビルド（arm 環境） | `nix build --accept-flake-config .#packages.aarch64-linux.sdImage` |
| 状態空間の再生成 | `python3 scripts/gen_networks.py --check` |
| 起動 | `./target/release/vertfx serve` |
| 開発環境（ワークツリーごとの画面確認） | `./scripts/dev.sh`（下の「ワークツリーごとの開発環境」を見る） |

- `cargo build` は `web/dist/index.html` が無いと止まる（UI をバイナリに埋め込むため）。先に UI をビルドする。

## ワークツリーごとの開発環境

複数のワークツリーで同時に UI を確認するときは `./scripts/dev.sh` を使う（ホットリロードあり）。
`8787`〜`8797` から空いているポートを 1 つ選んで Vite を公開し、`vertfx serve` は `127.0.0.1` の空きポートで動かす。
開く URL（`http://192.168.5.252:<ポート>/`、ホストは `VERTFX_DEV_LAN_HOST` で変更可）が表示され、ブラウザタブのタイトルにブランチ名が付く。`Ctrl+C` で両方止まる。

```bash
./scripts/dev.sh                    # 8787〜8797 の空きポートで起動する
./scripts/dev.sh --wifi-fake ap     # Wi-Fi 設定画面を擬似 AP モードで確認する（ap / client）
./scripts/dev.sh --system-fake      # システム設定画面を擬似モードで確認する（SSH・OS 更新を擬似実行）
./scripts/dev.sh --audio-fake hxstomp # HX Stomp をつないだときの入出力の選択を擬似デバイスで確認する
./scripts/dev.sh --live-demo        # 画面から踏む足元スイッチと、見本のパッチ・曲でライブ運用を試す（保存先は live-demo-state/）
VERTFX_WIFI_FAKE=client VERTFX_SYSTEM_FAKE=1 ./scripts/dev.sh  # 環境変数でも指定できる
```

## 層と依存の向き

上の層から下の層へだけ依存してよい（下の層から上の層への `use` を禁止する）。DSP は別クレート `vertfx-dsp` に切り出し、外の I/O・サーバー・cpal に依存できないようにしている。`vertfx-dsp` はファイルを読まない。WAV・IR・NAM の読み込みは `src/assets/` が受け持つ。

```text
main.rs          CLI（clap）の定義と振り分けだけ
app/             serve / render / bench の組み立て
├ server/        HTTP・WebSocket と、UI との取り決め
├ audio_io/      cpal（デバイス一覧・録音・再生・時計・バッファサイズ）
├ midi/          ALSA の MIDI 入力（専用のスレッドで受け、番号と値だけを渡す）
└ control/       配線の管理（制御スレッド）と Engine
   └ realtime/   音声スレッドで回す部分（ヒープ確保禁止）
      └ nodes/   NodeDsp・ParamSpec・カタログ・製品ごとのつなぎ
         ├ assets/   WAV（Sample）・IR・NAM の読み込み
         └ vertfx-dsp（crates/vertfx-dsp/）  信号処理。外の I/O・サーバー・cpal に依存しない
offline/         固定チェーン（chain・params）。render / bench / tests/dsp.rs 専用
storage.rs       永続ファイルの安全な書き込みと保存先パス（どの層からも使う下回り）
sync.rs          AtomicF32（どの層からも使う下回り）
```

## テストの考え方

- テストは、今の動作が今後の変更で壊れたときに気づくために書く。「どんなバグが入ったら落ちるか」を言えないテストは書かない。
- 画面のテストは、人が使う順に操作し、その結果（値・表示・保存された状態）で確かめる。
- 新しいテストは、わざと不具合を入れて落ちることを一度確かめる。

## ルール

- DSP の原本は `resources/gear/*/*.dsp` である（共通ライブラリ `common.lib` と `gen/` は `dsp/` に置く）。Faust が生成した Rust はコミットしない（`crates/vertfx-dsp/build.rs` が毎回生成する）。
- `dsp/gen/` は `scripts/gen_networks.py` の生成物である。手で編集せず、スクリプトを直して生成し直す。
- 384kHz で回す部分（`bd2_core.dsp`）では `ma.SR` を使わない（192kHz で頭打ちになる）。`common.lib` の `SR` / `K` を使う。
- 音声スレッドで呼ばれる処理（`Engine::render` から下）では、ヒープ確保・ロック・I/O をしない。`tests/no_alloc.rs` で確かめている。
  配線の変更は `src/control/`（制御スレッド）で部品と順番を作り、命令の列で `src/realtime/rig.rs` へ渡す。要らなくなったものは、ごみの列で制御スレッドへ返して解放する。
- 新しいエフェクトは、回路を `crates/vertfx-dsp/src/circuits/` に、製品情報（名前・副題・ジャンル・表示設定・DK 法かどうか等）を `resources/gear/<モデル>/gear.toml` に置き、`src/nodes/`（`params.rs`・`impls.rs`・`catalog.rs`）に部品（`NodeDsp`）と `params_of`・`create` を足す。UI は `Product` と `ParamSpec` から描画とつまみを作るので、通常は Web 側を変えなくてよい（独自の筐体外観や回路図を足すときは `resources/gear/<モデル>/face.css` や `schematic.tsx` を置く）。
- サーバーと UI の取り決め（状態・操作・計測値）を変えたら、`docs/graph.md` と `web/src/api.ts` を合わせて直す。
- 画面は直観的に操作できることを重視する。状態や操作は色・アイコン等で示し、文言は、エラーや取り消せない操作の確認など、無いと判断できないものに限って付ける。
- 画面の文言は `web/src/i18n/locales/ja.json` に置き、コードへ直接書かない（追加・変更時は `npm --prefix web run i18n:types` と `npm --prefix web run i18n:verify` を通す）。
- 画面の文言（サーバーから画面に出すエラーや状態文を含む）は、です・ます調にする（下の「文書とコメントは、である・する調」とは対象が異なる）。原則は [Apple HIG の Writing](https://developer.apple.com/design/human-interface-guidelines/writing) と [NN/g のエラー文ガイドライン](https://www.nngroup.com/articles/error-message-guidelines/) に従う。
- UI の動きは `@nuage/ui` に揃える。シートと進む・戻るは `--duration-nav` と `--ease-nav`、閉じる動きは `Presence` または `Modal` で `--duration-exit` と `--ease-exit` を使う。
  押すときは `--duration-press` と `--ease-snappy`、戻すときは `--duration-release` と `--ease-spring` を使う。JS も `usePrefersReducedMotion` に従う。
  LED・つまみの値・ケーブルに動きを足さず、メーターの追従は変えない。
- UI では、1 秒に 10 回変わる計測値を React Flow のノード・ケーブルのデータに入れない（`NodeLiveContext` から読む）。
  入れると更新のたびにケーブルの要素が作り直され、iOS の Safari がタップを押したことにしなくなる。
  計測値で要素を出し入れするのも同じ理由で避ける。確かめるときは、URL に `?debug` を付けて開くと、
  タップの前後に届いたイベントと画面の変化がサーバーのログ（`タップ:`）に出る。
- パッチ・シーン・セットリスト・足元のスイッチは `src/control/library.rs`（保存形式と位置の動き）・`live.rs`（適用）・`foot.rs`（短押し・長押し）に置く。
  MIDI の受け取りと割り当ての実行は `src/server/foot.rs` のスレッドで行い、音声スレッドでは扱わない。保存形式を変えたら `LIBRARY_VERSION` と `docs/graph.md` を合わせて直す。
  保存先の一覧と壊れたときの扱いは `docs/storage.md` にまとめる。
- `src/offline/chain.rs` と `src/offline/params.rs` は、`vertfx render` / `bench` と `tests/dsp.rs` が使う固定の連結である。サーバーは使わない。
- 回路の定数や近似を変えたら、`resources/gear/<モデル>/model.md`（例: `resources/gear/bd2/model.md`・`resources/gear/ts808/model.md`・`resources/gear/dm2/model.md`）を合わせて直す。参照した資料と、近似した理由を必ず残す。
- 回路図からペダルを足すときは、スキル `.agents/skills/pedal-add/SKILL.md` の手順に従う。参照回路（`resources/gear/<モデル>/<id>.cir`）との突き合わせのテストを通すまでを一つの仕事とする。
- 既存のペダルに間違いが無いかを、資料・写真・実機の NAM と照らして洗い直すときは、スキル `.agents/skills/pedal-verify/SKILL.md` に従う。機材ごとの確認状況は `docs/gear-verification.md` にあり、照合したら更新する。
- 推定で作ったペダルを、写真・資料・録音などの新しい証拠で直すときは、スキル `.agents/skills/pedal-refine/SKILL.md` に従う。
- TS808 の部品の定数を変えたら、`resources/gear/ts808/ts808.cir` も合わせて直す（突き合わせのテストが外れる）。
- 回路のソルバー（`crates/vertfx-dsp/src/solver/dk.rs`）を変えたら、使う各ペダルの SPICE との突き合わせのテスト（`spice_*`）と速さの測定（`bench_*`）で、出力・歪み・未収束の回数・速さが悪くなっていないことを確かめる。
- NAM の計算（`crates/vertfx-dsp/src/nam.rs`）を変えたら、公式の実装との一致のテスト（`cargo test --release -p vertfx-dsp --lib nam`）を通し、`docs/nam.md` の速さを測り直す。
  参照の出力（`tests/fixtures/nam/out_*.wav`）は、NeuralAmpModelerCore の `tools/render` で `in.wav` を処理して作り直せる。
- サンプル音源と IR はライセンスが確かなもの（CC0 など）だけを使い、出典を `resources/samples/README.md`・`resources/irs/README.md` に書く。同梱対象として確認済みの CC0 ファイル（`.gitignore` で例外許可したもの）だけをコミットし、私用やライセンス不明な WAV はコミットしない。
- 文書とコメントは日本語の、である・する調で書く。
- 周辺の画面を足したり状態を増やしたりしたら、対応する Storybook のストーリー（`web/src/stories/*.stories.tsx`）も追加する（機材外観一覧はカタログから自動生成される）。
- 機材・つまみ定義（`src/nodes/params.rs`）・プリセット（`src/nodes/presets.rs`）・ジャンル（`GENRES`）を追加・変更したときは、`./scripts/gen_catalog.sh` で `web/src/stories/catalog.generated.json` を再生成する。
- ケースの寸法は `hardware/enclosure/dimensions.scad` だけに書き、値ごとに出どころの区分（公式・有志・販売店・仮・設計）を付ける。形や寸法を変えたら `./scripts/build_enclosure.sh` を通し、`hardware/enclosure/README.md` を合わせて直す。
- lint の設定はルート `Cargo.toml` の `[workspace.lints]` にある。警告を残さない（CI で `-D warnings` にしている）。
- 未リリースなので、後方互換のためのコード（旧形式の読み込み・別名・移行期間）は足さない。ただし、テスト機（Raspberry Pi）は OTA で更新して使い続ける。更新で起動しなくなる変更や、`/var/lib/vertfx` の `library.json`・`settings.json`・追加した NAM・`ssh-state/`・`hostname-state/`、Wi-Fi 設定を失う変更はしない。避けられないときは、作業の前に人間に確かめる。

## 変更先の手引き

主な変更先は下表のとおりである。

| 直すもの | 見るファイル |
| :-- | :-- |
| Web の全体 CSS（画面・部品ごと） | `web/src/style.css`（`@import` 順）と `web/src/styles/`（`base.css`・`topbar.css`・`pedal.css`・`amp-cab.css`・`cable.css`・`inspector.css`・`settings.css`・`overlays.css`・`browser.css`・`schematic.css`） |
| 配線キャンバスのノード同期・移動・ゴミ箱・挿入 | `web/src/workspace/useNodeSyncAndDrag.ts` |
| 配線キャンバスのケーブル接続・つなぎ替え・接続ガイド | `web/src/workspace/useCableConnections.ts` |
| 配線画面の 10Hz 更新ラッパー・ノード種別割り当て | `web/src/workspace/slots.tsx` |
| 配線画面全体の組み立て・モーダル開閉・WS 接続 | `web/src/App.tsx` |
| パラメータ面板の枠・電源・シーン展開・削除 | `web/src/InspectorPanel.tsx` |
| パラメータ面板の中身（入力・出力・エフェクト・ポート選択） | `web/src/inspector/`（`InputSection.tsx`・`OutputSection.tsx`・`EffectSection.tsx`・`PortSelect.tsx`） |
| HTTP / WebSocket サーバー（`App`・`serve`・ルーター・共通応答） | `src/server/mod.rs` |
| 静的配信とキャプティブポータルのリダイレクト | `src/server/static_files.rs` |
| NAM パックの追加とサンプル音源配信の API | `src/server/media.rs` |
| Wi-Fi 設定・システム設定の HTTP API | `src/server/wifi.rs`・`src/server/system.rs` |
| オーディオ機器の監視・再接続 | `src/server/devices.rs` |
| 計測値・状態の定期配信（10Hz） | `src/server/status.rs` |
| WebSocket 接続・音声中継 | `src/server/ws.rs` |
| WebSocket の操作適用・取り決め（`Command`・`state_json`） | `src/server/commands.rs`・`src/server/protocol.rs` |
| 足元スイッチ（MIDI・擬似スイッチ）・チューナー配信 | `src/server/foot.rs`・`src/server/tuner.rs` |
| サーバーのテスト | `src/server/tests.rs` |
| システム管理（`SystemManager` 本体） | `src/system/mod.rs` |
| システム管理の定数・設定・型定義 | `src/system/config.rs`・`src/system/types.rs` |
| `settings.json`・バージョン確認・更新検証 | `src/system/settings.rs` |
| SSH・ホスト名・OTA 更新・電源オフ | `src/system/ssh.rs`・`src/system/hostname.rs`・`src/system/update.rs`・`src/system/power.rs` |
| システム管理の特権操作（root 側） | `src/system/ops.rs` |
| システム設定の擬似モード・温度読み取り | `src/system/fake.rs`・`src/system/thermal.rs` |
| システム管理のテスト | `src/system/tests.rs` |
| ルーパーの公開型・制御ハンドル・`process`・`tick_sample` | `src/realtime/looper/mod.rs` |
| ルーパーのチャンク・スロット・サンプル読み書き | `src/realtime/looper/storage.rs` |
| ルーパーの操作振り分け（`exec_action`）・録音・重ね録り・トラック選択・ミュート・短押し取り消し・置換 | `src/realtime/looper/recording.rs` |
| ルーパーの取り消し・フェード解放・消去 | `src/realtime/looper/undo.rs` |
| ルーパーの漸進的合成・波形更新 | `src/realtime/looper/merge.rs`・`src/realtime/looper/wave.rs` |
| ルーパーのテスト | `src/realtime/looper/tests.rs`・`src/realtime/looper/matrix_tests.rs` |
