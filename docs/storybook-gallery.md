# Storybook 見本帳・スクショギャラリー・ブランチ間比較

vertfx の Web UI 全体（周辺画面・全機材外観一覧・ノードエディタの見本配線）を、サーバー接続や実機打鍵なしで一覧・比較確認する仕組みである。

## 1. 構成

| 要素 | パス | 役割 |
| :--- | :--- | :--- |
| Storybook 本体設定 | `web/.storybook/` | Story の構成、MSW 初期化（`./mockServiceWorker.js`）、ビューポート定義、フォント読み込み |
| ストーリー・モック | `web/src/stories/` / `web/src/mocks/` | 周辺画面、自動生成の機材外観一覧、見本配線のストーリーと決定的な静的フィクスチャ |
| カタログ JSON 生成 | `scripts/gen_catalog.sh` | Rust 側の `GENRES` / `Resources::catalog()`（同梱 CC0 IR 2 本のみ、NAM 空）から `web/src/stories/catalog.generated.json` を生成する |
| カタログ同期検査 | `tests/catalog_sync.rs` | `catalog.generated.json` と Rust 側カタログの一致を `cargo test` で検証する |
| 撮影・比較・ギャラリーツール | `tools/storybook-gallery/` | アプリ非依存の Node.js CLI 群（`capture.mjs`, `compare.mjs`, `build-gallery.mjs`） |
| vertfx 用ラッパー | `scripts/storybook-gallery.sh` | 3 画面幅（`mobile:スマホ:390x844`, `desktop:PC:1280x800`, `kiosk:kiosk:800x480`）を固定で渡して実行する |
| 静的配信コンテナ | `storybook-report/` | Nginx（port 8080、`readOnlyRootFilesystem: true` 対応）で `/storybook/` と `/gallery/` を配信する |

Storybook と MSW の依存はすべて `web/package.json` の `devDependencies` に分離し、Service Worker も `web/.storybook/public/mockServiceWorker.js` へ隔離しているため、本番用 `web/dist` や `vertfx` バイナリ・Pi 5 SD イメージには一切混入しない。

## 2. 手元での実行手順

### Storybook の起動・ビルド

```bash
nix develop
npm --prefix web run storybook        # 開発サーバー (http://localhost:6006)
npm --prefix web run build-storybook  # 静的ビルド (web/storybook-static/)
```

製品・つまみ・プリセット・ジャンルを変更したときは、カタログ JSON を再生成する。

```bash
./scripts/gen_catalog.sh
```

### ブラウザの解決（Linux / macOS）

`tools/storybook-gallery/capture.mjs` は暗黙の PATH フォールバックを行わず、次の優先順で Chromium を解決する。

1. `--executable-path <path>`
2. 環境変数 `PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH`
3. 環境変数 `CHROMIUM_PATH`
4. Playwright 既定ブラウザ

- **Linux（`nix develop` 内）**: `flake.nix` が `pkgs.chromium` と `PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH`、`PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1` を自動設定する。
- **macOS（`aarch64-darwin` 等）**: `tools/storybook-gallery` で `npx playwright install chromium` を実行して Playwright 既定ブラウザを使うか、`--executable-path` / `PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH` を明示する。

### 撮影・比較・ギャラリー生成

初回のみ `tools/storybook-gallery` の依存を入れる。

```bash
npm --prefix tools/storybook-gallery ci
```

単体ギャラリーを生成する例:

```bash
npm --prefix web run build-storybook
./scripts/storybook-gallery.sh single \
  --storybook-dir web/storybook-static \
  --out-dir out/gallery \
  --storybook-url ../../web/storybook-static/
```

`base` と `head` を比較（揺れ検知付き）して比較ギャラリーを生成する例:

```bash
./scripts/storybook-gallery.sh capture --storybook-dir /path/to/base/storybook-static --out-dir out/cap-base
./scripts/storybook-gallery.sh capture --storybook-dir /path/to/head/storybook-static --out-dir out/cap-head
./scripts/storybook-gallery.sh compare \
  --head-dir out/cap-head \
  --base-dir out/cap-base \
  --head-storybook-dir /path/to/head/storybook-static \
  --base-storybook-dir /path/to/base/storybook-static \
  --out-dir out/compare
./scripts/storybook-gallery.sh build-gallery \
  --compare-dir out/compare \
  --head-dir out/cap-head \
  --base-dir out/cap-base \
  --out-dir out/gallery-compare \
  --storybook-url /storybook/
```

なお `--base-dir` に存在しないパスや `manifest.json` 欠損を渡した場合は非 0 で失敗する。空のベースとして全件 `added` 扱いにしたい場合のみ `--empty-base` を明示する。

## 3. 撮影の失敗検知と揺れ（Flaky）判定

撮影時は `scrollIntoView({ behavior: "smooth" })` による移動を、フォントの読み込み後に一度で行う。代替フォントで計算した位置に止まったり、スクロールの途中を撮影したりするのを防ぐ。通常の Storybook とアプリの動作は変えない。

### 失敗検知

撮影中（`capture.mjs`）に次のいずれかが 1 件でも発生した場合、ストーリー ID・画面幅・種別・詳細を標準エラー出力へ出して非 0 終了する。

- `pageerror`（未捕捉例外）
- `console.error`
- 外部ホストへの HTTP リクエスト、またはローカルサーバーでの `404` / `5xx`・`requestfailed`
- WebSocket 接続の試行（`new WebSocket(...)` や接続イベント）

### 揺れ（Flaky）判定と比較閾値

