# 自由配線（グラフ）

エフェクトを床に自由に置き、パッチケーブルでつなぐ。エフェクターボードの決まった順番は無い。
サーバーが配線（グラフ）を持ち、音声スレッドはそれをもとに音を作る。ブラウザはキャンバスに描いて操作する。

## 考え方

- 箱（ノード）は 3 種類あり、どれも「＋」から何個でも置けて、消せる（合わせて上限 64）。
  - 入力（kind `input`）: 音の入り口。出力端子だけを持つ。入り口（`port`）を選ぶ。
    - `wav`: サーバーの音源のループ再生。箱ごとに音源・再生/停止・位置・ループ区間を持つ。
    - `ch:<n>@<デバイスの id>`: オーディオインターフェースの入力 n チャンネル目（1 始まり）。
  - 出力（kind `output`）: 音の出口。入力端子だけを持つ。マスター音量とリミッターを持つ。出口（`port`）を選ぶ。
    - `browser`: ブラウザへ配る。聴く端末は、どのブラウザ出力を聴くかを選ぶ（A/B の聴き比べに使える）。
    - `ch:<n>@<デバイスの id>`: オーディオインターフェースの出力 n チャンネル目（1 始まり）。同じチャンネルの出力が 2 つあれば足す。
  - エフェクト: カタログの製品（BD-2、NAM の各モデル、IR の各キャビ）を置いたもの。
  - ループスイッチャー（kind `switcher`）: 4 つのループを持つ箱。下の「ループスイッチャー」を見る。
- どのオーディオインターフェースを使うかは、入出力の箱が選んだチャンネルから決まる（全体で選ぶ欄は無い）。
  同時に使えるのは 1 台で、別のデバイスのチャンネルを選ぶとエラーにして断る（2 台の時計を合わせる仕組みが無いため）。
  使っているときは、そのデバイスの時計で音を作る。どの箱も使っていない（`none`）ときはサーバーの時計で音を作る。
  使うデバイスが変わると、エンジンを作り直す（一瞬途切れる）。開けないときは `none` で回し、そのチャンネルの箱は無音になる。
  開けていない間は制御側が数秒ごとにデバイスを探し直し、見つかり次第・挿し直し次第自動で開き直す。
  ブラウザ出力は、どちらのときも配る。
- 信号はモノラル。ステレオは、出力を L・R の 2 つのチャンネルに置けば組める（ステレオのエフェクトは、まだ無い）。
- ケーブルは出力端子から入力端子へ引く。普通の箱の端子は、入力と出力が 1 つずつである。
  ループスイッチャーは、IN・OUT に加えて、ループごとに SEND（出力端子 `send1`..`send4`）と RETURN（入力端子 `ret1`..`ret4`）を持つ。
  - 1 つの出力から何本でも引ける（並列に分ける）。
  - 1 つの入力に何本でもつなげる（足し合わせる）。
  - ループになるつなぎ方、同じ 2 点（端子まで同じ）の重複、自分自身へのケーブル、出力ノードから出す・入力ノードへ入れるケーブルは受け付けない。
    ただしスイッチャーは、自分の SEND から同じか後ろのループの RETURN へはつなげる（ループの中を直結するなど）。
- どの出力ノードにもつながっていないノードは計算しない。
- エフェクトを OFF（バイパス）にすると、入力をそのまま出す（10ms のクロスフェード）。OFF の間は計算しない。入力とインターフェースの出力は、OFF にすると無音になる（5ms のフェード）。ブラウザの出力は OFF にできない。
- 配線を変えると、出力を 5ms で絞ってから切り替え、5ms で戻す。

### ループスイッチャー

- 音は IN → ループ 1 → ループ 2 → ループ 3 → ループ 4 → OUT の順に通る。
- ON のループは、SEND から出して RETURN に戻った音を次へ送る。OFF のループは、素通しの音を次へ送り、SEND には何も出さない。
- ON なのに RETURN に何もつないでいないループは無音になる（実物と同じ）。画面の箱には「RETURN 未接続」と出す。
- ループの ON / OFF はつまみ `loop1`..`loop4`（`display: "switch"`。0 か 1）で持ち、`node_param` で切り替える。
  切り替えの瞬間は 10ms で混ぜる。スイッチャー自体は OFF（バイパス）にできない。
- ループになるかは、スイッチャーの段（IN、ループ 1..4 の RETURN）の単位で確かめる。
  後ろのループの SEND から前のループの RETURN へ戻すつなぎ方や、OUT から IN へ戻すつなぎ方は、ループになるので断る。
- 音声スレッドは、スイッチャーを段に分け、外のペダルと交互に計算する（`rig::Step`）。
- 配線・置き場所・つまみの値・入出力の port と WAV の音源は、パッチ・シーン・セットリストと一緒にサーバーのファイルに保存する（下の「パッチ・シーン・セットリスト」を見る）。
  起動時に読み込み、箱が使っているデバイスを開く。
- 最初（ファイルが無いとき）は、WAV の入力 1 つとブラウザの出力 1 つが置かれ、つながっていない。

## パッチ・シーン・セットリスト（ライブ運用）

- **パッチ**: ボード 1 枚（箱・ケーブル・置き場所・つまみ）と、そのシーンの一覧。キャンバスに出るのは、今開いているパッチである。
- **シーン**: パッチの中の場面。機材ごとの ON / OFF とつまみの値（スイッチャーのループ `loop1`..`loop4` を含む）を持つ。
  配線と置き場所はシーンで変わらない。数は 1 以上で自由。名前と色（`blue` / `green` / `orange` / `red` / `gray`）を持つ。
  入出力の ON / OFF は「鳴らす・聴く」の操作なので、シーンに持たない（つまみは持つ）。
- **セットリスト**: パッチの id の並び（ライブごとの曲順）。いくつでも作れる。パッチが主で、セットリストはそれを並べるだけである。
  1 つのパッチを複数のセットリストに入れられ、同じセットリストに 2 回入れてもよい。外してもパッチは残る。
- オーディオインターフェースのバッファサイズは、パッチでなく全体の設定である。

動き:

- シーンを選んでいる間のつまみ・ON / OFF の変更は、今のシーンだけに入る。面板の「設定を全シーンに反映」（`scene_spread`）で、
  その機材の今の設定（つまみ・ON / OFF・スイッチャーのループ）を全シーンへ写す。
