# SD カードへの書き込み手順（Mac）

`scripts/flash_sd.sh` を使って、Raspberry Pi 5 用イメージの取得・Wi-Fi / ホスト名の事前設定・SD カードへの書き込み・取り出しまでをまとめて行う。

前提:
- macOS（bash 3.2 と BSD 系コマンドで動作する）
- Nix がインストールされていること
- リモートの Artifact を取得する場合は、sops の鍵（`~/ghq/github.com/k-wa-wa/nuage-cluster/scripts/secrets.yaml` を復号できるもの）があること

## 使い方

```sh
# master の最新の成功した sd-image を取得して焼く
./scripts/flash_sd.sh

# 指定 PR の最新の成功した sd-image を取得して焼く
./scripts/flash_sd.sh --pr 70

# 指定 workflow run の sd-image を取得して焼く
./scripts/flash_sd.sh --run 1234567890

# 手元のイメージ（.img または .img.zst）を焼く
./scripts/flash_sd.sh --image ~/Downloads/vertfx-raspi5.img.zst
```

## 処理の流れと安全対策

1. `diskutil list -plist external physical` と各 `diskutil info -plist` から、**外付けの物理ディスクだけ**を番号付きで表示する（内蔵ディスクや仮想ディスクは候補に出ない）。
2. Wi-Fi の SSID・パスワード（非表示入力）・隠し SSID かどうか・ホスト名（空欄なら `vertfx`）を最初にまとめて入力する。検証規則は本体（`validate_ssid`・`validate_password`・`validate_hostname`）と揃えている。SSID が空欄なら Wi-Fi 設定は書き込まない。
3. 消去するディスクの名前と容量、書き込むイメージの commit・日時を表示して最終確認を取る。続けて `sudo` のパスワード（Mac のもの）を入力すると、あとは最後まで入力なしで進む。
4. イメージを取得（sops の読み取りトークンと `aria2c` の 16 本並行ダウンロード）して展開する。
5. イメージ内の ext4 区画を一時的に切り出し、`debugfs`（`nixpkgs#e2fsprogs`）で以下を直接書き込む（FAT 区画には書かない）。
   - Wi-Fi: `/etc/NetworkManager/system-connections/vertfx-*.nmconnection`（`root:root` `0600`、NetworkManager のキーファイル形式。特殊文字・日本語もエスケープ）
   - ホスト名: `/var/lib/vertfx/hostname-state/hostname`（既存の `/var/lib/vertfx` の所有者を継承し、`0644`）
6. 書き込んだ内容を `dump` で読み返してバイト一致・権限・所有者を確かめ、`e2fsck -fn` が通ったときだけ元イメージへ書き戻す。失敗した場合は SD カードへ書かずに止める。
7. パスワードはコマンド引数・標準出力・ログに一切出さず、一時ディレクトリは `0700`・一時ファイルは `0600` で作成して中断時も含め終了時に削除する。
8. ディスクが選択時と同じものかをもう一度確かめ、SD カードをアンマウントし、`sudo dd` で書き込んで `sync`・`diskutil eject` で取り出す。
