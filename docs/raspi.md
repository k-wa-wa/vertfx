# Raspberry Pi 5 用 SD イメージの使い方

Raspberry Pi 5 に SD カードを刺して電源を入れるだけで、`vertfx serve`（`0.0.0.0:8787`）、本体の DSI タッチ画面へのキオスク表示（`http://localhost:8787`）、Wi-Fi 管理（NetworkManager + Avahi）が立ち上がる。普段は自宅の Wi-Fi や iPhone のテザリングにつないだまま `http://vertfx.local:8787` や本体画面から操作し、つなげる Wi-Fi が無い場所や初回設定時だけ Pi 自身が設定用のアクセスポイント（AP）を出す。

## 1. リリース版と調査版のイメージ

用途に応じて 2 種類のイメージをビルドしている。

| 種類 | Artifact 名 | イメージ名 | root ログインと SSH |
| :-- | :-- | :-- | :-- |
| リリース版（`vertfx-pi`） | `vertfx-raspi5-sd-image` | `vertfx-raspi5-*.img.zst` | root はロック済み（`hashedPassword = "!"`）、SSH 無効、自動ログイン無し。root へログインする手段を持たない |
| 調査版（`vertfx-pi-debug`） | `vertfx-raspi5-sd-image-debug` | `vertfx-raspi5-debug-*.img.zst` | パスワードログイン無効（`hashedPassword = "*"`）、OpenSSH を鍵認証のみで有効化。調査用の公開鍵を組み込み済み（秘密鍵は `secrets/pi-login-key.yaml` で管理） |

- 調査版で `hashedPassword = "*"` にしているのは、OpenSSH が `!` を「ロック済みアカウント」として公開鍵認証まで拒むためである。`*` にすることでパスワードによるログインをすべて拒みつつ、公開鍵認証だけを受け付ける。
- 本番・持ち出し用途にはリリース版を使う。

## 2. イメージの入手と SD カードへの焼き方

Mac で焼くときのコマンドの並びは [sd-flash.md](sd-flash.md) にある。

x86_64 環境（atelier）および M1 Mac では `aarch64-linux` の SD イメージをそのままビルドできないため、GitHub Actions の `ubuntu-24.04-arm` ランナーでビルドする。

1. GitHub リポジトリの Actions タブから **sd-image** ワークフローを開く（`master` へのマージ前は、pull request の更新時に自動実行された結果から取得する）。
2. Artifacts から目的のイメージ（`vertfx-raspi5-sd-image` または `vertfx-raspi5-sd-image-debug`）をダウンロードし、zstd で展開する。
   ```sh
   zstd -d vertfx-raspi5-*.img.zst
   ```
3. Raspberry Pi Imager（「カスタムイメージを使う」、**OS カスタマイズ設定は使わない**）または `dd` で SD カードへ書き込む。

Mac から事前に Wi-Fi の接続先を書き込む仕組みは持たない（FAT 区画への書き込みによる起動区画の破損を防ぐため、Wi-Fi 設定はルート区画 `/etc/NetworkManager/system-connections/` にのみ保存する）。

## 3. 初回の設定の流れ（画面の QR から Wi-Fi をつなぐ）

起動すると、まず保存済みの Wi-Fi（初回は空）へ 30 秒間接続を試み、どれにもつながらない場合に設定用の AP を自動で起動する。

1. **画面（tty2）を見る**
   - 本体の画面（tty1）はキオスク（vertfx の操作画面）が使うため、USB キーボードで `Ctrl+Alt+F2` を押して tty2 へ切り替える（`Ctrl+Alt+F1` でキオスク画面に戻る）。tty2 に 2 つの QR コードと次の情報が出る。
     - SSID: `vertfx-XXXX`（`XXXX` は `wlan0` の MAC アドレス下 4 桁の 16 進・大文字）
     - パスフレーズ（全台共通の固定値）: **`vertfx-setup`**（WPA2-PSK）
2. **AP につなぐ**
   - iPad / iPhone のカメラで上の QR コードを読み取り、`vertfx-XXXX` へ接続する。
   - **画面が無い場合**: iPad / iPhone の Wi-Fi 設定から `vertfx-XXXX` を選び、共通パスフレーズ **`vertfx-setup`** を手で入力する。
3. **設定画面が自動で開く（captive portal）**
   - AP へ接続すると、iOS の簡易ブラウザ（Captive Network Assistant / CNA）が自動で開き、vertfx の Wi-Fi 設定タブ（`http://192.168.4.1:8787/?wifi=1`）が表示される。
   - 自動で開かない場合は、下の QR コードを読み取るか、Safari で `http://192.168.4.1:8787` を開く。
4. **自宅 Wi-Fi やテザリングを選んで保存する**
   - 「周辺の Wi-Fi」一覧から使いたいネットワークを選ぶか、一覧に出ない（iPhone のテザリングやステルス SSID 等）場合は SSID を手入力してパスワードを入れる。
   - 単一無線のハードウェア制約により AP 動作中は再スキャンできないことがあるため、一覧には AP 開始直前に取得した一覧（取得時刻付き）を表示する。
   - 「保存してこの Wi-Fi につなぐ」を押すと、画面に「iPad もその Wi-Fi に戻り、`http://vertfx.local:8787` を開く」という案内が出てから、約 0.8 秒後に Pi が AP を終了してその Wi-Fi へ切り替わる。