- 機材を足すと全シーンに同じ初期値で入り、消すと全シーンから消える。シーンを足すと、今のシーンを複製し、その複製を選ぶ。
- 同じパッチの中のシーンの切り替えは、つまみと ON / OFF の原子変数を書き換えるだけで行う（既存の 10ms のクロスフェードで混ざる。配線は組み直さない）。
- 別のパッチへの切り替えは、新しい部品を先に作ってから、配線の変更と同じ短い絞り（約 10ms）で差し替える。部品を作っている間も前のパッチは鳴り続ける。
  音声スレッドの番号の場所は、新旧 2 パッチ分（`SLOTS = MAX_NODES * 2`）を持つ。
  鳴っていた WAV の入力は、替えた先の同じ音源の入力を同じ位置から鳴らす。ブラウザで聴いている端末は、替えた先の最初のブラウザ出力を続けて聴く。
- ライブ中の位置（パッチ・シーン・開いているセットリストとその何番目か）はサーバーが持ち、全端末と MIDI で同じになる。
  - 前後のシーンは、パッチのシーンの並びの順に進む。端では止まり、次のパッチへは勝手に進まない。
  - 前後のパッチは、セットリストを開いていればその順に、開いていなければパッチの一覧の順に進む。パッチの最初のシーンから始まる。
  - パッチを替えた直後（新しいパッチでまだシーンを動かしていない間）に反対向きへパッチを替えると、替える前の位置（シーンを含む）へ戻る。
  - セットリストに入るのは、セットリストの中の項目を選んだとき（`goto_setlist`）だけである。パッチを選ぶと（`goto_patch`、別のパッチのシーンを選ぶのも同じ）、
    そのパッチが入っていてもセットリストを閉じる。1 つのパッチは複数のセットリストに入りうるので、どれの何番目かを決められないためである。

下書き（保存していない変更）:

- 保存の単位はパッチである。今のパッチの中身（機材・ケーブル・置き場所・つまみ・エフェクトの ON / OFF・シーンの追加 / 削除 / 名前 / 色 / 順番・パッチごとの割り当て）を
  変えると下書きになり、保存（`patch_save`）するまで保存した姿は変わらない。足元のスイッチで変えたつまみ・ON / OFF・タップテンポも同じである。
- 画面の保存ボタンは押すとすぐ保存する。破棄・別名保存の操作は置かない。変更を捨てたいときは、保存せずに別のパッチへ移る。
- 下書きのまま別のパッチへ移ると（画面・足元・パッチの削除のどれでも）、下書きを捨てる。足元から移るときに確認を出せないためである。
- 足元の短押しで別のパッチへ移り、長押しでその短押しを取り消して戻ったときは、捨てた下書きも戻す。
  短押しの ON / OFF・つまみ・タップテンポを長押しで取り消したときは、短押しで始まった下書きも消す。
- 確かめて断った操作（最後のシーンの削除・知らない色など）では、下書きを始めない。
- 次のものは下書きにせず、すぐ保存する。パッチ・セットリストの管理（作成・複製・名前・削除・曲順）、全パッチ共通の割り当てとスイッチ、
  入出力の port と WAV の音源、入出力の ON / OFF（WAV の再生など）、バッファサイズ。今のパッチのものは、保存した姿にも同じ変更を入れる。
- 下書きのあるパッチを複製すると、保存した姿を複製する。
- 別のパッチの部品を作る間は前の部品が鳴り続けるので、機材の一覧も前のまま置いておく。行き先は写しで用意し、部品ができてから同じロックの中で
  機材の一覧・保存した姿・部品・位置を差し替える（その間のメーターの読み出しやつまみの操作が、鳴っている部品と食い違わないように）。
- `patch_save` には画面で開いていたパッチを付け、今のパッチと違えば何もせずにエラーにする
  （足元で別のパッチへ移った直後に届いた保存で、移った先を保存しないように）。
- `patch_save` は、ファイルに書けなければ下書きのまま残してエラーにする（保存ボタンは押せるまま残る）。
- 保存したことも、移って捨てたことも、トーストなどでは知らせない。保存ボタンが押せなくなることで分かる。

保存: `--graph` / `VERTFX_GRAPH`（既定 `graph.json`）の拡張子を `.patches.json` に替えたファイル（既定 `graph.patches.json`）に、全体を 1 つの JSON で書く。

```jsonc
{
  "version": 3,                     // 知らない版は読まずにエラーにする（黙って捨てない）
  "buffer_size": 128,               // 省略可
  "next_id": 60,                    // id の番号は全体で重ならない（接頭辞は種類: p パッチ / s シーン / l セットリスト / n 機材 / c ケーブル / w スイッチ）
  "patches": [
    { "id": "p1", "name": "パッチ 1",
      "nodes": [ /* Graph の nodes と同じ。つまみと ON / OFF は今のシーンの写しで、正本は scenes */ ],
      "cables": [ /* Graph の cables と同じ */ ],
      "scenes": [ { "id": "s1", "name": "シーン 1", "color": "blue",
                    "nodes": { "n3": { "bypass": false, "params": { "gain": 0.5 } } } } ],
      "assigns": { "w3": { "short": { "do": "boost" } } },   // 全パッチ共通の割り当ての上書き（省略可）
      "sample": true }                                        // 開発者設定から足した見本（省略可。省略は false）
  ],
  "setlists": [ { "id": "l2", "name": "1/12 下北沢", "patches": ["p1", "p1"], "sample": true } ],  // sample は省略可
  "switches": [ /* 下の「MIDI と足元のスイッチ」を見る */ ],
  "position": { "patch": "p1", "scene": "s1", "setlist": "l2", "at": 1 },  // 保存したときの位置（setlist は null 可）
  "draft": { "id": "p1", /* patches と同じ形 */ }   // 今のパッチの下書き（省略可）。patches には保存した姿を置く
}
```

- `.patches.json` が無く、前の形式の `graph.json`（1 枚の配線）があれば、パッチ 1 つ・シーン 1 つとして読み込む。前の形式のファイルは書き換えない。
- 読めない・解釈できないファイルは、起動をエラーで止める（空から始めて上書きしない）。
- 位置が変わったときは、つまみと同じく 1 秒ごとにまとめて書く（画面を開いていなくても書く）。
- 下書きも同じファイルの `draft` に書くので、再起動しても下書きのまま残る。`draft` は `position.patch` のものだけを読み、ほかは捨てる。
  読み込んだ位置が無効で先頭のパッチを開いたときも、下書きのパッチからは移ったので下書きを捨てる。
