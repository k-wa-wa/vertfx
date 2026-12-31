# Xotic 3 兄弟（AC Booster・RC Booster・BB Preamp）の回路モデル

Xotic の「3 兄弟」である **AC Booster（初代 V1）**・**RC Booster（初代 V1）**・**BB Preamp（初代 pre-2007 / BB-AT 相当）** を、回路図の部品定数から 1 つの回路モデル（`crates/vertfx-dsp/src/circuits/xotic.rs`）として組み立てる。
3 機種とも入力バッファ（2SC1815）＋オペアンプ帰還クリッピング段＋バクサンドール 2 バンド EQ＋出力バッファ（2SC1815）を共有しており、クリッピング段の極性（AC/RC は反転、BB は非反転）と段間フィルタ／固定トーン段の有無、部品定数・ダイオード本数だけが違うため、`XoticVariant` で切り替える設計にした。
ngspice で解いた参照回路（`resources/gear/xotic/acbooster.cir`・`resources/gear/xotic/rcbooster.cir`・`resources/gear/xotic/bbpreamp.cir`）と突き合わせて、組み間違いと近似の大きさを確かめている（`crates/vertfx-dsp/tests/spice_xotic.rs`）。

## 参照した資料

複数の独立した解析・実機トレース資料を突き合わせて定数と接続を決めた（回路図の画像はリポジトリに含めない）。

- **Aion FX の実機トレースと製作資料**
  - Tracing Journal（AC Booster・RC Booster・Bass RC Booster の直接トレース）: https://aionfx.com/news/tracing-journal-xotic-ac-booster-rc-booster-and-bass-rc-booster/
  - Malacandra（AC/RC Booster 再現）V2 文書: https://aionfx.com/app/files/docs/malacandra_documentation.pdf
  - Malacandra V1 文書: https://aionfx.com/app/files/docs/malacandra_documentation_v1.pdf
  - Tracing Journal（BB Preamp 5 変種の直接トレース）: https://aionfx.com/news/tracing-journal-xotic-bb-preamp-five-variants/
  - Perelandra（BB Preamp 再現）V2 文書: https://aionfx.com/app/files/docs/perelandra_documentation.pdf
  - Perelandra V1 文書: https://aionfx.com/app/files/docs/perelandra_documentation_v1.pdf
- **初期 DIY 社区のトレース（V1 初期個体の定数・対照用）**
  - La Révolution Deux「Xotic RC/AC Booster Overdrive」（2008 年の AC 回路図および Kusi 氏の RC 改造定数）: https://revolutiondeux.blogspot.com/2008/06/xotic-rcac-booster-overdrive.html
  - Tagboard Effects「Xotic RC Booster」（2012 年）: https://tagboardeffects.blogspot.com/2012/10/xotic-rc-booster.html
  - La Révolution Deux「Xotic - BB Preamp」（2012 年、Madbean/KHE 系回路）: https://revolutiondeux.blogspot.com/2012/01/xotic-bb-preamp.html
  - PedalPCB フォーラム（Malacandra の構成・文脈の確認）: https://forum.pedalpcb.com/threads/malacandra-and-thulcandra-opp.11890/
  - PCBWay「Xotic 3in1 AC/RC/BASS RC boosters」（共有構成の確認）: https://www.pcbway.com/project/shareproject/Xotic_3in1_AC_RC_BASS_RC_boosters_b4bc04da.html
- **外観（筐体色・つまみ配置・LED 色）の確認**
  - Xotic 公式 AC Booster V1 ページ（Wayback Machine 2020-05-13 アーカイブ）: https://web.archive.org/web/20200513200609/https://xotic.us/effects/ac-booster/
  - Aion FX Tracing Journal 内の実機写真（RC Booster V1 正面・内部、BB Preamp 初代オレンジ赤筐体）

## 回路

### 共通部分（入力バッファ・バクサンドール EQ・出力段）

