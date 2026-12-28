import assert from "node:assert/strict";
import { test } from "node:test";
import {
  buildDiscWavePath,
  expandStretchAt,
  FIRST_REC_INITIAL_SEC,
  firstRecWindowSec,
  loopFractionToAngleRad,
  loopFractionToNeedleDeg,
  MAX_LOOP_SEC,
  mergeLooperWaves,
  replaceLooperWaves,
  waveBinPoint,
} from "./looperWaves.ts";

test("replaceLooperWaves は同じ id と rev でも中身が違う波形へ丸ごと置き換える", () => {
  const prev = {
    "1": { rev: 1, peaks: [10, 20, 30] },
    "2": { rev: 3, peaks: [40, 50, 60] },
  };
  const incoming = {
    "1": { rev: 1, peaks: [200, 150, 0] },
  };

  // 旧 mergeLooperWaves だと rev=1 が同じなので古い波形が残り、id=2 も残る
  const merged = mergeLooperWaves(prev, incoming);
  assert.deepEqual(merged["1"].peaks, [10, 20, 30]);
  assert.ok(merged["2"]);

  // replaceLooperWaves は全量で置き換えるため、新波形になり消えた id=2 も残らない
  const replaced = replaceLooperWaves(incoming);
  assert.deepEqual(replaced, { "1": { rev: 1, peaks: [200, 150, 0] } });
  assert.equal(replaced["2"], undefined);

  // 空・未定義なら空マップになる
  assert.deepEqual(replaceLooperWaves(undefined), {});
  assert.deepEqual(replaceLooperWaves({}), {});
});

test("0 / 25 / 50 / 75% で針の向きが 6 時 / 9 時 / 12 時 / 3 時となり、波形の点と一致する", () => {
  const cx = 48;
  const cy = 48;
  const r = 30;
  const count = 96;
  const cases = [
    { frac: 0.0, bin: 0, deg: 0, x: cx, y: cy + r }, // 6 時（真下）
    { frac: 0.25, bin: 24, deg: 90, x: cx - r, y: cy }, // 9 時（左）
    { frac: 0.5, bin: 48, deg: 180, x: cx, y: cy - r }, // 12 時（真上）
    { frac: 0.75, bin: 72, deg: 270, x: cx + r, y: cy }, // 3 時（右）
  ];

  for (const c of cases) {
    assert.equal(loopFractionToNeedleDeg(c.frac), c.deg);
    const p = waveBinPoint(c.bin, count, cx, cy, r);
    assert.ok(Math.abs(p.x - c.x) < 1e-6, `frac=${c.frac} の x がずれた: ${p.x} != ${c.x}`);
    assert.ok(Math.abs(p.y - c.y) < 1e-6, `frac=${c.frac} の y がずれた: ${p.y} != ${c.y}`);

    // 初期向き 6 時 (0, +1) の針を時計回り deg° 回した方向ベクトルと一致すること
    const rad = loopFractionToAngleRad(c.frac);
    const needleRad = (c.deg * Math.PI) / 180;
    const needleX = -Math.sin(needleRad); // (0, +1) を時計回り回転
    const needleY = Math.cos(needleRad);
    assert.ok(Math.abs(Math.cos(rad) - needleX) < 1e-6);
    assert.ok(Math.abs(Math.sin(rad) - needleY) < 1e-6);
  }
});

test("1 本目と 2 本目の録音波形が同じ 6 時スタート・時計回りで伸び、8 秒超でウィンドウが倍になる", () => {
  assert.equal(FIRST_REC_INITIAL_SEC, 8);
  assert.equal(MAX_LOOP_SEC, 300);

  const winCases = [
    [0, 8],
    [5, 8],
    [7.99, 8],
    [8, 16],
    [12, 16],
    [15.99, 16],
    [16, 32],
    [32, 64],
    [64, 128],
    [128, 256],
    [256, 300],
    [300, 300],
  ];
  for (const [elapsed, expected] of winCases) {
    assert.equal(firstRecWindowSec(elapsed), expected, `elapsed=${elapsed}`);
  }

  // 1 本目（8 秒中 2 秒 = 25%）、2 本目（ループ長の 25%）はいずれも 6 時→9 時へ伸びる
  const peaks = Array.from({ length: 96 }, (_, i) => (i < 24 ? 180 : 0));
  const path = buildDiscWavePath(peaks, 48, 48, 30, 10);
  const segs = path.match(/M[^M]+/g) ?? [];
  assert.equal(segs.length, 24);
  // 最初のセグメントは 6 時（x=48, y=78）
  assert.ok(segs[0].startsWith("M48.0,78.0L"), `始点が 6 時でない: ${segs[0]}`);
  // 中間セグメント（bin=12 = 12.5%）は左下象限（x < 48, y > 48）= 時計回り
  const mid = segs[12].match(/M([-\d.]+),([-\d.]+)L/) ?? [];
  assert.ok(Number(mid[1]) < 48 && Number(mid[2]) > 48, `時計回りに伸びていない: ${segs[12]}`);
  // 末尾セグメント直前（bin=23 ≈ 24%）は 9 時付近（x ≈ 18, y ≈ 48）
  const end = segs[23].match(/M([-\d.]+),([-\d.]+)L/) ?? [];
  assert.ok(Number(end[1]) < 20 && Number(end[2]) > 48, `9 時付近へ届いていない: ${segs[23]}`);

  // 1 本目録音終了直後の展開アニメーション: progress=0 は縮んだ元の位置、progress=1 で 1 周全体へ広がる
  const halfPeaks = Array.from({ length: 96 }, (_, i) => (i < 48 ? 180 : 0));
  const at0 = expandStretchAt(0.5, 0);
  const atMid = expandStretchAt(0.5, 0.5);
  const at1 = expandStretchAt(0.5, 1);
  assert.equal(at0, 1);
  assert.equal(atMid, 1.5);
  assert.equal(at1, 2);
  // 展開が単調増加して縮まないこと
  assert.ok(at0 < atMid && atMid < at1);

  const p0 = waveBinPoint(48, 96, 48, 48, 30, at0);
  const pMid = waveBinPoint(48, 96, 48, 48, 30, atMid);
  const p1 = waveBinPoint(48, 96, 48, 48, 30, at1);
  assert.ok(Math.abs(p0.x - 48) < 1e-6 && Math.abs(p0.y - 18) < 1e-6, `progress=0 の終端が 12 時でない: ${JSON.stringify(p0)}`);
  assert.ok(Math.abs(pMid.x - 78) < 1e-6 && Math.abs(pMid.y - 48) < 1e-6, `progress=0.5 の終端が 3 時でない: ${JSON.stringify(pMid)}`);
  assert.ok(Math.abs(p1.x - 48) < 1e-6 && Math.abs(p1.y - 78) < 1e-6, `progress=1 の終端が 6 時でない: ${JSON.stringify(p1)}`);

  const stretched = buildDiscWavePath(halfPeaks, 48, 48, 30, 10, at1);
  const stretchedSegs = stretched.match(/M[^M]+/g) ?? [];
  assert.equal(stretchedSegs.length, 48);
  // bin=24（0.5 の半分 = 25% * 2 = 50%）が 12 時（x=48, y=18）へ移る
  assert.ok(
    stretchedSegs[24].startsWith("M48.0,18.0L"),
    `stretch=2 の中間点が 12 時でない: ${stretchedSegs[24]}`,
  );
});
