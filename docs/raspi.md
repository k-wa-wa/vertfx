# Raspberry Pi 5 用 SD イメージの使い方

Raspberry Pi 5 に SD カードを刺して電源を入れるだけで、`vertfx serve`（`0.0.0.0:8787`）、本体の DSI タッチ画面へのキオスク表示（`http://localhost:8787`）、Wi-Fi 管理（NetworkManager + Avahi）が立ち上がる。普段は自宅の Wi-Fi や iPhone のテザリングにつないだまま `http://vertfx.local:8787`（ホスト名変更時は `http://<ホスト名>.local:8787`）や本体画面から操作し、つなげる Wi-Fi が無い場所や初回設定時、手動で選んだときに Pi 自身が設定用のアクセスポイント（AP）を出す。

## 1. Raspberry Pi 5 用イメージ（1 種類に統一）

用途ごとにイメージを分けることはせず、`vertfx-pi`（Artifact 名: `vertfx-raspi5-sd-image`、ファイル名: `vertfx-raspi5-*.img.zst`）の 1 種類だけをビルドしている。

- **パスワードログイン・自動ログイン**: 無効（`users.mutableUsers = false`、`services.getty.autologinUser = null`、`users.users.root.hashedPassword = "*"`）。
- **OpenSSH**: 組み込み済みだが普段は停止している（`sshd.service` の `wantedBy = []`）。設定画面の「開発者設定」で「SSH を許可」を ON にしたときだけ起動し、組み込み済みの公開鍵（秘密鍵は `secrets/pi-login-key.yaml` で管理）による鍵認証だけを受け付ける。
- `hashedPassword = "*"` にしているのは、OpenSSH が `!` を「ロック済みアカウント」として公開鍵認証まで拒むためである。`*` にすることでパスワードによるログインをすべて拒みつつ、公開鍵認証だけを受け付ける。

## 2. イメージの入手と SD カードへの焼き方

初回導入時だけ Mac から SD カードへイメージを焼く。2 回目以降は本体画面（キオスク）や iPad の UI から OS ごと更新できる（「9. 端末からの OS 更新と開発者設定」を参照）。

Mac で SD カードに焼くときは `./scripts/flash_sd.sh` を使う。詳細な手順は [sd-flash.md](sd-flash.md) にある。

x86_64 環境（atelier）および M1 Mac では `aarch64-linux` の SD イメージをそのままビルドできないため、GitHub Actions の `ubuntu-24.04-arm` ランナーでビルドする（`master` への push、`nix/**`・`flake.nix`・`flake.lock`・`.github/workflows/sd-image.yml` を変更した PR、または手動実行 `workflow_dispatch` で起動する）。

Mac からの書き込みスクリプトでは、起動区画（FAT）の破損を避けるため FAT 区画には一切書かず、ext4 区画へ `debugfs` で Wi-Fi 設定（`/etc/NetworkManager/system-connections/`）とホスト名（`/var/lib/vertfx/hostname-state/hostname`）を直接書き込んで `e2fsck -fn` で検証してから焼く。

## 3. 初回の設定の流れ（画面の QR から Wi-Fi をつなぐ）

起動すると、まず保存済みの Wi-Fi（初回は空）へ 30 秒間接続を試み、どれにもつながらない場合に設定用の AP を自動で起動する。

1. 本体の「設定」から「Wi-Fi」を開く。上部で現在のモードを確認できる。本体だけで設定する場合は手順 3 へ進む。
2. スマホから操作する場合は「アクセスポイント（AP）」に表示される QR コードをカメラで読み取る。手入力の場合は SSID `vertfx-XXXX`（`wlan0` の MAC アドレス下 4 桁）と全台共通の公開パスフレーズ **`vertfx-setup`** を使う。接続後、captive portal で設定画面が開く。自動で開かない場合は `http://192.168.4.1:8787/?wifi=1` を開く。
3. 「Wi-Fi に接続」を選ぶ。選んだだけでは AP は止まらない。接続中の行にはチェックが付く。「マイネットワーク」は保存済みで圏内の接続先、「ほかのネットワーク」は未保存の接続先である。AP 中は開始直前の一覧を使い、再スキャンできない場合がある。一覧から「アクセスポイント（AP）」に戻ると、AP の動作を変えずに QR を再表示する。
4. 接続先を押す。未保存で鍵の付いた Wi-Fi はパスワードを入力する。ステルス SSID は「その他…」から手入力する。AP 経由で操作中は切断前に案内を確認して「接続」を押す。
5. 本体では接続先の行に進行状況が出て、成功するとチェックに変わる。スマホは同じ Wi-Fi に戻して **`http://vertfx.local:8787`**（ホスト名を変更している場合は `http://<ホスト名>.local:8787`）を開く。失敗すると AP に戻り、設定画面に理由が出る。

行の ⓘ から接続中の IP アドレスと URL を確認できる。保存済みの設定は詳細または「編集」から確認後に削除できる。一覧にない保存済み Wi-Fi は「編集」から接続できる。保護付き Wi-Fi への接続に失敗したら、その行を押してパスワードを入力し直せる。失敗表示を閉じた場合も ⓘ から再入力できる。パスワードを空欄で送っても保存済みの認証情報を保持する。パスワードを更新してもステルス設定は変わらない。「その他…」で新たに登録した SSID はステルスとして扱う。

開発時は `./scripts/dev.sh --wifi-fake ap` または `--wifi-fake client` で実際の無線を操作せずに試せる。「その他…」で SSID を `WrongNet` にすると認証失敗を再現する。

## 4. つながり方と待機動作

- **起動時・切断時**: NetworkManager が保存済み Wi-Fi への接続を試みる。30 秒以内に接続できなければ、`vertfx-XXXX`（`192.168.4.1/24`、NetworkManager の `ipv4.method shared` による DHCP）を起動する。
- **手動 AP** は「アクセスポイント（AP）」を選び、切断の警告を確認して「切り替える」を押すと起動する。`wlan0` を切り替えるためクライアントと同時には使わない。端末がつながっていなくても、Wi-Fi への接続に成功するか、手動指定を解除するか、本体を再起動するまで続く。接続に失敗した場合も手動 AP に戻る。本体では一時的に未接続になっても一覧と失敗理由が残り、同じ行から入力し直せる。再起動時は保存済み Wi-Fi の探索からやり直すため、本体画面から AP を選び直せる。
  - 「Wi-Fi に接続」で一覧を開き「AP モードを解除」を押すと、AP を止めて保存済み Wi-Fi を探す。AP 経由の端末は切断される。起動待ちや無線を利用できない間も解除できる。
  - 手動 AP 自体の起動に失敗すると、画面に理由を表示する。未接続の間は 30 秒後に再試行する。AP を選び直して「切り替える」を押すと、30 秒を待たずに起動を試みる。保存済み Wi-Fi に戻れたら自動で手動指定を解除し、接続を維持する。