- 1 回目の撮影結果を `pixelmatch(..., { threshold: 0.1, includeAA: false })` で比較し、画像サイズ一致かつ `diffPixels <= 20` かつ `diffRatio <= 0.0001`（AND 条件）を満たすものを `unchanged` とする。
- 閾値を超えた「変更候補」だけについて、`--head-storybook-dir` と `--base-storybook-dir` の両方から 2 回目を再撮影する。
  - `base` または `head` のいずれかで 1 回目と 2 回目が閾値を超えて食い違った場合は `flaky` とし、`changed` とは別枠に表示する。
  - 両版とも 1 回目と 2 回目が一致した場合のみ `changed` として Diff 画像を生成する。
- ギャラリー出力時は容量削減のため、`unchanged` には `head` の画像 1 枚だけを含める。

## 4. ギャラリーの見方

- 上部 2 行にタイトル・画面数・検索アイコンと画面幅の切り替え（`スマホ` / `PC` / `kiosk`）が並び、比較時は 1 行の件数サマリに続けて `変更`・`追加`・`削除` が表示される（`変更なし` は既定で折りたたみ、生成日時やブラウザ版・揺れ検知の補足は最下部に置く）。
- `変更` カード内では **並べて**（Base / Diff / Head）と **スライド** を切り替えられる。
- 画像をタップすると拡大モーダルが開き、「Storybook で開く」リンクから同じ画面幅（`?path=/story/<id>&globals=viewport.value:<viewportId>`）のまま Storybook を開ける。

## 5. 公開先と Kubernetes / CI 運用

### 公開先

- **master（常時公開）**:
  - `https://vertfx-demo.wpcapp.net/storybook/`
  - `https://vertfx-demo.wpcapp.net/gallery/`
  - `.github/workflows/storybook.yml` の `publish-master` が `storybook-report/Dockerfile` から `ghcr.io/k-wa-wa/vertfx-storybook:latest` / `:sha-<SHA>` を push し、`k8s/overlays/demo/storybook.yaml` の Deployment を Keel（`@every 2m`）が自動更新する。
- **PR プレビュー（`preview` ラベル付き PR。信頼済み作者には自動付与）**:
  - `https://vertfx-pr-<番号>.wpcapp.net/`（本体・`/api/`・`/ws`）
  - `https://vertfx-pr-<番号>.wpcapp.net/storybook/`
  - `https://vertfx-pr-<番号>.wpcapp.net/gallery/`
  - `.github/workflows/auto-preview-label.yml` が信頼済み作者（`k-wa-wa`・`bot-wa-wa`、および同一リポジトリ非フォークの `renovate[bot]`）の PR に自動で `preview` ラベルを付与し、第三者がコミットを追加したときは外す。
  - `.github/workflows/storybook.yml` の `preview-gate` が `auto-preview-label` の完了と `preview` ラベルを確認した上で、`capture-head`（head 撮影）・`capture-base`（base 撮影）・`build-app`（`Dockerfile` の `runtime` 段、Faust は `docker/faust.Dockerfile` のビルド済み GHCR イメージを使用）を並列に実行する。続いて `publish-preview` が比較とギャラリー生成を行い、`runtime` イメージをベースに `storybook-report/Dockerfile.prebuilt` で本体・nginx・Storybook・比較ギャラリーを 1 つのイメージへまとめる。
  - 本体のビルドに失敗すると、新しいイメージを公開できず、Storybook と比較ギャラリーも更新されない。プレビューでは `master` のビルドキャッシュを参照し、PR ごとのキャッシュは保存しない。
  - Trivy 検査（修正版のある `CRITICAL` をブロック）と両サーバーの起動・疎通確認を通してから `:pr-<番号>` / `:sha-<head_sha>` を push し、PR コメントに各 URL を掲載する。
  - `vertfx-app` と `vertfx-storybook` は同じ PR タグを Keel で追従する。本体はデモと同じ疑似 Wi-Fi・疑似システムを使う。配線・設定は PR ごとに独立し、同じ PR の閲覧者で共有する。Pod の交代時に初期化され、PR 終了時には Namespace ごと削除される。

### `nuage-cluster` ApplicationSet での差し替え対象

`k8s/overlays/preview/` を Argo CD の ApplicationSet から展開する際は、次の値を PR 番号ごとに差し替える。

- `path`: `k8s/overlays/preview`
- `kustomize.namespace`: `vertfx-pr-{{number}}`
- `kustomize.images`: `ghcr.io/k-wa-wa/vertfx-storybook=ghcr.io/k-wa-wa/vertfx-storybook:pr-{{number}}`
- `kustomize.patches`:
  - `Namespace/vertfx-preview` の `metadata.name` → `vertfx-pr-{{number}}`
  - `Ingress/vertfx-preview` の `spec.rules[0].host` と `spec.tls[0].hosts[0]` → `vertfx-pr-{{number}}.wpcapp.net`

### GHCR パッケージの公開範囲確認

初回 push 後は `vertfx-storybook` パッケージがクラスタから認証なしで pull できるよう `public` になっているか確認する。

```bash
gh api users/k-wa-wa/packages/container/vertfx-storybook --jq '.visibility'
```

`private` の場合は、GitHub のパッケージ設定画面（`Package settings` → `Change visibility` → `Public`）で公開範囲を切り替える。

### 今回の範囲外

- GHCR に蓄積される `pr-<番号>` および `sha-*` タグの自動削除（GC）は今回の範囲外であり、リポジトリ共通の保持ポリシーとして別途扱う。