- `draft` と `sample` は省略できる欄なので、版は 3 のままにする。前のバイナリへ戻したときは `draft` を読まずに保存した姿で起動し、次に書くときに下書きは消える
  （保存した姿は残る）。版を上げると、前のバイナリがファイルを読めずに起動できなくなるためである。

## MIDI と足元のスイッチ

- ALSA の rawmidi の入力（USB の機器と、Pisound の MIDI 端子）を全部開いて受ける。CC・PC・ノートを受け、チャンネルは見分けない。
  受けるのは専用のスレッド（`midi-in`）で、音声スレッドは MIDI を扱わない。抜けたら 2 秒ごとに探し直し、挿し直せば自動で開き直す。
- 受けた番号は `foot` のスレッドで、登録したスイッチ → 割り当て → 動作の順に処理する。
- スイッチは番号（`{ kind: "cc" | "pc" | "note", number }`）で見分け、数は決め打ちにしない。最初は CC 20〜23 の 4 つで、
  1 が短押し「前のシーン」・長押し「前のパッチ」、2 が「次のシーン」・「次のパッチ」、3 は空、4 は短押しが空・長押し「チューナー」である。
  画面の「スイッチを追加」を押してから 30 秒以内に踏むと、その番号をスイッチとして覚える（MIDI ラーン）。
- CC は 64 以上を踏んだ、64 未満を離したとみなす。ノートは強さによらず、ノートオンを踏んだ、ノートオフ（強さ 0 のノートオンを含む）を離したとする。PC は踏んだだけを送る。
- 短押しは踏んだ瞬間に効かせる（長押しの判定を待たない）。そのまま 0.5 秒踏み続けたら、短押しの結果を取り消して長押しを効かせる。
  長押しに何も割り当てていなければ、短押しのまま残す。離した信号が届いたことの無いスイッチ（PC だけを送る機器など）では短押しだけが効く。
- 割り当て（`do`）: `none` / `prev_scene` / `next_scene` / `prev_patch` / `next_patch` / `scene`（`scene`: シーンの id）/
  `node`（`node`: 機材の id、`param`: スイッチャーのループ `loop1`..`loop4`。無ければ機材の ON / OFF）/ `boost`（出力を +3 dB。もう一度で戻す）/ `tap`（タップテンポ）/ `tuner`（全画面チューナー）。
  `scene` と `node` はパッチの中を指すので、パッチごとの割り当てでだけ選べる。
- チューナー中は全端末に全画面で表示し、出力をミュートする（開閉時は 5ms のフェード）。エフェクトを通る前の入力音（ON のうち平滑化エネルギーが最も大きいもの）を音声スレッドの外（専用スレッド `tuner`）で解析し、クロマチック・A=440Hz 固定・7 弦の低 B（約 62Hz）から検出して `t: "tuner"` を配る。入力が切り替わったら解析中の波形を捨てて混ぜない。
  チューナー中はどのスイッチ（登録済みスイッチ、および未登録の PC・ノートと 0→127 の明確な CC 踏み）でも踏めば閉じ、その踏みでは本来の動作も長押しも起こさない（短押しでチューナーを開いた本人の長押しは従来の取り消しに従い、他のスイッチの押下中タイマーは取り消す）。画面のタップでも閉じる。開閉は保存せず、再起動すると閉じた状態に戻る。
- 割り当ては「全パッチ共通」（`switches[].short` / `long`）を基本とし、パッチごとの `assigns` で押し方ごとに上書きできる。
- タップテンポは、直近 4 間隔（2 秒より空いたらやり直す）の平均を、今のパッチの `delay` の `time` と DM-2 の `repeat_rate` に入れる。
  DM-2 の上限より長い拍は、半分ずつにして収める。
- ブーストは出力ノードのマスターに掛ける倍率（`AtomicF32`）で、パッチを替えても保つ。保存しない。
- 画面から踏む擬似スイッチ（CC 20〜23）は、開発者設定の「足元スイッチ（試用）」（`foot_demo`）がオンの間だけ帯として常に出す（ヘッダーの開閉ボタンは持たない）。
  `VERTFX_LIVE_DEMO=1`（`./scripts/dev.sh --live-demo`）の起動では、まだ選んだことが無ければオンにして保存する（一度選んだ後は、オフも含めて選んだ方に従う）。
  押す・離すは `midi_sim` で MIDI のメッセージそのものを送り、本物の機器と同じ経路（番号の受け取り → 割り当て → 動作）を通る。オフのときの `midi_sim` は捨てる。
- 見本（パッチ 4 つ・セットリスト 2 つ。同梱の WAV と IR、ブラウザ出力で鳴る）は、開発者設定の `sample_add` で新しい id を付けて足し、`sample_remove` で消す。
  見本には `sample: true` を付け、消すときはこれだけを消す。見本を複製したパッチは自分のものにする（`sample` を付けない）。
  `VERTFX_LIVE_DEMO=1` で保存ファイルが無いときは、見本だけで始める。

## 状態（サーバー → ブラウザ）

接続したとき、と全体が変わったときに `t: "state"` を送る。

