# SD カードへの書き込み手順（Mac）

上から順に実行する。Mac に Nix と sops の鍵（nuage-cluster を復号できるもの）がある前提である。

```sh
diskutil list external                     # SD の番号（diskN）を容量で確かめる
ARTIFACT_URL='https://github.com/k-wa-wa/vertfx/actions/runs/<run>/artifacts/<id>'  # Actions の Artifacts のリンク
DISK=disk4                                 # 上で確かめた SD の番号（間違えると Mac のディスクを消す）
cd ~/Downloads && rm -rf vertfx-img && mkdir vertfx-img   # 作業場所を作り直す
TOKEN=$(nix shell nixpkgs#sops -c sops -d --extract '["github_access_token"]' ~/ghq/github.com/k-wa-wa/nuage-cluster/scripts/secrets.yaml)   # 読み取り用トークンを取り出す
URL=$(curl -s -o /dev/null -w '%{redirect_url}' -H "Authorization: Bearer $TOKEN" "https://api.github.com/repos/k-wa-wa/vertfx/actions/artifacts/${ARTIFACT_URL##*/}/zip")   # 10 分有効の直リンクを得る
nix shell nixpkgs#aria2 -c aria2c -x16 -s16 -d vertfx-img -o a.zip "$URL"   # 16 本並行で落とす
unzip -o vertfx-img/a.zip -d vertfx-img    # zip を開く
diskutil unmountDisk /dev/$DISK            # SD を外す
nix shell nixpkgs#zstd -c zstd -dc vertfx-img/*.img.zst | sudo dd of=/dev/r$DISK bs=4m   # 展開しながら焼く
sync                                       # 書き込みを終わらせる
diskutil mountDisk /dev/$DISK              # 調査版のみ: FAT 区画を付ける
cp ~/.ssh/id_ed25519.pub /Volumes/FIRMWARE/vertfx-authorized_keys   # 調査版のみ: SSH の鍵を置く
diskutil eject /dev/$DISK                  # SD を取り出す
```
