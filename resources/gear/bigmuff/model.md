# Big Muff π の回路モデル

Electro-Harmonix Big Muff π を、回路図の部品定数から組み立てる（`crates/vertfx-dsp/src/circuits/bigmuff.rs`）。
回路をそのまま DK 法のソルバ（`crates/vertfx-dsp/src/solver/dk.rs`）に渡し、入力ジャックから出力ジャックまでを一つの非線形回路として解く。
ngspice で解いた参照回路（`resources/gear/bigmuff/bigmuff.cir`）と突き合わせて、組み間違いと近似の大きさを確かめている（`crates/vertfx-dsp/tests/spice_bigmuff.rs`）。

抵抗 22 本・コンデンサ 13 本はすべて回路図の画面から交換できる。ダイオードの特性（Is・n）とトランジスタの hFE も替えられる。
年代違いの定数（V3 76#3・V1 Triangle・'73 Ram's Head・Green Russian）は、部品をまとめて替えるプリセットとして持つ。

## 参照した資料

回路図の画像はリポジトリに含めない。

- **ElectroSmash「Big Muff Pi Analysis」**（土台。V3、1976〜77 年の赤と黒の筐体の回路図・部品表・各段の解説）
  - https://www.electrosmash.com/big-muff-pi-analysis
  - 取得時に本サイトが応答しなかったため、Internet Archive の写し（https://web.archive.org/web/20231217223930/https://www.electrosmash.com/big-muff-pi-analysis）を読んだ。
- **Kit Rae「Big Muff π Page」の年代別の回路図**（年代違いのプリセットの定数）
  - part 1（V1 Triangle 67#1、V2 Violet Ram's Head '73 #4）: https://www.bigmuffpage.com/Big_Muff_Pi_versions_schematics_part1.html
  - part 2（V3 76#3）: https://www.bigmuffpage.com/Big_Muff_Pi_versions_schematics_part2.html
  - part 3（V7C Green Russian "Bubble Font"）: https://www.bigmuffpage.com/Big_Muff_Pi_versions_schematics_part3.html
- **LTspice の標準ライブラリ**（`standard.bjt` の 2N5088、`standard.dio` の 1N914）。半導体の定数と、近似の確認に使う。

## 回路

```
入力 ─R2 39k─ C1 1µ ─ q4_b ─R14 47k─ GND
q4_b → Q4（エミッタ接地）: q4_c ─R13 10k─ 9V、q4_e ─R22 100─ GND
       帰還 q4_c ─(R9 470k // C10 470p)─ q4_b
q4_c ─C4 1µ─ SUSTAIN 100k(B) の上端、下端 ─R23 1k─ GND
SUSTAIN のワイパー ─C5 100n─ R19 10k ─ q3_b ─R20 100k─ GND
q3_b → Q3（1 段目のクリッピング段）: q3_c ─R18 10k─ 9V、q3_e ─R21 150─ GND
       帰還 q3_c ─(R17 470k // C12 470p)─ q3_b、q3_b ─C6 1µ─ [D3/D4 逆並列] ─ q3_c
q3_c ─C13 100n─ R12 10k ─ q2_b ─R16 100k─ GND
q2_b → Q2（2 段目のクリッピング段）: q2_c ─R11 10k─ 9V、q2_e ─R10 150─ GND
       帰還 q2_c ─(R15 470k // C11 470p)─ q2_b、q2_b ─C7 1µ─ [D1/D2 逆並列] ─ q2_c
q2_c ─R8 39k─ tone_lp ─C8 10n─ GND        （ローパス）
q2_c ─C9 4n─ tone_hp ─R5 22k─ GND         （ハイパス）
tone_lp ─ TONE 100k(B) ─ tone_hp、ワイパー ─C3 100n─ q1_b
q1_b ─R7 430k─ 9V、q1_b ─R3 100k─ GND
q1_b → Q1（出力段、帰還なし）: q1_c ─R6 15k─ 9V、q1_e ─R4 3.3k─ GND
q1_c ─C2 100n─ VOLUME 100k(B) ─ GND、ワイパー ─ 出力 ─R_LOAD 1M─ GND
```

### 各段の式と周波数（V3 の定数）

