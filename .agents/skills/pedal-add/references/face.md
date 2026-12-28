# 筐体の外観（face.css と表示設定）

ペダルのノード（キャンバス上の箱と、機材一覧の見本表示）の見た目を決める手順である。
UI 側（`web/`）の TypeScript や共通 CSS を触らず、`resources/gear/<id>/face.css` と `resources/gear/<id>/gear.toml` だけで製品ごとの外観を仕上げる。

## 1. 置き場所とセレクタ

- **ファイル:** `resources/gear/<id>/face.css` に置く。
  - 1 つのディレクトリで複数製品を扱う場合は、同じディレクトリの `face.css` にまとめて書ける（例: `resources/gear/xotic/face.css`）。
- **自動読み込み:** `web/src/gearFaces.ts` が `import.meta.glob("../../resources/gear/*/face.css", { eager: true })` で読み込むため、Web 側の import 追加は不要である。
- **セレクタ:** `web/src/PedalNode.tsx` が、`genre` が `"drive"` または `"space"` のノード（`.is-pedal`）および `"amp"`（`.is-amp`）に対して `product-<id>`（英数字・`_`・`-` 以外は `-` に置換）のクラスを付ける。ペダルでは次のセレクタを使う。

```css
.pedal-node.is-pedal.product-<id> {
  /* ... */
}
```

## 2. `gear.toml` の表示設定

`build.rs` が検証・生成し、`src/nodes/catalog.rs` から `Product` として UI に渡される項目は次の通りである。

| キー | 型・値 | 働きと使い分け |
| :-- | :-- | :-- |
| `face_title` | 文字列（空不可） | 筐体銘板（`.pedal-node-title`、既定は上部）に出す短い名称。省略時は `name` を使う。推定回路で `name = "Stella（推定）"` のように末尾に括弧が付くときは、`face_title = "Stella"` を指定して筐体銘板を実機表記に揃える（`stella`・`monica`）。 |
| `knob_order` | 文字列の配列 | 筐体上のつまみの並び順をパラメータ `id` で指定する。省略時は `src/nodes/params.rs` の定義順。グリッドは左から右・上から下の行順（2×2 なら `[左上, 右上, 左下, 右下]`、逆三角形 3 つまみなら `[左上, 右上, 下中央]`）に並ぶ。詳細パネルのつまみ順は `params.rs` の順になるため、両方揃えておくと迷わない。 |
| `knob_layout` | `"tri"` のみ可 | 省略時はつまみ数に応じて自動で 1 列（1 個）・2 列（2 個または 4 個）・3 列（3 個または 5 個以上）になる。3 つまみを「上 2 つ・下中央 1 つ」の逆三角形に並べるときに `"tri"` を指定する（`bd2`・`ts808`・`monica`）。4 つまみを横一列にするなど既定の列数を変えたいときは、`face.css` で `.pedal-knobs` の `grid-template-columns` を上書きする（`dumbloid`）。 |
| `knob_ticks` | `"none"` / `"dots"` / `"numbers"` | つまみ周囲の目盛り。ペダルの既定は `"none"`。270 度のドット目盛りを付けるときは `"dots"`（`ts808`）、1〜10 の数字を付けるときは `"numbers"` を指定する。 |
| `preview_size` | `[幅, 高さ]`（正の整数） | 機材一覧（`web/src/GearBrowser.tsx`）のプレビュー縮小倍率の計算に使う元の描画サイズ（px）。`drive`・`space` の既定は `[132, 200]`（`.pedal-node.is-pedal` の既定サイズ）。**`face.css` で `height`（または `width`）を変えたときは、同じ値を `preview_size` にも必ず書く**（例: `stella`・`zendrive`・`xotic` は `height: 224px` と `preview_size = [132, 224]`、`janray` は `height: 236px` と `preview_size = [132, 236]`、横長筐体の `dumbloid` は `width: 200px; height: 160px` と `preview_size = [200, 160]`）。指定しないと一覧で箱がはみ出すか縮尺がずれる。 |

