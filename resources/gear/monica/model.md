# monica（推定回路）の回路モデル

Virtues monica を、公開されている製品説明、基板写真つきの解析記事、TS808 Tube Screamer の回路図から**推定回路**として組み立てる（`crates/vertfx-dsp/src/circuits/monica.rs`）。
**注意: Virtues monica の実機回路図は公開されていない。** 本モデルは実機の写しではなく、Ibanez TS808（ElectroSmash の解析記事）を骨格とし、解析記事で分かった部品と、公開説明にある JFET 入力オペアンプ・BJT クリップ・**Low Boost** を合わせた推定回路である。
ngspice で解いた同じ推定回路の参照ネットリスト（`resources/gear/monica/monica.cir`）と突き合わせて、実装の一致を確かめている（`crates/vertfx-dsp/tests/spice_monica.rs`）。実機を録った NAM は手元に無く、音は実機と比べていない。

## 参照した資料

- **Virtues monica の公開説明（回路仕様・クリップ構成・つまみ・Low Boost）**
  - RockBoard PedalPedia「monica by Virtues」: https://www.rockboard.de/en/pedalPedia/Virtues/monica/8535803027/
  - 島村楽器 アミュプラザ博多店 記事: https://www.shimamura.co.jp/update/shops/hakata/amp-effector/36705/
  - イシバシ楽器（AssH Signature 説明）: https://intl.ishibashi.co.jp/products/09-2800005036862
  - 上記資料より、東京のハンドメイドであること、クリップにダイオードではなくバイポーラトランジスタを使うこと、JFET 入力のオペアンプを使うこと、つまみが Volume・Tone・Gain であること、上面に中域を変えず低域を調整する Low Boost トリム（ゲイン段以降に配置）があること、電源が 9V センターマイナスであることを確認した。
- **Virtues Stella の公開説明（同社の設計文脈）**
  - [resources/gear/stella/model.md](../stella/model.md) に引用された「古典的 OD を JFET 入力オペアンプで再設計」「`monica` と同じバイポーラトランジスタによるクリッピング」という記述。
- **基板写真つきの解析記事（Effects Factory）**
  - monica: https://effects-factory.com/monica-kaiseki/
  - AssH Signature 版: https://effects-factory.com/monica-assh-kaiseki/
- **骨格とした TS808 の回路図・解析**
  - [resources/gear/ts808/model.md](../ts808/model.md) および ElectroSmash「Tube Screamer Analysis」（Web アーカイブ: https://web.archive.org/web/2023/https://www.electrosmash.com/tube-screamer-analysis）。

## 解析記事から分かったこと

### 記事と写真で確かめたもの

- **オペアンプは 8 ピンの 2 回路入り 1 個:** 使える回路は 2 つだけである。直す前のモデルは 3 回路を使っており、実機では組めない構成だった。
- **入力バッファを持つ:** 直す前のモデルは省いていた。
- **読めた部品の値:** 抵抗 `1MΩ`・`510kΩ`・`27kΩ`・`10kΩ`・`4.7kΩ`・`1kΩ`、`1µF` のコンデンサ、帰還のセラミックコンデンサ（`C7`）。
- **GAIN は「500k の可変範囲ではない」**（記事の記述）。
- **通常版のトリマーは、トーンを補助する**（記事の記述）。

### 推定のままのもの

- **オペアンプの型番:** 刻印は `LF412CN` と読めるが、確度は半分である。
- **読めた抵抗の割り当て:** `510kΩ` を入力バッファのバイアス、`27kΩ` を GAIN の直列抵抗とみたのは、TS808 の対応する位置（`510kΩ`・`51kΩ`）からの推定である。
- **GAIN の値 `1MΩ`:** 「500k ではない」から大きい側とみた。
- **コンデンサの値と Low Boost の接続**

## 回路