- **入力段（Q4）:** 利得はおよそ `R13 / R22 = 100`（帰還 R9 で下がる）。帰還の `C10 470p` と `R9 470k` で `1/(2π·470k·470p) ≈ 720 Hz` から上の利得を落とす。
- **SUSTAIN:** 入力段の出力を分圧して次段へ送る。`R23 1k` があるので、最小でも信号はゼロにならない。
- **クリッピング段（Q3・Q2）:** 構成は入力段と同じで、利得はおよそ `R18 / R21 ≈ 67`。帰還に `C6`（`C7`）を通した逆並列ダイオードがあり、振幅が `0.6V` 程度を超えると帰還が強まって柔らかく頭打ちになる。2 段を重ねるので、長いサステインと濃い歪みになる。
- **トーン回路:** ローパス `1/(2π·R8·C8) ≈ 408 Hz` とハイパス `1/(2π·R5·C9) ≈ 1.8 kHz` を TONE で混ぜる。中央では 1 kHz 付近がへこむ（Big Muff 特有の中域の凹み）。
- **出力段（Q1）:** 利得はおよそ `R6 / R4 ≈ 4.5`（13 dB）。トーン回路の損失を取り戻す。

## つまみ

| つまみ | ポット | カーブ | 既定値 | 向き |
| :-- | :-- | :-- | :-- | :-- |
| VOLUME | 100kΩ | B（直線） | 0.5 | 1 でワイパーが C2 側（最大） |
| TONE | 100kΩ | B（直線） | 0.5 | 0 でローパス側（低域）、1 でハイパス側（高域） |
| SUSTAIN | 100kΩ | B（直線） | 0.5 | 1 でワイパーが C4 側（歪み最大） |

- 3 つとも資料どおり 100k のリニアである。
- 既定のつまみで、110Hz の減衰する正弦波（ピーク 0.05〜0.3V、ギターの単音相当）を入れると、出力はピーク約 0.25V にそろう（入力の RMS 比で `+8.6〜+23.4 dB`）。歪みペダルとして実機どおり音量は上がるが、出力が 1V を超えて振り切れることはない。

## 交換できる部品と年代違いの定数

- 抵抗 22 本・コンデンサ 13 本のすべてを、詳細パネルの「回路図」から替えられる。値を替えても音を止めず、行列を組み直すだけで済む（抵抗は `Dk::set_resistance`、コンデンサは `Dk::set_capacitance`）。
- `Dk::set_capacitance` は、コンデンサの電圧を保ったまま値を替える（状態 `x` をコンダクタンスの比で掛け直す）。替えた瞬間に音が跳ねない。
- ダイオード（D1〜D4 の 4 本まとめて）は Is と n、トランジスタ（Q1〜Q4 の 4 本まとめて）は hFE を替えられる。候補として、ゲルマ 1N34A・ショットキー・赤色 LED（BD-2 と同じ値）と、hFE 150 / 300 / 500 / 1000 を置く。
- 年代違いの定数（`VARIANTS`。値はすべて `bigmuff.rs` の表にある）:

| 名前 | 出典 | V3 との主な違い |
| :-- | :-- | :-- |
| V3（ElectroSmash） | ElectroSmash | 既定 |
| V3 76#3 | Big Muff Page part 2 | C1 10µ、R13・R18・R11 15k |
| V1 Triangle | Big Muff Page part 1（67#1） | 結合と帰還のコンデンサ 0.1µ、R14 100k、R5・R8 33k、ミラー容量 500p |
| '73 Ram's Head | Big Muff Page part 1（Violet '73 #4） | 結合と帰還のコンデンサ 0.1µ、コレクタ抵抗 12k、R23 560、R7 470k |
| Green Russian | Big Muff Page part 3（V7C） | エミッタ抵抗 390、C6・C7 47n、R8 20k、C9 3.9n、R6 10k |

- 年代違いは、部品をまとめて替えるプリセットとして回路図の上（「回路ごと替える」）に並べる。トランジスタは各年代でも 2N5088 相当、ダイオードは 1N914 相当のままにしてある（年代ごとの石の違いは、ダイオードと hFE の候補で別に替える）。

## 資料間の相違

| 箇所 | 食い違い | 採った値と理由 |
| :-- | :-- | :-- |
| R11（Q2 のコレクタ） | ElectroSmash の部品表は「2 Resistances 15K」と書きながら R6 しか挙げておらず、本文の 2 段目のクリッピング段の計算は Rc = 15K を使う。回路図と部品表の 10K の列は R11 を 10k とする | **10k**。回路図と部品表の部品番号が一致するため。15k にした版は「V3 76#3」のプリセットで選べる |
| V1 の R13 | Big Muff Page の V1 67#1 は「10k or 15k」 | **10k**。他の 2 つのクリッピング段のコレクタ抵抗（R18 10k）とそろえた |

## 仮定

