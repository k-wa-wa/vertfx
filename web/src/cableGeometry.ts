import { Position, type InternalNode, type Node } from "@xyflow/react";
import type { Graph } from "./api";

export interface Point {
  x: number;
  y: number;
}

export interface PatchCableGeometry {
  path: string;
  p0: Point;
  c1: Point;
  c2: Point;
  p1: Point;
  labelX: number;
  labelY: number;
  sourceAngle: number;
  targetAngle: number;
}

export interface CableSample {
  id: string;
  points: Point[];
  minX: number;
  minY: number;
  maxX: number;
  maxY: number;
}

const LOOPS = 4;

/** React Flow の端子の id を、ケーブルの端子名にする（普通の端子は空文字） */
export function portOf(handle: string | null | undefined): string {
  return !handle || handle === "in" || handle === "out" ? "" : handle;
}

/** ケーブルの端子名を React Flow の端子の id にする（スイッチャーの普通の端子は in / out） */
export function handleIdOf(
  kind: string | undefined,
  port: string | undefined,
  dflt: "in" | "out",
): string | undefined {
  if (port) return port;
  return kind === "switcher" ? dflt : undefined;
}

function loopNo(port: string, prefix: string): number | null {
  if (!port.startsWith(prefix)) return null;
  const k = Number(port.slice(prefix.length));
  if (!Number.isInteger(k) || k < 1 || k > LOOPS) return null;
  return k;
}

function outStage(kind: string, port: string): number | null {
  if (kind === "output") return null;
  if (kind === "switcher") {
    if (port === "") return LOOPS;
    const k = loopNo(port, "send");
    return k === null ? null : k - 1;
  }
  return port === "" ? 0 : null;
}

function inStage(kind: string, port: string): number | null {
  if (kind === "input") return null;
  if (kind === "switcher") {
    if (port === "") return 0;
    return loopNo(port, "ret");
  }
  return port === "" ? 0 : null;
}

/**
 * 2 つの端子をつなげるか確かめる（スイッチャーの段単位のループ判定も含む）。
 * 差し替え中は、外す予定のケーブル ignoreCableId を除いて判定する
 */
export function canConnectInGraph(
  graph: Graph,
  fromId: string,
  fromPort: string,
  toId: string,
  toPort: string,
  ignoreCableId?: string | null,
): boolean {
  const src = graph.nodes.find((n) => n.id === fromId);
  const dst = graph.nodes.find((n) => n.id === toId);
  if (!src || !dst) return false;
  if (src.kind === "output" || dst.kind === "input") return false;
  if (fromId === toId && src.kind !== "switcher") return false;

  const fs = outStage(src.kind, fromPort);
  const ts = inStage(dst.kind, toPort);
  if (fs === null || ts === null) return false;

  const activeCables = ignoreCableId
    ? graph.cables.filter((c) => c.id !== ignoreCableId)
    : graph.cables;

  if (
    activeCables.some(
      (c) =>
        c.from === fromId &&
        c.to === toId &&
        (c.from_port ?? "") === fromPort &&
        (c.to_port ?? "") === toPort,
    )
  ) {
    return false;
  }

  // 段の単位で依存グラフを作り、to -> from へたどれるならループになる
  const adj = signalEdges(graph, activeCables);
  const start = `${toId}:${ts}`;
  const goal = `${fromId}:${fs}`;
  const stack = [start];
  const seen = new Set<string>();
  while (stack.length > 0) {
    const u = stack.pop()!;
    if (u === goal) return false;
    if (seen.has(u)) continue;
    seen.add(u);
    const nexts = adj.get(u);
    if (nexts) {
      for (const v of nexts) stack.push(v);
    }
  }

  return true;
}

/** 配線のループ判定とライブ表示が共有する、段ごとの信号の行き先。 */
export function signalEdges(graph: Graph, activeCables = graph.cables) {
  const kindOf = new Map(graph.nodes.map((n) => [n.id, n.kind]));
  const adj = new Map<string, string[]>();
  const addEdge = (a: string, b: string) => {
    let list = adj.get(a);
    if (!list) {
      list = [];
      adj.set(a, list);
    }
    list.push(b);
  };

  for (const n of graph.nodes) {
    if (n.kind === "switcher") {
      for (let st = 1; st <= LOOPS; st++) {
        addEdge(`${n.id}:${st - 1}`, `${n.id}:${st}`);
      }
    }
  }
  for (const c of activeCables) {
    const fk = kindOf.get(c.from);
    const tk = kindOf.get(c.to);
    if (!fk || !tk) continue;
    const cfs = outStage(fk, c.from_port ?? "");
    const cts = inStage(tk, c.to_port ?? "");
    if (cfs !== null && cts !== null) {
      addEdge(`${c.from}:${cfs}`, `${c.to}:${cts}`);
    }
  }

  return adj;
}