## 3. 色・質感・部品の決め方

1. **実機を調べる:** 商品写真や販売店の記事から、次の要素を拾う（画像そのものはリポジトリに入れない）。
   - 筐体の地色・光沢や塗装（例: ハンマートーン、トーレックス、外枠の縁取り）
   - 文字の色・大文字小文字
   - つまみの色・形・大きさ・ラベル表記
   - LED の色（消灯色・点灯色）と位置
   - つまみの並び・数、フットスイッチやトグルスイッチの形
2. **出典を残す:** 色やつまみ配置の参照元にした記事・URL は、`resources/gear/<id>/model.md` の「参照した資料」に書いて残す（例: `resources/gear/stella/model.md` の島村楽器記事の注記）。
3. **CSS 変数で筐体色を塗る:** `.pedal-node.is-pedal`（`web/src/styles/pedal.css`）は次の 5 つの変数を使って立体グラデーション・影・文字色を描く。
   - `--c`: 筐体の地色（中央色）
   - `--hi`: 左上からのハイライト色（`linear-gradient(165deg, var(--hi), var(--c) 40%, var(--lo))` の開始色）
   - `--lo`: 右下側の暗い影色（グラデーション終端色）
   - `--side`: 箱の厚みを見せる下側の側面色（`box-shadow` の立体の縁）
   - `--ink`: 文字色（`.pedal-node-title`・`.pedal-node-body`・つまみラベル・トグル表記）
4. **よく調整する下位セレクタ（`web/src/styles/pedal.css` の既定を上書きする）:**
   - `.pedal-node-title`・`.pedal-node-head`: 既定は `text-transform: uppercase; letter-spacing: 0.14em; font-size: 11px;` かつ `overflow: hidden;`。大文字小文字を実機に合わせるときは `text-transform: none;`，明るい筐体で文字影がうるさいときは `text-shadow: none;` にする。`.pedal-node-head` には `position: relative` が付いていないため、タイトルを左下などへ `position: absolute` で移すときは `.pedal-node` が基準になる。この場合、`.pedal-node-head` を `height: 0; margin: 0;` にして `.pedal-node-load` も `position: absolute` で右上などへ固定しないと、デバッグ表示の ON/OFF でつまみの縦位置が動く。また `.pedal-node-title::after` 等で銘板の外側に副ラベルを出すときは `overflow: visible;` が必要である。
   - `.node-led` / `.node-led.on`: 既定は赤 LED でタイトル横並び。筐体中央（`position: absolute; left: 50%; top: 37px〜40px; transform: translateX(-50%);`）や右寄り中段に移し、緑・青・青白・琥珀・透明などの `radial-gradient` と `box-shadow` を指定する。
   - `.pedal-knobs`・`.pedal-face`: `.pedal-knobs` は既定では `.pedal-knobs-2` 等で列数が決まる。4 つまみ横一列にしたいときは製品セレクタ配下の `.pedal-knobs` に `grid-template-columns: repeat(4, 1fr);` を指定して上書きする（`dumbloid`）。
   - `.pedal-knob-svg`・`.pedal-knob-skirt`・`.pedal-knob-cap`・`.pedal-knob-pointer`・`.pedal-knob-label`: `PedalNode.tsx` の `PedalDefs` に SVG グラデーション `#pedal-knob-black`・`#pedal-knob-cream`・`#pedal-knob-gold`・`#pedal-knob-brass` がある（銀系グラデーションは無いため、銀つまみは単色 `fill` と `stroke` や `stroke-dasharray` で表す）。つまみサイズやスカート径 `r`、ラベルの `font-size`・`letter-spacing` を合わせる。
   - `.pedal-switches`・`.pedal-toggle`・`.pedal-toggle-end`・`.pedal-toggle-bat`: トグルスイッチの位置や見た目を調整する。`PedalNode.tsx` の DOM 順は左 `ROCK`・中央レバー・右 `JAZZ` で、`.on` 時に `.pedal-toggle-bat` が右へ動く。実機が左 `JAZZ`・右 `ROCK` のときは `.pedal-toggle` に `flex-direction: row-reverse;` を付け、さらに `.pedal-toggle-bat`（通常時＝右倒れ）と `.pedal-toggle.on .pedal-toggle-bat`（ON 時＝左倒れ）の `transform` も逆にする（`dumbloid`）。
   - `.pedal-footswitch`・`.pedal-footswitch-cap`: 既定はクロームの六角ナット＋丸ボタン。BOSS 風のゴム踏み板（`bd2`・`dm2`）や角形スイッチ（`ts808`）にするときや、右下などへ寄せて置くとき（`dumbloid`）に上書きする。
   - `.pedal-node-load`: デバッグモードで右上に表示される負荷率バッジ。白・銀・クリーム・黄など明るい筐体では文字が読めるよう背景と文字色（`.warn` 含む）を指定する（`acbooster`・`rcbooster`・`janray`・`zendrive`・`dumbloid`）。
   - `::before` や多層 `background`: 細い内枠線（`xotic`・`zendrive`・`spring`）、ハンマートーン・トーレックスの質感（`dumbloid`・`spring`）、上部の銀パネルなどを出せる。`::before` を塗りつぶしの面として `position: absolute` で置く場合は、`.pedal-node-body` に `position: relative; z-index: 1;`（および `::before` に `z-index: 0;`）を付けないと、つまみやスイッチが `::before` の後ろに隠れる。

