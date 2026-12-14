# SD カードへの書き込み手順（Mac）

上から順に実行する。Mac に Nix が入っている前提である。

```sh
diskutil list external                     # SD の番号（diskN）を容量で確かめる
ARTIFACT_URL='https://github.com/k-wa-wa/vertfx/actions/runs/<run>/artifacts/<id>'  # Actions の Artifacts のリンク
ZIP=~/Downloads/vertfx-raspi5-sd-image.zip # 保存される zip（調査版は vertfx-raspi5-sd-image-debug.zip）
DISK=disk4                                 # 上で確かめた SD の番号（間違えると Mac のディスクを消す）
rm -f "$ZIP" && open "$ARTIFACT_URL"       # ブラウザで落とす（GitHub にログインしておく）。保存し終わるまで待つ
cd ~/Downloads && rm -rf vertfx-img        # 作業場所を作り直す
unzip -o "$ZIP" -d vertfx-img              # zip を開く
diskutil unmountDisk /dev/$DISK            # SD を外す
nix shell nixpkgs#zstd -c zstd -dc vertfx-img/*.img.zst | sudo dd of=/dev/r$DISK bs=4m   # 展開しながら焼く
sync                                       # 書き込みを終わらせる
diskutil mountDisk /dev/$DISK              # 調査版のみ: FAT 区画を付ける
cp ~/.ssh/id_ed25519.pub /Volumes/FIRMWARE/vertfx-authorized_keys   # 調査版のみ: SSH の鍵を置く
diskutil eject /dev/$DISK                  # SD を取り出す
```