```jsonc
{
  "t": "state",
  "catalog": {
    "genres": [ { "id": "io", "name": "入出力" }, { "id": "drive", "name": "歪み" }, { "id": "amp", "name": "アンプ" }, { "id": "cab", "name": "キャビネット" } ],
    "products": [
      { "id": "input", "genre": "io", "name": "入力", "subtitle": "…", "params": [ /* input_db */ ], "presets": [] },
      { "id": "output", "genre": "io", "name": "出力", "subtitle": "…", "params": [ /* master_db */ ], "presets": [] },
      {
        "id": "bd2",                 // add_node の kind に使う
        "genre": "drive",
        "name": "BD-2",
        "subtitle": "BOSS Blues Driver · WDF 回路モデル",
        "params": [ /* ParamSpec */ ],
        "presets": [ { "label": "C15 86nF（Phat）", "values": { "tone_cap_nf": 86 } } ],
        // 省略可能（resources/gear/*/gear.toml の設定がある場合だけ送る）
        "face_title": "Stella",      // 筐体に出す名前（既定は name）
        "knob_order": ["level", "gain", "tone"], // 筐体のつまみの並び（既定は params の順）
        "knob_layout": "tri",        // 筐体のつまみ配置（"tri": 逆三角形。既定は個数に応じた格子）
        "knob_ticks": "dots",        // つまみの目盛り（"none" | "dots" | "numbers"）
        "preview_size": [132, 236],  // 機材一覧の縮小に使う元の描画サイズ [幅, 高さ]
        "dk_solver": true,           // DK 法の未収束カウンタをデバッグバーに出すか
        "variants": ["clean.nam", "lead.nam"] // NAM パック（nampack:<id>）内の表示用ファイル名一覧
      }
      // "nam:<モデル名>", "nampack:<パック id>", "ir:<IR 名>", "reverb", "delay"
    ]
  },
  "graph": { /* Graph。下記。今開いているパッチの、今のシーンの値 */ },
  "live": { /* Live。下記 */ },
  "samples": [ { "id": 0, "name": "riff1", "duration": 16.8, … } ],
  "devices": [ { "id": "device:…", "label": "…", "inputs": 2, "outputs": 2 } ],  // 利用できるインターフェースの一覧。ALSA が 1 台を何度も並べても 1 台 1 つにまとめる（起動時と、デバイス未接続時の接続・再探索で更新する）
  "interface": "none",                 // 今開いているインターフェース（箱が選んだチャンネルから決まる）
  "interface_error": null,             // インターフェースを開けない・抜けた理由（問題なければ null または省略）
  "buffer_size": 128,                  // オーディオインターフェースのバッファサイズ（サンプル数。0 はデバイスの既定値）
  "audio": { "sample_rate": 48000, "channels": 1, "frame_samples": 480, "format": "s16le", "header_bytes": 4 }
}
```

ParamSpec:

```jsonc
{ "id": "gain", "label": "GAIN", "unit": "", "min": 0, "max": 1, "default": 0.5,
  "scale": "linear" | "log",
  "display": "dial" | "db" | "value" | "switch",   // dial: 0〜10 の目盛りで見せる / db: ±dB / value: 値と単位 / switch: ON(1)・OFF(0)
  "advanced": false,                    // true は「改造」など、普段は畳んでおく項目
  "ends": ["CLEAN", "LEAD"] }           // switch の 0 と 1 の名前。2 つから選ぶ切り替えだけに付く（無ければ label の ON / OFF）
```

Graph:

```jsonc
{
  "nodes": [
    { "id": "n1", "kind": "input",  "x": 40,  "y": 240, "bypass": true, "params": { "input_db": 0 },
      "port": "wav", "sample": "riff1" },          // sample は WAV の音源名（port が wav のとき使う）。WAV の入力は、起動時と port を wav に替えたときに OFF になる
    { "id": "n2", "kind": "output", "x": 420, "y": 240, "bypass": false, "params": { "master_db": 0 },
      "port": "browser" },
    { "id": "n3", "kind": "bd2", "x": 250, "y": 180, "bypass": false, "params": { "gain": 0.5, … },
      "missing": false }              // true: 製品が見つからない（NAM のファイルを消したなど）。無音を出す
  ],
  "cables": [
    { "id": "c4", "from": "n1", "to": "n3" },
    // 端子を選んだケーブル（空の端子は書かない）。スイッチャーの SEND・RETURN に使う
    { "id": "c5", "from": "n9", "from_port": "send1", "to": "n3" }
  ]
}
```

エフェクトの `port`・`sample` は空文字である。

Live:

```jsonc
{
  "patches": [ { "id": "p1", "name": "パッチ 1",
                 "scenes": [ { "id": "s1", "name": "シーン 1", "color": "blue" } ],
                 "nodes": [ { "id": "n3", "kind": "bd2" } ],          // ON / OFF を割り当てられる機材（入出力を除く）
                 "assigns": { "w3": { "long": { "do": "scene", "scene": "s1" } } } } ],
  "setlists": [ { "id": "l2", "name": "1/12 下北沢", "patches": ["p1"] } ],
  "switches": [ { "id": "w1", "trigger": { "kind": "cc", "number": 20 },
                  "short": { "do": "prev_scene" }, "long": { "do": "prev_patch" }, "releases": true } ],
  "position": { "patch": "p1", "scene": "s1", "setlist": null, "at": 0 },
  "draft": false,                    // 今のパッチに保存していない変更がある
  "boost": false,
  "tuner": false,                    // チューナーを全画面で表示して出力をミュートしている（保存しない）
  "learning": false,                 // 足すスイッチが踏まれるのを待っている
  "midi": { "unavailable_reason": null,
            "devices": [ { "name": "Pisound MIDI PS-1", "connected": true } ] },  // error は省略可
  "samples": false                   // 見本のパッチかセットリストが入っている
}
```

## 操作（ブラウザ → サーバー）

| 操作 | 送るもの | 返るもの（全クライアントへ） |
| :-- | :-- | :-- |
| ノードを置く | `{ t: "add_node", kind, x, y, link? }`（入出力は kind `input` / `output`。`link: { from?, from_port?, to?, to_port? }` を付けると置くのと同時にケーブルをつなぐ） | `{ t: "graph", graph }` |
| ノードを消す | `{ t: "remove_node", id }` | `{ t: "graph", graph }` |
| ノードを動かす（ドラッグを離したとき） | `{ t: "move_node", id, x, y }` | `{ t: "graph", graph }` |
| ケーブルを引く | `{ t: "connect", from, to, from_port?, to_port? }`（端子は省くと普通の出力・入力。スイッチャーは `send<n>`・`ret<n>`） | `{ t: "graph", graph }` |
| ケーブルを外す | `{ t: "disconnect", id }` | `{ t: "graph", graph }` |
| ケーブルをまとめて付け替える | `{ t: "rewire", remove, add }`（`remove`: 外すケーブルの id の配列、`add`: `[{ from, to, from_port?, to_port? }]`。外してからつなぐのを一度に行い、どれか 1 つでも不正なら何も変えない） | `{ t: "graph", graph }` |
| つまみ | `{ t: "node_param", id, param, v }` | `{ t: "node_param", id, param, v }`（範囲に丸めた値） |
| ON / OFF | `{ t: "node_bypass", id, on }`（on: true で OFF。エフェクトは素通し、入力は無音になり、WAV はその位置で止まる。インターフェースの出力は無音になる。ブラウザの出力とスイッチャーには無い（ブラウザの出力は、聴くかどうかを端末ごとに `listen` で切り替える。出力を `browser` に替えると ON に戻る）） | `{ t: "graph", graph }` |
| 入出力の port | `{ t: "node_port", id, port }`（入力: `wav` / `ch:<n>@<デバイス>`、出力: `browser` / `ch:<n>@<デバイス>`） | `{ t: "graph", graph }`（使うデバイスが変われば `{ t: "state", … }` も） |
| WAV の音源 | `{ t: "node_sample", id, sample }`（sample は samples の id） | `{ t: "graph", graph }` |
| WAV の再生位置 | `{ t: "seek", id, pos }`（秒） | 計測値に出る |
| 聴く | `{ t: "listen", on, out? }`（out はブラウザ出力のノード id。省くと最初のブラウザ出力） | — |
| バッファサイズ | `{ t: "set_buffer_size", size }`（サンプル数。0 はデバイスの既定値） | `{ t: "state", … }` |
| パッチ・シーン・セットリスト・スイッチ | `{ t: "live", op }`（下の表） | `{ t: "live", live, graph }` |
| 擬似スイッチ | `{ t: "midi_sim", bytes }`（MIDI のメッセージのバイト列。`VERTFX_LIVE_DEMO=1` のときだけ受ける） | 本物の MIDI と同じ |