- **自動 AP の再探索** は自動で起動した AP だけが対象である。どの端末も接続していない状態が **2 分** 続くと、一度 AP を止めて周辺の Wi-Fi を再探索し、保存済み Wi-Fi が見つかれば自動で切り替わる（見つからなければ再び AP に戻る）。
- **接続中の疎通監視と自動復旧**: Wi-Fi クライアントとして接続している間、30 秒ごとに `wlan0` 側の IPv4 既定ゲートウェイを ARP（近隣テーブル）で確認する（ICMP に答えないルーターや iPhone テザリングで誤切断しないため）。`STALE` は `nud probe`、エントリ無し・`FAILED` は `wlan0` に固定した UDP 1 バイト送信で ARP 解決だけを促し、10 秒後に結果を読む。接続直後から確認を始め、3 回続けて失敗したら `nmcli --wait 25 connection up <プロファイル> ifname wlan0` でつなぎ直す（有効なプロファイルへの `up` だけで再接続でき、自動接続設定も止めない）。直らない場合は再接続の待ち時間を 180 秒（3 分）→ 360 秒（6 分）→ 最大 600 秒（10 分）へ延ばし、疎通が復旧したらリセットする。ゲートウェイが無いときや確認コマンド自体が失敗したときは警告だけを出してつなぎ直さない。有線接続のみ・AP モード中・手動 AP 依頼中・切り替え中は働かない。
- **有線 LAN（`eth0`）**: NetworkManager の DHCP でアドレスを取得し、同じネットワークから `http://vertfx.local:8787`（ホスト名を変更している場合は `http://<ホスト名>.local:8787`、SSH 許可時は SSH も可）で到達できる。Wi-Fi が未接続なら AP の待機動作は有線接続の有無にかかわらず動く。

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

## 6. SSH と運用

設定画面の「開発者設定」で「SSH を許可」を ON にした状態で、Mac を同じ Wi-Fi または有線 LAN（あるいは AP `vertfx-XXXX` の `192.168.4.1`）につなぎ、`secrets/pi-login-key.yaml` から `sops` で秘密鍵を取り出して `root` へ SSH する。

```sh
KEY=$(mktemp)
chmod 600 "$KEY"
sops -d --extract '["pi_debug_ssh_key"]' secrets/pi-login-key.yaml > "$KEY"
ssh -i "$KEY" root@vertfx.local # ホスト名を変更している場合は root@<ホスト名>.local
rm -f "$KEY"
```

鍵を作り直す場合は `bash scripts/gen-pi-login-key.sh` を実行し、出力された公開鍵を `nix/raspi5.nix` の `users.users.root.openssh.authorizedKeys.keys` に反映する。

主な確認コマンドは次のとおりである。

```sh
# vertfx 本体のログ（USB オーディオの認識、リアルタイム優先度、Wi-Fi API 操作）
journalctl -u vertfx -f

# Wi-Fi 監視（起動待機・AP 切り替え・2 分タイムアウト）のログ
journalctl -u vertfx-wifi-watch -f

# tty2 の QR 表示サービス
journalctl -u vertfx-tty -f

# キオスク表示サービス（起動・停止と PAM セッション）と cage / Chromium コンソール出力
journalctl -u cage-tty1 -f
journalctl -t cage -f

# NetworkManager の接続状況と保存済み一覧
nmcli device status
nmcli connection show

# ALSA が認識しているオーディオデバイス一覧
aplay -l
arecord -l
vertfx devices
```

### NAM モデルを `scp` で置く

既定の A2 モデル 2 本はイメージの `/run/current-system/sw/share/vertfx/nams/bundled` から直接読む（`/var/lib/vertfx/nams` にはコピーしない）。モデルを足すときは `.nam` ファイル（48kHz）を `/var/lib/vertfx/nams` にコピーし、サービスを再起動すると一覧に現れる。同梱モデルと同じ名前のファイルを置いた場合は同梱モデルを使い、追加側は警告を出して外す。

```sh
# ホスト名を変更している場合は <ホスト名>.local に読み替える
scp MyAmp.nam root@vertfx.local:/var/lib/vertfx/nams/
ssh root@vertfx.local systemctl restart vertfx
```

### 配線の保存場所

Web UI で組んだ配線・ツマミの値・パッチ・シーン・セットリストは `/var/lib/vertfx/library.json` に保存される（`fsync` + `rename` + 親ディレクトリ `fsync` で電源断に備えている）。全ファイルの保存先と壊れたときの扱いは [storage.md](storage.md) を参照する。

## 7. Pi 5 での処理負荷

全機材と全 NAM 種別を、2026-12-28 に Raspberry Pi 5 で `vertfx measure-weights --cpu 2` により測り、重み表に入れた（重い順に bigmuff 52%・octavia 47%・stella 42%・bd2 40%・dumbloid 38%、NAM は A2 が 30%・A1 Standard が 40%）。値は 200 回に 1 回の重いブロック（p99.5）であり、普段はもっと軽い（A2 の中央値は 17%）。単体で測った値なので、パッチの中で並べて動かすとこれより高く出ることがある。実機では次の方法で確かめる。

- 設定画面の「開発者設定」で「計測表示」を有効にするか URL に `?debug` を付けて開き、上部バーの `DSP %` と `計算エラー` を見る。
- 音切れを調べるときは、演奏の前後で `再生の途切れ` と `録音の途切れ` がそれぞれ何回増えたかを確認する。どちらもサービス起動からの xrun 通知の累計である。2 コアでの演奏では `補助待ちで超過` の増加も確認する。
- `入力の不足` は前回の配信から（通常 100 ms 間）録音用リングバッファで足りなかった量を示す。ここが 0 でも再生側で音が途切れることがある。
- SSH 上でベンチマークを実行し、実時間の何倍で処理できるか測る。
  ```sh
  VERTFX_IRS=/run/current-system/sw/share/vertfx/irs \
  VERTFX_BUNDLED_NAMS=/run/current-system/sw/share/vertfx/nams/bundled \
  VERTFX_STATE_DIR=/var/lib/vertfx \
  vertfx bench
  ```
- 2 コア分割の重み表（`src/realtime/rig/weights.rs`）を更新するときは、全機材を 1 つずつ 32 フレームで実測する `vertfx measure-weights` を使う（`--only bd2,ts808` や `--only nampack:<id>` で絞り込み可）。表へ写す値は「推奨%」（既定・重い側の p99.5 の大きい方を切り上げた整数 %）である。モデルが無くて未計測になった NAM 種別は末尾に表示される。
  SSH セッションは `user.slice`（`AllowedCPUs=0-1`）の中にあるため、`--cpu 2` で測るときは `vertfx` を止めてから `vertfx.slice` で実行し、終了後に戻す。
  ```sh
  systemctl stop vertfx
  systemd-run --pty --wait -p Slice=vertfx.slice \
    -E VERTFX_SAMPLES=/run/current-system/sw/share/vertfx/samples \
    -E VERTFX_IRS=/run/current-system/sw/share/vertfx/irs \
    -E VERTFX_BUNDLED_NAMS=/run/current-system/sw/share/vertfx/nams/bundled \
    -E VERTFX_STATE_DIR=/var/lib/vertfx \
    vertfx measure-weights --cpu 2
  systemctl start vertfx
  ```

