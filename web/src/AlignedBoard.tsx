import { ArrowRight } from "lucide-react";
import { useContext, useMemo } from "react";
import type { Cable, Graph, GraphNode, Product } from "./api";
import { previewRawSize } from "./GearBrowser";
import { getGearDisplayName } from "./gearLooks";
import { useT, type TFunction } from "./i18n/t";
import { NodeLiveContext, PedalBox, ioView } from "./PedalNode";
import { SwitcherBox } from "./SwitcherNode";

interface Props {
  graph: Graph;
  catalogMap: Map<string, Product>;
}

interface PlacedNode {
  node: GraphNode;
  col: number;
  row: number;
  tag?: string;
}

function isReturnCable(c: Cable, nodeMap: Map<string, GraphNode>): boolean {
  const dst = nodeMap.get(c.to);
  return dst?.kind === "switcher" && Boolean(c.to_port?.startsWith("ret"));
}

function isSendCable(c: Cable, nodeMap: Map<string, GraphNode>): boolean {
  const src = nodeMap.get(c.from);
  return src?.kind === "switcher" && Boolean(c.from_port?.startsWith("send"));
}

/** 信号の流れ（直列は横、並列やスイッチャーのループは上下の行）に並べる計算 */
function layoutAligned(
  graph: Graph,
  t: TFunction,
): {
  placed: PlacedNode[];
  maxCol: number;
  unconnected: GraphNode[];
} {
  const nodeMap = new Map(graph.nodes.map((n) => [n.id, n]));
  const allOut = new Map<string, Cable[]>();
  const allIn = new Map<string, Cable[]>();
  for (const c of graph.cables) {
    if (!nodeMap.has(c.from) || !nodeMap.has(c.to)) continue;
    const oe = allOut.get(c.from) ?? [];
    oe.push(c);
    allOut.set(c.from, oe);
    const ie = allIn.get(c.to) ?? [];
    ie.push(c);
    allIn.set(c.to, ie);
  }

  const connected = new Set<string>();
  for (const n of graph.nodes) {
    if (n.kind === "input" || n.kind === "output" || allOut.has(n.id) || allIn.has(n.id)) {
      connected.add(n.id);
    }
  }
  const connectedNodes = graph.nodes.filter((n) => connected.has(n.id));
  const unconnected = graph.nodes.filter((n) => !connected.has(n.id));

  // スイッチャーの ret* 戻りケーブルを除くと有向非巡回グラフになる
  const forwardCables = graph.cables.filter(
    (c) =>
      c.from !== c.to &&
      connected.has(c.from) &&
      connected.has(c.to) &&
      !isReturnCable(c, nodeMap),
  );
  const returnCables = graph.cables.filter(
    (c) => connected.has(c.from) && connected.has(c.to) && isReturnCable(c, nodeMap),
  );

  const col = new Map<string, number>();
  for (const n of connectedNodes) col.set(n.id, 0);

  // 最長パス緩和（スイッチャーの out 先はループ戻り元の末端よりも後ろの列に置く）
  const maxIter = connectedNodes.length + 2;
  for (let iter = 0; iter < maxIter; iter++) {
    let changed = false;
    for (const c of forwardCables) {
      let baseCol = col.get(c.from) ?? 0;
      const src = nodeMap.get(c.from);
      if (src?.kind === "switcher" && !isSendCable(c, nodeMap)) {
        for (const rc of returnCables) {
          if (rc.to === c.from) {
            baseCol = Math.max(baseCol, col.get(rc.from) ?? 0);
          }
        }
      }
      const nextCol = baseCol + 1;
      if (nextCol > (col.get(c.to) ?? 0)) {
        col.set(c.to, nextCol);
        changed = true;
      }
    }
    if (!changed) break;
  }

  // 列順・X座標順で処理順を作る
  const order = [...connectedNodes]
    .sort((a, b) => {
      const ca = col.get(a.id) ?? 0;
      const cb = col.get(b.id) ?? 0;
      if (ca !== cb) return ca - cb;
      if (a.kind === "input" && b.kind !== "input") return -1;
      if (b.kind === "input" && a.kind !== "input") return 1;
      return a.x - b.x;
    })
    .map((n) => n.id);

  const fwdOut = new Map<string, Cable[]>();
  const fwdIn = new Map<string, Cable[]>();
  for (const c of forwardCables) {
    const oe = fwdOut.get(c.from) ?? [];
    oe.push(c);
    fwdOut.set(c.from, oe);
    const ie = fwdIn.get(c.to) ?? [];
    ie.push(c);
    fwdIn.set(c.to, ie);
  }

  // 行（並列レーン）の割り当て: 本線は同じ行、分岐・スイッチャーループは別の行へ分ける
  const row = new Map<string, number>();
  const nodeTag = new Map<string, string>();
  const laneTags = new Map<number, string>();
  const occupied = new Set<string>();
  const claim = (id: string, preferredRow: number, tag?: string) => {
    const c = col.get(id) ?? 0;
    let r = preferredRow;
    while (occupied.has(`${c}:${r}`)) r += 1;
    row.set(id, r);
    occupied.add(`${c}:${r}`);
    if (tag) {
      nodeTag.set(id, tag);
      if (!laneTags.has(r)) laneTags.set(r, tag);
    }
    return r;
  };

  let nextRootRow = 0;
  for (const id of order) {
    const parents = fwdIn.get(id) ?? [];
    if (parents.length === 0) {
      const assigned = claim(id, nextRootRow);
      nextRootRow = Math.max(nextRootRow, assigned + 1);
      continue;
    }

    const firstParent = parents[0];
    const pRow = row.get(firstParent.from) ?? 0;
    const parentNode = nodeMap.get(firstParent.from);
    const siblings = [...(fwdOut.get(firstParent.from) ?? [])];
    siblings.sort((a, b) => {
      if (parentNode?.kind === "switcher") {
        const sendA = isSendCable(a, nodeMap) ? 1 : 0;
        const sendB = isSendCable(b, nodeMap) ? 1 : 0;
        if (sendA !== sendB) return sendA - sendB;
        return (a.from_port ?? "").localeCompare(b.from_port ?? "");
      }
      return (nodeMap.get(a.to)?.y ?? 0) - (nodeMap.get(b.to)?.y ?? 0);
    });

    const branchIdx = Math.max(
      0,
      siblings.findIndex((s) => s.id === firstParent.id),
    );
    let tag: string | undefined;
    if (parentNode?.kind === "switcher" && isSendCable(firstParent, nodeMap)) {
      const loopNum = firstParent.from_port?.replace("send", "") ?? "";
      tag = t("switcher.loop.nameText", { index: loopNum });
    } else if (branchIdx > 0) {
      tag = t("alignedBoard.lane.parallelLabel");
    } else {
      tag = laneTags.get(pRow);
    }
    claim(id, pRow + branchIdx, tag);
  }

  let maxCol = 0;
  const placed: PlacedNode[] = order.map((id) => {
    const c = col.get(id) ?? 0;
    const r = row.get(id) ?? 0;
    maxCol = Math.max(maxCol, c);
    return {
      node: nodeMap.get(id)!,
      col: c,
      row: r,
      tag: nodeTag.get(id),
    };
  });
  return { placed, maxCol, unconnected };
}