- **半導体:** 2N5088 は LTspice 標準の `IS=5.911f BR=1.271 VAF=62.37` を使う。BF は SPICE モデルの 1122 ではなく **500** とした。LTspice のモデルにはベースの漏れ電流（ISE・NE）があり、動作点の電流（0.2〜0.7mA）では実効の hFE が下がるためである。ngspice で完全なモデルと BF だけのモデルの動作点を比べ、各コレクタ電圧が最も近くなる値を選んだ（完全なモデル: Q4 7.16V・Q3 4.43V・Q2 4.39V・Q1 4.39V、BF 500: 7.16V・4.46V・4.42V・4.40V）。
- 1N914 は `IS=2.52n N=1.752` を使う。
- 電源は理想の 9V とし、電源の保護ダイオード・平滑コンデンサ・バイパススイッチは入れない。入力は理想の電圧源（ギターの出力インピーダンスを入れない）、出力の負荷は 1MΩ とする。

## 近似

| 何を | どうした | 影響（下の突き合わせで測った） |
| :-- | :-- | :-- |
| BJT（2N5088） | Early 効果つきの Ebers-Moll（ngspice の Gummel-Poon で VAF だけを残したものと同じ式）。端子抵抗・接合容量・拡散時間・ISE を入れない | 完全な LTspice モデルとの差: 小信号 2kHz 未満 `0.30 dB`、波形 `≤3.0%`、H2・H4 `−0.36 dB` |
| ダイオード（1N914） | ショックレー式（Is・n）。直列抵抗・接合容量を入れない | 上の差に含まれる |
| ダイオードの節点 | 直流では C6・C7 が開放になり、ダイオードとの間の節点が浮く。ngspice が各ダイオードに並列に入れる GMIN（2 本で 2·GMIN）を線形の抵抗として置いた | 1e12Ω 相当で、音への影響は無い |
| 離散化 | 2 倍オーバーサンプリング（96kHz）、θ = 0.55 | 12kHz で `−1.98 dB`（下の表）。耳で聞こえる帯域の上端だけである |

## SPICE との突き合わせ

`cargo test --release -p vertfx-dsp --test spice_bigmuff -- --nocapture` で表が出る。2 段に分けて比べる。

- **実装の確認**（`Variant::Ideal`。SPICE 側もモデルと同じ単純な BJT・ダイオードにする）
  - 部品の組み合わせは V3・V3 76#3・'73 Ram's Head・Green Russian と、わざと離れた改造（V1 に C9 10n・C8 22n、ゲルマのダイオード、hFE 150）の 5 通り。
  - 小信号の利得（入力 1µV、`SUSTAIN, TONE` = `(0,0) (0,1) (0.5,0.5) (1,0) (1,1)`、50Hz〜12kHz。モデルの Newton の許容差だけ 1e-13 に下げる）: 2kHz 未満は最大 **`0.10 dB`**、2kHz 以上は 12kHz で最大 **`1.99 dB`** 低い（離散化による）。
  - 歪ませた波形（`SUSTAIN 0.3, 0.05V 440Hz`・`0.7, 0.2V 196Hz`・`1.0, 0.5V 110Hz`、最後の 20 周期）: 波形の差 **`0.0〜0.5%`**、H2〜H5 の差 **`0.05 dB` 以内**。
  - わざと C6 の行き先を接地にした場合（波形 `9〜84%`）と、R18 を 1.1 倍にした場合（小信号 `0.21 dB`、Ram's Head の H2・H4 `0.7 dB`）に、どちらも外れることを確かめた。
- **近似の確認**（`Variant::Real`。SPICE 側を LTspice 標準の完全な 2N5088・1N914 にする。部品は V3）
  - 小信号の利得の差は 2kHz 未満で最大 **`0.30 dB`**、2kHz 以上で最大 **`1.56 dB`**。
  - 波形の差は **`0.6〜3.0%`**、高調波の差は **`0.36 dB` 以内**（H2・H4）。

| 許す差 | 実装の確認 | 近似の確認 |
| :-- | :-- | :-- |
| 小信号の利得（2kHz 未満） | 0.1dB | 0.4dB |
| 小信号の利得（2kHz 以上） | 2.2dB | 1.8dB |
| 歪ませた波形 | 1% | 4% |
| 高調波（−60dB 以上） | 0.3dB | 0.6dB |

離散化による 12kHz の差は、オーバーサンプリングの倍率でこう変わる（2 次で縮む）:

| 倍率 | 12kHz の差 |
| :-- | :-- |
| 2 倍（96kHz、採用） | −1.98 dB |
| 4 倍（192kHz） | −0.54 dB |
| 8 倍（384kHz） | −0.16 dB |

## 実機との照合