```
[共通バクサンドール EQ]
eq_in ─R_arm 4k7─ bass_3 ─BASS_IN─ bass_2 ─BASS_FB─ bass_1 ─R_arm 4k7─ eq_out
                  └─C_BASS 33n─┘          └─C_BASS 33n─┘
                                   bass_2 ─R_BASS_MID 33k─ eq_m

eq_in ─C_TREB 4n7─ treb_3 ─TREB_IN─ treb_2 ─TREB_FB─ treb_1 ─C_TREB 4n7─ eq_out
                                    treb_2 ─R_TREB_MID 10k─ eq_m
eq_m → IC_EQ(−),  4.5V → IC_EQ(+),  出力 → eq_out

[共通出力段]
eq_out ─C_vol_in─ VOLUME 100k(B) ─(AC/RC は 4.5V、BB は GND)
ワイパー ─100n─ q2_base ─470k─ 4.5V
q2_base ─(Q2 エミッタフォロワ)─ q2_em ─10k─ GND
q2_em ─10µ─ 470Ω─ 出力 ─100k─ GND
```

### AC Booster（初代 V1）

```
入力 ─1M─ GND
入力 ─10k─ 20n─ q1_base ─1M─ 5.92V(※モデルは4.5V) ─(Q1 エミッタフォロワ)─ q1_em ─10k─ GND
q1_em ─100n─ 10k─ m1(IC1A −),   4.5V → IC1A(+)
m1 ─[150p // (47k + GAIN 500kB) // 非対称 D1+D2(→) / D3(←)]─ clip
clip ─1k─ eq_in ─100n─ GND    （1.59kHz ローパス）
```

### RC Booster（初代 V1）

```
入力 ─1M─ GND
入力 ─10k─ 47n─ q1_base ─1M─ 5.92V(※モデルは4.5V) ─(Q1 エミッタフォロワ)─ q1_em ─10k─ GND
q1_em ─1µ─ 22k─ m1(IC1A −),    4.5V → IC1A(+)
m1 ─[150p // (47k + GAIN 250kB) // 対称 D1..D3(→) / D4..D6(←)]─ clip
clip ────────────────────────── eq_in （直結・ローパス無し）
```

### BB Preamp（初代 pre-2007 / BB-AT 相当）

```
入力 ─1M─ GND
入力 ─1k─ 22n─ q1_base ─470k─ 4.5V ─(Q1 エミッタフォロワ)─ q1_em ─10k─ GND
q1_em ─1µ─ p1(IC1A +) ─10k─ 4.5V
m1(IC1A −) ─47n─ 4k7─ 4.5V
m1 ─[47p // (10k + GAIN 1MB) // 対称 D2(→) / D3(←)]─ clip

[TS808 相当の固定トーン段 (IC1B)]
clip ─1k─ p2(IC1B +) ─220n─ GND、  p2 ─10k─ 4.5V
ts_out ─1k─ m2(IC1B −)、  p2 ─1k─ tw ─18k─ m2、  tw ─220n─ 220Ω─ GND

[プリ EQ 反転増幅段 (IC2A, 2 連 VOLUME B)]
ts_out ─C7(1µ)─ 1k─ [47k // VOLUME_B(100kB)]─ C8(100n)─ 10k─ m3(IC2A −)
（※モデルでは C7・C8 を直列合成 C_eq=90.91nF に、1k と 10k を 11k に縮約）
4.5V → IC2A(+),   m3 ─[47k // 150p]─ eq_in
```

### 各段の式と周波数

- **AC Booster:**
  - 入力結合: `C7 20nF + R7 1MΩ` で `fc = 7.96 Hz`。
  - 反転クリッピング段（IC1A）: `C6 100nF + R4 10kΩ` で `fc = 159 Hz` 以下を抑える。中域利得（ダイオード導通前）は `-(47k + GAIN) / 10k` で `4.7 〜 54.7 倍`（`13.4 〜 34.8 dB`）。帰還 `150pF` は GAIN 最大で約 `1.94 kHz` に極を作り角を丸める。2 本対 1 本の非対称クリップにより 2 次・4 次の偶数次高調波を出す。
  - 段間ローパス: `R3 1kΩ + C9 100nF` で `fc = 1.59 kHz`。