`live` の `op`（`{ op: "…", … }`）:

| op | 中身 |
| :-- | :-- |
| `goto_patch` | `patch`。パッチの最初のシーンへ。そのパッチが入っていても、セットリストは閉じる |
| `goto_scene` | `scene`。別のパッチのシーンなら、`goto_patch` と同じくセットリストを閉じる |
| `goto_setlist` | `setlist`、`at`（0 始まり）。セットリストの `at` 番目のパッチの最初のシーンへ |
| `patch_add` | `name`、`from?`（複製元）、`setlist?`。`from` が無ければ今の入出力だけを置いたパッチ。`setlist` があればその末尾に足す。作成・複製時は演奏位置を保ち、明示的に選んだ時点で開く |
| `patch_rename` / `patch_remove` | `id`、`name` / `with_setlists`（セットリストに入っているパッチは、true のときだけ消してセットリストからも外す。最後のパッチは消せない） |
| `patch_save` | `patch`（画面で開いていたパッチ。今のパッチと違えばエラー）。今のパッチの下書きを保存する。書けなければ下書きのままエラー |
| `scene_add` | `patch`。今のシーン（他のパッチなら最後のシーン）の複製を足す。開いているパッチなら複製したシーンを選ぶ |
| `scene_update` / `scene_move` / `scene_remove` | `id`、`name?`・`color?` / `to` / —（最後のシーンは消せない。そのシーンへの割り当ても外す） |
| `scene_spread` | `node`。機材の今の設定（つまみ・ON / OFF・スイッチャーのループ）を、今のパッチの全シーンに写す |
| `setlist_add` / `setlist_rename` / `setlist_remove` | `name` / `id`・`name` / `id`（パッチは残す。開いていたら閉じる） |
| `setlist_push` / `setlist_move` / `setlist_drop` | `id`、`patch`（最後に足す） / `from`・`to`（開いている項目は動かしても同じ項目を指す） / `at`（外す。パッチは残す。今いる項目を外すと、パッチはそのままでセットリストを閉じる） |
| `switch_assign` | `id`、`press`（`short` / `long`）、`action?`、`patch?`。`patch` があればそのパッチだけの上書きで、`action` を省くと共通に戻す |
| `switch_remove` | `id` |
| `learn` | `on`。次に踏まれた番号をスイッチとして覚える（30 秒で諦める） |
| `sample_add` | なし。見本のパッチとセットリストを足す（演奏位置は変えない。もう入っていればエラー） |
| `sample_remove` | なし。見本のパッチとセットリストを消す。今のパッチが見本なら自分のパッチ（無ければ空のパッチを作る）へ移り、見本のセットリストを開いていれば閉じる。自分のセットリストからは見本のパッチを外し、今いる場所を詰める（見本が無ければエラー） |
| `tuner` | `open`（真偽値）。全画面チューナーを開閉する（保存しない） |

失敗したときは、送った端末へ `{ t: "error", message }` を返す（ループになるケーブル、2 台目のインターフェース、範囲外のチャンネル、開けないインターフェースなど）。

聴いている端末へは、選んだブラウザ出力の音だけを送る（バイナリ。形式は `audio` のとおり）。

足元のスイッチの信号が届くと、全端末へ `{ t: "midi_in", trigger, value }` を送る（MIDI の設定画面の「最後に届いた信号」に出す）。
パッチ・シーン・セットリスト・位置・割り当てが変わったとき（足元のスイッチで動いたときを含む）は、全端末へ `{ t: "live", live, graph }` を送る。
つまみ・配線などの操作で下書きが始まったときも、`live.draft` を知らせるために 1 回送る。

## 計測値（10Hz）

```jsonc
{
  "t": "status",
  "dsp_load": 0.31,           // 実時間に対する処理時間の比（直近 100ms の最大）
  "pipeline": {               // 補助コアの指定がなければ null
    "cpu": "3",               // 補助コアの指定値。主コアは audio_rt.cpus
    "main_load": 0.25,        // 主スレッドの処理時間（補助待ちを除く）の比
    "helper_load": 0.28,      // 補助スレッドの処理時間の比
    "wait_misses": 0,         // 補助待ちを含めて初めて締め切りを超えた回数
    "error": null,            // 起動失敗や応答停止により 1 コアで処理する場合はその理由
    "stalled": false          // 補助の応答が途絶え、1 コアで再開するまでの間は true
  },
  "amp_failures": 0,          // DK 法の回路モデルの未収束（直近 100ms）
  "input_underruns": 0,       // インターフェースの入力が足りなかったサンプル数（直近 100ms）
  "input_xruns": 0,           // 録音ストリームの xrun 通知回数（前回の計測からの増分）
  "output_xruns": 0,          // 再生ストリームの xrun 通知回数（前回の計測からの増分）
  "input_xruns_total": 0,     // 録音ストリームの xrun 通知回数（サービス起動からの累計）
  "output_xruns_total": 0,    // 再生ストリームの xrun 通知回数（サービス起動からの累計）
  "clients": 1,               // 聴いている端末の数
  "audio_rt": {               // 音声出力スレッドのリアルタイム優先度・コア固定の状態
    "state": "active",        // "pending" | "active" | "failed" | "unsupported"
    "thread": "device",       // "none" | "clock" | "device" | "fake" | "input"
    "policy_ok": true,
    "priority": 70,           // SCHED_FIFO 適用成功時の優先度（未適用・失敗時は null）
    "policy_error": null,     // 優先度変更に失敗した理由
    "affinity_configured": true,
    "affinity_ok": true,
    "affinity_error": null,   // コア固定に失敗した理由
    "cpus": "2"               // 指定した cpulist（未設定なら null）
  },
  "audio_input_rt": {         // 音声入力（録音）スレッドのリアルタイム優先度・コア固定の状態（形式は audio_rt と同じ）
    "state": "active",
    "thread": "input",
    "policy_ok": true,
    "priority": 71,
    "policy_error": null,
    "affinity_configured": true,
    "affinity_ok": true,
    "affinity_error": null,
    "cpus": "2"
  },
  "node_loads": { "n3": 0.07 },   // 各ノードの処理時間の比（直近 100ms の最大）。計算していないノードは載らない
  "node_meters": {
    "n1": { "peak_db": -12.0, "position": 3.2 },  // WAV の入力
    "n5": { "peak_db": -20.0 },                       // インターフェースの入力
    "n2": { "peak_db": -6.0, "limiter_db": -0.5 }     // 出力
  }
}
```

