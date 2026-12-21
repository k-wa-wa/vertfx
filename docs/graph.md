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
  - エフェクト: カタログの製品（BD-2、NAM の各モデル、回路モデル Deluxe、IR の各キャビ、簡易 EQ）を置いたもの。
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
- 配線・置き場所・つまみの値・入出力の port と WAV の音源は、サーバーのファイル（既定 `graph.json`。`--graph` / `VERTFX_GRAPH`）に保存する。
  起動時に読み込み、箱が使っているデバイスを開く。
- 最初（ファイルが無いとき）は、WAV の入力 1 つとブラウザの出力 1 つが置かれ、つながっていない。

## パッチ・セットリスト・ライブ

上部のパッチ名とシーン名から切り替え一覧を開き、「セットリストを編集」で曲順とパッチを編集する。
「ライブ」は演奏専用の全画面である。流れの中のシーンをタップして移り、右上のボタンを長押しして閉じる。
`VERTFX_LIVE_DEMO=1`（`./scripts/dev.sh --live-demo`）では画面の足元スイッチを使える。
保存ファイルが無いときだけ同梱 WAV とブラウザ出力をつないだ 2 パッチ・3 曲で始める。ライブを開く操作でブラウザの試聴も始める。

### 保存と切り替え

- `graph.json` のルートに `patches`、`setlists`（曲配列の配列。先頭を使用）、`position`、次の id `next`、共通の `bindings`、`buffer_size` を保存する。旧形式の `nodes` と `cables` は最初のパッチとシーンに取り込み、次の保存で新形式にする。読み取りや解釈に失敗したら起動を止める。
- 旧形式を初めて保存するときは、移行前の内容を同じ場所の `graph.json.legacy`（既存なら `.legacy.1`、`.legacy.2` の順）に控える。控えを作れなければ元のファイルを上書きしない。旧版へ戻すにはサーバーを止め、新形式のファイルを別名で保管し、今回の控えを元のパスにコピーして旧版を起動する。移行後の編集は控えには含まれない。
- サーバーでは保存専用のスレッドが 100ms ごとに変更をまとめて書き込む。書き込みに失敗すると全端末に `graph.live.save_failed: true` を送り、変更はメモリに残す。次の編集または「再保存」操作で保存に成功すると通知が消える。再起動前に保存を確認する。
- パッチごとに `graph`（位置・配線・端子・入出力の ON/OFF・音源を含む）、`scenes` と MIDI の `overrides` を持つ。インターフェースは全パッチの端子が指定する 1 台を開き続ける。通常起動時には従来どおり WAV 入力を OFF にし、見本では保存した再生状態を使う。
- シーンの `values` はノード id ごとの `bypass` と `params`（ループの ON/OFF を含む）である。入出力は音量などの `params` だけを持ち、以前の形式でシーンに残る入出力の `bypass` は使わない。追加した機材は全シーンで同じ初期値にし、削除時は全シーンから外す。シーン追加時は現在の値を複製する。全シーンへの反映は現在の値で他のシーンを上書きする。
- 曲は `{id, name, patch, flow}` で、同じシーン id を何度でも `flow` に入れられる。位置は `{patch, scene, song, step}` で、`step` は 0 から始まる。曲を選んでいないときは `song: null` でパッチのシーン順に進む。流れの端では止まる。曲変更は先頭から開始し、シーンを動かす前に元の曲に戻ると変更前の位置に戻す。
- 制御側がシーンの値を既存の原子変数に書き、音声側では通常のクロスフェードを使う。パッチ変更は新しい部品と処理順を用意し、`Cmd::Patch` を送る。出力を絞りきったときにまとめて差し替え、旧部品を制御側へ返す。入力 id と WAV 音源が一致すればその時点の再生位置を引き継ぐ。出力 id が一致すればブラウザのリングバッファを引き継ぎ、旧パッチを絞る間の音も配る。音声処理を休止中は絞りを待たずに差し替える。

### MIDI と WebSocket

`graph.live` に `position`、`patches`（各シーンの id・名前・色）、`songs`、`bindings`、現在のパッチの `overrides`、`devices`（MIDI の接続状態）、`learning`、`boost`、`demo`、`save_failed` を載せる。
操作はサーバーで順に処理し、変更後の配線と演奏位置を同じ `graph` イベントで全端末へ送る。音の試聴だけは端末ごとに選ぶ。

`{t:"live", patch:1, edit:{op:"step", song:1, index:2}}` で曲 1 の 3 番目に移る。`patch` は操作時に選んでいたパッチの id である。
引数は `web/src/api.ts` の `Edit` に対応する。

| 操作対象 | edit.op |
| :-- | :-- |
| パッチ | `select_patch`、`new_patch`、`copy_patch`、`rename_patch`、`delete_patch`（使用中は `confirmed: true` で曲も削除） |
| シーン | `select_scene`、`new_scene`、`rename_scene`、`color`、`move_scene`、`delete_scene`、`all_scenes` |
| 曲と流れ | `select_song`、`new_song`、`rename_song`、`move_song`、`delete_song`、`song_patch`、`step`、`add_step`、`move_step`、`delete_step` |
| MIDI | `learn`（`on` で次の押下を登録）、`bind`、`unbind`（`local` が真ならパッチ専用） |

