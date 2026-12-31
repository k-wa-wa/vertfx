# TS808 の回路モデル

Ibanez TS808 Tube Screamer を、回路図の部品定数から組み立てる（`crates/vertfx-dsp/src/circuits/ts808.rs`）。
回路をそのまま DK 法のソルバ（`crates/vertfx-dsp/src/solver/dk.rs`）に渡し、入力ジャックから出力ジャックまでを一つの非線形回路として解く。
ngspice で解いた参照回路（`resources/gear/ts808/ts808.cir`）と突き合わせて、組み間違いと近似の大きさを確かめている（`crates/vertfx-dsp/tests/spice_ts808.rs`）。

## 参照した資料

- 部品の定数と各段の働き: ElectroSmash「Tube Screamer Analysis」。
  - 元の URL（https://www.electrosmash.com/tube-screamer-analysis）は 404 になっていたので、Web アーカイブで読んだ:
    https://web.archive.org/web/2023/https://www.electrosmash.com/tube-screamer-analysis
  - 部品表（True Bypass 版の Bill of Materials）の値を使う。本文と部品表で部品番号がずれている（220Ω が R8 とも R10 とも書かれる）ので、番号ではなく値と役割で対応を取った。
- 接続（どの端子がどこにつながるか）: cushychicken「Simulating the TS808 Tube Screamer in LTSpice」の回路図ファイル
  https://cushychicken.github.io/assets/tube_screamer.asc
  - `scripts/asc_netlist.py` で座標から接続を読み起こした。浮いた端子は無かった。
  - 定数は、下の「回路図との相違」を除いて ElectroSmash の部品表と一致した。
- 照合に使った独立の資料: General Guitar Gadgets「ITS8」の回路図（https://generalguitargadgets.com/pdf/ggg_its8_sc.pdf ）と部品表（https://generalguitargadgets.com/pdf/ggg_its8_bom.pdf ）
- 基板と外観の写真: Legendary Tones（https://legendarytones.com/?p=362 ）。1980 年頃の実機と復刻の基板が並んでいる。画像はリポジトリに含めない

## 回路

```
入力 ─C1 0.02µ─ R1 1k ─ B1 ─(Q1 エミッタフォロワ)─ E1 ─R3 10k─ GND
                         B1 ─R2 510k─ 4.5V

E1 ─C2 1µ─ P1 ─R5 10k─ 4.5V                     U1A: 非反転増幅（P1 が +、M1 が −、出力 CLIP）
M1 ─C3 0.047µ─ R4 4k7 ─ GND
M1 ─R6 51k─ DRIVE 500k(A) ─ CLIP
M1 ─C4 51p─ CLIP、 M1 ─[D1 D2 逆並列]─ CLIP

CLIP ─R7 1k─ P2 ─C5 0.22µ─ GND、 P2 ─R9 10k─ 4.5V   U1B: P2 が +、M2 が −、出力 TOUT
TOUT ─R11 1k─ M2
P2 ─TONE 20k(G)─ M2、 ワイパー ─R10 220─ C6 0.22µ ─ GND

TOUT ─C7 1µ─ R12 1k ─ VOLUME 100k(A) ─ GND、 ワイパー ─C8 0.1µ─ B2 ─R13 510k─ 4.5V
B2 ─(Q2 エミッタフォロワ)─ E2 ─R14 10k─ GND、 E2 ─RB 100─ C9 10µ ─ 出力 ─RC 10k─ GND
```

（部品番号は `resources/gear/ts808/ts808.cir` のもの。ElectroSmash の番号とは一致しない。）

- クリッピング段の利得は `1 + (51k + DRIVE) / 4k7` で、12〜118 倍（21〜41dB）。帰還の 4k7 と 0.047µ で 720Hz より下の利得が下がる（低音ほど歪まない）。
- 51pF は帰還を高域で短絡し、DRIVE 最大で約 5.6kHz から歪みの角を丸める。
- R7 1k と C5 0.22µ のローパス（723Hz）で高域を削り、TONE のアクティブ回路で戻す。TONE を 0（+ 入力側）にすると低域寄り、1（− 入力側）にすると高域が持ち上がる。