各負荷は処理するフレーム数を 48kHz で割った時間を 1 とし、配信間隔ごとの最大を取る。
2 コアの処理時間は重なる。全体の負荷は補助の完了待ちを含む `dsp_load` で確認する。
`wait_misses` はエンジンを作ってからの累計とする。補助待ちを除いても締め切りを超えた場合は含めない。

計測バーの「再生の途切れ」「録音の途切れ」は cpal の xrun 通知の累計である。
画面を閉じていても 100 ms ごとに増分を求め、通知があった区間は入出力別にまとめて警告を記録する。
累計はインターフェースやバッファサイズの変更をまたいで保持する。
「入力の不足」は前回の配信から録音用リングバッファで不足したフレーム数であり、xrun とは別に数える。

チューナー表示中（約 25Hz）:

```jsonc
{ "t": "tuner", "detected": true, "freq": 82.41, "note": "E", "octave": 2, "cents": 0.0 }
{ "t": "tuner", "detected": false }  // 音なし・未検出（切り替わり時に送る）
```

## NAM パックのアップロード（HTTP API）

TONE3000 等の ZIP ファイル（複数の `.nam` を含む）を手元で解凍せずアップロードし、1 ZIP を 1 台の機材（`nampack:<id>`、`genre: "amp"`）として追加する。展開先は `VERTFX_NAMS` 配下の `packs/<id>/` とし、各 `.nam` は `0000.nam` 等の連番フラット名で保存し、元の表示用ファイル名との対応は `manifest.json` に持つ。ファイル名からつまみ値は推定しない。

| メソッド・パス | 役割 | 返すもの |
| :-- | :-- | :-- |
| `POST /api/nam-packs?filename=<ZIP名>` | 生の ZIP バイト列（上限 64 MiB、`Content-Type: application/zip` または `application/x-zip-compressed`）を検証・展開して新しい NAM パックとして保存し、`state` を全クライアントへ配信する | `201 Created` `{ ok: true, pack: { id, kind, name, variant_count }, skipped: [{ label, reason }] }`（Content-Type 不一致は `415`、他の ZIP を追加中は `429`、検証エラーは `400`、上限超過は `Content-Length` あり・なしとも `413` で `{ error }` JSON を返す） |

- 選択中の `.nam` は `params.variant`（0 始まりの整数インデックス、`advanced: true`）に保存するため、パッチ・シーン・下書き・再起動後の復元がそのまま働く（`LIBRARY_VERSION` は変更しない）。
- 起動時やパッチ切替時に NAM パックのモデルを読み込めない場合、パッチ自体は開いたままにし、そのノードの JSON（`graph.nodes[]`）に永続化しない `dsp_error` を添えて画面へ知らせる。機材追加時や同じパッチ内のシーン切替時に読み込めない場合は、エラーを返して位置や選択を変更しない。
- 音声スレッドでは、切り替え時のみ 5ms の絞りの間に `Cmd::SwapDsp` で `Box<dyn NodeDsp>` を差し替え、旧 DSP は `Trash::Dsp` 経由で制御スレッドへ返して解放する。
- 起動時とパッチ切替時は現在のシーンで使うモデルだけ同期で読み込み、他のシーンのバリアントは切替後に専用スレッドで先読みする（上限はパックごとに 16 件）。

## Wi-Fi 設定（HTTP API・captive portal）

音声の制御とは独立して、設定画面の「Wi-Fi」から `src/wifi/` 経由で NetworkManager（`nmcli`）を操作する。

| メソッド・パス | 役割 | 返すもの |
| :-- | :-- | :-- |
| `GET /api/wifi` | 現在の接続状態・周辺ネットワーク一覧（AP 中は開始前キャッシュ含む）・保存済み一覧・直前の失敗理由を返す | `WifiState` JSON（NetworkManager が無い環境では `available: false` と理由） |
| `POST /api/wifi/ap` | 手動 AP を監視サービスに依頼する。要求本文は不要 | `{ ok: true, switching: true }`（依頼できない場合は 503 と `{ error }`） |
| `DELETE /api/wifi/ap` | 手動指定を取り消す。稼働中の手動 AP は監視が停止して保存先を再探索する。自動 AP と接続中の Wi-Fi は維持する | `{ ok: true }`（解除できない場合は 503 と `{ error }`） |
| `POST /api/wifi/scan` | 周辺の Wi-Fi を再スキャンして最新の `WifiState` を返す | `WifiState` JSON（非対応環境は HTTP 501 `{ error }`） |
| `POST /api/wifi/connect` | `{ ssid, password, hidden? }` を保存し、応答後（約 0.8 秒後）に AP を落としてその Wi-Fi へ切り替える | `{ ok: true, ssid, switching: true }`（検証エラーは 400、非対応環境は 501） |
| `POST /api/wifi/use` | `{ uuid }` で指定した保存済み Wi-Fi へ切り替える | `{ ok: true, ssid, switching: true }` |
| `DELETE /api/wifi/connections/{uuid}` | 保存済み Wi-Fi 設定を削除する（AP 用の `vertfx-ap` は削除不可） | `{ ok: true }` |
| `POST /api/wifi/error/dismiss` | 直前の接続失敗理由を消す | `{ ok: true }` |

