# Zendrive の回路モデル

Hermida Audio Zendrive を、回路図の部品定数から組み立てる（`crates/vertfx-dsp/src/circuits/zendrive.rs`）。
回路をそのまま DK 法のソルバ（`crates/vertfx-dsp/src/solver/dk.rs`）に渡し、入力ジャックから出力ジャックまでを一つの非線形回路として解く。
ngspice で解いた参照回路（`resources/gear/zendrive/zendrive.cir`）と突き合わせて、組み間違いと近似の大きさを確かめている（`crates/vertfx-dsp/tests/spice_zendrive.rs`）。

## 参照した資料

- **Aion FX「Azimuth Dynamic Overdrive」ビルドドキュメント v1.1.1（2024-08-08）**
  - プロジェクトページ: https://aionfx.com/project/azimuth-dynamic-overdrive/
  - PDF: https://aionfx.com/app/files/docs/azimuth_documentation.pdf （写し: https://www.scribd.com/document/890388224/azimuth-documentation ）
  - 回路図・部品表・ドリルテンプレート・改訂履歴から定数と接続、つまみ配置を確認した（画像はリポジトリに含めない）。
- **PedalPCB「Mahayana Drive」ビルドドキュメント（Revision 02.01.19）**
  - 製品ページ: https://www.pedalpcb.com/product/mahayanadrive/
  - PDF: https://docs.pedalpcb.com/project/Mahayana.pdf
  - フォーラムスレッド: https://forum.pedalpcb.com/threads/ppcb-mahayana-drive-zendrive.30023/
  - 回路図・部品表・基板パターンから定数と 2N7000 のピン接続を確認した。
- **GuitarPCB「Zenith」v5 部品表（Web 検索経由）**
  - 製品ページ: https://guitarpcb.com/product/zenith-mini/
  - 抵抗・コンデンサ・IC・ダイオード・ポットの定数を突合せに用いた。

## 回路

```
入力 ─R_PD 2.2M─ GND
入力 ─C1 470n─ u1a_plus ─R1 470k─ 4.5V

u1a_plus → U1A(+): U1A は非反転増幅（+ が u1a_plus、− が u1a_minus、出力が u1a_out）
u1a_minus ─R3 1k─ voice_3 ─VOICE 10k(B)─ voice_c3 ─C3 100n─ 4.5V
u1a_minus ─GAIN 500k(B) (3─ワイパー─1)─ u1a_out、 ワイパー ─R2 1k─ u1a_minus
u1a_minus ─C2 100p─ u1a_out
u1a_minus ─[BAT41 → 1N34A → Q1(2N7000 S→D)]─ u1a_out
u1a_out   ─[BAT41 → Q2(2N7000 S→D)]─────────── u1a_minus

u1a_out ─R4 10k─ TONE 50k(B)─ u1b_plus ─C4 3.3n─ GND
u1b_plus → U1B(+): U1B はボルテージフォロワ（+ が u1b_plus、− と出力が直結で u1b_out）

u1b_out ─C5 470n─ R5 1k─ VOLUME 100k(B) ─ GND、 ワイパー ─ 出力
```

（部品番号は Aion FX Azimuth の回路図の表記に準拠。）

### 部品ごとの端子の接続（回路図からの読み起こし）

