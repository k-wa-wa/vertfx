import assert from "node:assert/strict";
import { test } from "node:test";
import { describeThermal } from "./thermal.ts";

test("describeThermal は通常・制限中・過去発生を区別する", () => {
  assert.deepEqual(
    describeThermal({ temp_c: 52.34, throttled: false, throttled_occurred: false }),
    { tempText: "52.3", tone: "neutral", throttled: false, occurred: false },
  );
  assert.deepEqual(
    describeThermal({ temp_c: 81.2, throttled: true, throttled_occurred: true }),
    { tempText: "81.2", tone: "warn", throttled: true, occurred: true },
  );
  // 過去に制限があったが今は解除されている場合、色は通常で occurred だけ true にする
  assert.deepEqual(
    describeThermal({ temp_c: 64.0, throttled: false, throttled_occurred: true }),
    { tempText: "64.0", tone: "neutral", throttled: false, occurred: true },
  );
  // vcio を読めない環境では制限状態を付けず、温度だけ通常表示にする
  assert.deepEqual(
    describeThermal({ temp_c: 48.5, throttled: null, throttled_occurred: null }),
    { tempText: "48.5", tone: "neutral", throttled: false, occurred: false },
  );
});

test("describeThermal は値なし・0℃・非有限値・異常値を表示しない", () => {
  assert.equal(describeThermal(undefined), null);
  assert.equal(describeThermal(null), null);
  assert.equal(describeThermal({ temp_c: 0, throttled: false }), null);
  assert.equal(describeThermal({ temp_c: -5, throttled: false }), null);
  assert.equal(describeThermal({ temp_c: 200, throttled: false }), null);
  assert.equal(describeThermal({ temp_c: Number.NaN, throttled: false }), null);
  assert.equal(describeThermal({ temp_c: Number.POSITIVE_INFINITY, throttled: false }), null);
});