function posDir(pos: Position): { x: number; y: number; angle: number } {
  switch (pos) {
    case Position.Right:
      return { x: 1, y: 0, angle: 0 };
    case Position.Left:
      return { x: -1, y: 0, angle: 180 };
    case Position.Top:
      return { x: 0, y: -1, angle: -90 };
    case Position.Bottom:
      return { x: 0, y: 1, angle: 90 };
  }
}

export function evalCubic(p0: Point, c1: Point, c2: Point, p1: Point, t: number): Point {
  const u = 1 - t;
  const tt = t * t;
  const uu = u * u;
  const uuu = uu * u;
  const ttt = tt * t;
  return {
    x: uuu * p0.x + 3 * uu * t * c1.x + 3 * u * tt * c2.x + ttt * p1.x,
    y: uuu * p0.y + 3 * uu * t * c1.y + 3 * u * tt * c2.y + ttt * p1.y,
  };
}

/**
 * 重力で下に垂れるパッチケーブルのベジェ曲線を計算する。
 * プラグの根元（stub）から出て、2 点の距離に応じて下方向へ膨らむ
 */
export function getPatchCablePath({
  sourceX,
  sourceY,
  sourcePosition,
  targetX,
  targetY,
  targetPosition,
  hasSourcePlug = true,
  hasTargetPlug = true,
}: {
  sourceX: number;
  sourceY: number;
  sourcePosition: Position;
  targetX: number;
  targetY: number;
  targetPosition: Position;
  hasSourcePlug?: boolean;
  hasTargetPlug?: boolean;
}): PatchCableGeometry {
  const sDir = posDir(sourcePosition);
  const tDir = posDir(targetPosition);
  const rawDist = Math.hypot(targetX - sourceX, targetY - sourceY);
  const stub = Math.min(12, rawDist * 0.22);

  const p0 = {
    x: sourceX + (hasSourcePlug ? sDir.x * stub : 0),
    y: sourceY + (hasSourcePlug ? sDir.y * stub : 0),
  };
  const p1 = {
    x: targetX + (hasTargetPlug ? tDir.x * stub : 0),
    y: targetY + (hasTargetPlug ? tDir.y * stub : 0),
  };

  const dx = p1.x - p0.x;
  const dy = p1.y - p0.y;
  const dist = Math.hypot(dx, dy);

  let sag = dist < 4 ? 0 : Math.min(115, dist * 0.22 + Math.min(18, dist * 0.35));
  if (sourcePosition === Position.Right && targetPosition === Position.Left && dx < 0) {
    sag += Math.min(60, Math.abs(dx) * 0.16);
  }

  let c1: Point;
  if (sourcePosition === Position.Top) {
    const up = Math.max(32, Math.min(120, dist * 0.28));
    c1 = { x: p0.x, y: p0.y - up };
  } else if (sourcePosition === Position.Bottom) {
    const dn = Math.max(32, Math.min(120, dist * 0.28)) + sag * 0.5;
    c1 = { x: p0.x, y: p0.y + dn };
  } else {
    const forward = dx >= 0 && sourcePosition === Position.Right;
    const pull = forward
      ? Math.max(36, Math.min(140, Math.abs(dx) * 0.42 + dist * 0.1))
      : Math.max(52, Math.min(155, dist * 0.32));
    c1 = { x: p0.x + sDir.x * pull, y: p0.y + sag };
  }

  let c2: Point;
  if (targetPosition === Position.Top) {
    const up = Math.max(32, Math.min(120, dist * 0.28));
    c2 = { x: p1.x, y: p1.y - up };
  } else if (targetPosition === Position.Bottom) {
    const dn = Math.max(32, Math.min(120, dist * 0.28)) + sag * 0.5;
    c2 = { x: p1.x, y: p1.y + dn };
  } else {
    const forward = dx >= 0 && targetPosition === Position.Left;
    const pull = forward
      ? Math.max(36, Math.min(140, Math.abs(dx) * 0.42 + dist * 0.1))
      : Math.max(52, Math.min(155, dist * 0.32));
    c2 = { x: p1.x + tDir.x * pull, y: p1.y + sag };
  }

  const mid = evalCubic(p0, c1, c2, p1, 0.5);
  return {
    path: `M ${p0.x} ${p0.y} C ${c1.x} ${c1.y}, ${c2.x} ${c2.y}, ${p1.x} ${p1.y}`,
    p0,
    c1,
    c2,
    p1,
    labelX: mid.x,
    labelY: mid.y,
    sourceAngle: sDir.angle,
    targetAngle: tDir.angle,
  };
}