- **RC Booster:**
  - 入力結合: `C7 47nF + R7 1MΩ` で `fc = 3.39 Hz`。
  - 反転クリッピング段（IC1A）: `C6 1µF + R4 22kΩ` で `fc = 7.2 Hz` から通し、低域を削らない。中域利得は `-(47k + GAIN) / 22k` で `2.14 〜 13.5 倍`（`6.6 〜 22.6 dB`）。3 本対 3 本の対称クリップにより約 `±2V` まで歪まず高いクリーンヘッドルームを持つ。段間ローパスは無いため高域まで伸びる。
- **BB Preamp:**
  - 入力結合: `C1 22nF + R2 470kΩ` で `fc = 15.4 Hz`。
  - 非反転クリッピング段（IC1A）: `C4 47nF + R6 4.7kΩ` で TS808 と同じ `720 Hz` の中域強調。中域利得は `1 + (10k + GAIN) / 4.7k` で `3.13 〜 215 倍`（`9.9 〜 46.6 dB`）。1 本対 1 本の対称クリップ。
  - 固定トーン段（IC1B）: `1kΩ + 220nF`（`723 Hz`）の後ろを `1kΩ / 18kΩ` の固定分圧（TS808 の TONE 約 5% 位置相当）で受けるため、歪みの高域が滑らかに抑えられる。
  - プリ EQ 段（IC2A）: `R14 47kΩ` と並列の 2 連 `VOLUME B` が最小時 `100kΩ`（合成 32kΩ、利得 `47k / 43k = 1.09`、`+0.8 dB`）、最大時 `0Ω`（利得 `47k / 11k = 4.27`、`+12.6 dB`）になり、音量を絞ったときに EQ 段が過負荷になるのを防ぐ。`C_eq` との低域の折れ点も約 `41 Hz` から `159 Hz` へ上がるので、音量を上げるほど低域が締まる。
- **共通バクサンドール 2 バンド EQ:**
  - 低域シェルビング（`4.7kΩ`, `33nF`, `33kΩ`, `50kΩ`）と高域シェルビング（`4.7nF`, `10kΩ`, `50kΩ`）が独立して約 `±15 dB` 以上（DC で最大 `±21 dB`）を増減し、中央（0.5, 0.5）で平坦（0 dB、極性反転）になる。

## つまみ

| つまみ | ポット | カーブ | 既定値（AC / RC / BB） |
| :-- | :-- | :-- | :-- |
| GAIN | AC: 500kΩ / RC: 250kΩ / BB: 1MΩ | B（リニア） | 0.5 / 0.5 / 0.5 |
| TREBLE | 50kΩ | B（リニア） | 0.5 / 0.5 / 0.5 |
| VOLUME | 100kΩ（BB は 2 連） | B（リニア） | 0.15 / 0.15 / 0.2 |
| BASS | 50kΩ | B（リニア） | 0.5 / 0.5 / 0.5 |

- 内部トリマ・DIP スイッチ: AC Booster 初代・RC Booster 初代 V1・BB Preamp 初代のいずれにも内部トリマおよび内部 DIP スイッチは存在しない（V2 や Custom Shop 機種で追加された）。よって固定値や隠しパラメータは無い。
- 既定音量: AC / RC は VOLUME が B カーブのため 0.5 ではクリッピング出力が大きくなりすぎる（0.06 Vrms ギター信号に対して大きく増幅される）。`AC = 0.15`（`-0.1 dB`）・`RC = 0.15`（`+0.6 dB`）にすることで素の音・他ペダルと音量が揃う。BB Preamp は `VOLUME = 0.2` で、0.06 Vrms の和音に対して `-4.2 dB` になる（`VOLUME B` のつなぎ方を直す前の 0.5 は `-4.9 dB` で、置いただけの音量をほぼ保った）。