5. **iPad を戻して演奏画面を開く**
   - iPad / iPhone も同じ Wi-Fi に戻し、Safari で **`http://vertfx.local:8787`**（画面にも QR とアドレスが表示される）を開く。
   - 指定した Wi-Fi につながらなかった場合（パスワード違い等）は自動で AP へ戻り、次に設定画面を開いたときに失敗理由を表示する。

## 4. つながり方と待機動作

- **起動時・切断時**: NetworkManager が保存済み Wi-Fi への接続を試みる。30 秒以内に接続できなければ、`vertfx-XXXX`（`192.168.4.1/24`、NetworkManager の `ipv4.method shared` による DHCP）を起動する。
- **AP 無接続の自動復帰**: AP 起動中にどの端末も接続していない状態が **2 分** 続くと、一度 AP を止めて周辺の Wi-Fi を再探索し、保存済み Wi-Fi が見つかれば自動で切り替わる（見つからなければ再び AP に戻る）。
- **有線 LAN（`eth0`）**: NetworkManager の DHCP でアドレスを取得し、同じネットワークから `http://vertfx.local:8787`（調査版では SSH も可）で到達できる。Wi-Fi が未接続なら AP の待機動作は有線接続の有無にかかわらず動く。

## 5. Captive Portal の設計と判断理由

- **AP 時だけの限定動作**:
  - `/etc/NetworkManager/dnsmasq-shared.d/captive-portal.conf` に `address=/#/192.168.4.1` を置き、AP モード（`ipv4.method shared`）で起動する `dnsmasq` にだけ適用する。
  - nftables で `wlan0` から `192.168.4.1:80` へ向かう HTTP 通信だけを `8787` 番へ転送する。
  - これにより、Wi-Fi クライアント接続中や有線 LAN 利用中の名前解決・インターネット通信を一切妨げない。
- **iOS 簡易ブラウザ（CNA）での「完了」「キャンセル」対策**:
  - iOS 14 以降の RFC 8910（DHCP Option 114）は有効な HTTPS 証明書を要求するため、オフラインのローカル AP では使わず、従来の HTTP プローブ（`captive.apple.com/hotspot-detect.html` や Android の `/generate_204` 等）に対する `302 Found`（`Location: http://192.168.4.1:8787/?wifi=1`、`Cache-Control: no-store`）で CNA を起動する方式を採る。
  - AP 動作中はプローブに対して `Success` を返さず **常に captive 状態を保つ**。途中で `Success` を返すと右上のボタンが「完了」に変わり CNA が閉じやすくなるためである。
  - ユーザーには「CNA のまま設定を進められること」と「Safari に移りたい場合は右上の『キャンセル』から『インターネットを使わずに使用』を選び、`http://192.168.4.1:8787` を開くこと（別のネットワークを選ぶと切断される）」を画面上で案内する。
- **操作経路と権限分離**:
  - `vertfx` サーバーからは D-Bus ライブラリを追加せず `nmcli` を呼び出す方式を採った（SSH での調査手順とコマンドが一致し、NetworkManager のキーファイル保存と polkit 判定をそのまま使えるため）。
  - polkit では `vertfx` ユーザーに `networkmanager` グループ全体ではなく Wi-Fi のスキャン・接続制御・設定変更に必要な 4 つの権限（`wifi.scan` / `network-control` / `settings.modify.system` / `settings.modify.own`）だけを許可している。

## 6. 調査版での SSH と運用

Mac を同じ Wi-Fi または有線 LAN（あるいは AP `vertfx-XXXX` の `192.168.4.1`）につなぎ、`secrets/pi-login-key.yaml` から `sops` で秘密鍵を取り出して `root` へ SSH する。

```sh
KEY=$(mktemp)
chmod 600 "$KEY"
sops -d --extract '["pi_debug_ssh_key"]' secrets/pi-login-key.yaml > "$KEY"
ssh -i "$KEY" root@vertfx.local
rm -f "$KEY"
```

鍵を作り直す場合は `bash scripts/gen-pi-login-key.sh` を実行し、出力された公開鍵を `nix/raspi5-debug.nix` の `users.users.root.openssh.authorizedKeys.keys` に反映する。

主な確認コマンドは次のとおりである。

```sh
# vertfx 本体のログ（USB オーディオの認識、リアルタイム優先度、Wi-Fi API 操作）
journalctl -u vertfx -f

# Wi-Fi 監視（起動待機・AP 切り替え・2 分タイムアウト）のログ
journalctl -u vertfx-wifi-watch -f

# tty2 の QR 表示サービス
journalctl -u vertfx-tty -f

# キオスク表示サービス
journalctl -u cage-tty1 -f

# NetworkManager の接続状況と保存済み一覧
nmcli device status
nmcli connection show

# ALSA が認識しているオーディオデバイス一覧
aplay -l
arecord -l
vertfx devices
```

