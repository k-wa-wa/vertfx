# キャビネットの IR

スピーカーキャビネットをマイクで録ったインパルス応答（IR）である。`scripts/fetch_irs.sh` で取得する（WAV はリポジトリに入れない）。
どれも 48kHz / 24bit / モノラルである。

| ファイル | 元のファイル | キャビネット・スピーカー | マイク（作者の説明） |
| :-- | :-- | :-- | :-- |
| `01-greenback-sm57-a.wav` | Emerald `1_Nacho_Guacamole_48.wav` | Marshall 1960AX / Celestion G12M Greenback | SM57、上段左 |
| `02-greenback-sm57-b.wav` | Emerald `2_Pickle_Punisher_48.wav` | 同上 | SM57、上段左（位置違い） |
| `03-greenback-sm57-c.wav` | Emerald `3_Wasabi_Warrior_48.wav` | 同上 | SM57、上段左（位置違い） |
| `04-greenback-e606.wav` | Emerald `4_Pesto_Paladin_48.wav` | 同上 | e606、上段左 |
| `05-greenback-sm57-lower.wav` | Emerald `5_Don_Spinacio_48.wav` | 同上 | SM57、下段左 |
| `06-greenback-e606-lower.wav` | Emerald `6_Kill_Dill_48.wav` | 同上 | e606、下段左 |
| `07-v30-sm57.wav` | Brutal `1_Cookie_Monster.wav` | Behringer BG412S / Celestion Vintage 30 | SM57 |
| `08-dv77-sm57.wav` | Brutal `2_Darth_Genocider.wav` | Behringer BG412S / Eminence DV-77 | SM57 |
| `09-rockdriver-sm57.wav` | Brutal `11_Wumbo.wav` | Behringer BG412S / Celestion Rockdriver Jr | SM57 |

- 出典: Jester Dyne Productions の Emerald Pack 1.0 と Jester's Brutal Pack 1.0
  - https://www.jester-dyne-productions.com/content/files/2023/04/Emerald-Pack-1.0.zip
  - https://www.jester-dyne-productions.com/content/files/2023/04/JestersBrutalPack_1.0.zip
- ライセンス: CC0（パブリックドメイン相当。各パックの説明書 PDF による）
- Fender Deluxe Reverb の純正（Jensen C12N の 1x12 オープンバック）の IR ではない。
  CC0 で再配布できる Fender 系の IR が見つからなかったためである。
  手元に好きな IR があれば、48kHz の WAV をここに置いてサーバーを起動し直せば選べるようになる。

サーバーは起動時に `irs/` の WAV を名前順にすべて読み込む。
長さは 8192 サンプル（約 170ms）で打ち切り、200Hz〜4kHz の平均の利得が 0dB になるよう音量をそろえる。