`connect` のパスワードが空または省略された場合、同じ SSID の保存済みプロファイルがあれば UUID・認証情報・ステルス設定をそのまま使う。新規の場合だけ公開ネットワークとして保存する。`hidden` は新規作成時だけ適用する。「その他…」から新規に手入力するときは `true` を送る。保存済みならパスワードを更新しても `802-11-wireless.hidden` を変更しない。

クライアントへの切り替え処理中は `connect`・`use`・`ap` への新たな要求を HTTP 409 と `{ error }` で拒否する。先の要求が完了するまで接続先や保存済み設定を上書きしない。

切り替え要求の応答は受付を表す。画面は `GET /api/wifi` で結果を追う。

- `switching_to` はクライアント接続の処理中だけ対象 SSID、それ以外は `null` である。成功時は `mode: "client"` と `active_ssid`、失敗時は `last_error` の `ssid`・`reason`・`at`・`kind`（`"client"` または `"ap"`、省略時は `"client"`）を確認する。AP 復帰前に `mode: "disconnected"` を受け取っても、失敗理由と接続先の一覧を表示し続ける。
- AP 起動後は `mode: "ap"` となる。`ap_ssid` と `ap_passphrase`（公開の設定用パスフレーズ）を使い、Web 側で接続用 QR を生成する。AP 以外では両方とも `null` である。クライアントのパスワードは返さない。
- `manual_ap` は手動指定（`/run/vertfx-wifi/manual-ap`）の有無を示す。起動待ちや無線を利用できない間も指定を取り消せる。クライアントへの切り替え中は監視を休止し、成功時に手動指定を解除する。失敗時は指定を残して AP を再開する。AP 自体の起動失敗は接続失敗と別に記録する。未接続なら 30 秒後に再試行し、Wi-Fi に戻れたら失敗理由を残して手動指定を解除する。待機と自動解除は失敗した依頼だけに適用する。`POST /api/wifi/ap` を再度受け付けたら次の監視で起動を試みる。画面は `manual_ap: false` でも起動待ちを終える。AP の起動失敗だけがあるときは `kind: "ap"`・`reason` に原因詳細だけを返し、画面は「AP を起動できませんでした」を見出しにする。両方が失敗した場合は `kind: "client"` として接続先の `last_error.reason` に「AP を起動できませんでした: …」を連結して表示し、AP 起動後は接続失敗の理由だけを残す。

AP 動作中（`/run/vertfx-wifi/ap-active` が存在するとき）および各 OS の captive portal 判定パス（`/hotspot-detect.html`, `/generate_204` 等）へのリクエストは、`http://192.168.4.1:8787/?wifi=1` へ `302 Found`（`Cache-Control: no-store`）で転送し、画面は設定画面の「Wi-Fi」を最初から開く。

## システム更新・開発者設定・ホスト名・電源制御（HTTP API・WebSocket 通知）

設定画面の「ホスト名」「開発者設定」「ソフトウェア更新」「電源を切る」から `src/system/` 経由で、ホスト名変更・開発者設定・SSH 制御・OS（toplevel）更新・ロールバック確認・電源オフを行う。設定は `/var/lib/vertfx/system-settings.json` や `/var/lib/vertfx/hostname-state/hostname` 等に保存され、再起動・OTA 更新・ロールバック後も残る。

| メソッド・パス | 役割 | 返すもの |
| :-- | :-- | :-- |
| `GET /api/system` | 現在の commit・開発者設定・SSH 稼働状態・チャンネル一覧・更新進捗・自動ロールバック通知・電源オフ状態（`poweroff`）・ホスト名状態（`hostname`）を返す | `SystemState` JSON |
| `POST /api/system/settings` | `{ metrics?, ssh_enabled?, channel?, foot_demo? }` を更新して保存し、`ssh_enabled` は systemd の path ユニット経由で `sshd.service` に反映する | `SystemState` JSON（SSH 制御非対応環境で `ssh_enabled` を変えようとした場合は HTTP 501 `{ error }`） |
| `POST /api/system/hostname` | `{ hostname }` を検証（RFC 1123 ラベル: 英小文字・数字・ハイフン、1〜63 文字、先頭・末尾のハイフン不可、`.` 不可、`localhost` 不可）して保存し、root 権限の `vertfx-hostname-sync.service`（`vertfx system-hostname-sync`）でカーネルホスト名と `avahi-daemon` に反映する。擬似モード（`VERTFX_SYSTEM_FAKE=1`）時はメモリ上で更新する | `{ ok: true, system }`（非対応環境は 501、不正な名前は保存せず 400、反映失敗は黙って戻さず 500。500 時も最新状態を全クライアントへ配信する） |
| `POST /api/system/update/check` | 公開 Release API から `channel-master-*.json` / `channel-pr-<番号>-*.json` 一覧を取得して最新の版を返す | `SystemState` JSON（取得失敗時は HTTP 502 `{ error }`） |
| `POST /api/system/update/apply` | `{ channel, commit, toplevel }` の更新要求を書き出し、root 権限の `vertfx-update.service`（`/boot/firmware` 確認・署名付き取得・`switch-to-configuration boot`・再起動）を起動する | `{ ok: true, system }`（非対応環境は 501、実行中は 409） |
| `POST /api/system/rollback/dismiss` | 直前の自動ロールバック通知を消す | `{ ok: true, system }` |
| `POST /api/system/poweroff` | 電源オフ要求を書き出し、root 権限の `vertfx-poweroff.service`（`vertfx system-poweroff`）で状態を `shutting_down` にしたあと `systemctl poweroff` を実行する。擬似モード（`VERTFX_SYSTEM_FAKE=1`）時は数秒間 `shutting_down` にしたあと自動で `idle` へ戻す | `{ ok: true, system }`（非対応環境は 501、すでに終了処理中は 409） |

`SystemState.poweroff` は `{ available, unavailable_reason, state }`（`state` は `"idle"` または `"shutting_down"`）を持つ。
`SystemState.hostname` は `{ available, unavailable_reason, configured, active, error }`（既定の `configured` / `active` は `"vertfx"`）を持つ。

`/api/system/settings`・`/api/system/hostname`・`/api/system/update/check`・`/api/system/update/apply`・`/api/system/rollback/dismiss`・`/api/system/poweroff` が状態を変えたとき（および擬似モードでの自動遷移時）は、接続中の全クライアントへ WebSocket で `{ t: "system", system }` を配る。

