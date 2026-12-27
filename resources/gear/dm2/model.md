# DM-2 の回路モデル

BOSS DM-2 Analog Delay（初期型 MN3005 + MN3101 版）を、サービスノートと復刻資料の部品定数から組み立てる（`crates/vertfx-dsp/src/circuits/dm2.rs`）。
BBD の前後の線形フィルタ部は DK 法のソルバ（`crates/vertfx-dsp/src/solver/dk.rs`）で解き、ngspice の参照回路（`resources/gear/dm2/dm2.cir`）と周波数特性を突き合わせている（`crates/vertfx-dsp/tests/spice_dm2.rs`）。
BBD（MN3005: 4096 段）とクロック（MN3101）は、遅延時間 `4096 / (2 × f_clk)` を守るクロック駆動サンプル＆ホールド遅延線として組んでいる。

## 参照した資料

- 部品定数・仕様・調整手順: BOSS DM-2 Service Notes（PCB `ET5214-510`、First Edition 1981-06-25）
  - https://www.scribd.com/document/511269168/Boss-DM-2-Service-Notes
  - https://elektrotanya.com/boss_dm2-analog-delay.pdf/download.html
  - MN3005（4096 段 BBD）、MN3101（2 相クロック）、NE570N（コンパンダ）、uPC4558C（デュアルオペアンプ）、2SC732TM-GR（Q1〜Q4）、2SK30ATM-Y（Q5）、2SC945（Q6〜Q7）。
  - 遅延時間 20ms〜300ms、最大遅延時 MN3101 4 番ピン周期 146µs（約 6.85kHz）。ポットは REPEAT RATE 50kΩ-B・INTENSITY 50kΩ-B・ECHO 1MΩ-B。
- 部品表（R1〜R36・C1〜C35・Q1〜Q4・IC1〜IC4）: Aion FX「Amethyst Analog Delay」（BOSS DM-2 復刻）
  - プロジェクト: https://aionfx.com/project/amethyst-analog-delay/
  - 資料 PDF: https://aionfx.com/app/files/docs/amethyst_documentation.pdf
  - 実機の電子スイッチ（2SK30・2SC945）を除いた音声経路が Q1〜Q4・IC1〜IC4 であることが分かる。
- トランジスタ各部の実測直流電圧・コンパンダ動作の補足: Madbean Pedals「Aquaboy / Aquababy」資料
  - https://www.madbeanpedals.com/
  - Q2 が NE570（7 番ピン、約 3.0V）に、Q3・Q4 が MN3005 出力（約 6.5V → 6.2V → 5.6V）に直結したエミッタフォロワ段であることが分かる。
- MN3005 最大入力・THD 仕様: Panasonic MN3005 データシート（`V_DD = -15V` 時に最大入力 `1.0Vrms @ THD 2.5%`、`0.78Vrms @ THD 1%`）
- コンパンダ回路・時定数: ON Semiconductor / Philips NE570 データシート・AN174
- BBD モデリング手法: Colin Raffel & Julius O. Smith (DAFx-10)「Practical Modeling of Bucket-Brigade Device Circuits」
  - https://colinraffel.com/software/bbdmodeling/

## 回路