## 仮定

- **電源とバイアス電圧:** AC/RC の実機分圧（`15k / 6.8k / 22k` による `VC ≒ 5.92V`, `VB ≒ 4.52V`）および BB の分圧（`10k / 10k` による `VB = 4.5V`）と電源保護ダイオード・平滑コンデンサを省略し、すべて理想の `4.5V` 電圧源 `VBIAS` に置き換えた（Q1・Q2 を理想バッファとするため結合コンデンサで直流は遮断され、交流・過渡特性への影響は無い）。
- **オペアンプ（JRC4557D / JRC4558D）:** 利得 `1e5` の理想電圧制御電圧源（`vcvs`）とする。GBW（約 3MHz）と 9V 単電源での出力頭打ち（約 `1.2V〜7.8V`）は入れない（BB Preamp の EQ 段だけは、出力の側で切る）。
- **エミッタフォロワ Q1・Q2（2SC1815）:** 利得 `1.0` の理想バッファ（`vcvs`）とし、BJT の Vbe 降下・ベース入力インピーダンス・非線形は入れない。
- **クリップ用ダイオード（1N4148 / 1N914）:** `IS = 2.52nA, N = 1.752` の理想ショックレー式を使い、直列抵抗（RS）と接合容量（CJO）は入れない。直列本数 `(n_pos, n_neg)`（AC `(2, 1)`・RC `(3, 3)`・BB `(1, 1)`）を `N * n_pos` / `N * n_neg` の 1 ポートにまとめた（同一ダイオードの直列で数学的に等価）。
- **BB Preamp の直列コンデンサ C7・C8:** 回路図上は `C7 (1µF)` と `C8 (100nF)` の間に抵抗しか無く直流が浮くため、モデルでは直列合成容量 `C_eq = 1/(1/1µ + 1/100n) ≒ 90.91nF` とR13 と R15 の直列合成抵抗 `1k + 10k = 11kΩ` に縮約した（R14 47k は VOLUME B と並列なので別に置く）（SPICE 参照回路では原図どおり `C7`・`C8` を残し `1GΩ` の収束用抵抗を入れて等価性を検証した）。

## 近似

| 何を | どうした | 影響（下の突き合わせで測った） |
| :-- | :-- | :-- |
| Q1・Q2 エミッタフォロワ（2SC1815） | 利得 1 の理想バッファ | 小信号 `<2kHz` で AC +0.45dB・RC +0.24dB・BB +0.55dB 高い。0.3V 入力時の波形差は 1.1〜2.2%、対称機種（RC/BB）では実物が −52〜−70dB 程度の偶数次高調波を出すがモデルは出さない |
| オペアンプ JRC4558/4557 | 利得 `1e5` の理想 VCVS（GBW 3MHz・電源クリップ 1.2〜7.8V 無し） | 小信号 `>=2kHz` で BB GAIN 最大時に +2.64dB 高い（AC +0.71dB・RC +0.36dB）。1.0V 入力 + BASS=1 の極端な設定ではバクサンドール段が 9V 電源上限に当たり、RC で波形 32.7%・H3 +11.26dB、AC で波形 19.9%・H3 +4.12dB の差が出る（0.3V 入力時の奇数次差は 0.22dB 以内）。**BB だけは頭打ちを簡単に入れた**（次の行） |
| BB Preamp のオペアンプの頭打ち | EQ 段（IC2B）の出力の上限を、出力の側で `±3.3V × VOLUME` として切る。段の中の帰還と、IC2A の頭打ちは入れない | 無いと、すべて最大のときに 9V 電源ではありえない 18V が出た。すべて最大・1.0V 入力で、波形の差は 126 → 48%、H3 の差は 12.7 → 1.1dB。VOLUME 0.7 では波形 12%・H3 3.2dB。VOLUME 0.5 以下、または EQ が 0.75 以下の測定点では頭打ちせず、4% 以内 |
| ダイオード 1N4148 | RS=0・CJO=0 の理想指数特性 | 上記と合わせた 0.3V 入力時の波形差 1.1〜2.2% に含まれる |

