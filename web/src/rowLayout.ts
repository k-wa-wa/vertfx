import type { Graph, GraphNode } from "./api";
import { LOOPS } from "./cableGeometry";

/** 一列の表示の 1 マスの大きさ（等倍のとき）。スイッチャーだけは、ループを踏めるように横へ広くとる */
export const TILE_W = 132;
export const TILE_H = 170;
export const SWITCHER_W = 250;
/** マスの下の名前の高さ */
export const CAPTION_H = 22;
const COL_GAP = 40;
const LANE_GAP = 14;
/** 機材を通らない線が、列の中でとる高さ */
const WIRE_H = 26;
const PAD = 20;

export interface RowTile {
  node: GraphNode;
  /** マスの左上 */
  x: number;
  y: number;
  w: number;
  /** どこにもつながっていない */
  loose: boolean;
}

export interface RowLayout {
  width: number;
  height: number;
  tiles: RowTile[];
  /** 信号の線（折れ線の通り道。両端は機材の左右の真ん中） */
  wires: { id: string; points: { x: number; y: number }[] }[];
}

interface Edge {
  from: string;
  to: string;
}

/**
 * 見た目のつながり。スイッチャーのループは中で直列につながっているので、
 * スイッチャー → ループ 1 の機材 → ループ 2 の機材 → … の順にほどく
 */
function visualEdges(graph: Graph): Edge[] {
  const kindOf = new Map(graph.nodes.map((n) => [n.id, n.kind]));
  const stage = (id: string, n: number) => (n === 0 ? id : `${id}#${n}`);
  const next = new Map<string, Set<string>>();
  const link = (a: string, b: string) => {
    const s = next.get(a) ?? new Set<string>();
    s.add(b);
    next.set(a, s);
  };
  const hidden = new Set<string>();
  for (const n of graph.nodes) {
    if (n.kind !== "switcher") continue;
    for (let i = 1; i <= LOOPS; i++) {
      hidden.add(stage(n.id, i));
      link(stage(n.id, i - 1), stage(n.id, i));
    }
  }
  const loopNo = (port: string | undefined) => Number(port?.match(/\d+$/)?.[0] ?? 0);
  for (const c of graph.cables) {
    const send = loopNo(c.from_port);
    const from =
      kindOf.get(c.from) === "switcher" ? stage(c.from, send > 0 ? send - 1 : LOOPS) : c.from;
    link(from, stage(c.to, loopNo(c.to_port)));
  }

  const edges: (Edge & { through: boolean })[] = [];
  for (const n of graph.nodes) {
    const seen = new Set<string>();
    const walk = (at: string, through: boolean) => {
      for (const to of next.get(at) ?? []) {
        if (seen.has(to)) continue;
        seen.add(to);
        if (hidden.has(to)) walk(to, true);
        else edges.push({ from: n.id, to, through });
      }
    };
    walk(n.id, false);
  }
  // ループを通らない道は、間に機材があれば描かない（実際のケーブルの並列は残す）
  const out = new Map<string, string[]>();
  for (const e of edges) out.set(e.from, [...(out.get(e.from) ?? []), e.to]);
  const reaches = (from: string, to: string, seen = new Set<string>()): boolean =>
    (out.get(from) ?? []).some((v) => {
      if (v === to) return true;
      if (seen.has(v)) return false;
      seen.add(v);
      return reaches(v, to, seen);
    });
  return edges.filter(
    (e) => !e.through || !(out.get(e.from) ?? []).some((v) => v !== e.to && reaches(v, e.to)),
  );
}

interface Item {
  id: string;
  node?: GraphNode;
  /** 並べる順の手がかり（キャンバスでの高さ） */
  hint: number;
  h: number;
  y: number;
}