```
入力 ─R1 10k─ C2 47n─ q1_b ─(Q1 エミッタフォロワ)─ q1_e ─R3 10k─ GND
                         └─R2 470k─ 4.5V
       ┌─── 原音（Dry: q1_e - 4.5V）────────────────────────────────────┐
       ▼                                                                ▼
q1_e ──┴─(+ 帰還)─ C3 1µ─ R4 47k─ u1a_m ─(IC1A 反転 1次 LPF)─ u1a_out   │
                                     └─ R5 47k // C4 6.8n ─┘            │
u1a_out ─R10 10k─ aa1 ─R11 10k─ q2_b ─(Q2 バッファ)─ q2_e ─C13 82n─ bbd_in
                   │             │                    │              │
                 C12 6.8n      C14 330p            R12 10k        R14 100k─ 4.5V
                   │             │                    │
                  GND           GND                  GND

bbd_in ─→ [NE570 圧縮 (2:1)] ─→ [MN3005 BBD (4096段, 飽和 tanh) @ f_clk] ─→ bbd_out

bbd_out ─R20 10k─ sk3_x ─R21 10k─ q3_b ─(Q3 Sallen-Key)─ q3_e ─R22 10k─ GND
                    └── C20 33n ──┘ │                       │
                                  C19 2.2n                 GND
                                    │
                                   GND
q3_e ─R23 10k─ sk4_x ─R24 10k─ q4_b ─(Q4 Sallen-Key)─ q4_e ─R25 10k─ GND
                 └── C22 39n ──┘ │                       │
                               C21 1n                   GND
                                 │
                                GND
q4_e ─C27 1µ─ c27_out ─R30 47k─ u1b_m ─(IC1B 反転バッファ)─ u1b_out
                │                  └─ R31 47k // C30 100p ─┘
             R26 100k─ 4.5V
u1b_out ─C32 1µ─ R32 470─ out ─R33 100k─ GND

out ─→ [NE570 伸長 (1:2)] ─┬─ × INTENSITY ──→（入力の帰還加算へ）
                           └─ × ECHO ───────→（Dry + ECHO·Wet 出力）
```

### 各段の式と周波数

- **入力バッファ（Q1）:** C2 47nF と R2 470kΩ で 7.2Hz のハイパスを作る。原音はこの直後から分岐するため、原音の帯域は損なわれない。
- **BBD 前段（IC1A + Q2）:**
  - C3 1µF・R4 47kΩ で 3.4Hz の結合ハイパス。
  - IC1A の R5 47kΩ // C4 6.8nF が 498Hz の 1 次ローパスとなり、後段 Q3・Q4 の急峻なピークを打ち消しつつ BBD 手前の高域を下げる。
  - Q2 段の R10 10kΩ・C12 6.8nF（2.34kHz）と R11 10kΩ・C14 330pF（48.2kHz）がさらに高域を落とし、3.4kHz（300ms 時のナイキスト周波数）で約 -18dB、6.8kHz で約 -28dB 減衰させる。
  - C13 82nF・R14 100kΩ で 19.4Hz の結合ハイパスを作る。
- **BBD（MN3005）とクロック（MN3101）:**
  - 段数 `N = 4096`（2 相クロック 1 周期あたり `N / 2 = 2048` セル）。
  - 遅延時間とクロックの関係は `T_d = 4096 / (2 × f_clk) = 2048 / f_clk` で固定する。
  - クロック周波数 `f_clk` で入力をサンプル＆ホールド（ゼロ次ホールド）するため、長い遅延（低い `f_clk`）ほどゼロ次ホールドの sinc 減衰と高域の折り返しが増える。また `REPEAT RATE` を動かすと `f_clk` が連続的に変わり、保持中の信号の読み出し速度が変わってピッチが揺れる。
- **BBD 後段の再構成フィルタ（Q3・Q4・IC1B）:**
  - Q3（10kΩ, 10kΩ, C20 33nF, C19 2.2nF）は `f0 = 1.87kHz, Q = 1.94` の 2 次 Sallen-Key ローパス。
  - Q4（10kΩ, 10kΩ, C22 39nF, C21 1nF）は `f0 = 2.55kHz, Q = 3.12` の 2 次 Sallen-Key ローパス。
  - 前段の 498Hz / 2.34kHz 極と合わさることで、通過域（100Hz〜2kHz）を -0.6〜-4.0dB に保ったまま、2.5kHz 以上を急峻に落とす（3.2kHz で -24dB、4kHz で -40dB、6.4kHz で -67dB）。
  - 繰り返しのたびに前後のフィルタを再び通るため、2 回目・3 回目と高域が落ちてこもっていく。