| 部品 | 値 | 端子 1 / + / A / S | 端子 2 / ワイパー / G | 端子 3 / − / K / D | 備考 |
| :-- | :-- | :-- | :-- | :-- | :-- |
| RPD | 2.2MΩ | `input` | — | `GND` | 入力プルダウン |
| C1 | 470nF | `input` | — | `u1a_plus` | 入力結合 |
| R1 | 470kΩ | `u1a_plus` | — | `vref` (4.5V) | 入力バイアス |
| R3 | 1kΩ | `u1a_minus` | — | `voice_3` | VOICE と直列 |
| VOICE | 10kΩ (B) | `voice_c3` | `voice_c3` | `voice_3` | 1–2 短絡 |
| C3 | 100nF | `voice_c3` | — | `vref` (4.5V) | VOICE シャント容量 |
| GAIN | 500kΩ (B) | `u1a_out` | `gain_w` | `u1a_minus` | 1=OUT, 2=ワイパー, 3=−入力 |
| R2 | 1kΩ | `u1a_minus` | — | `gain_w` | ワイパー〜−入力間に並列挿入 |
| C2 | 100pF | `u1a_minus` | — | `u1a_out` | 帰還の高域バイパス |
| D2 | BAT41 | `u1a_minus` (A) | — | `d2_d3` (K) | 上枝ショットキー |
| D3 | 1N34A | `d2_d3` (A) | — | `q1_s` (K) | 上枝ゲルマニウム |
| Q1 | 2N7000 | `q1_s` (S) | `u1a_out` (G) | `u1a_out` (D) | D–G 短絡。S→D ボディダイオードが導通 |
| D4 | BAT41 | `u1a_out` (A) | — | `q2_s` (K) | 下枝ショットキー |
| Q2 | 2N7000 | `q2_s` (S) | `u1a_minus` (G) | `u1a_minus` (D) | D–G 短絡。S→D ボディダイオードが導通 |
| U1A | AD712 (1–3) | ピン 3 (`+`): `u1a_plus` | ピン 2 (`−`): `u1a_minus` | ピン 1 (`OUT`): `u1a_out` | — |
| R4 | 10kΩ | `u1a_out` | — | `tone_1` | トーン段直列抵抗 |
| TONE | 50kΩ (B) | `tone_1` | `tone_1` | `u1b_plus` | 1–2 短絡 |
| C4 | 3.3nF | `u1b_plus` | — | `GND` | トーン段ローパス容量 |
| U1B | AD712 (5–7) | ピン 5 (`+`): `u1b_plus` | ピン 6 (`−`): `u1b_out` | ピン 7 (`OUT`): `u1b_out` | ボルテージフォロワ |
| C5 | 470nF | `u1b_out` | — | `c5_r5` | 出力結合 |
| R5 | 1kΩ | `c5_r5` | — | `vol_in` | 出力直列抵抗 |
| VOLUME | 100kΩ (B) | `GND` | `out` | `vol_in` | 1=GND, 2=出力, 3=R5 側 |

### 各段の式と周波数

- **入力段:** `RPD 2.2MΩ // R1 470kΩ` で入力インピーダンスは約 `387kΩ`、`C1 470nF` と `R1 470kΩ` で `0.72Hz` のハイパスを作る。
- **クリッピング増幅段（U1A）:**
  - シャント枝（`R3 1kΩ + VOICE 10kΩ` と `C3 100nF`）の遮断周波数は、`Voice = 0`（合計 `11kΩ`）で `145Hz`、`Voice = 0.5`（`6kΩ`）で `265Hz`、`Voice = 1`（`1kΩ`）で `1.59kHz` である。`Voice` を上げるほど低域の利得が抑えられ、同時に中〜高域の利得が上がる。
  - 帰還枝は `Gain` ポットのワイパーから `R2 1kΩ` を `u1a_minus` へ戻す構成のため、`Gain = 0` で `1kΩ // 500kΩ ≒ 1kΩ`、`Gain = 0.5` で `250kΩ + (250kΩ // 1kΩ) ≒ 251kΩ`、`Gain = 1` で `500kΩ` となる。中〜高域の開ループ前の閉ループ利得（ダイオード導通前）は、最小（`Gain = 0, Voice = 0`）で `1.09 倍`（`+0.8dB`）、中央（`0.5, 0.5`）で `42.8 倍`（`+32.6dB`）、最大（`Gain = 1, Voice = 1`）で `501 倍`（`+54.0dB`）になる。
  - `C2 100pF` は `Gain = 1` のとき `3.18kHz`（`Gain = 0.5` では `6.3kHz`）から帰還を高域で短絡し、歪みの角を丸める。
  - クリッピング素子の `Q1・Q2`（2N7000）はどちらも D と G を直結し、S 側を直列ダイオードのカソードにつないである。直列の `BAT41`・`1N34A` により D→S 方向（MOSFET チャネルが開く向き）は逆バイアスで遮断されるため、順方向は常に **S→D 方向の寄生ボディダイオード** が導通する。上枝（`BAT41 + 1N34A + 2N7000 ボディダイオード`）は `1mA` 付近で約 `+1.27V`、下枝（`BAT41 + 2N7000 ボディダイオード`）は約 `-0.98V` で導通し、非対称なソフトクリッピング（偶数次高調波を含む）を作る。