## 8. 画面（キオスク）・tty2 の QR・コア分け・メモリ設定

音声処理と画面描画が互いに邪魔しないよう、次の分離を入れている（`nix/plymouth.nix`・`nix/kiosk.nix`・`nix/realtime.nix`・`nix/raspi5.nix`）。

### 画面（キオスク）・起動スプラッシュ・tty2 の QR

- **電源投入〜Plymouth（`nix/raspi5.nix`・`nix/plymouth.nix`）**:
  - `config.txt` の `disable_splash=1` で Pi ファームウェアの虹色スプラッシュを抑止し、`quiet`・`boot.consoleLogLevel = 0`・`udev.log_level=3`・`systemd.show_status=false`・`vt.global_cursor_default=0`・`plymouth.ignore-serial-consoles` によりカーネル・initrd・systemd の文字や点滅カーソルを画面に出さない。
  - initrd（Pi 5 と Freenove 4.3 インチ DSI 向けに `rp1`・`drm-rp1-dsi`・`tc358762`・`panel-raspberrypi-touchscreen` 等の KMS/DSI モジュールを含める。`vc4` 等は `nixos-raspberrypi` 側で同梱される）から `vertfx` Plymouth テーマを起動し、黒背景（`#000000`）に `web/icons/icon.svg` 由来のロゴと「起動中…」を表示する。ロゴ・テキスト PNG はビルド時に `Noto Sans CJK JP` で生成しておくため、initrd に巨大な CJK フォントを含めずに済む。
  - `plymouth-quit.service` で `plymouth quit --retain-splash` を実行し、`cage-tty1.service` が DRM 画面を引き継ぐまで最後のロゴ画面を保持する。
- **キオスク（`cage-tty1.service`）と起動画面ページ**:
  - Wayland コンポジタ `cage` の上で Chromium（`--kiosk --app=file:///etc/vertfx-kiosk/index.html --ozone-platform=wayland --force-dark-mode`）を専用の一般ユーザー `kiosk` として動かす（デスクトップ環境は入れない）。落ちた場合は systemd（`Restart = "always"`）で再起動する。`--kiosk` に加えて `--app=` でアプリ窓として開くことで、実機での出力構成変化などにより万が一全画面が外れた場合でもタブ列・アドレスバー・⋮ メニューが出ないようにしている。
  - Chromium は最初にローカルの起動画面ページ（`file:///etc/vertfx-kiosk/index.html`、原本は `nix/kiosk/index.html`、黒背景・ロゴ・「起動中…」）を開く。このページが `http://localhost:8787/` の応答を待ってから内部の `<iframe>` で `http://localhost:8787/?kiosk=1` を読み込み、UI が WebSocket 接続と初期状態の受信を終えて `postMessage` で通知した時点でスプラッシュを外す。これにより白い画面のチラつきや接続失敗画面を防いでいる。
  - 起動画面ページでは `window.innerWidth` / `innerHeight`・`outerWidth` / `outerHeight` と `screen` の一致、および `display-mode: fullscreen` を監視しており、全画面が外れて食い違いが生じたときだけ `[vertfx-kiosk] 全画面が外れている可能性を検出 ...`（および復帰時のログ）を出力する。Chromium は `--enable-logging=stderr --log-level=0` で起動しており、`cage-tty1.service` は `PAMName=cage` によりログインセッションスコープ内で動くため、これらのログは `journalctl -t cage`（`journalctl -t cage | grep vertfx-kiosk`）から確認できる（サービス単位の起動・停止は `journalctl -u cage-tty1`）。
  - 使用中に `vertfx` が停止・再起動した場合は、UI 側の既存の WebSocket 再接続（`web/src/api.ts`）に任せたまま、`App.tsx` からの切断通知を受けて起動画面ページが「再接続中…」を前面に出し、再接続と状態同期が終わったら元の UI へ戻す。万が一 `iframe` の読み込み自体が失敗した場合も Chromium のエラーページを見せず、`vertfx` の応答を待って再読み込みする。
  - 本体のタッチ画面にマウスカーソルを出さないよう、1×1 透明の Xcursor テーマを `empty` に加えて `default` という名前でも `XCURSOR_PATH` に配置している。`cage`（wlroots）は `XCURSOR_THEME` を参照せず `default` のみを探すため `default` テーマが `cage` 側で読まれ、Chromium 側は `XCURSOR_THEME=empty` およびキオスク `iframe` 内（`?kiosk=1`）の `cursor: none` で非表示にしている（PC・iPad ブラウザでの表示には影響しない）。また `services.cage` の `PAMName=cage`（`pam_env.so`）が systemd 側の `XCURSOR_PATH` を上書きするため、`cage` ラッパー側で先頭に透明テーマのディレクトリを補っている。
  - 初回起動案内・翻訳バー・復元バー（電源断対策として起動前に `Preferences` の `exit_type` を `Normal` へ整える）・キーリング問い合わせ（`--password-store=basic`）・ピンチズーム等のキオスクに不要な表示・操作を抑止している。
- **更新・再起動・電源断時のスプラッシュ**:
  - `plymouth-reboot.service`・`plymouth-poweroff.service`・`plymouth-halt.service` に `After=cage-tty1.service` を設定し、`cage` 終了後に Plymouth が画面を取る。またシステム全体の停止中（`systemctl is-system-running` が `stopping`）は、`vertfx.service` の `ExecStop` で `cage-tty1.service` の停止を待ってから `vertfx` を終了させ、Plymouth 表示前に「再接続中…」が一瞬出るのを防いでいる。
  - UI が `poweroff.state === "shutting_down"` を受けると、`App.tsx` から起動画面ページへ `postMessage({ type: "vertfx-kiosk", status: "shutting_down" }, "*")` を送り、起動画面ページが `phase = "shutting_down"` に固定して「終了中…」を前面に出す。以後は `vertfx` 停止で接続が切れても「再接続中…」に戻さず、そのまま Plymouth の「終了中…」へつなぐ。
  - OTA 更新による再起動時は `vertfx ota-apply` が `/run/vertfx-system/updating` を置いてから `systemctl reboot` を呼び、`plymouth-reboot.service` がこれを見て `--updates` モード（「更新中…」）へ切り替える。通常の再起動では「再起動中…」、電源断では「終了中…」を表示する。
