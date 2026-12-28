import assert from "node:assert/strict";
import { test } from "node:test";
import {
  createStatusStore,
  sameLooperMeter,
  sameNodeStatusSlice,
  sameTopBarStatus,
  selectNodeStatus,
} from "./statusSelectors.ts";

function makeGraph(nodes = [{ id: "out1", kind: "output" }, { id: "fx1", kind: "ts808" }]) {
  return { nodes, cables: [] };
}

function makeStatus(overrides = {}) {
  return {
    dsp_load: 0.25,
    pipeline: {
      cpu: 3,
      main_load: 0.4,
      helper_load: 0.35,
      wait_misses: 0,
      error: null,
      stalled: false,
    },
    amp_failures: 0,
    input_underruns: 0,
    input_xruns: 0,
    input_xruns_total: 0,
    output_xruns: 0,
    output_xruns_total: 0,
    node_loads: { fx1: 0.12 },
    node_meters: {
      in1: { peak_db: -48.0 },
      out1: { peak_db: -42.0, limiter_db: 0 },
    },
    clients: 0,
    audio_rt: {
      state: "active",
      priority: 70,
      policy_ok: true,
      affinity_configured: true,
      affinity_ok: true,
      policy_error: null,
      affinity_error: null,
      cpus: "2",
    },
    audio_input_rt: {
      state: "active",
      priority: 70,
      policy_ok: true,
      affinity_configured: true,
      affinity_ok: true,
      policy_error: null,
      affinity_error: null,
      cpus: "2",
    },
    ...overrides,
  };
}

function makeLooperMeter(overrides = {}) {
  return {
    phase: "stopped",
    loop_len: 4.0,
    position: 0.0,
    rec_first_elapsed: 0.0,
    rec_first_window: 8.0,
    selected: 1,
    rec_pending: false,
    rec_pending_number: 0,
    memory_full: false,
    tracks: [
      { id: 1, number: 1, muted: false, pending_mute: false, selected: true, state: "stopped" },
    ],
    ...overrides,
  };
}

test("createStatusStore は購読者へ通知し、解除後は通知しない", () => {
  const store = createStatusStore();
  assert.equal(store.get(), null);
  let calls = 0;
  const unsub = store.subscribe(() => {
    calls += 1;
  });
  const s1 = makeStatus();
  store.set(s1);
  assert.equal(store.get(), s1);
  assert.equal(calls, 1);

  unsub();
  store.set(makeStatus({ dsp_load: 0.5 }));
  assert.equal(calls, 1);
});

test("sameTopBarStatus は無変化と非表示項目だけの変化を無視する", () => {
  const g = makeGraph();
  const a = makeStatus();
  const b = makeStatus({
    node_loads: { fx1: 0.99 },
    clients: 3,
    input_xruns: 1,
    output_xruns: 2,
    node_meters: {
      in1: { peak_db: -10.0 },
      out1: { peak_db: -3.0, limiter_db: 0 },
    },
  });
  assert.equal(sameTopBarStatus(a, b, g, true), true);
  assert.equal(sameTopBarStatus(a, b, g, false), true);
});

test("sameTopBarStatus は main_load / helper_load の 80% 警告境界を検出する", () => {
  const g = makeGraph();

  // 0.796 と 0.804 はどちらも round(x * 100) === 80 だが、>= 0.8 の警告判定が異なる
  const mainBelow = makeStatus({ pipeline: { ...makeStatus().pipeline, main_load: 0.796 } });
  const mainAbove = makeStatus({ pipeline: { ...makeStatus().pipeline, main_load: 0.804 } });
  assert.equal(sameTopBarStatus(mainBelow, mainAbove, g, true), false);
  assert.equal(sameTopBarStatus(mainAbove, mainBelow, g, true), false);

  // 同じ警告側で丸め後の % も同じなら再描画しない
  const mainBelow2 = makeStatus({ pipeline: { ...makeStatus().pipeline, main_load: 0.797 } });
  const mainAbove2 = makeStatus({ pipeline: { ...makeStatus().pipeline, main_load: 0.801 } });
  assert.equal(sameTopBarStatus(mainBelow, mainBelow2, g, true), true);
  assert.equal(sameTopBarStatus(mainAbove, mainAbove2, g, true), true);

  // helper_load も同様
  const helperBelow = makeStatus({ pipeline: { ...makeStatus().pipeline, helper_load: 0.796 } });
  const helperAbove = makeStatus({ pipeline: { ...makeStatus().pipeline, helper_load: 0.804 } });
  assert.equal(sameTopBarStatus(helperBelow, helperAbove, g, true), false);
  assert.equal(sameTopBarStatus(helperAbove, helperBelow, g, true), false);
});

test("sameTopBarStatus は未知のトップレベル項目（thermal 等）の変化を debug の有無によらず検出する", () => {
  const g = makeGraph();
  const base = makeStatus();
  const withThermal = makeStatus({ thermal: { cpu_c: 65, throttled: false } });
  const hotter = makeStatus({ thermal: { cpu_c: 72, throttled: false } });
  const throttled = makeStatus({ thermal: { cpu_c: 72, throttled: true } });

  // 追加・削除・値変化のすべてで再描画する側に倒す
  for (const debug of [false, true]) {
    assert.equal(sameTopBarStatus(base, withThermal, g, debug), false);
    assert.equal(sameTopBarStatus(withThermal, base, g, debug), false);
    assert.equal(sameTopBarStatus(withThermal, hotter, g, debug), false);
    assert.equal(sameTopBarStatus(hotter, throttled, g, debug), false);
    // 未知項目が同じ値なら再描画しない
    assert.equal(
      sameTopBarStatus(hotter, makeStatus({ thermal: { cpu_c: 72, throttled: false } }), g, debug),
      true,
    );
  }
});