- **トーン段と出力バッファ（U1B）:** `R4 10kΩ + TONE 50kΩ(B)` と `C4 3.3nF` の受動 1 次ローパスで、遮断周波数は `804Hz`（`Tone = 0`）〜 `1.38kHz`（`Tone = 0.5`）〜 `4.82kHz`（`Tone = 1`）である。`U1B` は利得 `1` のボルテージフォロワで出力段と分離する。
- **出力段:** `C5 470nF`、`R5 1kΩ`、`VOLUME 100kΩ(B)` で `3.35Hz` のハイパスを作る。

## つまみ

| つまみ | ポット | カーブ | 既定値 | 配置（実機） |
| :-- | :-- | :-- | :-- | :-- |
| Volume | 100kΩ | B（リニア） | 0.1 | 左上 |
| Gain | 500kΩ | B（リニア） | 0.5 | 右上 |
| Tone | 50kΩ | B（リニア） | 0.5 | 左下 |
| Voice | 10kΩ | B（リニア） | 0.5 | 右下 |

- 既定は `Volume 0.1・Gain 0.5・Tone 0.5・Voice 0.5`。歪ませたときの出力はクリップ電圧付近（約 `0.83Vrms` 程度）まで上がるため、B カーブ `Volume 0.1`（−20dB）付近で素のギター音（`440Hz 0.06Vrms` に対して `−0.1dB`）と並べて音量が揃うようにしている。

## 資料間の相違と採択

- **オペアンプの型番:** Mahayana は初期 Hermida 実機仕様とされる `AD712`（JFET 入力）、Azimuth は 2013 年以降の Lovepedal 期仕様の `NE5532P`、Zenith は `TL072` としている。本モデルは可聴域で十分広い帯域を持つ理想 `vcvs`（利得 `1e5`）とし、SPICE の近似確認では初期 Hermida 仕様として `AD712` 相当（GBW 4MHz・出力制限 `1.5〜7.5V`）を比較対象に採った。
- **クリップ用ダイオード（D3 / D2）:** Mahayana は `BAT41 × 2 + 1N34A × 1`、Azimuth は部品表の基本を `BAT41 × 3` としつつ「Zendrive の一部の版ではここに `1N34A` を使う」と注記（回路図上は `1N34a` を記載）、Zenith v5 は汎用代替として `1N4148 × 2` と LED/ジャンパを採っている。実機の非対称ソフトクリップの再現として、Mahayana と Azimuth 回路図で共通している **`BAT41 × 2 + 1N34A × 1`** を採った。
- **Gain 段の `1kΩ` 抵抗と `500kΩ` ポットの結線・カーブ:**
  - 結線: Azimuth と Mahayana は同じ結線である（ワイパーから 1kΩ を通して `u1a_minus` へ戻す）。以前は違うと書いていたが、図の読み違いだった。
  - カーブ: Mahayana（`B500K`）、Zenith（`B500K`）、Azimuth v1.1.0 以前は `500kΩ` B（リニア）である一方、Azimuth v1.1.1（2024-08-08）は操作感改善のため `500kA`（オーディオ）へ変更している。2 資料以上および初期実機仕様で一致している **`B（リニア）`** を採った。NAM との照合も B を支持する（下の「実機との照合」）。
- **Volume ポットのカーブ:** Azimuth と Mahayana は `100kB`（リニア）、Zenith v5 は `100kA`（オーディオ）としている。2 資料が一致している **`100kB`（リニア）** を採った。

## 仮定