- **tty2 の QR（`vertfx-tty.service`）**: `tty1` をキオスクに譲り、`vertfx-tty` は `tty2` に移している。キーボードで `Ctrl+Alt+F2` を押すと Wi-Fi 設定用の QR と状態を確認でき、`Ctrl+Alt+F1` でキオスクへ戻れる。

### コア分け（4 コア、`nix/realtime.nix`）

- **音声スレッド（コア 2）**: `vertfx.service` に `VERTFX_AUDIO_CPUS=2` を設定し、音声出力コールバック（cpal、インターフェース未接続時は `audio-clock`）が初回に `libc` で自分を `SCHED_FIFO`・優先度 70（`threadirqs` の 50 より上、`LimitRTPRIO=95` より下）へ上げ、コア 2 へ固定する。録音（入力）コールバックも同様にコア 2・優先度 71（入力リングバッファの欠落を防ぐため出力より 1 上）へ上げ、結果は出力と別に記録する。`cpal` の `realtime` 機能は Linux では `audio_thread_priority` に `with_dbus` が入らず何もしないスタブになるため外しており、rtkit に頼らず直接システムコールを呼ぶ。
- **その他と割り込み（コア 0・1）**: `vertfx.service` に `VERTFX_OTHER_CPUS=0-1` を設定し、`vertfx serve` が他スレッド作成前にプロセス全体をコア 0・1 へ固定する（tokio・WebSocket・制御・`audio-dist`・デバイス保持スレッドが継承する）。`system.slice`・`user.slice`・`init.scope`（キオスクを含む）にも `AllowedCPUs=0-1` を設定し、カーネル引数 `irqaffinity=0-1`（`threadirqs` と併用）で割り込みもコア 0・1 に寄せる。
- **補助スレッド（コア 3）**: `VERTFX_HELPER_CPU=3` または `vertfx serve --helper-cpu 3` で指定する。`vertfx.slice` の `AllowedCPUs` は `0-3` とする。`audio-helper` はコア 3 に固定し、優先度 70 の `SCHED_FIFO` で 1 ブロック前の後半を計算する。待機中は休止する。
- **tick・RCU の隔離**: Pi 5 のカーネル（`linux_rpi-bcm2712-6.18.65-stable_20261127`）が `CONFIG_NO_HZ_FULL=y` と `CONFIG_RCU_NOCB_CPU=y` に対応していることを確認済みのため、カーネル引数に `nohz_full=2-3`・`rcu_nocbs=2-3` を足してタイマーの tick と RCU のコールバックをコア 2・3 から外す。

補助コアを指定した `serve` では、入力と出力の間を 1 か所で分ける。
有効な機材ごとの重みを合計し、重い側が最も軽くなる位置を選ぶ。ループスイッチャーの段の途中では分けない。
土台の重みは `src/realtime/rig/weights.rs` に全機材（NAM はアーキテクチャ・規模の種別ごと）を列挙して置き、2 コアの偏りを減らして処理の余裕を増やす（仮の既定値は置かない）。
起動中は、ON で定常処理しているブロックの処理時間（作成・差し替え直後、バイパス遷移中、16 フレーム未満の端数、無音・ノイズフロア未満の `-60 dBFS` 未満、バッファサイズ不一致を除く）を機材ごと（NAM・NAM パックはファイルごと）に 1% 刻みヒストグラムで集め、2048 ブロックごとに区間の **p99.5（99.5 パーセンタイル）** を計算する。
区間の境目をまたぐ 1 回の一時的な乱れや散発的な乱れで値が跳ね上がらないよう、完了した区間 p99.5 のうち **上位 5 番目（5 区間以上で現れた値）** を確定値として使う。平均では無音・弱打区間で軽く見積もり、最大では 1 回の割り込みで跳ね上がる。p95 では、NAM が 4096 フレーム（約 85 ms）ごとに全層の履歴をまとめて写す重いブロック（32 フレームでは 128 回に 1 回、処理時間が 2 倍近い）を見落とす。このため p99.5 を使う。`measure-weights` の推奨値も同じ基準である。
表より重い負荷（確定 p99.5 > 表の値）は 5 区間目で上書きする。表より軽い値へ下げるのは、明らかな演奏音量（約 `-34 dBFS` 以上）が 30,000 ブロック（32 フレームで約 20 秒）以上溜まった後に限り、演奏音量の確定 p99.5 と全入力の確定 p99.5 の大きい方を採用して、起動直後や曲間のハムで軽く見積もるのを防ぐ。
覚えた重みはプロセスの中だけでバッファサイズごとに保持し、ファイルには保存しない（機器の抜き差しやサイズ切り替えから戻ったときは引き継ぎ、電源を切ると消えて起動直後は表の値を使う）。
配線・パッチの切り替えと、シーン変更などで機材の ON / OFF が変わったときにだけ見直す。測った値が変わっただけでは演奏中に分け直さない。
ON / OFF の変更で改善幅が合計の 5% 以下なら位置を保ち、分け直す場合は配線変更と同じく出力を絞って切り替える。
絞り切ったら旧配線で残った最大 1 ブロックを補助に渡し、次の呼び出しの先頭で回収してから新しい境界を使う。

直結も含めて全経路の遅れが 1 ブロック分増える。32 フレームなら約 0.67 ms である。
長さはデバイスに指定するフレーム数（上限 512）とし、デバイス任せなら最初の空でない呼び出しで決める。
バッファサイズやデバイスを替えるとエンジンを作り直す。未指定の開発機や `render`・`bench` は従来の 1 コアで動く。

補助の起動・固定・優先度設定に失敗した場合は遅れを増やさず 1 コアで処理し、ログと通常画面・計測バーに理由を出す。
計測バーでは主・補助それぞれの負荷と、補助待ちで締め切りを超えた回数（エンジンごとの累計）を確認できる。
処理開始後に補助が終了するか、1 回の完了待ちが 100 ms に達した場合は、音声をいったん止め、同じ入出力とバッファ設定でエンジンを作り直す。
プロセス全体の一時停止を補助の故障と誤認しないよう、停止判定では待ちループ 1 周を最大 1 ms として数える。負荷と締め切り超過は中断を含む実時間で計測する。
サービスの再起動までは 1 コアで処理し、理由をログと画面に残す。デバイスを開き直せなかった場合は、通常の接続失敗と同じく「なし」に戻し、エラーを表示する。

### メモリ（8GB、`nix/realtime.nix`・`nix/kiosk.nix`）

- **キオスク（`cage-tty1.service`）**: `MemoryHigh=1536M`・`MemoryMax=2G` で上限を設け、`OOMScoreAdjust=500` を付けてメモリ逼迫時に先に終了するようにしている。
- **音声処理（`vertfx.service`）**: `MemoryMin=512M`（`vertfx.slice` にも同じ下限を設定）と `OOMScoreAdjust=-500` で保護し、既存のリアルタイム優先度・メモリロック上限（`LimitRTPRIO=95`・`LimitMEMLOCK=infinity`）を維持している。

