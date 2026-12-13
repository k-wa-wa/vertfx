# キャビネットの IR

スピーカーキャビネットをマイクで録ったインパルス応答（IR）である。CC0 の 2 本（`01-greenback-sm57-a.wav`・`04-greenback-e606.wav`）はリポジトリに同梱している（検証・再取得には `scripts/fetch_irs.sh` を使う）。
どれも 48kHz / 24bit / モノラルである。

| ファイル | 元のファイル | キャビネット・スピーカー | マイク（作者の説明） |
| :-- | :-- | :-- | :-- |
| `01-greenback-sm57-a.wav` | Emerald `1_Nacho_Guacamole_48.wav` | Marshall 1960AX / Celestion G12M Greenback | SM57、上段左 |
| `04-greenback-e606.wav` | Emerald `4_Pesto_Paladin_48.wav` | 同上 | e606、上段左 |

- 出典: Jester Dyne Productions の Emerald Pack 1.0
  - https://www.jester-dyne-productions.com/content/files/2023/04/Emerald-Pack-1.0.zip
- ライセンス: CC0（パブリックドメイン相当。パックの説明書 PDF による）
- Fender Deluxe Reverb の純正（Jensen C12N の 1x12 オープンバック）の IR ではない。
  CC0 で再配布できる Fender 系の IR が見つからなかったためである。
  手元に好きな IR があれば、48kHz の WAV をここに置いてサーバーを起動し直せば選べるようになる。

サーバーは起動時に `resources/irs/` の WAV を名前順にすべて読み込む。
長さは 8192 サンプル（約 170ms）で打ち切り、200Hz〜4kHz の平均の利得が 0dB になるよう音量をそろえる。