## 回路図との相違（食い違いの判断と理由）

| 機種・箇所 | 資料間の食い違い | 採った値と理由 |
| :-- | :-- | :-- |
| **AC Booster** 入力コンデンサ | Aion 直接トレース・2008 回路図: `20nF` / Malacandra BOM: `22nF` | **`20nF`**。実機トレースと初期回路図の両方が一致しており、22nF は現代の入手用代替品のため |
| **AC Booster** クリップ段・GAIN・ダイオード | 2008 回路図・Malacandra V1: `C6=100nF`, `GAIN=500kB`, 非対称 2 対 1 / 2019 直接トレース: `C6=47nF`, `GAIN=1MB`, 5 本ブリッジ | **初代（2008 回路図・V1）の `100nF`・`500kB`・非対称 2 対 1**。Aion Tracing Journal でも初期 V1 から後期生産で変更されたと明記されており、本モデルの対象である「初代」に一致するため |
| **AC Booster** 段間ローパス抵抗 | 2008 回路図: `10kΩ` / Aion 直接トレース・Malacandra V1/V2: `1kΩ` | **`1kΩ`**。10kΩ + 100nF（159Hz）では極端に暗くなり、Aion の実機トレースと Malacandra 全版が `1kΩ`（1.59kHz）で一致しているため、2008 回路図の誤記と判断した |
| **RC Booster** 入力コンデンサ | Tagboard・2008 Kusi 改造・Malacandra V1: `47nF` / Aion 直接トレース・Malacandra V2: `1µF` | **`47nF`**（初期 V1 の定数）。50Hz での利得差は `0.02 dB` 未満で可聴帯域の差は無視できる |
| **RC Booster** ダイオード種類 | Tagboard・Kusi・Malacandra BOM: `1N4148/1N914` / Aion 直接トレース写真: `1N4007` | **`1N4148`**。初期 V1 の定番定数であり Malacandra BOM でも推奨され、3 機種でモデル定数を統一できるため |
| **全 3 機種** VOLUME ポットカーブ | 2008 AC・Tagboard RC・V1 文書: `100kA` / Aion 4 機種すべての実機トレース・Madbean BB: `100kB` | **`100kB`（リニア）**。Aion が実機を直接開封して確認した全機種（AC/RC/BB-AT/BB v1.5）で B カーブだったため |
| **BB Preamp** クリップダイオード | 2007 年以前（初代 / BB-AT）: 対称 1 対 1 / 2007 年以降（v1.5）: 対称 2 対 2 | **初代（pre-2007）の対称 1 対 1**。依頼対象が「BB Preamp（初代）」であるため |
| **BB Preamp** VOLUME とプリ EQ 段 | KHE/Madbean 2006 簡易版・Perelandra V1: 単連 100k + `R23=10k` / 実機直接トレース（Perelandra V2）: 2 連 `100kB`（`47k` と並列）+ `1k`・`10k` + `C7/C8` | **実機トレースの 2 連 `100kB` 構成**（`VOLUME B` は `R14 47k` と並列）。Aion Tracing Journal により単連版は 2006 年の簡略化クローン由来で実機は一貫して 2 連と判明したため |
| **BB Preamp** 固定トーン抵抗・帰還 C・出力抵抗 | Madbean/Perelandra V1: `19kΩ`・`51pF`・`47Ω` / Aion 直接トレース: `18kΩ`・`47pF`・`470Ω` | **Aion 直接トレース（`18kΩ`・`47pF`・`470Ω`）**。実機の基板トレースと AC/RC の出力段（`470Ω`）とも整合するため |

## SPICE との突き合わせ

`cargo test --release --test spice_xotic -- --nocapture` で全 3 変種の表が出る。2 段に分けて比べる（SPICE の `.ac` 格子点による約 0.7% の周波数ずれを除くため、対数周波数で線形補間して比較している）。