## つまみ

| つまみ | ポット | カーブ |
| :-- | :-- | :-- |
| OVERDRIVE | 500k | A（`taper::audio_taper`） |
| TONE | 20k | G（S 字）。`ts808::g_taper` で、A カーブを中央で折り返して近似した |
| LEVEL | 100k | A |

- ElectroSmash は TONE を G カーブとしている（中央付近で細かく動く）。G カーブの正確な形は資料に無いので近似である。
- LEVEL は、部品表では「100K Lin」、本文では「audio potentiometer」とある。本文と LTspice の回路図（log）に合わせて A カーブにした。
- 既定は OVERDRIVE 0.5・TONE 0.5・LEVEL 0.7。LEVEL 0.5（A カーブで約 −21dB）だと、歪ませたときに素の音よりかなり小さくなるため、少し上げた。

## 近似

| 何を | どうした | 影響（下の突き合わせで測った） |
| :-- | :-- | :-- |
| オペアンプ JRC4558 | 利得 1e5 の電圧制御電圧源。周波数特性（GBW 約 3MHz）と出力の振れ幅の上限は入れない | GBW は DRIVE 最大で閉ループの帯域を約 25kHz にするが、可聴域への影響は小さいと見積もった（SPICE でも同じ近似なので測っていない） |
| エミッタフォロワ Q1・Q2（2SC1815） | 利得 1 のバッファ。Vbe の降下・入力インピーダンス・トランジスタの非線形は入れない | 実物のトランジスタとの差: 利得 +0.2〜0.3dB（50Hz で +0.58dB）、2 次高調波が出ない（実物は 0.3V 入力で −56dB、1V で −46dB）、波形の差 2.7〜4.5% |
| ダイオード（MA150 / 1N4148） | 1N4148 の Is = 2.52nA、n = 1.752 の逆並列。直列抵抗と容量は入れない | — |
| 電源 | 9V と 4.5V を理想の電圧源にする。電源の電圧降下・リップルは入れない | — |
| バイパスの JFET スイッチ | 入れない（エフェクトの ON/OFF はアプリ側でする） | — |

## 回路図との相違

- LTspice の回路図には、VOLUME のワイパーと 4.5V の間に 510k（R19）がある。ElectroSmash の部品表は 510k を 2 本（入力と出力のバイアス）としているので、入れていない。
- LTspice の回路図は、出力バッファ手前の結合コンデンサを 1µF にしている。ElectroSmash の部品表と GGG の回路図に合わせて 0.1µF にした（下の「実機との照合」）。
- LTspice の回路図には、出力の 100Ω・10µF・10k が無い。ElectroSmash にはあるので、入れた。
- LTspice の回路図はオペアンプを LT1214、ダイオードを 1N4148 にしている。実物は JRC4558 と MA150（ElectroSmash）である。

## SPICE との突き合わせ

`cargo test --release --test spice_ts808 -- --nocapture` で表が出る。2 段に分けて比べる。

- **実装の確認**（参照回路のエミッタフォロワを利得 1 のバッファにして、モデルと同じ近似にする）
  - 配線や式の間違いを見つける。わざと TONE のワイパーの抵抗を 330Ω にしたときと、51pF を接地につないだときは、どちらもここで外れた（2kHz 以上で 2.9dB と 6.7dB の差）。
  - 小信号の利得の差（DRIVE・TONE の端と中央の 5 通り、50Hz〜12kHz）:
    - 2kHz 未満は 0.06dB 以内。
    - 2kHz 以上は高域ほど低く、12kHz で最大 0.42dB 低い。DK 法の離散化（192kHz、θ = 0.55。台形則より少し減衰させてある）による。
  - 歪ませた波形（440Hz 0.3V・196Hz 1V、DRIVE 0.5・1）の差は出力の 0.1% 以下。3・5 次の高調波の差は 0.01dB 程度。