## つまみ

| つまみ | 実機のポット | カーブ | 動作 | 既定値 |
| :-- | :-- | :-- | :-- | :-- |
| REPEAT RATE | 50kΩ | B（リニア） | 0（左一杯）で 300ms（`f_clk ≒ 6.83kHz`）、1（右一杯）で 20ms（`f_clk = 102.4kHz`） | 0.35（約 202ms） |
| ECHO | 1MΩ（Service Notes）/ 50kΩ（復刻） | B（リニア） | 原音に加えるエコー音の割合（0〜1） | 0.5 |
| INTENSITY | 50kΩ | B（リニア） | 帰還量（0〜`MAX_FEEDBACK_GAIN = 1.45`） | 0.35 |

- 実機の BOSS DM-2 は `REPEAT RATE` を時計回りに回すほど遅延が短く（速く）なるため、モデルも同じ向きにしている。
- `INTENSITY` は実機の 50kB ポットと同様に、中央やや上（0.69 付近）でループ利得が 1 を超えて自己発振へ入り、BBD の飽和で頭打ちする。

## 仮定と推測

資料から直接読み取れなかった点については、推測・仮定として以下を置いている。

- **線形フィルタの接続（推測を含む再構成）:** BOSS DM-2 のサービスノートおよび Aion FX Amethyst の回路図 PDF は画像／ベクタ図であり、部品表（R1〜R36・C1〜C35・Q1〜Q4・IC1〜IC4）と実測直流電圧から、前段（IC1A 1 次 LPF ＋ Q2 2 次受動 LPF）および後段（Q3・Q4 の 2 段 Sallen-Key LPF ＋ IC1B）の接続を再構成した。コンパンダ前後のプリエンファシス／ディエンファシスは線形通過域で相補（乗積 1）になるため、線形モデルおよび `resources/gear/dm2/dm2.cir` では独立した相補回路としては省略している。
- **BBD の飽和（換算＋推測）:** MN3005 データシートの 15V 電源時 `1.0Vrms @ THD 2.5%` を 9V 電源へ比例換算した `0.6Vrms（0.85Vpeak）` 付近で 2〜3% 程度の歪みになるよう `BBD_VSAT = 1.5V` とした。飽和曲線の形 `V_sat * tanh(v / V_sat)` は滑らかな頭打ちを表すための推測である。
- **コンパンダ NE570 の基準電圧（推測）:** 整流時定数 `COMP_TAU = 2.2ms` は部品表の `C9 = C25 = 220nF` と 10kΩ から決めたが、基準電圧 `COMP_VREF = 0.4V` と最小床 `COMP_VFLOOR = 0.04V`（最大 ±10dB）はギター信号の振幅域に合わせた推測である。
- **帰還最大倍率（推測）:** 実機が 50kB ポットの中央付近で発振に入るという復刻資料の記述から `MAX_FEEDBACK_GAIN = 1.45` と仮定した。

## 近似

| 何を | どうした | 影響（下の突き合わせで測った） |
| :-- | :-- | :-- |
| トランジスタ Q1〜Q4（2SC732） | 利得 1 の電圧制御電圧源（`vcvs`） | 2SC732 相当との差: 1kHz 未満で約 +0.5dB、1.6kHz で +1.41dB、2.4kHz で +4.26dB（実素子のエミッタ出力抵抗 `r_e` が高 Q の Sallen-Key をわずかに減衰させるため） |
| オペアンプ IC1（uPC4558） | 利得 `1e5` の理想 `vcvs`（GBW 3MHz や出力上限は入れない） | 上のトランジスタ近似との合算に含まれる |
| コンパンダ NE570 | 前段 2:1 圧縮・後段 1:2 伸長の包絡線追従モデル（非線形ポートにしない） | 小信号（定常状態）は乗積 1 で線形フィルタと一致する |
| バイパス電子スイッチ（Q5・Q6・Q7） | 入れない（ON/OFF はアプリ側で切り替える） | — |