- **実装の確認**（`Realism::Ideal`: 理想バッファ・理想 VCVS 利得 `1e5`・`RS=0, CJO=0` でモデルと同じ近似）
  - わざと誤り（AC の `R_AC_LP = 2.2kΩ`、RC のダイオード `(2, 2)`、BB の `R_BB_TS_HIGH = 10kΩ`）を入れると、それぞれ小信号 7.05dB 差・波形 32.9% 差・小信号 0.26dB 差で即座に外れることを確かめた。
  - 小信号の利得の差（端と中央の 6〜7 通り、50Hz〜12kHz）:
    - `< 2kHz`: AC 最大 `0.03 dB`、RC 最大 `0.02 dB`、BB 最大 `0.03 dB`。
    - `>= 2kHz`: AC 最大 `0.29 dB`、RC 最大 `0.18 dB`、BB 最大 `0.41 dB`（DK 法の離散化 192kHz・`θ = 0.55` による高域減衰）。
  - 歪ませた波形（440Hz 0.3V・196Hz 1.0V）の差は全 3 機種とも `0.0〜0.1%`、H2〜H5 の高調波差は `0.14 dB` 以内（多くは `0.01 dB` 以内）。
- **近似の確認**（`Realism::Real`: 2SC1815 + JRC4558 相当の GBW 3MHz・出力制限 1.2〜7.8V + 1N4148 `RS=0.568Ω, CJO=4pF`）
  - BB は頭打ちが効く組を 3 つ含め、製品と同じ上限を入れて比べる。許す差は別に置く（波形 55%、高調波 5dB）。
  - 上の「近似」の表の実測値に収まる（0.3V 通常入力時は波形 1.1〜2.2%、奇数次高調波 0.22dB 以内。1.0V + BASS=1 の大入力時のみバクサンドール段の 9V 電源頭打ちにより最大 32.7%）。

| 許す差 | 実装の確認 | 近似の確認 |
| :-- | :-- | :-- |
| 小信号の利得（2kHz 未満） | 0.1dB | 0.75dB |
| 小信号の利得（2kHz 以上） | 0.5dB | 3.0dB |
| 歪ませた波形 | 1% | 35% |
| 高調波（−60dB 以上） | 0.3dB | 12.0dB（奇数次だけ） |

## 実機との照合

スキル `.agents/skills/pedal-verify/SKILL.md` の手順で、**BB Preamp** を資料・写真・実機を録った NAM と、**AC Booster・RC Booster** を資料と照らした。

### 資料