function getHandleAnchor(
  node: InternalNode<Node>,
  kind: "source" | "target",
  handleId: string | undefined,
): { x: number; y: number; position: Position } | null {
  const list = node.internals.handleBounds?.[kind];
  if (!list || list.length === 0) return null;
  const h = handleId ? list.find((item) => item.id === handleId) : list[0];
  if (!h) return null;
  const x = h.x + node.internals.positionAbsolute.x;
  const y = h.y + node.internals.positionAbsolute.y;
  const pos = h.position ?? (kind === "source" ? Position.Right : Position.Left);
  switch (pos) {
    case Position.Top:
      return { x: x + h.width / 2, y, position: pos };
    case Position.Right:
      return { x: x + h.width, y: y + h.height / 2, position: pos };
    case Position.Bottom:
      return { x: x + h.width / 2, y: y + h.height, position: pos };
    case Position.Left:
      return { x, y: y + h.height / 2, position: pos };
  }
}

/** ドラッグ開始時に一度だけ各ケーブルの曲線を点で近似しておく */
export function precomputeCableSamples(
  graph: Graph,
  getInternalNode: (id: string) => InternalNode<Node> | undefined,
): CableSample[] {
  const kindOf = new Map(graph.nodes.map((n) => [n.id, n.kind]));
  const out: CableSample[] = [];
  const steps = 24;
  for (const c of graph.cables) {
    const src = getInternalNode(c.from);
    const dst = getInternalNode(c.to);
    if (!src || !dst) continue;
    const s = getHandleAnchor(src, "source", handleIdOf(kindOf.get(c.from), c.from_port, "out"));
    const t = getHandleAnchor(dst, "target", handleIdOf(kindOf.get(c.to), c.to_port, "in"));
    if (!s || !t) continue;
    const geom = getPatchCablePath({
      sourceX: s.x,
      sourceY: s.y,
      sourcePosition: s.position,
      targetX: t.x,
      targetY: t.y,
      targetPosition: t.position,
    });
    const points: Point[] = [];
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (let i = 1; i < steps; i++) {
      const pt = evalCubic(geom.p0, geom.c1, geom.c2, geom.p1, i / steps);
      points.push(pt);
      if (pt.x < minX) minX = pt.x;
      if (pt.y < minY) minY = pt.y;
      if (pt.x > maxX) maxX = pt.x;
      if (pt.y > maxY) maxY = pt.y;
    }
    out.push({ id: c.id, points, minX, minY, maxX, maxY });
  }
  return out;
}

/** 箱の矩形と交わるケーブルのうち、中心に一番近いものを返す */
export function findInsertTargetEdge(
  rect: { x: number; y: number; width: number; height: number },
  samples: CableSample[],
): string | null {
  const x0 = rect.x;
  const y0 = rect.y;
  const x1 = rect.x + rect.width;
  const y1 = rect.y + rect.height;
  const cx = (x0 + x1) / 2;
  const cy = (y0 + y1) / 2;

  let bestId: string | null = null;
  let bestDist2 = Infinity;
  for (const s of samples) {
    if (x1 < s.minX || x0 > s.maxX || y1 < s.minY || y0 > s.maxY) continue;
    for (const p of s.points) {
      if (p.x >= x0 && p.x <= x1 && p.y >= y0 && p.y <= y1) {
        const d2 = (p.x - cx) * (p.x - cx) + (p.y - cy) * (p.y - cy);
        if (d2 < bestDist2) {
          bestDist2 = d2;
          bestId = s.id;
        }
      }
    }
  }
  return bestId;
}