## 回路図との相違

- 電源の逆接続保護・デカップリング（R36 22Ω、C34 47µF、C35 220µF 等）は省き、電源と `VBIAS = 4.5V` を理想電圧源にした。
- トリマ（VR1 バイアス、VR2 クロック漏れキャンセル、VR3 クロック上限）は校正済みの中立点とし、クロック漏れノイズ（雑音）の注入は入れていない。

## SPICE との突き合わせ

`cargo test --release --test spice_dm2 -- --nocapture` で線形フィルタ部の周波数特性と BBD の振る舞いを確かめる。

- **実装の確認（線形フィルタ、`Ideal`）:** `BUF` を利得 1 の E 素子、`OPAMP` を利得 `1e5` の E 素子にした `resources/gear/dm2/dm2.cir` との比較（50Hz〜6.4kHz）。
  - 2kHz 未満の差は **最大 0.065dB**（許容 0.1dB）。
  - 2kHz 以上の差は **最大 0.965dB**（許容 1.2dB。Q=3.12 の Sallen-Key 肩部 2.4kHz や -67dB 減衰域 6.4kHz での DK 離散化 `θ = 0.55` の影響）。
  - わざと `C_SK3_GND`（C19）を 2.2nF から 22nF に変えたときは、2kHz 未満で 23.52dB・2kHz 以上で 25.69dB の差が出て外れることを確かめた。
- **近似の確認（線形フィルタ、`Real`）:** `BUF` を `Q2SC732` トランジスタ、`OPAMP` を GBW 3MHz の 1 次極にした参照回路との比較。
  - 2kHz 未満の差は **最大 1.412dB**（許容 1.6dB）、2kHz 以上は **最大 4.260dB**（許容 4.5dB）。
- **BBD の振る舞い:**
  - `REPEAT RATE = 0 / 0.5 / 1.0` で遅延時間が `4096 / (2 × f_clk)`（300ms / 160ms / 20ms、フィルタ群遅延約 2.3ms を含め誤差 2.34ms 以内）に一致する。
  - 繰り返すたびに 250Hz に対する 2200Hz の比が `0.614 → 0.377 → 0.231` と下がり、高域が落ちてこもる。
  - 300ms（`f_clk ≒ 6.83kHz`）は 20ms（`f_clk = 102.4kHz`）に比べ 2.5kHz の利得が低く（0.03645 → 0.02896）、4.2kHz 入力の折り返し成分（2627Hz）も増える（0.000000 → 0.019331）。
  - `REPEAT RATE` を 0 → 1 へ回すと 440Hz 入力の出力周波数が平均 1270Hz へ上昇する。
  - 大入力（4.0V）で 3 次高調波比が増加し（0.0059 → 0.0930）、自己発振時も発散せず頭打ちする。

## 処理負荷

- 4 倍オーバーサンプリング（192kHz）で、DK 法の線形状態空間（入力バッファ＋前段＋後段の 3 回路、コンデンサ計 11 個、非線形ポート 0 個）と 2048 セルの BBD リングバッファを動かす。
- 実時間の約 29.9 倍で処理する（`cargo test --release --lib bench_dm2 -- --ignored --nocapture`、5 回交互比較の中央値。`master` は約 30.6 倍）。未収束は 0 回（非線形ポート 0 個）。

## 次に忠実度を上げるなら

1. コンパンダのプリエンファシス／ディエンファシス（`47k || (10k + C4 6.8n)`・`C31 6.8n`）を線形部にも入れ、BBD の飽和に対する高域の当たり方をさらに実機へ寄せる。
2. `Q1〜Q4` のトランジスタ出力抵抗 `r_e`（約 70Ω）または非線形ポートを入れ、2.4kHz 付近の Sallen-Key の肩（約 4dB の差）を実測に近づける。
3. BBD 固有のわずかなクロック漏れや雑音フロアを加える。