### NAM モデルを `scp` で置く

NAM モデルは著作権の都合でイメージに同梱していない。`.nam` ファイル（48kHz）を `/var/lib/vertfx/nams` にコピーし、サービスを再起動すると一覧に現れる。

```sh
scp MyAmp.nam root@vertfx.local:/var/lib/vertfx/nams/
ssh root@vertfx.local systemctl restart vertfx
```

### 配線の保存場所

Web UI で組んだ配線やツマミの値は `/var/lib/vertfx/graph.json` に保存される（`fsync` + `rename` で電源断に備えている）。

## 7. Pi 5 での処理負荷（未計測）

Raspberry Pi 5 実機での DSP 負荷（特に回路モデルや NAM を複数つないだときの余裕、128 サンプルバッファでの音切れ有無）は**未計測**である。実機で動かしたあと、次の方法で確かめる。

- 設定画面の「一般」タブで「デバッグモード」を有効にするか URL に `?debug` を付けて開き、上部バーの `DSP %`・`未収束`・`入力途切` を見る。
- SSH 上（調査版）でベンチマークを実行し、実時間の何倍で処理できるか測る。
  ```sh
  VERTFX_IRS=/run/current-system/sw/share/vertfx/irs vertfx bench
  ```

## 8. 画面（キオスク）・tty2 の QR・コア分け・メモリ設定

音声処理と画面描画が互いに邪魔しないよう、リリース版・調査版ともに次の分離を入れている（`nix/kiosk.nix`・`nix/raspi5-common.nix`）。

### 画面（キオスク）と tty2 の QR

- **キオスク（`cage-tty1.service`）**: Wayland コンポジタ `cage` の上で Chromium（`--kiosk --ozone-platform=wayland`）を専用の一般ユーザー `kiosk` として動かし、`http://localhost:8787` を全画面表示する（デスクトップ環境は入れない）。
  - 起動スクリプト内で `http://127.0.0.1:8787/` の応答を待ってから Chromium を開くため、起動直後に接続失敗画面が残らない。落ちた場合は systemd（`Restart = "always"`）で再起動する。
  - 初回起動案内・翻訳バー・復元バー（電源断対策として起動前に `Preferences` の `exit_type` を `Normal` へ整える）・キーリング問い合わせ（`--password-store=basic`）・ピンチズーム等のキオスクに不要な表示・操作を抑止している。
- **tty2 の QR（`vertfx-tty.service`）**: `tty1` をキオスクに譲り、`vertfx-tty` は `tty2` に移している。キーボードで `Ctrl+Alt+F2` を押すと Wi-Fi 設定用の QR と状態を確認でき、`Ctrl+Alt+F1` でキオスクへ戻れる。

### コア分け（4 コア）

- **音声処理（コア 2・3）**: `vertfx.service` を専用の `vertfx.slice`（`AllowedCPUs=2-3`）に入れ、音声処理用の 2 コアを確保する。
- **その他と割り込み（コア 0・1）**: `system.slice`・`user.slice`・`init.scope`（キオスクを含む）には `AllowedCPUs=0-1` を設定し、カーネル引数 `irqaffinity=0-1`（既存の `threadirqs` と併用）で割り込みもコア 0・1 に寄せる。

### メモリ（8GB）

- **キオスク（`cage-tty1.service`）**: `MemoryHigh=1536M`・`MemoryMax=2G` で上限を設け、`OOMScoreAdjust=500` を付けてメモリ逼迫時に先に終了するようにしている。
- **音声処理（`vertfx.service`）**: `MemoryMin=512M`（`vertfx.slice` にも同じ下限を設定）と `OOMScoreAdjust=-500` で保護し、既存のリアルタイム優先度・メモリロック上限（`LimitRTPRIO=95`・`LimitMEMLOCK=infinity`）を維持している。

### 確かめ方

調査版へ SSH で入り、サービス状態と cgroup の設定値を確かめる。

```sh
# キオスク・音声処理・QR 表示の状態
systemctl status cage-tty1 vertfx vertfx-tty

# コア割り当ての実効値（vertfx.slice は 2-3、他は 0-1）
cat /sys/fs/cgroup/vertfx.slice/cpuset.cpus.effective
cat /sys/fs/cgroup/system.slice/cpuset.cpus.effective
cat /sys/fs/cgroup/user.slice/cpuset.cpus.effective
cat /sys/fs/cgroup/init.scope/cpuset.cpus.effective
grep Cpus_allowed_list /proc/$(systemctl show -p MainPID --value vertfx.service)/status

# カーネル引数（threadirqs と irqaffinity=0-1 が入っていること）
cat /proc/cmdline
```

画面やブラウザ上で `?debug` を付けて開くと、上部バーの `DSP %`・`未収束`・`入力途切` からキオスク表示中・操作中の負荷の余裕を確かめられる。