## 4. 手本から写して始める

ゼロから書かず、つまみの数・並び・形が近い既存の `resources/gear/*/face.css` を写して始める。

- **2×2 の 4 つまみ（`height: 224px`、`preview_size = [132, 224]`）:**
  - `resources/gear/stella/face.css`（標準的な黒つまみ・中央青白 LED・シンプルな構成）
  - `resources/gear/zendrive/face.css`（明るい筐体・内枠の細線・`.pedal-node-load` の調整例）
  - `resources/gear/xotic/face.css`（複数色・クリームつまみ・琥珀/青 LED の例）
- **横長筐体・横一列の 4 つまみ＋トグルスイッチ（`width: 200px; height: 160px`、`preview_size = [200, 160]`）:**
  - `resources/gear/dumbloid/face.css`（横一列 4 つまみの上書き・上部アルミパネル・トグル左右反転・右下フットスイッチ・左下銘板の例）
- **逆三角形の 3 つまみ（`knob_layout = "tri"`、`height: 200px`）:**
  - `resources/gear/monica/face.css`（標準の六角フットスイッチ・緑 LED）
  - `resources/gear/ts808/face.css`（`knob_ticks = "dots"`・ローレット付きつまみ・角型スイッチ）
  - `resources/gear/bd2/face.css`（大小つまみ・BOSS 風のゴム踏み板）
- **横一列の 3 つまみ / 2 つまみ:**
  - 3 つまみ横一列は `resources/gear/dm2/face.css`、2 つまみは `resources/gear/octavia/face.css`

## 5. 商標・ロゴの扱い

- メーカーのロゴ画像や商標の図案（SVG パス・画像データ・ブランド特有の意匠マークなど）は写さない。
- `face_title`（および `.pedal-node-title`）のテキスト表記と、色・つまみ・スイッチの配置だけで特徴を表す。

## 6. 確かめ方

1. `nix develop` の中で Web UI をビルドする。
   ```bash
   npm --prefix web run build
   ```
2. `./scripts/build.sh` でビルドして `./target/release/vertfx serve` を起動し、ブラウザで次の 2 つの幅を確認する。
   - **PC 幅** と **スマホ幅（390px）** の両方で、キャンバスのペダル箱と機材追加画面のプレビューを見比べる。
   - つまみラベルが欠けたり隣のつまみと重なったりしていないか、`preview_size` を設定した製品が機材ブラウザから上下・左右にはみ出していないか、デバッグモード ON 時に `.pedal-node-load` が読めるかを確かめる。
