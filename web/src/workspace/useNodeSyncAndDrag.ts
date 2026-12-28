import { useCallback, useEffect, useRef, useState } from "react";
import type { OnNodeDrag, OnNodesChange, ReactFlowInstance } from "@xyflow/react";

import type { Connection, Graph } from "../api";
import type { CableFlowEdge } from "../CableEdge";
import {
  findInsertTargetEdge,
  precomputeCableSamples,
  type CableSample,
} from "../cableGeometry";
import type { PedalFlowNode, PedalNodeData } from "../PedalNode";
import type { GraphNode } from "../api";

interface UseNodeSyncAndDragOptions {
  canvasWrapRef: React.RefObject<HTMLDivElement | null>;
  trashZoneRef: React.RefObject<HTMLDivElement | null>;
  reactFlow: ReactFlowInstance<PedalFlowNode, CableFlowEdge>;
  graph: Graph;
  patchId: string;
  selectedNodeId: string | null;
  draggingNodeIdsRef: React.MutableRefObject<Set<string>>;
  makeNodeData: (gNode: GraphNode) => PedalNodeData;
  onSend: (cmd: Parameters<Connection["send"]>[0]) => void;
}

/** サーバーの graph と React Flow ノードの同期、回転時 fitView、ドラッグ移動・ゴミ箱・ケーブル挿入を管理する */
export function useNodeSyncAndDrag({
  canvasWrapRef,
  trashZoneRef,
  reactFlow,
  graph,
  patchId,
  selectedNodeId,
  draggingNodeIdsRef,
  makeNodeData,
  onSend,
}: UseNodeSyncAndDragOptions) {
  /** 全体が入るように合わせたパッチ */
  const fittedPatchRef = useRef<string | null>(null);
  const dragStartPosRef = useRef<Map<string, { x: number; y: number }>>(new Map());
  /** 直前の move_node の応答待ち（古い座標の通知でドラッグ後の箱が戻らないようにする） */
  const pendingNodeMovesRef = useRef<Map<string, { x: number; y: number; until: number }>>(
    new Map(),
  );
  const lastServerGraphRef = useRef<Graph | null>(null);
  const dragCableSamplesRef = useRef<CableSample[] | null>(null);
  const dragNodeSizeRef = useRef<{ width: number; height: number }>({ width: 160, height: 100 });
  const insertTargetRef = useRef<string | null>(null);

  const [rfNodes, setRfNodes] = useState<PedalFlowNode[]>([]);
  const [insertState, setInsertState] = useState<{ edgeId: string; nodeId: string } | null>(null);
  const [draggingNodeId, setDraggingNodeId] = useState<string | null>(null);
  const [trashHover, setTrashHover] = useState(false);

  // サーバーから新しい graph が届いたときは座標もサーバーを正として描き直す（ドラッグ中のみ手元を優先）
  useEffect(() => {
    const graphStructureOrServerChanged = lastServerGraphRef.current !== graph;
    lastServerGraphRef.current = graph;
    if (fittedPatchRef.current !== patchId) {
      pendingNodeMovesRef.current.clear();
    }
    const now = performance.now();

    setRfNodes((prev) => {
      const prevMap = new Map(prev.map((n) => [n.id, n]));
      return graph.nodes.map((gNode) => {
        const existing = prevMap.get(gNode.id);
        const pending = pendingNodeMovesRef.current.get(gNode.id);
        let waitForMoveEcho = false;
        if (pending) {
          if (Math.round(gNode.x) === pending.x && Math.round(gNode.y) === pending.y) {
            pendingNodeMovesRef.current.delete(gNode.id);
          } else if (now < pending.until) {
            waitForMoveEcho = true;
          } else {
            pendingNodeMovesRef.current.delete(gNode.id);
          }
        }
        const keepHandPos =
          existing &&
          (draggingNodeIdsRef.current.has(gNode.id) ||
            waitForMoveEcho ||
            !graphStructureOrServerChanged);
        return {
          id: gNode.id,
          type: "pedal",
          position: keepHandPos ? existing.position : { x: gNode.x, y: gNode.y },
          // 更新のたびに React Flow が未計測とみなしてノードを隠さないよう、実測値を引き継ぐ。
          measured: existing?.measured,
          selected: gNode.id === selectedNodeId,
          data: makeNodeData(gNode),
        };
      });
    });

    if (fittedPatchRef.current !== patchId && graph.nodes.length > 0) {
      fittedPatchRef.current = patchId;
      requestAnimationFrame(() => {
        // 箱が少ないときに大きくなりすぎないよう、等倍までにする
        void reactFlow.fitView({ padding: 0.25, maxZoom: 1, duration: 0 });
      });
    }
  }, [graph, makeNodeData, selectedNodeId, draggingNodeIdsRef, reactFlow, patchId]);

  // 端末の回転でボードが画面外に残らないようにする。ソフトキーボードで高さだけ変わるときは保つ
  useEffect(() => {
    const canvas = canvasWrapRef.current;
    if (!canvas) return;
    let width = canvas.clientWidth;
    let frame = 0;
    const observer = new ResizeObserver(() => {
      if (!canvas.clientWidth || canvas.clientWidth === width) return;
      width = canvas.clientWidth;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        void reactFlow.fitView({ padding: 0.25, maxZoom: 1, duration: 0 });
      });
    });
    observer.observe(canvas);
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [canvasWrapRef, reactFlow]);

  // 長押しで面板を開いたまま動かしたときは、面板から消せるのでゴミ箱を出さない
  const trashEnabled = selectedNodeId === null;

  const isInTrash = useCallback(
    (e: React.MouseEvent | MouseEvent | TouchEvent) => {
      const rect = trashZoneRef.current?.getBoundingClientRect();
      const pos = "touches" in e ? (e.touches[0] ?? e.changedTouches[0]) : e;
      if (!trashEnabled || !rect || !pos) return false;
      const { clientX: x, clientY: y } = pos;
      return x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom;
    },
    [trashEnabled, trashZoneRef],
  );

  const onNodesChange = useCallback<OnNodesChange<PedalFlowNode>>((changes) => {
    // 選択・削除は専用操作で扱うため、位置やサイズ変更だけを反映する
    for (const ch of changes.getByType("select")) changes.remove(ch);
    for (const ch of changes.getByType("remove")) changes.remove(ch);
    if (changes.isEmpty()) return;
    setRfNodes((prev) => changes.applyTo(prev));
  }, []);

  const onNodeDragStart: OnNodeDrag<PedalFlowNode> = useCallback(
    (_e, node) => {
      draggingNodeIdsRef.current.add(node.id);
      dragStartPosRef.current.set(node.id, { x: node.position.x, y: node.position.y });
      setDraggingNodeId(node.id);

      const gNode = graph.nodes.find((n) => n.id === node.id);
      const eligible =
        gNode &&
        gNode.kind !== "input" &&
        gNode.kind !== "output" &&
        gNode.kind !== "switcher" &&
        !graph.cables.some((c) => c.from === node.id || c.to === node.id);
      if (eligible) {
        const internal = reactFlow.getInternalNode(node.id);
        dragNodeSizeRef.current = {
          width: internal?.measured.width ?? 160,
          height: internal?.measured.height ?? 100,
        };
        dragCableSamplesRef.current = precomputeCableSamples(graph, reactFlow.getInternalNode);
      } else {
        dragCableSamplesRef.current = null;
      }
      insertTargetRef.current = null;
      setInsertState(null);
    },
    [draggingNodeIdsRef, graph, reactFlow],
  );

  const onNodeDrag: OnNodeDrag<PedalFlowNode> = useCallback(
    (e, node) => {
      const overTrash = isInTrash(e);
      setTrashHover(overTrash);
      if (overTrash) {
        insertTargetRef.current = null;
        setInsertState(null);
        return;
      }

      const samples = dragCableSamplesRef.current;
      if (!samples || samples.length === 0) return;
      const hit = findInsertTargetEdge(
        {
          x: node.position.x,
          y: node.position.y,
          width: dragNodeSizeRef.current.width,
          height: dragNodeSizeRef.current.height,
        },
        samples,
      );
      if (hit !== insertTargetRef.current) {
        insertTargetRef.current = hit;
        setInsertState(hit ? { edgeId: hit, nodeId: node.id } : null);
      }
    },
    [isInTrash],
  );

  const onNodeDragStop: OnNodeDrag<PedalFlowNode> = useCallback(
    (e, node) => {
      draggingNodeIdsRef.current.delete(node.id);
      setDraggingNodeId(null);
      setTrashHover(false);
      const start = dragStartPosRef.current.get(node.id);
      dragStartPosRef.current.delete(node.id);
      const insertEdgeId = insertTargetRef.current;
      dragCableSamplesRef.current = null;
      insertTargetRef.current = null;
      setInsertState(null);

      if (isInTrash(e)) {
        pendingNodeMovesRef.current.delete(node.id);
        onSend({ t: "remove_node", id: node.id });
        return;
      }

      const mx = Math.round(node.position.x);
      const my = Math.round(node.position.y);

      if (insertEdgeId) {
        const targetCable = graph.cables.find((c) => c.id === insertEdgeId);
        pendingNodeMovesRef.current.set(node.id, { x: mx, y: my, until: performance.now() + 2000 });
        onSend({
          t: "move_node",
          id: node.id,
          x: mx,
          y: my,
        });
        if (targetCable) {
          onSend({
            t: "rewire",
            remove: [targetCable.id],
            add: [
              {
                from: targetCable.from,
                from_port: targetCable.from_port ?? "",
                to: node.id,
                to_port: "",
              },
              {
                from: node.id,
                from_port: "",
                to: targetCable.to,
                to_port: targetCable.to_port ?? "",
              },
            ],
          });
        }
        return;
      }

      if (
        start &&
        Math.abs(node.position.x - start.x) < 0.5 &&
        Math.abs(node.position.y - start.y) < 0.5
      ) {
        return;
      }
      pendingNodeMovesRef.current.set(node.id, { x: mx, y: my, until: performance.now() + 2000 });
      onSend({
        t: "move_node",
        id: node.id,
        x: mx,
        y: my,
      });
    },
    [draggingNodeIdsRef, graph.cables, isInTrash, onSend],
  );

  const insertNodeId = insertState?.nodeId ?? null;
  const deleteNodeId = trashEnabled && trashHover ? draggingNodeId : null;

  return {
    rfNodes,
    insertState,
    insertNodeId,
    draggingNodeId,
    trashEnabled,
    deleteNodeId,
    onNodesChange,
    onNodeDragStart,
    onNodeDrag,
    onNodeDragStop,
  };
}