### 確かめ方

設定画面の「開発者設定」で「SSH を許可」を ON にしたあと SSH で入り、サービス状態・スレッドの優先度とコア固定・cgroup の設定値を確かめる。

```sh
# キオスク・音声処理・QR 表示の状態
systemctl status cage-tty1 vertfx vertfx-tty

# vertfx の全スレッドのスケジューリング種別・優先度・実行コア
# （audio-clock または出力コールバックが FF / 70 / コア 2、audio-helper が FF / 70 / コア 3、録音は FF / 71 / コア 2、ほかは TS / 0・1 であること）
ps -eLo tid,cls,rtprio,psr,comm -p $(systemctl show -p MainPID --value vertfx.service)

# スレッドごとの許可コア（入出力は 2、補助は 3、ほかは 0-1 であること）
pid=$(systemctl show -p MainPID --value vertfx.service)
for t in /proc/$pid/task/*; do
  echo "$(basename "$t") $(cat "$t/comm") $(awk '/^Cpus_allowed_list:/ {print $2}' "$t/status")"
done

# コア割り当ての実効値（vertfx.slice は 0-3、他は 0-1）
cat /sys/fs/cgroup/vertfx.slice/cpuset.cpus.effective
cat /sys/fs/cgroup/system.slice/cpuset.cpus.effective
cat /sys/fs/cgroup/user.slice/cpuset.cpus.effective
cat /sys/fs/cgroup/init.scope/cpuset.cpus.effective

# カーネル引数（threadirqs・irqaffinity=0-1・nohz_full=2-3・rcu_nocbs=2-3 が入っていること）
cat /proc/cmdline

# 音声スレッドの RT 設定結果のログ
journalctl -u vertfx | grep '音声スレッド'
```

画面やブラウザ上で「開発者設定」の「計測表示」を ON にすると（URL の `?debug` でも有効）、上部バーの `DSP %`・`RT FIFO 70`（失敗時は `RT 無効`）・`計算エラー`・`CPU 温度` からリアルタイム設定とキオスク表示中・操作中の負荷の余裕を確かめられる。音切れがあれば `再生の途切れ`・`録音の途切れ`・`入力の不足` を確認する。

### 温度と温度制限の表示

計測表示では、音声スレッドの外（ステータス配信ループ）から 2 秒ごとに `/sys/class/thermal/thermal_zone*/temp`（`cpu-thermal` を優先）を読み、CPU の温度を表示する。読めない環境（Mac 等）や 0℃ 以下の異常値では表示しない。

Raspberry Pi 5 の温度制限状態（`vcgencmd get_throttled` 相当）は、`/dev/vcio`（VideoCore mailbox）の `IOCTL_MBOX_PROPERTY`（タグ `0x00030046`）で取得する。`/dev/vcio` は OTP 書き込みや再起動設定などファームウェアの全タグを受け付けるため、常駐の `vertfx` ユーザーには渡さない。代わりに `nix/raspi5.nix` で root の `vertfx-throttled-sync.timer`（5 秒間隔）を動かし、`get_throttled` の値だけを `/run/vertfx-system/throttled`（`0644`）へ原子的に書き出す。`vertfx` はこのファイルが 30 秒以内に更新されている場合だけ読み、bit 3 を「今、温度制限中」（警告色で表示）、bit 19 を「起動後に一度でも温度制限があった」として扱う。ファイルが無い・古い環境では制限状態を推測せず、温度のみを表示する。

### ALSA の溜め方（periods）と USB オーディオの余裕

USB オーディオ（Pi 5 + XSONIC XTONE、USB 2.0 High Speed、48 kHz）で途切れを ftrace で記録したところ、割り込みから起床・実行までの遅れは最大 0.06 ms でスケジューリングは原因ではなく、再生スレッドが起こされて 2.03 ms 後に処理中の溜めが尽きていた。USB オーディオは 1 ms（48 フレーム）単位でまとめて進むため、起こされた時点の空きが period ちょうどではなく最大 47 フレーム以上多くなり（`avail_max` 183 を観測）、2 period 固定だと実質の締め切りが period より短くなる。

`cpal` 0.18.2 は `BufferSize::Fixed(n)` でバッファ全体を `2 × n`・`start_threshold` を `2 × n` に固定しており、回数を変える API が無い。そのため `vendor/cpal` に最小差分のパッチを当てて（詳細は `vendor/cpal/VERTFX_PATCH.md`）、選んだバッファサイズ（`period`）に応じて「溜め全体が `period + 160` フレーム以上になる最小の回数（下限 2）」を自動で設定する。

| period（フレーム） | 回数（2 回 → 新） | 再生の溜め全体（2 回 → 新） |
| :-- | :-- | :-- |
| 32 | 2 → 6 | 1.3 ms（64） → 4.0 ms（192） |
| 64 | 2 → 4 | 2.7 ms（128） → 5.3 ms（256） |
| 128 | 2 → 3 | 5.3 ms（256） → 8.0 ms（384） |
| 256 | 2 → 2 | 10.7 ms（512） → 10.7 ms（512） |

余裕を増やした引き換えとして再生の溜めは 32・64・128 のいずれも約 +2.7 ms 増え、32 と 64 の差は約 1.3 ms に縮む。バッファサイズを選ぶときはこの遅延と途切れにくさの釣り合いを見て決める。

再生側は確定した溜めを `period` の倍数に切り下げた値（`start_threshold = (buffer_size / period_size) * period_size`）まで満たしてから開始し、xrun 復帰後も同じ溜めに戻る。`buffer_size` が `period_size` の倍数でない機器でも端数のせいで再生が永久に始まらず無音になることを防ぐ。また XTONE は Implicit Feedback を使うため、`snd-usb-audio` が先に開いた録音側の period・回数に再生側を合わせさせる。再生側だけ回数を増やすとエラーにならず 2 回に戻ってしまうので、録音・再生それぞれの `BufferSize` を先に解決し、大きい方の回数を両側に要求する。機器が望む回数を受け付けなかった場合や、録音と再生で実際の `period` が食い違った場合は黙って続けず、起動ログに実際の `period`・`buffer` と警告を出す。

開始時と途切れ後の復帰時は、溜めを満たすために `render` が 3〜6 回続けて呼ばれる。`src/realtime/rig.rs` の `read_capture` は録音リングの残りを「1 ブロック + `n.clamp(64, 256)`」に切る仕様（今回は変更していない）のため、64×4 で最大 128、32×6 で最大 96、128×3 で最大 128 フレームが 0 埋めになり、「入力の不足」として数えられる。これは起動・復帰時の挙動であり、定常演奏中の不足とは区別して見る。

実機（Pi 5 + XSONIC XTONE、48 kHz）で書き込む直前に残っていたフレーム数の実測は次のとおりである。

