import type { LooperWaveUpdate } from "./api";

/**
 * トラック ID ごとの粗い波形ピークを保持する軽量キャッシュ。
 * 10Hz の status 配信で変化が無いトラックの波形を再計算・再描画しないために使う。
 */
export interface LooperWaveMap {
  [trackId: string]: LooperWaveUpdate;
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

/**
 * 粗いピーク配列（0..=255）を円盤の縁に沿った SVG path（d 属性）へ変換する。
 * 12 時方向（上）をループの頭（pos = 0）とし、時計回りに並べる。
 */
export function buildDiscWavePath(
  peaks: readonly number[] | undefined,
  cx: number,
  cy: number,
  innerRadius: number,
  maxAmplitude: number,
): string {
  if (!peaks || peaks.length === 0) return "";
  const count = peaks.length;
  const parts: string[] = [];
  for (let i = 0; i < count; i++) {
    const raw = peaks[i] ?? 0;
    if (raw <= 1) continue;
    const amp = (Math.min(255, Math.max(0, raw)) / 255) * maxAmplitude;
    const angle = (i / count) * Math.PI * 2 - Math.PI / 2;
    const cos = Math.cos(angle);
    const sin = Math.sin(angle);
    const r0 = innerRadius;
    const r1 = innerRadius + Math.max(1.2, amp);
    const x0 = cx + cos * r0;
    const y0 = cy + sin * r0;
    const x1 = cx + cos * r1;
    const y1 = cy + sin * r1;
    parts.push(`M${x0.toFixed(1)},${y0.toFixed(1)}L${x1.toFixed(1)},${y1.toFixed(1)}`);
  }
  return parts.join("");
}