MIDI ラーンは開始した端末の操作で解除する。設定画面を離れたとき、開始端末が切断したとき、または 30 秒経過したときも待機を解除する。
Linux では専用スレッドで ALSA シーケンサーのハードウェア入力を 3 秒ごとに探索し、全チャンネルの CC・PC・ノートを受け取る。
デモの `{t:"foot", number:21, down:true}` は同じ CC の処理を通り、離すときは `down:false` とする。
割り当ては `{key:{kind:"cc",number:21},short:"next_scene",long:"next_song",short_only:false}` の形である。
`kind` は `cc`、`pc`、`note` で、番号は 0〜127。CC の 0 とノートオフ（ベロシティ 0 を含む）は解放を表す。
PC は短押し専用である。解放を送らない CC・ノートでは短押し専用を選ぶ。
押下・解放とタップ間隔は受信時刻で判定する。押した時点で短押しを適用し、長押しの割り当てがあり 500ms 続いたら短押しを取り消して長押しを適用する。
CC 20・21 は前後のシーンと曲、22・23 は空である。見本では 22 が出力ブースト（リミッター前に +3 dB）、23 がタップテンポ（20〜2000ms の間隔を `delay.time` へ反映）である。
パッチ専用の割り当てを優先し、特定シーンへの移動と機材の切り替えはパッチ専用に限る。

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
        "dk_solver": true            // DK 法の未収束カウンタをデバッグバーに出すか
      }
      // "nam:<モデル名>", "deluxe", "ir:<IR 名>", "cab_eq", "reverb", "delay"
    ]
  },
  "graph": { /* Graph。下記 */ },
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
  "advanced": false }                   // true は「改造」など、普段は畳んでおく項目