| period × 回数 | 条件 | 最小の残り | 途切れ |
| :-- | :-- | :-- | :-- |
| 128 × 2 | 画面側コアに負荷 | 16（0.33 ms） | 0 / 40 秒 |
| 64 × 2 | 通常 | 2（0.04 ms） | 4 / 20 秒 |
| 32 × 2 | 通常 | 2（0.04 ms） | 78 / 20 秒 |
| 64 × 3 | 通常 | 59（1.23 ms） | 0 / 15 秒 |
| 64 × 4 | 画面側コアに負荷 | 121（2.52 ms） | 0 / 40 秒 |
| 32 × 5 | 通常 | 93（1.94 ms） | 0 / 15 秒 |
| 32 × 6 | 画面側コアに負荷 | 125（2.60 ms） | 0 / 40 秒 |

## 9. 端末からの OS 更新と開発者設定

SD カードを Mac から焼き直さずに、Pi 本体のキオスク画面や iPad の UI（設定画面「ソフトウェア更新」）から OS ごと更新できる（`src/system/`・`nix/ota.nix`）。

### 開発者設定

UI にログインは無いため、どの端末からでも「開発者設定」と「ソフトウェア更新」の更新チャンネルを操作できる。設定は `/var/lib/vertfx/settings.json`（SSH の希望値は `/var/lib/vertfx/ssh-state/enabled` のみ）に保存され、再起動後も残る。詳細は [storage.md](storage.md) を参照する。

