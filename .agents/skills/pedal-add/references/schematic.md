# 回路図（schematic.tsx）の作成と登録

詳細パネルの「回路図」ボタンから開く対話式 SVG 回路図を作る手順である。
手本は改造できる回路図の `resources/gear/bd2/schematic.tsx`・`resources/gear/monica/schematic.tsx`、解説だけの `resources/gear/stella/schematic.tsx` である。

## 1. 置き場所と登録

- **ファイルの置き場所:** `resources/gear/<id>/schematic.tsx` に置く。
  - `web/tsconfig.json` の `"include"` に `"../resources/gear/*/schematic.tsx"` が入っており、`@web/*`（`web/src/*`）と `@gear/*`（`resources/gear/*`）のパスエイリアスが使える。
- **公開する定数:** `web/src/schematics/types.ts` の `ProductSchematic` 型に合う定数（例: `export const <ID>_SCHEMATIC: ProductSchematic = ...`）を export する。
- **登録:** `web/src/schematics/index.ts` に import を足し、`SCHEMATICS` マップに `<id>: <ID>_SCHEMATIC` を登録する。
  - `web/src/InspectorPanel.tsx` が `getSchematic(product.id)` を参照し、登録されていれば詳細パネルに「回路図」ボタンを出して `web/src/ModifyModal.tsx` を開く。画面は 1 つで、`paramIds` を持つ部品だけが替えられる。`advanced: true` のパラメータは、どれかの部品の `paramIds` に入れないと画面から触れない。

## 2. 2 つの使い方

`ProductSchematic`（`web/src/schematics/types.ts`）の作り方は目的に応じて 2 通りある。

### A. 改造できる回路図（BD-2・monica 型）

- `parts: ModPartSpec[]` の各要素で、`paramIds` に `src/nodes/params.rs` で定義した `advanced: true` のパラメータ `id` を並べる。
- 凡例は `ModifyModal.tsx` が自動で「交換可（純正）」「改造済み」を出し、`values` が既定値から変わっているパーツは `modifiedParts[id]` が `true` になる（`.schem-part` が `.schem-part.is-mod` として橙色に変わる）。
- パーツをタップすると、右（スマホでは下）の詳細カードに `title`・`description`・該当 `paramIds` を含むパーツ候補プリセット・`ParamSlider`・「このパーツを純正に戻す」が出る。
- パーツの現在値バッジ（例: `18nF` やダイヤル値 `5.0`）を SVG 上に出すときは `props.values`・`props.specMap`・`props.presets` を読む。

### B. 解説だけの回路図（Stella 型）

- `ProductSchematic` に `legend: SchematicLegendItem[]` を設定する。
- `parts` の各要素は `paramIds: []` とし、**`provenance`（出どころ区分）** と **`basis`（根拠の文章）** を書く。
- `paramIds` が空の部品には、スライダーやリセットボタンが表示されない。凡例は `legend` が使われる。改造できる部品と解説だけの部品を 1 枚に混ぜてもよい。つまみの現在値バッジだけは SVG 上に出せる。

## 3. 出どころの塗り分け（`PartProvenance`）

`web/src/schematics/types.ts` と `web/src/styles/schematic.css` の現状に注意する。

- 現在 `PartProvenance` は `"rat" | "inferred" | "photo"` の 3 つであり、Stella（ProCo RAT を骨格とした推定回路）向けの名前になっている。
- `web/src/styles/schematic.css` の塗り分けスタイル（`.mod-legend-dot.prov-*`・`.mod-part-ref.prov-*`・`.mod-prov-tag.prov-*`・`.schem-part.is-prov-*`）も、この 3 種類だけが定義されている（`rat`: 青、`inferred`: 橙、`photo`: 緑）。
- **骨格が RAT でない別のペダルで出どころを塗り分けるとき**は、`PartProvenance` の型と `web/src/styles/schematic.css` の `prov-*` クラスを広げる（または汎用区分を追加する）必要がある。不要な範囲に手を出さないため、型と CSS を広げるかどうかは対象ペダルの作業の中で判断する。

## 4. タップ操作・`basis`・`model.md` との整合

- **タップ可能な部品の作り方:** `<g>` 要素に `role="button"`・`tabIndex={0}`・`aria-label`・`aria-pressed`・`onClick={() => onSelectPart(id)}`・`onKeyDown`（`Enter` と空白キーで選択）を付け、子要素の先頭に当たり判定用の `<rect className="schem-hit" ... />` を置く。
- **`basis` と `model.md` の一致:** 部品をタップすると `description` の下に「根拠」枠（`basis`）が表示される。ここに書く定数・素子の種類・仮定や確認元は、**`resources/gear/<id>/model.md` の記述と食い違わないように書く**。`pedal-refine` でモデルを更新したら、対応する回路図の `provenance`・`basis`・`description`・図中の定数も必ず合わせて直す。

## 5. スマホ幅（390px）と UI ルール

- **スマホ幅からはみ出さない:** `.schem-svg`（`web/src/styles/schematic.css`）は `width: 100%; height: auto;` で描画される。既存の回路図は `viewBox="0 0 480 660"`（`monica`）、`"0 -4 480 592"`（`stella`）、`"0 0 480 572"`（`bd2`）のように幅 480 を 2 列の段ボックスで使っている。
  - 幅を広げすぎると 390px 幅のスマホ画面で文字やシンボルが潰れて読めなくなる。
  - テキストや線が `viewBox` の外にはみ出さないようにし、PC モーダルの高さ制限（`max-height: calc(min(90dvh, 780px) - 150px)`）でも見やすい縦横比に収める。
- **AGENTS.md の UI ルールを守る:** 1 秒に 10 回変わる計測値（`Status`・`node_meters`・`node_loads`）を React Flow のノード・ケーブルのデータに入れない。回路図コンポーネントも `SchematicProps` 経由の静的な値・設定値だけを描画し、計測値による高頻度再描画を持ち込まない。

## 6. 確かめ方

1. `nix develop` の中で型検査とビルドを通す。
   ```bash
   npm --prefix web run typecheck
   npm --prefix web run build
   ```
2. `./scripts/build.sh && ./target/release/vertfx serve` でサーバーを起動し、ブラウザで該当ペダルの詳細パネルから「回路図」を開く。
3. **PC 幅** と **スマホ幅（390px）** の両方で次を確かめる。
   - SVG が枠からはみ出さず、部品番号・定数・段のラベルが読めること。
   - すべての操作・解説対象（`parts`）をタップおよびキーボード操作で選択でき、説明と `basis`（または改造プリセット・スライダー）が正しく表示されること。
   - `model.md` に書いた定数・出どころと食い違いが無いこと。
