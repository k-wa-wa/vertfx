---
name: pedal-add
description: 実在のエフェクター（ペダル）を、公開されている回路図の部品定数や公開情報から vertfx の新しい回路モデルとして追加する手順。ngspice の参照回路と突き合わせて合否を決める。歪み系などの新しいペダルを足すときに使う（既存のペダルを基板写真や録音などの新しい証拠で直すときは pedal-refine を使う）。
---

# 回路図からペダルを作る

公開されている回路図から、ペダルを vertfx のエフェクトとして足す手順である。
回路図を DK 法のソルバ（`crates/vertfx-dsp/src/solver/dk.rs`）にそのまま渡して解き、ngspice で解いた参照回路と突き合わせて合否を決める。

手本は TS808 である。新しいペダルは `resources/gear/<id>/` に `gear.toml`・`model.md`・`<id>.cir` を置き、`crates/vertfx-dsp/src/circuits/<id>.rs` と `crates/vertfx-dsp/tests/spice_<id>.rs` を書く。次のファイルを、ペダルの名前を変えて写すところから始める。
- モデル: `crates/vertfx-dsp/src/circuits/ts808.rs`
- 製品定義: `resources/gear/ts808/gear.toml`
- 参照回路: `resources/gear/ts808/ts808.cir`
- 突き合わせのテスト: `crates/vertfx-dsp/tests/spice_ts808.rs`
- モデルの記録: `resources/gear/ts808/model.md`

以下では `<id>` をペダルの短い名前（例: `rat`、`bigmuff`）とする。

## 0. 始める前に

- `AGENTS.md` を読む。すべてのコマンドは `nix develop` の中で実行する（ngspice もそこに入っている）。
- 製品として載せてよいかを確かめる。回路の定数から自分で組むモデルは載せてよい。他人の録音・学習済みモデル・回路図の画像そのものは、リポジトリに入れない。

## 1. 資料を集める

1. **部品の定数と各段の働き:** ElectroSmash の解析記事（`https://www.electrosmash.com/<名前>-analysis`）が最もまとまっている。
   - 404 になる記事は、Web アーカイブ（`https://web.archive.org/web/2023/<元の URL>`）で読める。
   - HTML から文字を抜き出し、`kΩ`・`uF`・部品表（Bill of Materials）の行を拾う。
2. **接続（どの端子がどこにつながるか）:** 回路図の画像は読み違えやすい。LTspice の回路図ファイル（`.asc`）が公開されていれば、それを使う。
   - `python3 scripts/asc_netlist.py <回路図.asc>` で、部品ごとの端子の節点が出る。
   - `?浮` が付いた端子があれば、読み違いか描き損じである。原因が分かるまで先へ進まない。
   - 知らない部品が出たら、LTspice の部品の定義（`.asy` の `PIN` 行）を見て、スクリプトの `PINS` に足す。
3. **定数と接続を突き合わせる。** 2 つの資料で値・本数が合わないところは、どちらを採ったかと理由を記録に残す。
   - 資料の中で部品番号がぶれていることは珍しくない。番号ではなく、値と役割で対応を取る。
   - **推測で埋めない。** どの資料にも無い値（ポットのカーブなど）は、仮定したことを記録に書く。
4. **実物の回路図が公開されていないペダル（推定回路）を作るとき:**
   - まず公開説明・販売店記事・基板仕様から骨格にできる既知回路を決め（例: Stella は ProCo RAT、monica は TS808）、骨格の定数と推定で足した部分（クリップ構成・EQ・追加段など）を区別する。
   - 後で `pedal-refine` で直す前提で、部品・定数ごとの根拠（どの公開情報や設計上の仮定に基づくか）を必ず残す。

## 2. 記録を書く（`resources/gear/<id>/model.md`）

`resources/gear/ts808/model.md` と同じ節にする。
- 参照した資料（URL。アーカイブで読んだならその URL も）
- 回路（テキストの図と、各段の式・周波数）
- つまみ（ポットの値とカーブ）
- 近似（何を・どうした・影響。影響は 5. で測った値を書く）
- 回路図との相違
- SPICE との突き合わせ
- 処理負荷
- 次に忠実度を上げるなら