- **バイアス電圧 `VBIAS`:** `9V` 電源の分圧抵抗（`10kΩ / 10kΩ`）と平滑コンデンサ（`100µF / 47µF / 100nF`）・逆接保護ダイオード（`1N5817`）・電源直列抵抗（Azimuth の `100Ω`）を省略し、`4.5V` の理想電圧源とした。
- **半導体素子の SPICE パラメータ（推測・標準モデル採用）:** 実機の個体別実測データは各資料に記載が無いため、公開されている標準的な SPICE モデル値を採用した。
  - `BAT41`: `Is = 8.0e-9 A, N = 1.04, RS = 80Ω`。[Vishay のデータシート](https://www.vishay.com/docs/85659/bat41.pdf)の順方向特性（25℃で 0.13V 1µA、0.255V 0.1mA、代表 0.40V 1mA）に合わせた
  - `1N34A`: `Is = 2.0e-7 A, N = 1.3`
  - `2N7000` 寄生ボディダイオード: `Is = 2.71011e-10 A, N = 1.5`

## 近似

| 何を | どうした | 影響（下の突き合わせで測った） |
| :-- | :-- | :-- |
| オペアンプ（AD712 / NE5532） | 利得 `1e5` の理想 `vcvs`。GBW（4MHz）と 9V 単電源による出力の頭打ち（約 `1.5〜7.5V`）は入れない | 2N7000・ダイオードの近似と合わせて下のとおり |
| 2N7000 とダイオード（BAT41・1N34A） | 各素子の接合容量 `CJO` と、BAT41 以外の直列抵抗 `RS`・2N7000 の MOSFET 寄生容量（`CGSO`・`CJO`）を省略し、ボディダイオード＋各ダイオードの理想ショックレー直列を 1 変数ニュートン法で解く 1 ポートにまとめた | 小信号（`1µV`）の高ゲイン時に、`2N7000` とダイオードの寄生容量の枝が帰還と並列になり、`1.6kHz` で最大 `1.61dB`、`12kHz` で最大 `2.54dB` 低い（SPICE 側）。大信号の歪み波形では `0.7%`、高調波（2〜5 次）は `0.19dB` 以内 |
| 電源とバイアス | `9V` と `4.5V` の理想電圧源にし、電源保護・フィルタを省略 | — |

## 回路図との相違

- 電源保護ダイオード（`1N5817`）・電源フィルタ（`100Ω` / `100µF` / `100nF`）・`VREF` 分圧抵抗（`10kΩ × 2` / `47µF`）・バイパス用フットスイッチおよび LED 周りを省略し、`VBIAS = 4.5V` の理想電圧源に置き換えた点を除き、信号経路の部品定数と接続は Aion FX Azimuth 回路図どおりである。

## SPICE との突き合わせ

`cargo test --release --test spice_zendrive -- --nocapture` で表が出る。2 段に分けて比べる。

- **実装の確認**（参照回路を理想 `vcvs` 利得 `1e5`、`CJO=0` のダイオード直並列（BAT41 だけ `RS=80Ω`）にしてモデルと同じ近似にする）
  - 配線や式の間違いを見つける。わざと `R_TONE_SER` を `10kΩ` から `15kΩ` に変えたときは、小信号で `2kHz` 未満 `0.77dB`・`2kHz` 以上 `3.59dB`、歪ませた波形で `4.6%`・高調波 `0.75dB` の差が出て外れることを確かめた。
  - 小信号の利得の差（`Gain`・`Tone`・`Voice` の端と中央の 6 通り、`50Hz〜12kHz`、`1µV` 入力）:
    - `2kHz` 未満は **`0.08dB` 以内**（許容 `0.1dB`）。
    - `2kHz` 以上は高域ほど低く、`12kHz` で最大 **`0.43dB`** 低い（許容 `0.5dB`、DK 法 `192kHz`、`θ = 0.55` の離散化による）。
  - 歪ませた波形（440Hz `0.3V` `Gain 0.5/1.0` `Voice 0.5`、196Hz `1.0V` `Gain 1.0` `Voice 1.0`）:
    - 波形の差は **`0.0〜0.1%`**（許容 `1%`）。
    - 2〜5 次の高調波（非対称クリップのため 2・4 次の偶数次も含む）の差は **`0.01dB` 以内**（許容 `0.3dB`）。
- **近似の確認**（参照回路のオペアンプを `AD712` 相当、クリップ部を `2N7000` サブサーキットと `RS・CJO` 付きダイオードにする）
  - 小信号（`1µV`）では、`2kHz` 未満で最大 `1.61dB`、`2kHz` 以上で最大 `2.54dB` の差が出る（`2N7000` とダイオードの寄生容量と、オペアンプの GBW による）。
  - 歪ませた波形では差が **`0.7%`**、2〜5 次高調波の差は **`0.19dB` 以内** であった。

| 許す差 | 実装の確認 | 近似の確認 |
| :-- | :-- | :-- |
| 小信号の利得（2kHz 未満） | 0.1dB | 1.8dB |
| 小信号の利得（2kHz 以上） | 0.5dB | 2.8dB |
| 歪ませた波形 | 1% | 1.5% |
| 高調波（−60dB 以上） | 0.3dB | 0.4dB |

## 実機との照合

スキル `.agents/skills/pedal-verify/SKILL.md` の手順で、資料と NAM に照らした。

### 資料

- Azimuth・Mahayana・Z-Drive（2008 年、[製作記事](https://revolutiondeux.blogspot.com/2008/05/zendrive-project-at-fsborg.html)）の 3 つの回路図と、接続・抵抗・コンデンサ・ポットの値がすべて一致した。
- **BAT41 の定数が間違っていた。** 直す前の `Is = 1e-7, N = 1` は、データシートの逆方向の漏れ電流（50V で最大 100nA）をそのまま飽和電流に使ったもので、1mA で 0.24V にしかならない（データシートは代表 0.40V）。順方向特性に合わせ直した。クリップ電圧は約 0.15V 上がる。
- VOLUME のカーブは B（Azimuth・Mahayana）と A（Zenith・Z-Drive）に割れている。B のままにした。

### NAM との照合

再配布できないので、録音はリポジトリに含めない。**どちらも本家の初期型そのものではない。**

| 録音（5 本ずつ） | 直した後 | 直す前 | GAIN を A カーブにすると |
| :-- | :-- | :-- | :-- |
| [Velvet Katana](https://www.tone3000.com/tones/velvet-katana-zendrive-clone-pack-5223)（Zendrive のクローン） | 0.72 dB | 0.91 dB | 2.81 dB |
| [Zendrive Vanilla Mojo](https://www.tone3000.com/tones/zendrive-vanilla-mojo-13836)（本家の派生版） | 0.86 dB | 0.96 dB | — |
| 同上（5 本の音量が同じとみなす） | 1.86 dB | — | 3.44 dB |

```bash
cargo run --release -p vertfx-dsp --example nam_compare -- zendrive \
  "gain=0.2,tone=0.8,voice=0.4:<G 9 時・T 3 時・VC 11 時>.nam" …
```

- 時計の位置は、7 時を 0、5 時を 1 とした。入力感度は推定した。
- **GAIN のカーブは B が合う。** 資料が割れていた点を、2 組の録音がどちらも B に寄せた。
- わざと変えると（Velvet Katana）、C3 100n→47n で 1.81dB、C4 3.3n→4.7n で 1.26dB、R3 1k→2.2k で 1.16dB に増える。R4 10k→6.8k は 0.67dB で、録音では区別できない。

### 疑いのまま残すもの

- Velvet Katana の録音には入力レベル 12dBu の記録があるが、そのとおりに解くと差が 4.02dB（直す前は 4.46dB）になる。モデルのほうが約 8dB 早く歪む。Vanilla Mojo には記録が無い。記録の誤りか、クリップ素子の違いかは区別できないので、**歪み量の絶対値は確かめられていない**。
- 2N7000 のボディダイオードを、折れ方の鋭い `Is = 1e-14, N = 1` にすると、差が 0.38dB と 0.77dB に減る。手元の資料に裏付けが無く、クローンの素子も分からないので直していない。
- クリップ素子を「1N34A × 1 + BAT41 × 2」とする点は、製作者 2 人の証言（[1](https://effectslayouts.blogspot.com/2015/05/lovepedalhermida-audio-zendrive.html)・[2](https://revolutiondeux.blogspot.com/2008/05/zendrive-project-at-fsborg.html) のコメント欄）と合う。

## 処理負荷

- 4 倍オーバーサンプリング（192kHz）で、DK 法の状態（コンデンサ）は 5 個、非線形のポートはクリップ素子の 1 個である。
- AMD Ryzen 9 5900XT（1 コア相当の計測）で、Gain 最大・Voice 最大・196Hz 0.5V を実時間の約 **14.5 倍** で処理する（`cargo test --release --lib bench_zendrive -- --ignored --nocapture`）。未収束は 0 回。

## 次に忠実度を上げるなら

1. オペアンプに `AD712` / `NE5532` 相当の 1 次の極（GBW）と 9V 電源の手前での頭打ちを入れる。
2. クリップ用ダイオードと `2N7000` に接合容量 `CJO`・`C_oss` を入れる。
3. Aion FX Azimuth v1.1.1 相当の `500kA`（オーディオカーブ）Gain ポットを選べる改造パラメータ（`advanced: true`）を足す。