アップデート中（`update.status.state` が `"running"` または `"rebooting"`）と電源オフ中（`poweroff.state === "shutting_down"`）は画面全体に最前面のブロッキングオーバーレイを出し、他の操作と Escape キーを遮断する（終了中は更新中より優先して表示する）。一度 `shutting_down` を受けたクライアントは接続が切れても「終了中…」を出し続け、再起動後の再接続で `poweroff.state === "idle"` を受けたら通常画面へ戻る。

## 作り

| 場所 | 役割 |
| :-- | :-- |
| `src/nodes/` | 部品（`NodeDsp`）と製品の一覧（カタログ。表示情報は `resources/gear/*/gear.toml` からルート `build.rs` が生成）。部品を作る `Resources::create` |
| `src/control/` | 配線の管理（制御スレッド）と `Engine`。操作の検査、処理の順番（`Topo`）の組み立て、保存 |
| `src/realtime/` | 配線を音声スレッドで回す（`rig.rs`）。入力（WAV の再生・インターフェース）・各エフェクト・出力（マスター・リミッター） |
| `src/audio_io/` | オーディオインターフェースの一覧と録音・再生、音を作る時計（サーバーの時計か、デバイスのコールバック） |
| `src/control/library.rs`・`live.rs`・`foot.rs` | パッチ・シーン・セットリストの保存形式と位置の動き、その適用（シーン・パッチの切り替え）、短押し・長押しの判定 |
| `src/midi/` | ALSA の MIDI 入力を受けるスレッド。番号と値だけを `foot` のスレッド（`src/server/foot.rs`）へ渡す |
| `src/wifi/` | NetworkManager（`nmcli`）による Wi-Fi 設定操作と監視（`vertfx wifi-watch`）。音声スレッドに関わらない |
| `src/system/` | ホスト名・開発者設定・SSH 制御・OTA 更新・自動ロールバック管理（`system-hostname-sync` / `system-ssh-sync` / `system-poweroff` / `ota-apply` / `ota-boot-guard`）。音声スレッドに関わらない |
| `web/src/` | キャンバス（@xyflow/react）、下のシーンのバー（`SceneBar`）・全画面の演奏画面（`Stage`）、パッチとセットリスト（`SetlistModal`）、@nuage/ui に取り込む予定の部品（`ui/`）、機材ブラウザ、つまみの面板、MIDI・Wi-Fi・アップデート・開発者設定画面 |

- 制御スレッドは部品を作り（回路モデルは 0.3 秒の空回しを含むので重い）、命令の列（rtrb の SPSC リングバッファ）で音声スレッドへ渡す。
  音声スレッドは差し替えるだけで、外したものはごみの列で返し、制御スレッドが解放する。
- つまみの値・ON/OFF・WAV の再生の操作は、ノードごとの原子変数で渡す（命令の列を通らない）。
- 処理の順番の差し替えを待つ間は、後ろの命令（ノードを外すなど）を取り出さない。順番が外したノードを指すことは無い。
- ブラウザ出力は、音声スレッドがノードごとのリングバッファへ書き、配る係（ブラウザの時計のときは同じスレッド、
  インターフェースのときは 10ms ごとに起きる別のスレッド）が 480 サンプルずつ取り出して配る。
- インターフェースを切り替えるとエンジンを作り直す。そのとき部品も今の配線から作り直す（音の状態は引き継がない）。
- インターフェースは 48kHz で開く。開けないデバイスは使えない（サンプリング周波数の変換はしない）。
  入力は全チャンネルを録り、入力ノードが自分のチャンネルを取り出す。
  入力と出力の時計のずれで遅れが伸びないよう、たまりすぎたら古い分を捨てる。足りなければ無音で埋めて数える。
- つまみの変更は 1 秒ごとにまとめてファイルに書く。それ以外の変更はすぐ書く。
- 一覧に出るのは、出力を持つデバイスである（起動時と、デバイスを開いていない状態で画面が接続・再取得したとき、および配線が使うデバイスを開けずに待っている間に `/proc/asound` のカード・PCM の構成が変わったとき（と変化後の数回）や `/proc/asound` が無い環境で数秒ごとに取り直して更新する。開いている間は再列挙しない。既に一覧にある機器が開けなかった場合は再列挙せず開き直しだけを試す）。
  入力のチャンネル数は、同じ id の入力デバイスから取り、開くときにその録音も始める。
  開いていたデバイスが抜けてストリームがエラーになったときは、自動で `none` に戻して一覧を取り直し、見つけ次第開き直す。

## 確かめたこと

- 音声スレッドの処理が、配線・つまみ・ON/OFF・ノードの追加と削除・再生の操作・port の切り替えを挟んでもヒープを確保しない。
  WAV とインターフェースの入力、ブラウザとインターフェースの出力を同時に使う配線で確かめた（`tests/no_alloc.rs`）。
- ケーブルどおりに音が流れる（直結・並列で足す・バイパス・削除・マスター）。2 つの入力を 1 つの出力で足し、別の出力へも分けられる。
  入力ごとに止められる。インターフェースの入力 2 から出力 1 へ流れ、出力 2 は無音のまま。録音が足りなければ数える。
  ループ・重複・自分自身・出力から出す・入力へ入れるケーブルを断る。保存して読み直すと同じ配線になる（`tests/graph.rs`）。
- WebSocket で入力と出力を 2 つずつ置き、聴く出力を切り替えるとその出力の音だけが届くこと、片方の入力だけ止められることを確かめた。
- シーン・パッチ・ブーストの切り替えで音が変わり、パッチを替えても音声スレッドがヒープを確保しない（`tests/live.rs`・`tests/no_alloc.rs`）。
  前の形式の `graph.json` を 1 パッチとして読み、そのファイルを書き換えない。読めないファイルでは起動を止める。
  画面で作ったパッチ・シーン・セットリスト・割り当てが再起動後も残る。位置の動き（端で止まる・パッチを戻すと元の位置・長押しの取り消し・セットリストの編集で位置を保つ）と、割り当ての解決を確かめた。
- MIDI の実機（USB・Pisound）と、Pi 5 でのパッチの切り替えの負荷は未確認である。
- 画面を iPad の横向き（1180×820）と iPhone（390×844）の大きさで撮って確かめた（実機では未確認）。
- インターフェースの実機（USB）では未確認である（atelier には ALSA の null デバイスしか無い）。