function AlignedItem({
  node,
  product,
  cables,
  tag,
}: {
  node: GraphNode;
  product?: Product;
  cables: Cable[];
  tag?: string;
}) {
  const t = useT();
  const live = useContext(NodeLiveContext);
  const { w, h } = previewRawSize(product);
  const boxSize = 92;
  const scale = Math.min(boxSize / w, boxSize / h);
  const isEffect = node.kind !== "input" && node.kind !== "output";
  const io = isEffect ? undefined : ioView(node, live, t);
  const label = product
    ? getGearDisplayName(product)
    : node.kind === "input"
      ? t("common.node.inputTitle")
      : node.kind === "output"
        ? t("common.node.outputTitle")
        : node.kind;
  const isOff =
    node.kind === "output" && node.port === "browser"
      ? !io?.ledActive
      : node.kind === "switcher"
        ? false
        : node.bypass;

  return (
    <div className={`aligned-tile ${isOff ? "is-off" : ""}`}>
      {tag && <span className="aligned-tile-tag">{tag}</span>}
      <div className="aligned-stage">
        <div
          className="aligned-scaler"
          style={{ transform: `translate(-50%, -50%) scale(${scale})` }}
        >
          {node.kind === "switcher" ? (
            <SwitcherBox
              node={node}
              returns={Array.from({ length: 4 }, (_, l) =>
                cables.some((c) => c.to === node.id && c.to_port === `ret${l + 1}`),
              )}
              preview
            />
          ) : (
            <PedalBox
              node={node}
              product={product}
              ioData={io}
              hideHandles
            />
          )}
        </div>
      </div>
      <div className="aligned-label" title={label}>
        {label}
      </div>
    </div>
  );
}

export function AlignedBoard({ graph, catalogMap }: Props) {
  const t = useT();
  const { placed, maxCol, unconnected } = useMemo(() => layoutAligned(graph, t), [graph, t]);

  return (
    <div
      className="aligned-board nui-scroll"
      role="region"
      aria-label={t("alignedBoard.regionAriaLabel")}
    >
      <div className="aligned-inner">
        <div
          className="aligned-grid"
          style={{
            gridTemplateColumns: `repeat(${maxCol + 1}, auto)`,
          }}
        >
          {placed.map((item) => (
            <div
              key={item.node.id}
              className="aligned-cell"
              style={{
                gridColumn: item.col + 1,
                gridRow: item.row + 1,
              }}
            >
              {item.col > 0 && (
                <ArrowRight size={14} className="aligned-arrow" aria-hidden="true" />
              )}
              <AlignedItem
                node={item.node}
                product={catalogMap.get(item.node.kind)}
                cables={graph.cables}
                tag={item.tag}
              />
            </div>
          ))}
        </div>

        {unconnected.length > 0 && (
          <div className="aligned-lane is-unconnected">
            <span className="aligned-lane-tag">{t("alignedBoard.lane.unconnectedLabel")}</span>
            <div className="aligned-lane-row">
              {unconnected.map((n) => (
                <AlignedItem
                  key={n.id}
                  node={n}
                  product={catalogMap.get(n.kind)}
                  cables={graph.cables}
                />
              ))}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