推定回路の場合は、さらに「仮定（推定回路の設計根拠と素子定数）」などの節を設け、**骨格にした回路**（例: ProCo RAT・TS808）と**推定で足した部分**を分けて書き、部品ごとの根拠を残す（手本: `resources/gear/stella/model.md`・`resources/gear/monica/model.md`）。

## 3. 参照回路を書く（`resources/gear/<id>/<id>.cir`）

- 回路図のとおりに書く。トランジスタ・ダイオードは SPICE のモデルで入れる。
- モデルで近似する部分（例: エミッタフォロワを理想のバッファにする）は、**副回路にして、テストから差し替えられるようにする**（TS808 の `BUF`）。
  - 近似した版: 実装の確認に使う。
  - 実物の版: 近似の確認に使う。
- ポットの抵抗は `.param` にし、テストがモデルと同じ関数（`pot_values`）で値を入れる。

## 4. モデルを書く（`crates/vertfx-dsp/src/circuits/<id>.rs`）

`Circuit` に素子を足していく。

| 実物 | DK 法での書き方 |
| :-- | :-- |
| 抵抗・コンデンサ・コイル | `resistor`・`capacitor`・`inductor` |
| ポット | 2 本の `resistor`（`ResId` を取っておき、`set_resistance` → `rebuild`） |
| 電源・バイアス | `vsource(.., Source::Dc(V))` |
| オペアンプ | `vcvs(出力, GND, +入力, −入力, 1e5)` |
| エミッタフォロワ・ソースフォロワ（近似するとき） | `vcvs(出力, GND, 入力, GND, 1.0)` |
| ダイオード・トランジスタ・真空管など | `port(a, b)` で外に出し、`Devices::eval` で電流とヤコビアンを返す |

- オーバーサンプリングは 4 倍（192kHz）から始める。外側の部品（オーバーサンプリング・つまみの追従）は `Ts808` を写す。
- 非線形のポートは少ないほど速く、安定する。
  - まず「音を決めている非線形」（クリップ用のダイオード、歪ませるトランジスタ）だけをポートにする。
  - バッファの非線形は近似で落とし、差を 5. で測る。
- `Devices::step_limit` は、ポートの電圧の実際の振れ幅に合わせる（ダイオードなら 0.1V）。
- `crates/vertfx-dsp/src/circuits/mod.rs` に `pub mod <id>;` を足す。

## 5. 突き合わせる（`crates/vertfx-dsp/tests/spice_<id>.rs`）

`crates/vertfx-dsp/tests/spice_ts808.rs` を写し、`cargo test --release -p vertfx-dsp --test spice_<id> -- --nocapture` で実行する。比べるのは次の 2 種類である。
- **小信号の周波数特性:** つまみの端と中央の組み合わせ。
- **歪ませた波形:** 定常になった区間の差と、2〜5 次の高調波。

突き合わせは 2 段に分ける。

1. **実装の確認**（参照回路をモデルと同じ近似にする）: 厳しい基準で比べる。外れたら配線か式が間違っている。
   - TS808 の基準は、2kHz 未満 0.1dB、2kHz 以上 0.5dB、波形 1%、高調波 0.3dB である。
2. **近似の確認**（参照回路を実物に寄せる）: 差を測って記録に書き、記録した値より少し広く基準を取る。推定回路など実機の公開回路図が無い場合は「近似の確認」を行わず、推定回路の参照ネットリストとの「実装の確認」を通す（手本: `crates/vertfx-dsp/tests/spice_stella.rs`）。

**わざと間違いを入れて、実装の確認が外れることを確かめる。** 例えば、抵抗の値を変える、コンデンサを違う節点につなぐ。外れなければ、比べる条件が足りない。終わったら元に戻し、元に戻ったことを `git diff` で確かめる。

### 外れたときに確かめること