/** 機材を信号の順に列へ分け、同じ列（並列）は上下に並べる */
export function layoutRow(graph: Graph): RowLayout {
  const edges = visualEdges(graph);
  const linked = new Set(edges.flatMap((e) => [e.from, e.to]));
  const isLoose = (n: GraphNode) =>
    !linked.has(n.id) && n.kind !== "input" && n.kind !== "output";

  const depth = new Map(graph.nodes.map((n) => [n.id, 0]));
  // 配線はループにならないので、機材の数だけ繰り返せば必ず落ち着く
  for (let i = 0; i < graph.nodes.length; i++) {
    for (const e of edges) {
      depth.set(e.to, Math.max(depth.get(e.to) ?? 0, (depth.get(e.from) ?? 0) + 1));
    }
  }
  const main = graph.nodes.filter((n) => !isLoose(n));
  const last = Math.max(1, ...main.map((n) => depth.get(n.id) ?? 0));
  for (const n of main) if (n.kind === "output") depth.set(n.id, last);
  graph.nodes.filter(isLoose).forEach((n, i) => depth.set(n.id, last + 1 + i));

  const columns: Item[][] = Array.from({ length: last + 1 + graph.nodes.length - main.length }, () => []);
  for (const n of graph.nodes) {
    columns[depth.get(n.id) ?? 0].push({
      id: n.id,
      node: n,
      hint: n.y,
      h: TILE_H + CAPTION_H,
      y: 0,
    });
  }

  // 列をまたぐ線には、通る列ごとに場所をとって、機材の上を横切らせない
  const byId = new Map(graph.nodes.map((n) => [n.id, n]));
  const before = new Map<string, string[]>();
  const paths = edges.map((e) => {
    const [a, b] = [depth.get(e.from) ?? 0, depth.get(e.to) ?? 0];
    const path = [e.from];
    for (let c = a + 1; c < b; c++) {
      const id = `${e.from}>${e.to}@${c}`;
      const [ya, yb] = [byId.get(e.from)?.y ?? 0, byId.get(e.to)?.y ?? 0];
      columns[c].push({ id, hint: ya + ((yb - ya) * (c - a)) / (b - a), h: WIRE_H, y: 0 });
      path.push(id);
    }
    path.push(e.to);
    for (let i = 1; i < path.length; i++) {
      before.set(path[i], [...(before.get(path[i]) ?? []), path[i - 1]]);
    }
    return { id: `${e.from}>${e.to}`, path };
  });

  const heightOf = (col: Item[]) =>
    col.reduce((sum, it) => sum + it.h, 0) + LANE_GAP * Math.max(0, col.length - 1);
  const height = Math.max(TILE_H + CAPTION_H, ...columns.map(heightOf)) + PAD * 2;

  const tiles: RowTile[] = [];
  /** 線をつなぐ左右の点 */
  const ports = new Map<string, { left: number; right: number; y: number }>();
  let x = PAD;
  for (const col of columns) {
    if (col.length === 0) continue;
    const from = (it: Item) => {
      const ys = (before.get(it.id) ?? []).map((id) => ports.get(id)?.y ?? 0);
      return ys.length > 0 ? ys.reduce((a, b) => a + b, 0) / ys.length : 0;
    };
    col.sort((a, b) => from(a) - from(b) || a.hint - b.hint);
    const colW = Math.max(
      ...col.map((it) => (it.node?.kind === "switcher" ? SWITCHER_W : it.node ? TILE_W : 0)),
    );
    let y = (height - heightOf(col)) / 2;
    for (const it of col) {
      if (it.node) {
        const w = it.node.kind === "switcher" ? SWITCHER_W : TILE_W;
        const left = x + (colW - w) / 2;
        tiles.push({ node: it.node, x: left, y, w, loose: isLoose(it.node) });
        ports.set(it.id, { left, right: left + w, y: y + TILE_H / 2 });
      } else {
        ports.set(it.id, { left: x, right: x + colW, y: y + it.h / 2 });
      }
      y += it.h + LANE_GAP;
    }
    x += colW + COL_GAP;
  }

  const wires = paths.map(({ id, path }) => ({
    id,
    points: path.flatMap((p, i) => {
      const at = ports.get(p);
      if (!at) return [];
      const [l, r] = [
        { x: at.left, y: at.y },
        { x: at.right, y: at.y },
      ];
      return i === 0 ? [r] : i === path.length - 1 ? [l] : [l, r];
    }),
  }));
  return { width: x - COL_GAP + PAD, height, tiles, wires };
}