```
[入力バッファ]
入力 ─R1 1M─ GND、 入力 ─R3 1k─ in_c1 ─C1 47n─ q4_b ─R2 510k─ 4.5V
q4_b ─(Q4 エミッタフォロワ)─ q4_e ─R4 10k─ GND
q4_e ─C2 1µ─ u1a_plus ─R5 10k─ 4.5V

[クリッピング段 U1A]
u1a_minus ─R6 4k7─ C3 100n─ GND
u1a_minus ─R7 27k─ VR1 GAIN 1M(A)─ u1a_out
u1a_minus ─C7 33p─ u1a_out、 u1a_minus ─[Q1・Q2 (2SC1815 B-C 短絡 逆並列)]─ u1a_out

[トーン段 U1B]
u1a_out ─R8 1k─ u1b_plus ─C4 47n─ GND、 u1b_plus ─R9 10k─ 4.5V
u1b_plus ─VR2 TONE 20k(G)─ u1b_minus、 ワイパ ─R11 220─ C5 68n─ GND
u1b_minus ─R10 1k─ lb ─[VR4 LOW BOOST 10k(B) // C6 220n]─ u1b_out
u1b_minus ─R12 4k7─ 4.5V

[出力段]
u1b_out ─C8 1µ─ R14 1k─ VR3 VOLUME 100k(A)─ GND、 ワイパ ─ 出力
```

### 各段の式と周波数

- **入力バッファ:** TS808 と同じ形で、`C1`・`R2` のハイパスは `6.6Hz`、`C2`・`R5` のハイパスは `15.9Hz`。
- **クリッピング段（U1A）:** `R6 4.7kΩ + C3 100nF`（`339Hz`）と `R7 27kΩ + VR1 1MΩ(A)` により、中〜高域で `6.7 倍`（`+16.6dB`）から `219 倍`（`+46.8dB`）まで増幅する（直す前は `+6.0〜+40.7dB`）。帰還の BJT が約 `±0.65V` から滑らかにクリップさせる。`C7 33pF` は `GAIN` 最大で約 `4.7kHz` から高域を丸める。
- **トーン段（U1B）:** 受動ローパス `R8 1kΩ + C4 47nF`（`3.39kHz`）と `VR2 20kΩ(G)` で、広い帯域を保ったまま調整する。
- **Low Boost:** トーン段の帰還に入れたトリマー。`C6 220nF` が中高域を素通しするので、低域だけが持ち上がる。`Gain 0.5・Tone 0.5` で、最小から最大へ回すと `50Hz` が `+7.4dB`、`100Hz` が `+5.3dB`、`800Hz` が `+0.5dB`、`1.6kHz` 以上は `0.2dB` 以内で動く。
- **出力段:** `C8 1µF`・`R14 1kΩ`・`VR3 100kΩ(A)`（`1.6Hz`）。

## つまみ

| つまみ | ポット | カーブ | 既定値 | 配置 |
| :-- | :-- | :-- | :-- | :-- |
| Volume | 100kΩ | A（`taper::audio_taper`） | 0.5 | 左上 |
| Gain | 1MΩ | A（`taper::audio_taper`） | 0.5 | 右上 |
| Tone | 20kΩ | G（`ts808::g_taper`） | 0.5 | 中央下 |
| Low Boost | 10kΩ | B（リニア） | 0.5 | 回路図の画面（実機上面トリム、`advanced: true`） |

- 既定値（`Volume 0.5・Tone 0.5・Gain 0.5・Low Boost 0.5`）で、典型的なギター信号（`0.06 Vrms`, `440Hz`）に対する出力差は **`+0.1 dB`** である。

## 仮定（推定回路の設計根拠と素子定数）

- **TS808 を骨格に選んだ理由:** 3 つまみ（Volume・Tone・Gain）のオペアンプ・オーバードライブであり、入力バッファ・2 回路のオペアンプ・読めた抵抗値が TS808 の形に収まる。
- **TS808 から変えた定数:** TS808 そのままでは低域カット（`720Hz`）と高域の落ち（`723Hz`）が強い。説明にあるワイドレンジな音に合わせ、シャントを `4.7kΩ + 100nF`（`339Hz`）、帰還容量を `33pF`、トーンのローパスを `1kΩ + 47nF`（`3.39kHz`）へ広げた。
- **BJT クリップの素子モデル値:** 2SC1815 相当の NPN（`IS = 1e-14 A`, `N = 1.0`）をコレクタ・ベース短絡で逆並列にし、帰還に置いた。1N4148（`n = 1.752`）より立ち上がりが鋭い。
- **Low Boost の構成:** オペアンプが 2 回路しか無いので、独立した段は置けない。「ゲイン段より後ろ」「中域を変えない」「トーンを補助する」を満たす形として、U1B の帰還に `10kΩ(B)` と `220nF` の並列を入れ、`R12 4.7kΩ` で基準へ落とした。