- **近似の確認**（参照回路のエミッタフォロワを実物のトランジスタにする）
  - 上の表の「エミッタフォロワ」の行の値になる。

| 許す差 | 実装の確認 | 近似の確認 |
| :-- | :-- | :-- |
| 小信号の利得（2kHz 未満） | 0.1dB | 0.75dB |
| 小信号の利得（2kHz 以上） | 0.5dB | 0.75dB |
| 歪ませた波形 | 1% | 6% |
| 高調波（−60dB 以上） | 0.3dB | 1dB（奇数次だけ） |

## 実機との照合

スキル `.agents/skills/pedal-verify/SKILL.md` の手順で、資料・写真・実機を録った NAM と照らした。
**音に効く間違いは見つからなかった。** 資料との食い違いが 1 点あり、直した（可聴域には影響しない）。

### 資料との照合

ES は ElectroSmash の部品表、LT は LTspice の回路図、GGG は ITS8 の回路図と部品表である。

| 部品（モデルの名前） | モデル | ES | LT | GGG | 判定 |
| :-- | :-- | :-- | :-- | :-- | :-- |
| 入力 `C_IN`・`R_IN`・`R_IN_BIAS` | 0.02µ・1k・510k | 同じ | 同じ | 0.022µ・1k・510k | 一致（GGG の 0.022µ は 0.02µ に近い標準値） |
| `C_CLIP_IN`・`R_CLIP_BIAS` | 1µ・10k | 同じ | 同じ | 同じ | 一致 |
| `R_CLIP_GND`・`C_CLIP_GND` | 4k7・0.047µ | 同じ | 同じ | 同じ | 一致 |
| `R_CLIP_FB`・`C_CLIP_FB` | 51k・51p | 同じ | 同じ | 同じ | 一致 |
| `POT_DRIVE` | 500k A | 500k/470k Log | — | 500k Log | 一致（NAM からの疑いは下） |
| `R_TONE_LP`・`C_TONE_LP`・`R_TONE_BIAS` | 1k・0.22µ・10k | 同じ | 同じ | 同じ | 一致 |
| `R_TONE_FB`・`R_TONE_WIPER`・`C_TONE_WIPER` | 1k・220・0.22µ | 同じ | 同じ | 同じ | 一致 |
| `POT_TONE` | 20k G | 本文は G、部品表は Lin | 20k | 20k EQ | 一致（カーブの正確な形は未確認） |
| `C_OUT`・`R_OUT` | 1µ・1k | 同じ | 同じ | 同じ | 一致 |
| `POT_LEVEL` | 100k A | 本文は audio、部品表は Lin | 100k | 回路図は log、部品表は Linear | 資料の中で割れている |
| **`C_BUF_IN`** | **0.1µ**（照合前は 1µ） | 0.1µ | 1µ | 0.1µ | **相違があり直した** |
| `R_BUF_BIAS`・エミッタの 10k | 510k・10k | 同じ | 同じ | 同じ | 一致 |
| `R_B`・`C_FINAL`・`R_C` | 100・10µ・10k | 同じ | 無し | 同じ | 一致 |

- `C_BUF_IN` は 0.1µF が正しいとみて直した。独立の 2 資料が一致し、基板写真の電解コンデンサも、初期型・復刻とも 5 個（部品表の 100・47・10・1・1µF と同じ数）で、3 個目の 1µF が見当たらない。
  0.1µF と 510kΩ のハイパスは約 3Hz で、下の比較の結果も変わらない。
- 写真で確かめたもの: 4558D が 1 個、クリップ用ダイオードが IC の下に 2 個。抵抗の色帯とコンデンサの刻印は読み取れていない。
- 外観: つまみの配置（左 OVERDRIVE・右 LEVEL・中央下 TONE）と表記、中央上の LED、白枠、銀のボタンは実機と合う。実機の TONE の文字はつまみの上にあり、画面では下にある。