- **計測表示**: 上部バーの `LIM` / `DSP %` / `計算エラー` / `再生の途切れ` / `録音の途切れ` / `入力の不足`、ノードの処理負荷、タップ記録（旧 `?debug` 相当）を切り替える。
- **SSH を許可**: `vertfx` ユーザーは特権を持たず、`/var/lib/vertfx/ssh-state/enabled` を書き換えるだけである。root 権限の `vertfx-ssh-sync.path` / `vertfx-ssh-sync.service` が変更と起動を検知し、`sshd.service` だけを起動・停止する。
- **画面の見本**では、[Storybook](https://vertfx-demo.wpcapp.net/storybook/) と [画面ギャラリー](https://vertfx-demo.wpcapp.net/gallery/) の公開版を新しいタブで開く。Pi 本体のキオスクにはタブを切り替える操作がなく、元の画面に戻れなくなるおそれがあるため、この項目を表示しない。
- **更新チャンネル**: 既定は `master` である。「ソフトウェア更新」画面で「更新を確認」を押したあと、開いている PR を `PR #番号: タイトル` の選択肢から選べる。

### 更新の流れ

1. **確認（「更新を確認」ボタン）**: 自動では確認しない。ボタンを押したときだけ `vertfx` が公開 Release API（`https://api.github.com/repos/k-wa-wa/vertfx/releases/tags/cache`、認証なし）を 1 回取得し、`channel-master-<commit>.json` と `channel-pr-<番号>-<commit>.json` のうち各チャンネル最新のものを読む。
2. **確認画面と実行（「更新」ボタン）**: 更新対象と再起動の確認画面を挟んで実行すると、`vertfx` が `/var/lib/vertfx/update-request/request.json` を書き出し、root 権限の `vertfx-update.path` / `vertfx-update.service`（`vertfx ota-apply`）が起動する。更新が `running` または `rebooting` のあいだはアプリ全体に最前面のロックオーバーレイを出し、設定画面を閉じても進捗を追跡して他の操作を遮断する。
3. **起動区画の事前検査**: `vertfx ota-apply` は最初に `/boot/firmware` の automount を発動し、`vfat` としてマウント済みかつ書き込み可能であることを確かめる。付いていなければ何も変えずに失敗させる。
4. **差分取得と世代切り替え**: `nix-store --realise` で `cache.nixos.org`・`nixos-raspberrypi.cachix.org`・Release `cache` から不足分だけを署名検証付きで取得し、`nix-env -p /nix/var/nix/profiles/system --set <toplevel>` と `<toplevel>/bin/switch-to-configuration boot` で `/boot/firmware/nixos/default` を書き換えたあと、`/var/lib/vertfx-ota/pending.json` を書いて再起動する。途中で失敗した場合は元のまま動き続ける。

### ホスト名と mDNS（DNS-SD）

同じ LAN に複数台を置くときの名前衝突を避けるため、設定画面の「ネットワーク」→「ホスト名」からホスト名を変更できる（既定は `vertfx`）。

- **永続化と特権分離**: `vertfx` ユーザーは特権を持たず、`/var/lib/vertfx/hostname-state/hostname` を書き換えたうえで `/var/lib/vertfx/hostname-request/request` を作るだけである。起動時は `vertfx-hostname-init.service`（`avahi-daemon` 等より前、`--no-restart-avahi`、`RemainAfterExit = true`）、変更時は `vertfx-hostname-sync.path`（`PathExists` で要求ファイルを監視し、処理中に届いた次の変更を落とさないよう root 側が最初に削除）と `vertfx-hostname-sync.service`（root、`StartLimitIntervalSec = 10`・`StartLimitBurst = 50`）が名前を再検証したうえで `/proc/sys/kernel/hostname` と `avahi-daemon`（再起動前に `reset-failed`）を更新する。`nix/hostname.nix` で NetworkManager に `main.hostname-mode = "none"` を設定しており、再起動や再接続時に静的名（`/etc/hostname`）や DHCP 応答で上書きされない。
- **mDNS とサービス広告**: `services.avahi.hostName` を空にしてカーネルのホスト名へ追従させるため、名前を変えると `<ホスト名>.local` と標準の DNS-SD サービス（`_http._tcp`、ポート `8787`、TXT レコード `path=/`・`app=vertfx`、サービス名 `%h`）が自動で切り替わる。Wi-Fi 案内 URL と `tty2` の QR 表示も有効なホスト名に追従する。5353/udp の応答範囲は同じサブネット内だけに絞らない。
- **制約（同名衝突）**: 同じ LAN に同じホスト名の台が 2 台あると、avahi が片方を自動で別名（例: `vertfx-2.local`）にする。設定画面は現在有効な URL のみを表示しており、avahi の衝突による自動別名は検知・表示しない。複数台を置くときは台ごとに固有の名前を設定する。
- **保持と失敗時の扱い**: `/var/lib/vertfx` に保存されるため、再起動・OTA 更新・自動ロールバックの後も残る。不正な名前（英小文字・数字・ハイフン以外、64 文字以上、先頭・末尾のハイフン、`.` を含む名前、`localhost`）は保存せず理由を表示する。root 側の反映失敗時も黙って既定値へ戻さず、エラーと現在有効な URL を表示する。`systemctl` 等の詳細な英語ログは journald に残し、画面には短い日本語の理由と次の行動（再試行・再起動）を出す。`avahi-daemon` の再起動失敗後にサービスが復旧し、カーネル名が設定値と一致している場合はエラー表示を自動で解除する。
- **変えないもの**: AP の SSID（`vertfx-XXXX`）と本体キオスクの接続先（`http://localhost:8787`）は変わらない。
- **開発時の確認**: `./scripts/dev.sh --system-fake`（`VERTFX_SYSTEM_FAKE=1`）でメモリ上のホスト名変更を試せる。

### 電源を切る操作

本体画面（キオスク）と iPad などのブラウザーの双方から、設定画面の「本体」にある「電源を切る」で安全にシャットダウンできる。

1. 誤操作を防ぐため、押すと確認ダイアログが開き、もう一度「電源を切る」を押したときだけ `POST /api/system/poweroff` を送る。
2. `vertfx` は `/var/lib/vertfx/poweroff-request/request.json` を書き出し、root 権限の `vertfx-poweroff.path` / `vertfx-poweroff.service`（`vertfx system-poweroff`）を起動する。
3. `vertfx system-poweroff` は `/run/vertfx-system/poweroff-status.json` に `shutting_down` を書き込んで要求ファイルを即削除し、`sync` と約 800ms の猶予待機を行ったあと `systemctl poweroff` を実行する（失敗時はエラーをログに残して状態を `idle` へ戻す）。
4. 本体のキオスク画面は `shutting_down` 通知で黒背景＋「終了中…」に固定し、ブラウザー側も全画面オーバーレイ「終了中…（電源を入れ直すと再び起動します）」を出して操作を遮断する。再び使うときは電源を入れ直すと通常起動する。
5. 開発機で `VERTFX_SYSTEM_FAKE=1`（`./scripts/dev.sh --system-fake`）を有効にした場合は `systemctl poweroff` を呼ばず、数秒間「終了中…」を出したあと自動で元の画面へ戻る。

### 自動で戻す仕組み（ロールバック）

Pi 5 の `kernelboot` / `kernel` ブートローダーには起動時の世代選択メニューが無いため、起動後の自己確認で復旧する。

1. 更新後の初回起動時に `vertfx-ota-boot-guard.service`（`vertfx ota-boot-guard`）が `/var/lib/vertfx-ota/pending.json` を検出し、現在起動している `/run/current-system` が更新先の `toplevel` と一致する場合だけ監視を始める。
2. 起動から **180 秒（3 分）** 以内に `http://127.0.0.1:8787/api/state` が HTTP 200 を返せば、`pending.json` を消して新しい世代を確定する。
3. 180 秒以内に応答しなければ、保存していた前の世代番号・ストアパスへ `nix-env` と `<previous>/bin/switch-to-configuration boot` で戻し、`/var/lib/vertfx/ota/rollback.json` を残して再起動する。
4. 再起動後に UI を開くと「ソフトウェア更新」画面および設定アイコンの通知点に、前のバージョンへ戻した理由と版が出る（「閉じる」で消去できる）。

### バイナリキャッシュと CI の仕組み

- **キャッシュの置き場所**: 公開リポジトリの Release（固定タグ `cache`）を Nix のバイナリキャッシュ（`https://github.com/k-wa-wa/vertfx/releases/download/cache`）として使う。
- **平らな資産名**: GitHub Release の資産名にはスラッシュを含められないため、`.github/workflows/pi-cache.yml`（`scripts/ci_publish_cache.py`）が `narinfo` の `URL: nar/<file>` を `URL: <file>` へ書き換え、`.narinfo`・`.nar.zst`・`nix-cache-info` をすべて平らな資産として上げる（Nix は 302 リダイレクト越しでも取り込める）。
- **差分ビルドと署名**: `master` への push と PR の更新のたびに `ubuntu-24.04-arm` ランナーで `vertfx-pi` の `toplevel` をビルドし、`cache.nixos.org` と `nixos-raspberrypi.cachix.org` に無いパスだけを `nix store sign`（`NIX_CACHE_SIGNING_KEY`）で署名して `cache` Release へ追加する（同名重複 `already_exists` のみ飛ばし、上限超過などのエラーは失敗にする）。ビルドと公開を別ジョブに分け、PR の新しい push では古いビルドだけを `concurrency`（`cancel-in-progress: true`）で止め、公開ジョブは `cancel-in-progress: false` で途中中断させず順番に動かす（`master` はどちらも止めない）。
- **上限手前の片付けと事前停止**: アップロード前に既存数と新規予定数の合計が 900 件を超える場合は、先に `scripts/ci_cleanup_cache.py` の片付け処理を実行して資産一覧を再計算する。片付け後でも 1000 件を超える場合は中途半端に資産を残さないようアップロードを始めずに失敗させる。アップロードは `.nar.zst` → `.narinfo` → `nix-cache-info` → `channel-*.json` の順に行う。
- **チャンネル情報**: 共有インデックスは置かず、ビルドごとに `channel-master-<commit>.json` または `channel-pr-<番号>-<commit>.json`（チャンネル名・PR 番号・PR タイトル・commit・`toplevel`・作成日時）を置く。
- **Secrets が無い場合と fork PR の扱い**:
  - `master` への push および同一リポジトリ内の PR で `NIX_CACHE_SIGNING_KEY` Secret が未設定のときは、公開ステップを明示的に失敗させる（黙って飛ばさない）。
  - fork からの PR では GitHub Actions の仕様上 Secrets が渡らないため、`toplevel` のビルド検証だけを行いキャッシュ公開ステップはスキップする。
- **日次片付け（`.github/workflows/pi-cache-cleanup.yml`）**: 1 日 1 回 `scripts/ci_cleanup_cache.py` を動かし、閉じた PR の `channel-pr-*` 資産と、開いている PR の最新でない `channel-pr-*` 資産を削除する。あわせて、保持するチャンネル（開いている PR の最新・`master` の直近 3 件等）の `.narinfo` 参照グラフから辿れないキャッシュ資産を、置いてから 1 時間を過ぎたものから削除し（アップロード中のファイルを消さないための猶予）、Release 資産数の上限（1000 件）を超えないよう維持する。

### バイナリキャッシュ用署名鍵の作り方（人間が行う作業）

署名の鍵は作成済みである（公開鍵 `vertfx-cache-1:V4aF…` を `nix/ota.nix` と CI に入れ、秘密鍵を `secrets/nix-cache-key.yaml`（SOPS）と GitHub Secrets の `NIX_CACHE_SIGNING_KEY` に置いている）。鍵を作り直すときは、Mac で次の手順を行う。

1. **秘密鍵と公開鍵を生成する（Mac）**
   ```sh
   nix key generate-secret --key-name vertfx-cache-1 > /tmp/cache-signing-key.sec
   chmod 600 /tmp/cache-signing-key.sec
   nix key convert-secret-to-public < /tmp/cache-signing-key.sec
   ```
2. **秘密鍵を SOPS で暗号化して `secrets/` に保管する**
   - `.sops.yaml` の `creation_rules` に `secrets/nix-cache-key.yaml`（または既存ルールと同等の age 鍵グループ）を追加し、秘密鍵文字列を暗号化して保存する。
   ```sh
   jq -Rs '{nix_cache_signing_key: .}' /tmp/cache-signing-key.sec > /tmp/cache-key.json
   sops encrypt --filename-override secrets/nix-cache-key.yaml --input-type json --output-type yaml /tmp/cache-key.json > secrets/nix-cache-key.yaml
   ```
3. **GitHub Secrets に秘密鍵を登録する**
   - GitHub リポジトリの **Settings → Secrets and variables → Actions → New repository secret** を開く。
   - Name に `NIX_CACHE_SIGNING_KEY`、Secret に `/tmp/cache-signing-key.sec` の中身（`vertfx-cache-1:...` の 1 行）を貼り付けて保存する。
   - 登録後、平文の一時ファイル（`/tmp/cache-signing-key.sec`・`/tmp/cache-key.json`）を必ず削除する。
4. **公開鍵をリポジトリへコミットする**
   - 手順 1 で表示された公開鍵（`vertfx-cache-1:...`）を `nix/ota.nix` の `publicKey` の既定値と `.github/workflows/pi-cache.yml` / `.github/workflows/sd-image.yml` の `extra-trusted-public-keys` に反映し、コミットして `master` へ取り込む。

## 10. イメージ軽量化（外したものと理由）

SD イメージのサイズと OTA 更新時の閉包サイズを抑えるため、`nix/raspi5.nix`・`nix/plymouth.nix`・`nix/kiosk.nix`・`nix/wifi.nix` で以下を外している。なお、端末からの OTA 更新に必要な `nix` 本体・`substituter`・署名検証用公開鍵・`switch-to-configuration` はすべて残している。

| 外したもの | 構成・設定 | 理由 |
| :--- | :--- | :--- |
| `linux-firmware` 全体・Bluetooth ファームウェア | `hardware.enableRedistributableFirmware = false` とし、`raspberrypiWirelessFirmware` から Pi 5 Wi-Fi（`brcmfmac43455` / `cyfmac43455`）と `rpi-brcmfmac.conf` のみを切り出して `wireless-regdb` と共に導入 | 他機種・他デバイス向けの巨大ファームウェア群と使わない Bluetooth ファームウェアを除くため |
| Bluetooth スタック | `hardware.bluetooth.enable = false` および `config.txt` の `dtoverlay=disable-bt` | 本機では Bluetooth を使わないため |
| Mesa の汎用 GPU ドライバー群と `llvm-lib` | `hardware.graphics.package` のみを `v3d` / `vc4`（`kmsro` は自動有効）・LLVM 無効ビルドへ差し替え | ソフトウェアレンダラー（`llvmpipe`）等が引き込む LLVM を除くため（`pkgs.mesa` 自体は変えないため `chromium-unwrapped` 等の再ビルドは起きない） |
| Chromium ラッパー（`gtk4`・`pipewire`） | `nix/kiosk.nix` で `pkgs.chromium` ラッパーを使わず `chromium-unwrapped`（`pkgs.chromium.browser`）を直接起動 | `gtk4`（→ `gst-plugins-bad` 等）と `pipewire`（→ `bluez`・`libcamera`・`ffmpeg` 等）を外すため。キオスクは Wayland 単一画面で音を鳴らさず、Wayland・タッチ・フォント・ポリシーだけを維持する |
| `nixpkgs` ソース（flake registry・`NIX_PATH`・channel） | `nixpkgs.flake.setFlakeRegistry = false`・`nixpkgs.flake.setNixPath = false`・`nix.channel.enable = false` | OTA 更新は `nix-store --realise`・`nix-env`・`switch-to-configuration` のみで完結し、端末上で `nixpkgs` 式を評価しないため |
| `modemmanager`（`libqmi` 等）・NetworkManager の `bluez` 依存・`man` 出力要求 | `networking.modemmanager.enable = false` に加え、`networking.networkmanager.package` から `modem_manager` と `bluez` を無効化し、`meta.outputsToInstall = [ "out" ]` を設定 | セルラーモデムや Bluetooth DUN を使わず、また `system-path` が Release キャッシュ外の `man` 出力を要求して毎回再ビルドするのを防ぐため（サービス無効化だけでは `libmm-glib` 経由で `modemmanager` が残るためパッケージ側も外す） |
| `vertfx` 用の別世代 `nixpkgs` 依存 | `nix/raspi5.nix` 内で `pkgs.callPackage ./package.nix { }` を呼び、OS（`nixos-raspberrypi` 側）と同じ `nixpkgs` でビルド | `glibc` や共有ライブラリの二重持ちを防ぐため（`nixos-26.05` の `faust` 2.85.5 用に `nix/package.nix` へ `which` を追加） |
| `alsa-utils` のプラグイン群 | `withPipewireLib = false` と空の `alsa-plugins` でビルド | `pipewire`・`ffmpeg` 等を引き込まずに `aplay -l`・`arecord -l` 等を残すため |
| ドキュメント一式 | `documentation.{enable,man,info,doc,nixos}.enable = false` | `nixos-manual`・`nix-manual`・`man-db`・`texinfo` 等を省くため |
| インストーラー道具・汎用既定パッケージ | `system.disableInstallerTools = true`・`environment.defaultPackages = [ ]` | `nixos-generate-config`・`nixos-rebuild` 等とそれに付随する `perl`・`rsync`・`strace` を省くため |
| `profiles/base.nix`（`vim` 等）・使わないファイルシステム | `disabledModules = [ "${modulesPath}/profiles/base.nix" ]` と `boot.supportedFilesystems = { vfat = true; ext4 = true; }` | `vim` やインストール CD 向け復旧ツール群、`cifs-utils`・`xfsprogs`・`btrfs-progs`・`ntfs3g`・`f2fs-tools`・`zfs` を省くため |
| `systemd-importd`・`man` 出力要求 | `systemd.package` で `withImportd = false; withSysupdate = false;` とし、`meta.outputsToInstall = [ "out" ]` を設定 | コンテナイメージ取り込み機能（およびそれに依存する `sysupdate`）と `gnupg` を省き、また `system-path` / `udev-path` が Release キャッシュ外の `man` 出力を要求して毎回再ビルドするのを防ぐため |
| Plymouth 用の CJK フォント同梱 | ビルド時に `Noto Sans CJK JP` でロゴ・文言の PNG を生成して `vertfx` テーマに含める | initrd に約 62 MB のフォント本体を複製せず、SD イメージ（zip）全体の増加を約 15.8 MB（`nixos-raspberrypi` が `/nix/store` と `/boot/firmware` の双方に置く initrd の二重配置分と `plymouth` 本体を含む、`gtk+3` 等の GUI 依存は `chromium-unwrapped` と共有）に抑えるため |