## 近似

| 何を | どうした | 影響 |
| :-- | :-- | :-- |
| JFET 入力オペアンプ（U1A・U1B。`LF412CN` とみる） | 利得 `1e5` の理想 VCVS。GBW と電源上下限（9V 単電源クリップ）は入れない | 参照回路（`resources/gear/monica/monica.cir`）も同じ理想 VCVS で比較している。高ゲイン最大＋Low Boost 最大で非常に大きい入力を入れた場合、実機オペアンプの電源クリップによる制限は入らない |
| 入力バッファ Q4 | 利得 `1.0` の理想バッファ | 実トランジスタの Vbe 降下・わずかな歪みと、有限の入力抵抗は入らない |
| BJT クリップ（Q1・Q2） | 理想ダイオード式 `Is (e^{v/Vt} − e^{−v/Vt})`（`Is=1e-14, n=1`）。アーリー効果・寄生容量は入れない | `resources/gear/monica/monica.cir` の `Q2SC1815`（`BF=350, VAF=100`）との差は歪み波形で `0.1%` 以下・高調波 `0.01dB` 以内 |
| 電源とバイアス | `9V` と `4.5V` を理想電圧源にし、電源平滑フィルタ・LED 電池監視回路を省略 | — |

## 回路図（TS808・実機 monica）との相違

- 実機の回路図は非公開であり、本回路は公開説明と解析記事から推定した設計である。
- 実機の電池残量による多色 LED は入れず、通常の ON/OFF 表示灯としている。
- TS808 に対しては、帰還クリップの 1N4148 から BJT 逆並列への変更、シャント・帰還・トーンの定数変更、トーン段への Low Boost 追加、出力のエミッタフォロワの省略を行っている。

## SPICE との突き合わせ

`cargo test --release -p vertfx-dsp --test spice_monica -- --nocapture` で `resources/gear/monica/monica.cir`（推定回路そのもの）と突き合わせる。小信号は `Gain` 最大でもクリップしないよう `10µV` 入力・対数周波数補間で測った。

- わざと `R12` を `4.7kΩ` から `10kΩ` に変えると、小信号で最大 `3.67 dB`、波形で `9〜25%` の差が出て外れることを確かめた。
- 小信号の利得の差（`Gain`・`Tone`・`Low Boost` の端と中央の 10 通り、50Hz〜12kHz）: `2kHz` 未満は最大 **`0.02 dB`**（許容 `0.1 dB`）、`2kHz` 以上は最大 **`0.31 dB`**（許容 `0.5 dB`、192kHz `θ = 0.55` の離散化による）。
- 歪ませた波形（440Hz `0.2V`/`0.3V`、196Hz `0.3V`/`0.5V` の 4 通り）: 差は **`0.0〜0.1%`**（許容 `1%`）、H3・H5 の差は **`0.01 dB` 以内**（許容 `0.3 dB`）。

## 処理負荷

- 4 倍オーバーサンプリング（192kHz）で、非線形のポートは 1 個（BJT 逆並列）である。
- AMD Ryzen 9 5900XT（1 コア）で、Gain 最大・196Hz 0.5V を実時間の約 **24.4 倍**で処理する（`cargo test --release -p vertfx-dsp --lib bench_monica -- --ignored --nocapture`、3 回の中央値）。未収束は 0 回。

## 次に忠実度を上げるなら

1. 実機を録った NAM を `nam_compare` で比べ、GAIN の範囲・コンデンサの値・Low Boost の効きを合わせる。
2. JFET 入力オペアンプの GBW と、9V 単電源での出力頭打ちを入れる。
3. クリップ用 BJT のアーリー効果や寄生容量を含める。