Aion FX が実機を開けて起こした回路図（[AT 版](https://aionfx.com/app/files/schematics/bb-preamp-at-trace-schematic.pdf)・[v1.5](https://aionfx.com/app/files/schematics/bb-preamp-v1.5-trace-schematic.pdf)）と、部品を 1 つずつ照らした。

| 箇所 | モデル（直す前） | 実機トレース | 結果 |
| :-- | :-- | :-- | :-- |
| VOLUME B と R14 47k | 直列 | **並列**（AT・v1.5・Perelandra V2 の 3 枚とも） | **間違い。並列に直した** |
| ほかの抵抗・コンデンサ・ポット・ダイオードの本数 | — | AT 版の図 | すべて一致 |

- 参照回路（`bbpreamp.cir`）も同じ読み違いをしていたので、SPICE との突き合わせは通っていた。両方を直した。
- EQ の前の段の利得が、VOLUME 最小・中央・最大で `11.3 / 9.7 / 14.4 dB` 上がった。
- AC・RC は Malacandra V1 の回路図と接続を見比べ、並列・直列の取り違えは無かった。Aion FX が実機を開けて起こした AC・RC の図とも、接続と定数がすべて一致した。初代と後期で違う値（AC の C6・DRIVE・ダイオード、RC の C7・ダイオード）は、上の相違の表のとおり初代を採っている。
- 外観: つまみの並び（GAIN・TREBLE / VOLUME・BASS）と LED の位置（上段の中央）は、下の 2 つの録音ページの写真と合う。つまみは写真ではどちらも黒なのに画面では白かったので、AC・RC と同じ黒に直した。 文字は、朱色の個体が黒、赤い Andy Timmons 版が白である。

### NAM との照合

再配布できないので、録音はリポジトリに含めない。音量つまみの位置はどちらにも書かれておらず、0.5 と置いた。

```bash
cargo run --release -p vertfx-dsp --example nam_compare -- bbpreamp \
  "gain=0.2,treble=t,bass=b,volume=0.5:BB Preamp Gain 9.nam" \
  "gain=0.4,treble=t,bass=b,volume=0.5:BB Preamp Gain 11.nam" \
  "gain=0.6,treble=t,bass=b,volume=0.5:BB Preamp Gain 13.nam"
```

| 録音 | 直した後 | 直す前 | ダイオード 2 対 2（v1.5） |
| :-- | :-- | :-- | :-- |
| [BB Preamp V1](https://www.tone3000.com/tones/xotix-bb-preamp-v1-83709)（szecslasz、Gain 9・11・13 の 3 本） | 1.04 dB | 1.08 dB | 1.05 dB |
| [2017 年の Andy Timmons 版](https://www.tone3000.com/tones/xotic-bb-preamp--38651)（emmans、「BB preamp」1 本） | 0.24 dB | 0.31 dB | 0.27 dB |

- Gain の数字は時計の位置とみて、7 時を 0、5 時を 1 とした（9・11・13 時 = 0.2・0.4・0.6）。
- **録音は VOLUME B の間違いを裏付けも否定もしない。** 違いは音量と低域の折れ点に出るが、どちらも録音の音量と BASS の未知数に吸収される。直した根拠は回路図である。
- ダイオードの本数も区別できない。推定する入力感度が約 2 倍変わって吸収する。
- C4（47n）を 100n に変えると 1.88dB に増え、クリップ段の周波数特性は確かめられている。一方、C5（220n → 100n）は 1.03dB、R10（18k → 1k）は 1.11dB で、TREBLE の未知数に吸収されて判定できない。
- 1 本だけの比較は、GAIN・TREBLE・BASS がすべて未知数なので、差が小さくても強い証拠ではない。

### 疑いのまま残すもの

- AC・RC は、つまみの位置が分かる単体の録音が見つからず、NAM と比べていない。
- Gain 13 の録音だけ差が 1.45dB と大きい（ほかの 2 本は 0.75dB 以下）。110Hz の弱い入力で H3 が 10dB ほど多い。つまみの読み方を変えても 1.41〜1.83dB で、原因は分からない。

## 処理負荷

- 4 倍オーバーサンプリング（192kHz）で、非線形のポートは全 3 変種ともダイオードの 1 個、状態数（コンデンサ）は AC 11 個・RC 10 個・BB 15 個である。
- AMD Ryzen 9 5900XT（1 コア）で、GAIN 最大・196Hz 0.5V の処理速度は以下のとおり（`cargo test --release --lib bench_xotic -- --ignored --nocapture`、いずれも未収束 0 回）:
  - **AC Booster:** 実時間の約 **23.9 倍**
  - **RC Booster:** 実時間の約 **25.3 倍**
  - **BB Preamp:** 実時間の約 **21.0 倍**

## 次に忠実度を上げるなら

1. オペアンプに 1 次の極（GBW 3MHz）と 9V 単電源での出力頭打ち（約 `1.2V〜7.8V`）を入れ、特に BB Preamp の高域差（2.6dB）と RC/AC の大入力時のバクサンドール段クリップを再現する。
2. エミッタフォロワ Q1・Q2 をトランジスタのポートにし、0.5dB 前後の低域・利得差とわずかな偶数次高調波を再現する。
3. 変種オプションとして、AC Booster 後期版（47nF / 1MB / 5 本ダイオード）や BB Preamp v1.5（2 対 2 ダイオード）を改造プリセットで選べるようにする。