### NAM との照合

[TONE3000 の「Ibanez TS808 (Japan Reissue 2003)」](https://www.tone3000.com/tones/ibanez-ts808-japan-reissue-2003-30104)（v24x）の 5 本を使った。再配布できないのでリポジトリに含めない。

```bash
cargo run --release -p vertfx-dsp --example nam_compare -- ts808 \
  drive=0,tone=t3,level=l6:23-TS808_Hot_Lvl6_OD0_T3.nam \
  drive=od5,tone=t3,level=l6:28-TS808_Hot_Lvl6_OD5_T3.nam \
  drive=1,tone=t3,level=l6:33-TS808_Hot_Lvl6_ODmax_T3.nam \
  drive=od5,tone=t1,level=l6:6-TS808_Hot_Lvl6_OD5_T1.nam \
  drive=od5,tone=t5,level=l6:50-TS808_Hot_Lvl6_OD5_T5.nam
```

録音に入力レベルの記録が無いので、入力感度を 5 本に共通の未知数とした。5 本とも同じ感度・同じ LEVEL で録られたことと、OD0・ODmax がつまみの両端であることは仮定である。

| 回路 | 5 本まとめて（5kHz まで） | OD5・T3 の 1 本だけ（10kHz まで） |
| :-- | :-- | :-- |
| **今のモデル** | **0.53 dB** | 1.44 dB |
| `C_CLIP_GND` をわざと 0.1µ にする | 1.37 dB | 1.61 dB |
| `C_TONE_LP` をわざと 0.1µ にする | 1.22 dB | 2.34 dB |
| `C_BUF_IN` が 1µ だった照合前のモデル | 0.53 dB | 1.44 dB |
| `POT_DRIVE` を 400k にする | 0.47 dB | — |

- 求まった値: 入力感度はフルスケール 0.52V、OD5 は回転角 0.64、T1・T3・T5 は 0.14・0.34・0.51。
- **7kHz より上の差は、回路の誤りとはみなさない。** モデルは 10kHz で 12〜14dB 高いが、NAM は 10kHz から 12kHz だけで 11〜24dB 落ちる（0.0003〜0.01FS）。弱い入力どうしでは強さを変えても落ち方が変わらず、歪みによるものではない。1 次の RC を重ねたこの回路では作れない急さなので、録音か学習の帯域制限とみる。

### 疑いのまま残すもの（NAM だけが指す差）

- **DRIVE の可変幅:** OD0 と ODmax の音量差が、モデルの方が約 1.0dB 広い。400k にすると消えるが、資料は 500k（または 470k）で揃っている。録音した個体のポットの誤差や、端の位置の仮定でも説明できる。
- **強い入力の 1.5kHz:** フルスケールの 0.35 倍で、基音が 0.4〜1.8dB 低く、3 次高調波が 1.6〜5.3dB 多い。OD0 で最も大きい。ダイオードの特性・オペアンプの省略・NAM の高域の誤差のどれかは切り分けていない。
- **3.9kHz の小信号:** モデルの方が 0.5〜1.6dB 高い。上の帯域制限の裾の可能性がある。

## 処理負荷

- 4 倍オーバーサンプリング（192kHz）で、DK 法の状態（コンデンサ）は 9 個、非線形のポートはダイオードの 1 個である。
- atelier（AMD Ryzen 9 5900XT、1 コア）で、OVERDRIVE 最大・196Hz 0.5V を実時間の約 26 倍で処理する（`cargo test --release --lib bench_ts808 -- --ignored --nocapture`）。未収束は 0 回。

## 次に忠実度を上げるなら

1. エミッタフォロワを、トランジスタのポート（Vbe・Vbc の 2 ポート × 2 個）にする。2 次高調波と、50Hz で 0.5dB ほどの差が消える。
2. オペアンプに 1 次の極（GBW 3MHz）と、電源の手前での頭打ちを入れる。
3. ダイオードを MA150 の値にする（資料が見つかれば）。