test("sameTopBarStatus は graph だけの変更（出力ノード追加による limiter 対象変化）と debug OFF->ON を扱う", () => {
  const g1 = makeGraph([{ id: "out1", kind: "output" }]);
  const g2 = makeGraph([{ id: "out1", kind: "output" }, { id: "out2", kind: "output" }]);
  const s = makeStatus({
    node_meters: {
      out1: { peak_db: -10, limiter_db: 0 },
      out2: { peak_db: -1, limiter_db: -2.4 },
    },
  });
  const sSame = makeStatus({
    node_meters: {
      out1: { peak_db: -10, limiter_db: 0 },
      out2: { peak_db: -1, limiter_db: 0 },
    },
  });
  assert.equal(sameTopBarStatus(s, sSame, g1, true), true);
  assert.equal(sameTopBarStatus(s, sSame, g2, true), false);

  // debug=false の間は正常なら null と同じ扱い、異常や debug=true への遷移では更新される
  assert.equal(sameTopBarStatus(null, makeStatus(), g1, false), true);
  assert.equal(sameTopBarStatus(null, makeStatus(), g1, true), false);
  assert.equal(
    sameTopBarStatus(null, makeStatus({ pipeline: { ...makeStatus().pipeline, stalled: true } }), g1, false),
    false,
  );
});

test("selectNodeStatus と sameNodeStatusSlice は debug 切替・30% 警告境界・無音揺れを正しく判定する", () => {
  const sOff = makeStatus({ node_loads: { fx1: 0.161 } });
  const sOff2 = makeStatus({ node_loads: { fx1: 0.45 } });
  const fxOff1 = selectNodeStatus(sOff, "fx1", true, false);
  const fxOff2 = selectNodeStatus(sOff2, "fx1", true, false);
  assert.equal(fxOff1.loadText, "—");
  assert.equal(sameNodeStatusSlice(fxOff1, fxOff2), true);

  // debug OFF -> ON で負荷文字列へ切り替わる
  const fxOn = selectNodeStatus(sOff, "fx1", true, true);
  assert.equal(fxOn.loadText, "16%");
  assert.equal(sameNodeStatusSlice(fxOff1, fxOn), false);

  // 同じ表示文字列・同じ警告側なら再描画しない
  const fxOnSame = selectNodeStatus(makeStatus({ node_loads: { fx1: 0.164 } }), "fx1", true, true);
  assert.equal(sameNodeStatusSlice(fxOn, fxOnSame), true);

  // 30% の警告境界（0.296 -> 0.304 はどちらも 30% だが loadWarn が変わる）
  const fxWarnOff = selectNodeStatus(makeStatus({ node_loads: { fx1: 0.296 } }), "fx1", true, true);
  const fxWarnOn = selectNodeStatus(makeStatus({ node_loads: { fx1: 0.304 } }), "fx1", true, true);
  assert.equal(fxWarnOff.loadText, "30%");
  assert.equal(fxWarnOn.loadText, "30%");
  assert.equal(sameNodeStatusSlice(fxWarnOff, fxWarnOn), false);

  // 入出力ノード: 無音 (-65 / -72) でバー 0%・表示 "-∞" 同士なら同じ、limiter 境界は別
  const in1 = selectNodeStatus(makeStatus({ node_meters: { in1: { peak_db: -65 } } }), "in1", false, false);
  const in2 = selectNodeStatus(makeStatus({ node_meters: { in1: { peak_db: -72 } } }), "in1", false, false);
  // peakText は "-65.0" と "-72.0" で異なるので変化として扱う
  assert.equal(sameNodeStatusSlice(in1, in2), false);

  const inInf1 = selectNodeStatus(makeStatus({ node_meters: { in1: { peak_db: -95 } } }), "in1", false, false);
  const inInf2 = selectNodeStatus(makeStatus({ node_meters: { in1: { peak_db: -120 } } }), "in1", false, false);
  assert.equal(sameNodeStatusSlice(inInf1, inInf2), true);

  const outLimOff = selectNodeStatus(
    makeStatus({ node_meters: { out1: { peak_db: -42, limiter_db: -0.09 } } }),
    "out1",
    false,
    false,
  );
  const outLimOn = selectNodeStatus(
    makeStatus({ node_meters: { out1: { peak_db: -42, limiter_db: -0.11 } } }),
    "out1",
    false,
    false,
  );
  assert.equal(sameNodeStatusSlice(outLimOff, outLimOn), false);
});

test("sameLooperMeter は停止中の同値オブジェクトで再描画せず、状態変化を検出する", () => {
  const a = makeLooperMeter();
  const b = makeLooperMeter();
  assert.notEqual(a, b);
  assert.equal(sameLooperMeter(a, b), true);
  assert.equal(sameLooperMeter(undefined, undefined), true);
  assert.equal(sameLooperMeter(a, undefined), false);

  assert.equal(sameLooperMeter(a, makeLooperMeter({ position: 0.1 })), false);
  assert.equal(sameLooperMeter(a, makeLooperMeter({ phase: "playing" })), false);
  assert.equal(sameLooperMeter(a, makeLooperMeter({ rec_pending: true })), false);
  assert.equal(
    sameLooperMeter(
      a,
      makeLooperMeter({
        tracks: [{ ...a.tracks[0], muted: true }],
      }),
    ),
    false,
  );
});
