import type { LooperWaveUpdate } from "./api";

/** 最初の録音中に仮の 1 周とする初期長さ（秒）。いっぱいになるたびに倍にし、最長 `MAX_LOOP_SEC` まで広げる */
export const FIRST_REC_INITIAL_SEC = 8;
/** ルーパーの最長ループ時間（秒 = 5 分） */
export const MAX_LOOP_SEC = 300;

/**
 * トラック ID ごとの粗い波形ピークを保持する軽量キャッシュ。
 * 10Hz の status 配信で変化が無いトラックの波形を再計算・再描画しないために使う。
 */
export interface LooperWaveMap {
  [trackId: string]: LooperWaveUpdate;
}

/** 受信した全量波形（`looper_waves`）でキャッシュを丸ごと置き換える（同じ id / rev でも旧波形を残さない） */
export function replaceLooperWaves(
  updates: Record<string, LooperWaveUpdate> | undefined,
): LooperWaveMap {
  return updates ? { ...updates } : {};
}

/** 受信した波形差分をキャッシュへマージし、実際に更新があれば新しいマップを返す */
export function mergeLooperWaves(
  prev: LooperWaveMap,
  updates: Record<string, LooperWaveUpdate> | undefined,
  liveIds?: ReadonlySet<string>,
): LooperWaveMap {
  let next: LooperWaveMap | null = null;
  if (updates) {
    for (const [id, entry] of Object.entries(updates)) {
      const cur = prev[id];
      if (!cur || cur.rev !== entry.rev) {
        if (!next) next = { ...prev };
        next[id] = entry;
      }
    }
  }
  if (liveIds) {
    for (const id of Object.keys(prev)) {
      if (!liveIds.has(id)) {
        if (!next) next = { ...prev };
        delete next[id];
      }
    }
  }
  return next ?? prev;
}

/** 最初の録音中の経過秒数から、仮の 1 周の長さ（8 → 16 → 32 → ... → 300 秒）を返す */
export function firstRecWindowSec(elapsedSec: number, maxSec = MAX_LOOP_SEC): number {
  const cap = Math.max(1, maxSec);
  let win = Math.min(FIRST_REC_INITIAL_SEC, cap);
  while (elapsedSec >= win && win < cap) {
    win = Math.min(win * 2, cap);
  }
  return win;
}

/**
 * ループ内の位置割合（0..1）を SVG の角度（ラジアン）へ変換する。
 * 6 時方向（真下 = +Math.PI / 2）をループの頭（0）とし、時計回りに進める。
 */
export function loopFractionToAngleRad(fraction: number): number {
  return fraction * Math.PI * 2 + Math.PI / 2;
}

/**
 * ループ内の位置割合（0..1）を CSS の針回転角（度）へ変換する。
 * 初期向きが 6 時（真下）の針に対し、0 → 6 時、90 → 9 時、180 → 12 時、270 → 3 時。
 */
export function loopFractionToNeedleDeg(fraction: number): number {
  return fraction * 360;
}

/** 指定ビン位置（0..count-1）の円盤上の座標（6 時スタート・時計回り）を返す */
export function waveBinPoint(
  index: number,
  count: number,
  cx: number,
  cy: number,
  radius: number,
  stretch = 1,
): { x: number; y: number } {
  const frac = (index / count) * stretch;
  const angle = loopFractionToAngleRad(frac);
  return {
    x: cx + Math.cos(angle) * radius,
    y: cy + Math.sin(angle) * radius,
  };
}

/**
 * 1 本目の録音終了直後の展開アニメーションで使う倍率（1 = 元の縮んだ形、1/startFrac = 1 周ぴったり）。
 * `progress` は 0..1（ease 適用済み）。
 */
export function expandStretchAt(startFrac: number, progress: number): number {
  const safeStart = Math.min(1, Math.max(0.0001, startFrac));
  const target = 1 / safeStart;
  const p = Math.min(1, Math.max(0, progress));
  return 1 + (target - 1) * p;
}

/**
 * 粗いピーク配列（0..=255）を円盤の縁に沿った SVG path（d 属性）へ変換する。
 * 6 時方向（真下）をループの頭（pos = 0）とし、時計回りに並べる。
 * `stretch` は円周方向の拡大倍率（通常 1。1 本目終了時の展開では 1 → 1/startFrac へ広げる）。
 */
export function buildDiscWavePath(
  peaks: readonly number[] | undefined,
  cx: number,
  cy: number,
  innerRadius: number,
  maxAmplitude: number,
  stretch = 1,
): string {
  if (!peaks || peaks.length === 0) return "";
  const count = peaks.length;
  const parts: string[] = [];
  for (let i = 0; i < count; i++) {
    const frac = (i / count) * stretch;
    if (frac >= 1) break;
    const raw = peaks[i] ?? 0;
    if (raw <= 1) continue;
    const amp = (Math.min(255, Math.max(0, raw)) / 255) * maxAmplitude;
    const r0 = innerRadius;
    const r1 = innerRadius + Math.max(1.2, amp);
    const p0 = waveBinPoint(i, count, cx, cy, r0, stretch);
    const p1 = waveBinPoint(i, count, cx, cy, r1, stretch);
    parts.push(`M${p0.x.toFixed(1)},${p0.y.toFixed(1)}L${p1.x.toFixed(1)},${p1.y.toFixed(1)}`);
  }
  return parts.join("");
}