- **小信号の測定でダイオードが導通していないか。** 利得が大きいと、1mV の入力でも導通する。入力を 10µV 程度に下げる。SPICE の `.ac` は動作点で線形化した結果である。
- **差が高域ほど滑らかに増えるか。** それなら離散化の誤差である。θ = 0.55 で、TS808 では 12kHz で約 0.4dB 低い。特定の帯域だけずれるなら、配線の間違いを疑う。
- **偶数次の高調波だけが合わないか。** 対称な近似（理想バッファ）と、非対称な実物の差である。近似の確認では奇数次だけを比べ、偶数次の値は記録に書く。

**基準を緩めて通さない。** 緩めるのは、原因を測って説明できたときだけにする。その理由は、テストのコメントと記録に書く。

## 6. 製品にする

- `resources/gear/<id>/gear.toml` に `[[product]]` を書く（`id`・`name`・`subtitle`・`genre = "drive"`・`knob_order`・必要に応じて `knob_layout`・`knob_ticks`・`face_title`・`preview_size`・`dk_solver = true`）。
  - 推定回路では `name` に「（推定）」を付け、筐体に短い製品名だけを出すときは `face_title` を併記する（手本: `resources/gear/stella/gear.toml`）。
  - DK 法で毎サンプル解く部品は `dk_solver = true` を付ける（未収束の回数をデバッグバーに出すため）。
- 筐体の外観を作る・整えるときは [references/face.md](references/face.md) に従う。
- 回路図を出すときは [references/schematic.md](references/schematic.md) に従う。
- `src/nodes/`（`params.rs`・`impls.rs`・`catalog.rs`）に足す。
  - つまみ: `<ID>_PARAMS`。ラベルは実機の表記にする。
  - `params_of`・`create` と、`NodeDsp` の部品。`failures` で未収束の回数を返す。
- `src/realtime/rig/weights.rs` の `EFFECT_WEIGHTS` に `<id>` を追加する（忘れると `tests/weights.rs` が落ちる）。Pi 5 で測る前は `unmeasured(...)` とし、実機では `vertfx` を止めて `vertfx.slice`（`docs/raspi.md` の手順）から `vertfx measure-weights --only <id> --cpu 2` を回して「推奨%」（p95 の切り上げ）を `measured(...)` で反映する。
- `./scripts/gen_catalog.sh` を実行し、`web/src/stories/catalog.generated.json` を最新のカタログへ更新する（`tests/catalog_sync.rs` が一致を検査する）。
- `tests/no_alloc.rs` の配線に挟み、つまみを動かしても確保しないことを確かめる。
- 速さを測る（`cargo test --release -p vertfx-dsp --lib bench_ts808 -- --ignored --nocapture` を手本に `bench_<id>` を書く）。実時間の 10 倍を下回るなら、オーバーサンプリングの倍率やポートの数を見直す。
- 既定のつまみの位置で、置いただけで音が極端に小さく・大きくならないことを確かめる。

## 7. 仕上げ

- `npm --prefix web run build`（`build.rs` が `web/dist/index.html` を要求するため先に行う）・`cargo test --release --workspace`・`cargo clippy --release --workspace --all-targets -- -D warnings`・`cargo fmt`・`npm --prefix web run typecheck` を通す（まとめて検査するときは `./scripts/check.sh`）。
- コミットは「DK ソルバの変更（あれば）」「モデル＋参照回路＋テスト＋記録」「製品への登録」に分ける。

## 判断が要るところ（任せる側への注意）

次のところで考える力が要る。ここで迷ったら、人間に聞くか、記録に「仮定」として残す。
- 資料どうしが食い違うとき、どちらを採るか。
- どの非線形をポートとして残し、どれを近似で落とすか。
- 突き合わせが外れたとき、モデルの間違いか、近似の差か、測り方の問題か。

RAT のオペアンプのスルーレートのように、オペアンプ自体の非線形が音の正体であるペダルは、`vcvs` では表せない。
オペアンプを、内部の節点を持つマクロモデル（利得段＋スルーレートの非線形ポート）にする設計から考える。