スキル `.agents/skills/pedal-verify/SKILL.md` の手順で、資料・写真・実機を録った NAM と照らした。
**資料との間違いは見つからず、回路は変えていない。** NAM との差は残っており、下に疑いとして書く。

### 資料

| 定数の組 | 照らした資料 | 結果 |
| :-- | :-- | :-- |
| V3（ElectroSmash） | ElectroSmash の部品表（Internet Archive の写し） | 載っている値は一致。R7 は部品表に無く、同じ V3 の 76#3 の図（430k。390k・470k の個体もある）と合う |
| V3 76#3・V1 Triangle・'73 Ram's Head・Green Russian | Big Muff Page の回路図の画像 | 抵抗 22 本・コンデンサ 13 本とも一致 |
| Green Russian | PedalPCB「Muffin Fuzz」（https://docs.pedalpcb.com/project/MuffinFuzz.pdf ） | R4 だけ違う（資料 2k、モデル 2.7k） |
| Green Russian | General Guitar Gadgets（https://generalguitargadgets.com/pdf/ggg_bmp_rusg_bom.pdf ）。抵抗だけを照らした | R4 だけ違う（資料 2k） |

- R4 は 2.7k のままとする。モデルの出典（V7C Bubble Font）の図が 2.7k で、NAM の差も 3.58 と 3.60dB で区別が付かない。
- 外観は、つまみ 3 つの並び（VOLUME・TONE・SUSTAIN）が[実機写真](https://commons.wikimedia.org/wiki/File:EHPi.jpg)と合う。写真の LED は VOLUME と TONE の間にあり、画面では右上にある。題字と赤黒の図柄は簡略にしてある。

### NAM との照合（Green Russian）

[TONE3000 の「Green Russian Big Muff Pi」](https://www.tone3000.com/tones/electro-harmonix-green-russian-big-muff-pi-56738)（groovybear）の 5 本を使った。再配布できないのでリポジトリに含めない。
録音の説明に年式は無く、現行の復刻機か 1990 年代の実物かは分からない。

```bash
cargo run --release -p vertfx-dsp --example nam_compare -- bigmuff-gr \
  "sustain=0,tone=0.5:GreenRussian-06 0-5.nam" "sustain=0.5,tone=0.5:GreenRussian-08 5-5.nam" \
  "sustain=1,tone=0.5:GreenRussian-10 10-5.nam" "sustain=0.5,tone=0:GreenRussian-03 5-0.nam" \
  "sustain=0.5,tone=1:GreenRussian-13 5-10.nam"
```

つまみは名前の数字どおりに固定し、音量は録音ごとに独立、入力感度は推定とした。差は 5kHz までの実効値である。

| 回路 | 差 |
| :-- | :-- |
| **Green Russian** | **3.58 dB** |
| V1 Triangle / V3（ElectroSmash）/ '73 Ram's Head / V3 76#3 | 4.53 / 4.76 / 4.88 / 5.24 dB |
| Green Russian で C6・C7 をわざと 1µ にする | 5.04 dB |
| Green Russian で C10・C11・C12 を 1n にする | 2.42 dB |
| Green Russian の出力に 1 次のローパスを足す（1.5kHz / 1kHz） | 1.83 / 1.55 dB |

5 つの定数の組の中では Green Russian が最も近く、録音した機種と合う。ただし TS808（0.53dB）や BD-2（0.50dB）より差がずっと大きい。

つまみの端を 0・1 でなく 0.05・0.95 や 0.15・0.85 とみても、差は 3.79dB と 4.44dB に増える。目盛りの読み方は原因ではない。

### NAM との照合（EHX Big Muff Pi、別の作者）

高域の差がモデル全体のものかを確かめるため、[TONE3000 の「EHX Big Muff Pi」](https://www.tone3000.com/tones/ehx-big-muff-pi-61106)（ethanmh）の 5 本とも比べた。
音量は全録音で同じ、つまみは 1・3・5・7・9 の 5 段階とある。**年式は書かれておらず**、V3 の実物とは限らない。

```bash
cargo run --release -p vertfx-dsp --example nam_compare -- bigmuff \
  "sustain=0.1,tone=0.5:Big Muff Pi T5 S1.nam" "sustain=0.5,tone=0.5:Big Muff Pi T5 S5.nam" \
  "sustain=0.9,tone=0.5:Big Muff Pi T5 S9.nam" "sustain=0.5,tone=0.1:Big Muff Pi T1 S5.nam" \
  "sustain=0.5,tone=0.9:Big Muff Pi T9 S5.nam"
```

NYC Reissue は、2000 年の初版の定数を実験用の版で組んだもので、製品には入れていない。値は [Big Muff Page part 4](https://www.bigmuffpage.com/Big_Muff_Pi_versions_schematics_part4.html) の図により、[General Guitar Gadgets の NYC 版](https://generalguitargadgets.com/pdf/ggg_bmp_nyc_bom.pdf)とも合う。ダイオードは 1N914 のままとした。

| 回路 | 差（端 0.1・0.9） | 差（端 0・1） | 推定の入力感度（端 0.1・0.9） |
| :-- | :-- | :-- | :-- |
| **V3（既定）** | **1.68 dB** | 3.57 dB | 1.5 V |
| NYC Reissue（2000 年） | 2.01 dB | 2.25 dB | 38 V |
| V3 76#3 | 2.15 dB | 3.86 dB | 3.1 V |
| V1 Triangle | 2.27 dB | 3.45 dB | 1.5 V |
| '73 Ram's Head | 2.36 dB | 3.93 dB | 1.4 V |
| Green Russian | 3.61 dB | 4.72 dB | 2.9 V |

- つまみの 1 と 9 は、数字どおりの 0.1・0.9 とみるのが妥当と判断した。V3 の差は端 0.05・0.1・0.15・0.2 で 1.93・1.68・1.76・1.95dB となり、0.1 の近くで最も小さい。音量を 5 本で共有しても 1.73dB で、録音ごとのずれは ±0.7dB に収まる。
  ただし目盛りの読み方は推定で、端 0・1 とみると NYC Reissue のほうが近い。NYC Reissue は入力感度が 35V を超え、ほかの録音の 1〜3V から大きく外れるので、根拠として弱い。
- V3 の部品をわざと変えると、C6・C7 を 47n で 3.64dB、C8 を 22n で 3.77dB、R10・R21 を 390Ω で 2.65dB に増える。
- **高域が明るい差は、こちらでは出ない。** V3 の出力に 1.5kHz のローパスを足すと 1.68 → 2.40dB に悪化する。3kHz でも 1.72dB で、良くならない。

### 疑いのまま残すもの

- **Green Russian の高域が録音より明るい:** 強く歪ませても、SUSTAIN 5 以上の 4 本に共通して、倍音が 1.3kHz で約 3dB、4.5kHz で約 7dB 多い。
  歪みの後ろに 1〜1.5kHz の 1 次のローパスがあると考えると説明が付く。しかし照らした資料に該当する部品は無い。
  別の作者の EHX の録音では出ないので、全年代に共通するソルバーや回路の組み方の間違いとは考えにくい。
  残る候補は、Green Russian に固有の定数、録音した個体、録音の経路である。別の Green Russian の録音か、実物の部品の証拠が出るまで直さない。
- **小さい入力の 2kHz より上:** 3.9kHz の差が録音の間で 7.6〜15.6dB とばらつく。NAM の側の誤差が混ざっているとみられ、根拠に使わない。
- **既定の V3 の年式:** EHX の録音に最も近いが、録音の年式が不明なので「V3 の実機と一致した」とは言えない。1.68dB のうち目立つのは、110Hz を歪ませたときの H3 が 2〜3dB、H5 が 3〜8dB 少ない点である。
  R8 を 22k にすると 1.41dB に減るが、V3 の資料は 39k なので直さない（22k は NYC Reissue の値で、年式の違いかもしれない）。

## 処理負荷

- 2 倍オーバーサンプリング（96kHz）で、DK 法の状態（コンデンサ）は 13 個、非線形のポートは 10 個（Q1〜Q4 の各 2 ポート＋ダイオードの組 2 つ）である。
- AMD Ryzen 9 5900XT（1 コア）で、実時間の約 **12.1〜12.3 倍** で処理する（`cargo test --release -p vertfx-dsp --lib bench_bigmuff -- --ignored --nocapture`）。未収束は 0 回。
- 4 倍にすると処理はおよそ倍になり、目標の実時間 10 倍を割るので 2 倍にした。

## 外観

- `face.css` は、V3 の銀地に黒い大きな題字と赤い文字の筐体を模した。つまみは黒、LED は右上に置く。

## 次に忠実度を上げるなら

1. 処理に余裕ができたら 4 倍オーバーサンプリングにし、12kHz の差を 0.5 dB 程度まで縮める。
2. 2N5088 の ISE・NE（低電流での hFE の低下）を入れ、hFE をつまみ（動作点）に合わせて変わるようにする。
3. 年代ごとのトランジスタとダイオードの実測値を、年代違いのプリセットに入れる。
4. ギターのピックアップの出力インピーダンスを入れる（入力段の R2・C1 と組んで、低域と高域が少し変わる）。