```

Graph:

```jsonc
{
  "live": { /* 演奏位置・曲・パッチ・MIDI。上記 */ },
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

## 操作（ブラウザ → サーバー）

下表のノード・配線・つまみ・入出力の操作には、操作開始時の `target: { patch, scene }` を必ず加える。
別端末や MIDI が切り替えた後に届いた操作や対象のない操作は反映せず、最新の配線を配信して送信元にエラーを返す。
たとえば `{ "t": "node_bypass", "id": "n3", "on": true, "target": { "patch": 1, "scene": 2 } }` である。

| 操作 | 送るもの | 返るもの（全クライアントへ） |
| :-- | :-- | :-- |
| 再保存 | `{ t: "retry_save" }` | 保存失敗または復旧時に `{ t: "graph", graph }` |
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

失敗したときは、送った端末へ `{ t: "error", message }` を返す（ループになるケーブル、2 台目のインターフェース、範囲外のチャンネル、開けないインターフェースなど）。

聴いている端末へは、選んだブラウザ出力の音だけを送る（バイナリ。形式は `audio` のとおり）。

## 計測値（10Hz）

```jsonc
{
  "t": "status",
  "dsp_load": 0.31,           // 実時間に対する処理時間の比（直近 100ms の最大）
  "amp_failures": 0,          // 回路モデルのアンプの未収束（直近 100ms）
  "input_underruns": 0,       // インターフェースの入力が足りなかったサンプル数（直近 100ms）
  "clients": 1,               // 聴いている端末の数
  "node_loads": { "n3": 0.07 },   // 各ノードの処理時間の比（直近 100ms の最大）。計算していないノードは載らない
  "node_meters": {
    "n1": { "peak_db": -12.0, "position": 3.2 },  // WAV の入力
    "n5": { "peak_db": -20.0 },                       // インターフェースの入力
    "n2": { "peak_db": -6.0, "limiter_db": -0.5 }     // 出力
  }
}
```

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

## システム更新・開発者設定・電源制御（HTTP API・WebSocket 通知）

設定画面の「開発者設定」「ソフトウェア更新」「電源を切る」から `src/system/` 経由で、開発者設定・SSH 制御・OS（toplevel）更新・ロールバック確認・電源オフを行う。設定は `/var/lib/vertfx/system-settings.json` 等に保存され、再起動後も残る。

| メソッド・パス | 役割 | 返すもの |
| :-- | :-- | :-- |
| `GET /api/system` | 現在の commit・開発者設定・SSH 稼働状態・チャンネル一覧・更新進捗・自動ロールバック通知・電源オフ状態（`poweroff`）を返す | `SystemState` JSON |
| `POST /api/system/settings` | `{ metrics?, ssh_enabled?, channel? }` を更新して保存し、`ssh_enabled` は systemd の path ユニット経由で `sshd.service` に反映する | `SystemState` JSON（SSH 制御非対応環境で `ssh_enabled` を変えようとした場合は HTTP 501 `{ error }`） |
| `POST /api/system/update/check` | 公開 Release API から `channel-master-*.json` / `channel-pr-<番号>-*.json` 一覧を取得して最新の版を返す | `SystemState` JSON（取得失敗時は HTTP 502 `{ error }`） |
| `POST /api/system/update/apply` | `{ channel, commit, toplevel }` の更新要求を書き出し、root 権限の `vertfx-update.service`（`/boot/firmware` 確認・署名付き取得・`switch-to-configuration boot`・再起動）を起動する | `{ ok: true, system }`（非対応環境は 501、実行中は 409） |
| `POST /api/system/rollback/dismiss` | 直前の自動ロールバック通知を消す | `{ ok: true, system }` |
| `POST /api/system/poweroff` | 電源オフ要求を書き出し、root 権限の `vertfx-poweroff.service`（`vertfx system-poweroff`）で状態を `shutting_down` にしたあと `systemctl poweroff` を実行する。擬似モード（`VERTFX_SYSTEM_FAKE=1`）時は数秒間 `shutting_down` にしたあと自動で `idle` へ戻す | `{ ok: true, system }`（非対応環境は 501、すでに終了処理中は 409） |

`SystemState.poweroff` は `{ available, unavailable_reason, state }`（`state` は `"idle"` または `"shutting_down"`）を持つ。

`/api/system/settings`・`/api/system/update/check`・`/api/system/update/apply`・`/api/system/rollback/dismiss`・`/api/system/poweroff` が状態を変えたとき（および擬似モードでの自動遷移時）は、接続中の全クライアントへ WebSocket で `{ t: "system", system }` を配る。

アップデート中（`update.status.state` が `"running"` または `"rebooting"`）と電源オフ中（`poweroff.state === "shutting_down"`）は画面全体に最前面のブロッキングオーバーレイを出し、他の操作と Escape キーを遮断する（終了中は更新中より優先して表示する）。一度 `shutting_down` を受けたクライアントは接続が切れても「終了中…」を出し続け、再起動後の再接続で `poweroff.state === "idle"` を受けたら通常画面へ戻る。

## 作り

| 場所 | 役割 |
| :-- | :-- |
| `src/nodes/` | 部品（`NodeDsp`）と製品の一覧（カタログ。表示情報は `resources/gear/*/gear.toml` からルート `build.rs` が生成）。部品を作る `Resources::create` |
| `src/control/` | 配線の管理（制御スレッド）と `Engine`。操作の検査、処理の順番（`Topo`）の組み立て、保存 |
| `src/realtime/` | 配線を音声スレッドで回す（`rig.rs`）。入力（WAV の再生・インターフェース）・各エフェクト・出力（マスター・リミッター） |
| `src/audio_io/` | オーディオインターフェースの一覧と録音・再生、音を作る時計（サーバーの時計か、デバイスのコールバック） |
| `src/wifi/` | NetworkManager（`nmcli`）による Wi-Fi 設定操作と監視（`vertfx wifi-watch`）。音声スレッドに関わらない |
| `src/system/` | 開発者設定・SSH 制御・OTA 更新・自動ロールバック管理（`system-ssh-sync` / `ota-apply` / `ota-boot-guard`）。音声スレッドに関わらない |
| `web/src/` | キャンバス（@xyflow/react）、機材ブラウザ、つまみの面板、Wi-Fi・アップデート・開発者設定画面 |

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
- 一覧に出るのは、出力を持つデバイスである（起動時と、デバイスを開いていない状態で画面が接続・再取得したとき、および配線が使うデバイスを開けずに待っている間に数秒ごとで取り直して更新する。開いている間は再列挙しない）。
  入力のチャンネル数は、同じ id の入力デバイスから取り、開くときにその録音も始める。
  開いていたデバイスが抜けてストリームがエラーになったときは、自動で `none` に戻して一覧を取り直し、見つけ次第開き直す。

## 確かめたこと

- 音声スレッドの処理が、配線・つまみ・ON/OFF・ノードの追加と削除・再生の操作・port の切り替えを挟んでもヒープを確保しない。
  WAV とインターフェースの入力、ブラウザとインターフェースの出力を同時に使う配線で確かめた（`tests/no_alloc.rs`）。
- ケーブルどおりに音が流れる（直結・並列で足す・バイパス・削除・マスター）。2 つの入力を 1 つの出力で足し、別の出力へも分けられる。
  入力ごとに止められる。インターフェースの入力 2 から出力 1 へ流れ、出力 2 は無音のまま。録音が足りなければ数える。
  ループ・重複・自分自身・出力から出す・入力へ入れるケーブルを断る。保存して読み直すと同じ配線になる（`tests/graph.rs`）。
- WebSocket で入力と出力を 2 つずつ置き、聴く出力を切り替えるとその出力の音だけが届くこと、片方の入力だけ止められることを確かめた。
- 画面を iPad の横向き（1180×820）と iPhone（390×844）の大きさで撮って確かめた（実機では未確認）。
- インターフェースの実機（USB）では未確認である（atelier には ALSA の null デバイスしか無い）。
