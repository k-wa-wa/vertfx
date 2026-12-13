# Raspberry Pi 5 用 SD イメージの使い方

Raspberry Pi 5 に SD カードを刺して電源を入れるだけで、Wi-Fi アクセスポイント（SSID `vertfx`）と `vertfx serve`（`0.0.0.0:8787`）が立ち上がる。Line 6 HX Stomp などの USB オーディオ（48kHz）をつなぎ、iPad から操作できる。

## 1. イメージの入手

x86_64 環境（atelier）および M1 Mac では `aarch64-linux` の SD イメージをそのままビルドできないため、GitHub Actions の `ubuntu-24.04-arm` ランナーでビルドする。

1. GitHub リポジトリの Actions タブから **sd-image** ワークフローを開く。
   - 既定ブランチ（`master`）にワークフローが入っていれば、`workflow_dispatch` で手動実行できる。
   - **`master` へのマージ前は `workflow_dispatch` を手動実行できない**ため、pull request の作成・更新時に自動実行された **sd-image** ワークフローの実行から取得する。
2. 完了した実行の Artifacts から `vertfx-raspi5-sd-image` をダウンロードして展開すると、`vertfx-raspi5-*.img.zst` が得られる。

## 2. Mac での焼き方

zstd で圧縮されたイメージを展開してから SD カードへ書き込む。

### Raspberry Pi Imager を使う場合

1. 展開ツールが無い場合は `brew install zstd` を入れて展開する。
   ```sh
   zstd -d vertfx-raspi5-*.img.zst
   ```
2. Raspberry Pi Imager を開き、「OS を選択」→「カスタムイメージを使う」から展開した `.img` ファイルを選ぶ。
3. 書き込み先の SD カードを選び、**OS カスタマイズ設定（ユーザー名や Wi-Fi 設定）は使わずに**そのまま書き込む。

### `dd` を使う場合

1. 圧縮イメージを展開する。
   ```sh
   zstd -d vertfx-raspi5-*.img.zst
   ```
2. SD カードのディスク番号（例: `disk4`）を確かめ、アンマウントしてから書き込む（番号を間違えると内蔵ディスクを消すため注意する）。
   ```sh
   diskutil list
   diskutil unmountDisk /dev/disk4
   sudo dd if=vertfx-raspi5-*.img of=/dev/rdisk4 bs=4m status=progress
   sync
   ```

## 3. 焼いた後に FAT 区画へ置く 2 つのファイル

秘密情報（Wi-Fi のパスフレーズや SSH 公開鍵）をリポジトリに含めないため、焼いた後の SD カードの FAT 区画（ラベル `FIRMWARE`、Mac では通常 `/Volumes/FIRMWARE` にマウントされる）に次の 2 つのファイルを置く。焼いた直後に自動マウントされない場合は、SD カードを一度抜いて挿し直す。

1. **`vertfx-wifi-password.txt`**（必須）
   - SSID `vertfx` の WPA2-PSK（`wpa2-sha1`。Raspberry Pi 5 内蔵 Wi-Fi `brcmfmac` と iPad の互換性のため標準の WPA2-PSK を使用）パスフレーズを **1 行だけ** 書く（8〜63 文字）。
   - このファイルが無い、または 8 文字未満・64 文字以上・複数行の場合、既定のパスフレーズで開いたりせず、**Wi-Fi AP を起動せずにエラーをログに出す**。
   ```sh
   printf 'your-passphrase-here\n' > /Volumes/FIRMWARE/vertfx-wifi-password.txt
   ```

2. **`vertfx-authorized_keys`**（調査・NAM 追加用 SSH を使う場合）
   - `root` ユーザーへ鍵認証のみでログインするための SSH 公開鍵を置く（パスワードログインは無効）。
   ```sh
   cp ~/.ssh/id_ed25519.pub /Volumes/FIRMWARE/vertfx-authorized_keys
   ```

書き終えたら SD カードを安全に取り外し（`diskutil eject /dev/disk4`）、Raspberry Pi 5 に刺して電源を入れる。

## 4. iPad からのつなぎ方

1. Raspberry Pi 5 の起動を待ち、iPad の Wi-Fi 設定から SSID **`vertfx`** に `vertfx-wifi-password.txt` に書いたパスフレーズで接続する（インターネットには繋がらないローカル専用ネットワークとして振る舞う）。
2. Safari などで **`http://192.168.4.1:8787`** を開く。
3. Line 6 HX Stomp を USB でつなぐ（48kHz に設定しておく）。起動直後や後から挿した場合も数秒以内に自動認識されるため、入出力ノードのポートから選択する。

有線 LAN ケーブルをつないだ場合は DHCP で IP が振られ、同じネットワークからも SSH できる。

## 5. SSH での調査と運用

### ログの確認

Mac を Wi-Fi `vertfx`（`192.168.4.1`）につなぐか、有線 LAN 経由で `root` に SSH する。

```sh
ssh root@192.168.4.1
```

主な確認コマンドは次のとおりである。

```sh
# vertfx 本体のログ（USB オーディオの認識、リアルタイム優先度、エラー）
journalctl -u vertfx -f

# Wi-Fi AP が上がらないとき（パスフレーズファイルの検証結果と hostapd）
journalctl -u vertfx-wifi-config -u hostapd

# ALSA が認識しているオーディオデバイス一覧
aplay -l
arecord -l
vertfx devices
```

### NAM モデルを `scp` で置く

NAM モデルは著作権の都合でイメージに同梱していない。`.nam` ファイル（48kHz）を `/var/lib/vertfx/nams` にコピーし、サービスを再起動すると一覧に現れる。

```sh
scp MyAmp.nam root@192.168.4.1:/var/lib/vertfx/nams/
ssh root@192.168.4.1 systemctl restart vertfx
```

### 配線の保存場所

Web UI で組んだ配線やツマミの値は `/var/lib/vertfx/graph.json` に保存される（`fsync` + `rename` で電源断に備えている）。

## 6. Pi 5 での処理負荷（未計測）

Raspberry Pi 5 実機での DSP 負荷（特に回路モデルや NAM を複数つないだときの余裕、128 サンプルバッファでの音切れ有無）は**未計測**である。実機で動かしたあと、次の方法で確かめる。

- 画面の URL に `?debug` を付けて開き、上部バーの `DSP %`・`未収束`・`入力途切` を見る。
- SSH 上でベンチマークを実行し、実時間の何倍で処理できるか測る。
  ```sh
  VERTFX_IRS=/run/current-system/sw/share/vertfx/irs vertfx bench
  ```
  またはパッケージ内の IR ディレクトリを指定する（サービス実行中の環境変数または `systemctl show vertfx -p Environment` で確認できる）。
