# データ保存先の一覧

vertfx が保存する永続データの置き場所は、環境変数 `VERTFX_STATE_DIR`（CLI では `--state-dir`）だけで決める。
Raspberry Pi 5 では `/var/lib/vertfx`、開発時は既定で `.vertfx-state`（`.gitignore` 対象）を使う。

すべての永続ファイルの更新は、`src/storage.rs` の共通処理（一時ファイル作成 → `fsync` → `rename` → 親ディレクトリ `fsync`）を通す。systemd の path ユニットが監視するディレクトリへ書くときは、一時ファイルを別ディレクトリ（`VERTFX_STATE_DIR` または `/run/vertfx-system`）に作ってから `rename` し、重複発火を防ぐ。

## `VERTFX_STATE_DIR` 配下（永続）

| パス | 中身 | 書き手 | 権限 | 壊れている・読めないときの扱い |
| :-- | :-- | :-- | :-- | :-- |
| `library.json` | パッチ・シーン・セットリスト・スイッチ・現在位置・下書き | `vertfx serve`（`src/control/store.rs`） | `0644` | 起動をエラーで止める（元ファイルは上書きしない）。自動保存（`save` / `save_if_dirty`）に失敗したときは画面上部に警告を出し、1 秒周期で再試行して回復したら警告を消す |
| `settings.json` | バッファサイズ（`buffer_size`）・計測表示（`metrics`）・更新チャンネル（`channel`）・足元スイッチ試用（`foot_demo`） | `vertfx serve`（`src/system/settings.rs`） | `0644` | ファイルが無いときだけ既定値で起動する。読めない・解釈できないときは `settings.json.corrupt-<unix_now>` へ退避し、画面で知らせたうえで既定値で起動を続ける |
| `nams/`（`packs/` を含む） | 追加した NAM モデルおよび TONE3000 ZIP 展開パック | `vertfx serve`（`POST /api/nam-packs`）または `scp` | `0755` / `0644` | 壊れたパックやバリアントは該当ノードに `dsp_error` を添えて表示し、他の配線は保つ |
| `ssh-state/enabled` | SSH 有効化の希望値（`1` / `0`）。唯一の正本であり `settings.json` には持たない | `vertfx serve`（`POST /api/system/settings`） | `0644` | `vertfx-ssh-sync.path` / `vertfx-ssh-sync.service` が監視して `sshd.service` を切り替える。読めない・値が不正なら root 側がエラーをログに残し、サーバー側は `false` として扱う |
| `hostname-state/hostname` | ホスト名の希望値（RFC 1123 ラベル） | `vertfx serve`（`POST /api/system/hostname`）または `scripts/flash_sd.sh` | `0644` | 起動時に `vertfx-hostname-init.service` が読む。不正な値は反映せずエラーを表示する |
| `hostname-request/request` | ホスト名反映要求のトリガー | `vertfx serve` | `0644` | `vertfx-hostname-sync.path` が検知して root 側が最初に削除する |
| `update-request/request.json` | OTA 更新の要求 | `vertfx serve` | `0644` | `vertfx-update.path` が検知して `vertfx ota-apply` が処理する |
| `poweroff-request/request.json` | 電源オフの要求 | `vertfx serve` | `0644` | `vertfx-poweroff.path` が検知して `vertfx system-poweroff` が処理する |
| `ota/rollback.json` | 自動ロールバックの通知情報 | `vertfx ota-boot-guard` | `0644` | 画面に通知を出し、「閉じる」で削除する |

## その他の場所（既存どおり）

| パス | 中身 | 書き手 | 備考 |
| :-- | :-- | :-- | :-- |
| `/var/lib/vertfx-ota/pending.json` | OTA 更新後の自己確認待ち情報 | `vertfx ota-apply` | root 専用（`0700`） |
| `/run/vertfx-system/*` | 更新進捗・電源オフ状態・ホスト名状態・SSH 状態 | root サービス | 再起動で消える |
| `/run/vertfx-wifi/*` | Wi-Fi スキャンキャッシュ・失敗理由・手動 AP 指定・AP 稼働印 | `vertfx serve` / `vertfx-wifi-watch` | 再起動で消える |
| `/etc/NetworkManager/system-connections/*.nmconnection` | Wi-Fi 接続プロファイル（`root:root` `0600`） | NetworkManager / `scripts/flash_sd.sh` | SD 事前書き込み時も同じ形式で保存する |

## 廃止した環境変数・ファイル

- `VERTFX_GRAPH`（`--graph`）・`VERTFX_NAMS`（`--nams`）は廃止した。
- 旧ファイル（`graph.json`・`graph.patches.json`・`system-settings.json`）の読み込み・自動移行は行わない。
