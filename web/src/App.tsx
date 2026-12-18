import { Hand } from "lucide-react";
import { LoadingState, NuageUIProvider, ToastProvider, useToast } from "@nuage/ui";
import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ReactFlow,
  ReactFlowProvider,
  useConnection,
  useConnectionStore,
  useOptionsStore,
  useReactFlow,
  type Connection as FlowConnection,
  type IsValidConnection,
  type NodeProps,
  type OnConnectEnd,
  type OnNodeDrag,
  type OnNodesChange,
  type OnReconnect,
} from "@xyflow/react";

import {
  Connection,
  fetchSystemState,
  type Graph,
  type GraphNode,
  type NodeLink,
  type Product,
  type ServerState,
  type Status,
  type SystemState,
} from "./api";
import { PcmPlayer, type PlayerStats } from "./audio";
import { CableConnectionLine, CableEdge, type CableFlowEdge } from "./CableEdge";
import {
  canConnectInGraph,
  findInsertTargetEdge,
  handleIdOf,
  portOf,
  precomputeCableSamples,
  type CableSample,
} from "./cableGeometry";
import { GearBrowser } from "./GearBrowser";
import { InspectorPanel } from "./InspectorPanel";
import { ModifyModal } from "./ModifyModal";
import { getSchematic } from "./schematics";
import {
  ConnectGuideContext,
  NodeLiveContext,
  PedalDefs,
  PedalNode,
  type ConnectGuide,
  type ConnectOrigin,
  type NodeLive,
  type PedalFlowNode,
  type PedalNodeData,
} from "./PedalNode";
import { LOOPS, SwitcherNode, type SwitcherData } from "./SwitcherNode";
import { TopBar } from "./TopBar";
import { SettingsModal, type SettingsCategory } from "./SettingsModal";
import {
  createTapDebug,
  hasDebugQueryParam,
  type TapDebugController,
} from "./tapdebug";

/** スイッチャーだけ別の箱で描く（ノードの種類は 1 つのまま、中身で分ける） */
const AnyNode = memo(function AnyNode(props: NodeProps<PedalFlowNode>) {
  return props.data.node.kind === "switcher" ? <SwitcherNode {...props} /> : <PedalNode {...props} />;
});

const NODE_TYPES = { pedal: AnyNode };
const EDGE_TYPES = { cable: CableEdge };

interface PendingDropLink {
  x: number;
  y: number;
  fromNodeId: string;
  fromHandleId: string | null;
  fromHandleType: "source" | "target";
}

function pointerClientPos(
  e: React.MouseEvent | MouseEvent | TouchEvent,
): { x: number; y: number } | null {
  if ("touches" in e) {
    const t = e.touches[0] ?? e.changedTouches[0];
    return t ? { x: t.clientX, y: t.clientY } : null;
  }
  return { x: e.clientX, y: e.clientY };
}

/** ドラッグ中のパラメータ更新とサーバー状態を統合してノード一覧を更新する。 */
function mergeGraphWithDraggingParams(
  incoming: Graph,
  prevGraph: Graph | null,
  draggingParams: Set<string>,
): Graph {
  if (!prevGraph || draggingParams.size === 0) return incoming;
  const prevMap = new Map(prevGraph.nodes.map((n) => [n.id, n]));
  return {
    ...incoming,
    nodes: incoming.nodes.map((n) => {
      const prev = prevMap.get(n.id);
      if (!prev) return n;
      let merged: Record<string, number> | null = null;
      for (const key of Object.keys(prev.params)) {
        if (draggingParams.has(`${n.id}:${key}`)) {
          if (!merged) merged = { ...n.params };
          merged[key] = prev.params[key];
        }
      }
      return merged ? { ...n, params: merged } : n;
    }),
  };
}

export interface WorkspaceProps {
  isKiosk?: boolean;
  state: ServerState;
  graph: Graph;
  status: Status | null;
  system: SystemState | null;
  connected: boolean;
  listeningOutId: string | null;
  bufferMs: number;
  stats: PlayerStats | null;
  player: PcmPlayer;
  draggingNodeIdsRef: React.MutableRefObject<Set<string>>;
  onSend: (cmd: Parameters<Connection["send"]>[0]) => void;
  onSystemChange: (s: SystemState) => void;
  onChangeParam: (nodeId: string, paramId: string, v: number) => void;
  onDraggingParam: (nodeId: string, paramId: string, dragging: boolean) => void;
  onApplyPreset: (nodeId: string, values: Record<string, number>) => void;
  onPlayInput: (nodeId: string, playing: boolean) => void;
  onListenOutput: (nodeId: string) => void;
  onChangeBufferMs: (ms: number) => void;
}

export function FlowWorkspace({
  isKiosk = false,
  state,
  graph,
  status,
  system,
  connected,
  listeningOutId,
  bufferMs,
  stats,
  player,
  draggingNodeIdsRef,
  onSend,
  onSystemChange,
  onChangeParam,
  onDraggingParam,
  onApplyPreset,
  onPlayInput,
  onListenOutput,
  onChangeBufferMs,
}: WorkspaceProps) {
  const reactFlow = useReactFlow<PedalFlowNode, CableFlowEdge>();
  const canvasWrapRef = useRef<HTMLDivElement | null>(null);
  const didFitViewRef = useRef(false);
  const dragStartPosRef = useRef<Map<string, { x: number; y: number }>>(new Map());
  const lastServerGraphRef = useRef<Graph | null>(null);
  const reconnectingRef = useRef<{ edgeId: string; succeeded: boolean } | null>(null);
  const dragCableSamplesRef = useRef<CableSample[] | null>(null);
  const dragNodeSizeRef = useRef<{ width: number; height: number }>({ width: 160, height: 100 });
  const insertTargetRef = useRef<string | null>(null);
  const trashZoneRef = useRef<HTMLDivElement | null>(null);
  const trashHoverRef = useRef(false);

  const [rfNodes, setRfNodes] = useState<PedalFlowNode[]>([]);
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [selectedEdgeId, setSelectedEdgeId] = useState<string | null>(null);
  const [cableTap, setCableTap] = useState<{ x: number; y: number } | null>(null);
  const [reconnectingEdgeId, setReconnectingEdgeId] = useState<string | null>(null);
  const [insertState, setInsertState] = useState<{ edgeId: string; nodeId: string } | null>(null);
  const [placing, setPlacing] = useState(false);
  const [draggingNodeId, setDraggingNodeId] = useState<string | null>(null);
  const [trashHover, setTrashHover] = useState(false);
  const [pendingDropLink, setPendingDropLink] = useState<PendingDropLink | null>(null);
  const isCaptiveLaunch = useMemo(() => new URLSearchParams(window.location.search).has("wifi"), []);
  const [browserOpen, setBrowserOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(isCaptiveLaunch);
  const [settingsCategory, setSettingsCategory] = useState<SettingsCategory | undefined>(
    isCaptiveLaunch ? "wifi" : undefined,
  );
  const [modModal, setModModal] = useState<{ nodeId: string; readOnly: boolean } | null>(null);
  const metricsDebug = useMemo(
    () => Boolean(system?.developer.metrics) || hasDebugQueryParam(),
    [system?.developer.metrics],
  );

  const dragFrom = useConnection((c) =>
    c.inProgress && c.fromHandle
      ? {
          nodeId: c.fromHandle.nodeId,
          handleId: c.fromHandle.id ?? null,
          handleType: c.fromHandle.type,
        }
      : null,
  );
  const clickStartHandle = useConnectionStore((s) => s.connectionClickStartHandle);
  const updateConnectionClickStart = useOptionsStore((s) => s.updateConnectionClickStart);

  // @xyflow/react の EdgeUpdater は onMouseDown しか持たないため、タッチ操作でもプラグを掴めるようにする
  useEffect(() => {
    const el = canvasWrapRef.current;
    if (!el) return;
    const onTouchStart = (e: TouchEvent) => {
      if (e.touches.length !== 1) return;
      const target = e.target as Element | null;
      const updater = target?.closest(".react-flow__edgeupdater");
      if (!updater) return;
      const t = e.touches[0];
      e.preventDefault();
      updater.dispatchEvent(
        new MouseEvent("mousedown", {
          bubbles: true,
          cancelable: true,
          button: 0,
          buttons: 1,
          clientX: t.clientX,
          clientY: t.clientY,
          screenX: t.screenX,
          screenY: t.screenY,
          view: window,
        }),
      );
    };
    el.addEventListener("touchstart", onTouchStart, { capture: true, passive: false });
    return () => el.removeEventListener("touchstart", onTouchStart, { capture: true });
  }, []);
  const openInspector = useCallback((id: string) => {
    setSelectedNodeId(id);
    setSelectedEdgeId(null);
  }, []);

  const catalogMap = useMemo(() => {
    const m = new Map<string, Product>();
    for (const p of state.catalog.products) m.set(p.id, p);
    return m;
  }, [state.catalog.products]);

  const makeNodeData = useCallback(
    (gNode: GraphNode): PedalNodeData => {
      const data: SwitcherData = {
        node: gNode,
        product: catalogMap.get(gNode.kind),
        onLongPress: placing ? undefined : openInspector,
        onParam: placing ? undefined : onChangeParam,
        onDraggingParam,
      };
      if (gNode.kind === "switcher") {
        data.returns = Array.from({ length: LOOPS }, (_, l) =>
          graph.cables.some((c) => c.to === gNode.id && c.to_port === `ret${l + 1}`),
        );
      }
      return data;
    },
    [catalogMap, openInspector, graph.cables, onChangeParam, onDraggingParam, placing],
  );

  const nodeLive = useMemo<NodeLive>(
    () => ({
      status,
      listeningOutId,
      iface: state.interface,
      devices: state.devices,
      debug: metricsDebug,
    }),
    [listeningOutId, metricsDebug, state.devices, state.interface, status],
  );

  // サーバーから新しい graph が届いたときは座標もサーバーを正として描き直す（ドラッグ中のみ手元を優先）
  useEffect(() => {
    const graphStructureOrServerChanged = lastServerGraphRef.current !== graph;
    lastServerGraphRef.current = graph;

    setRfNodes((prev) => {
      const prevMap = new Map(prev.map((n) => [n.id, n]));
      return graph.nodes.map((gNode) => {
        const existing = prevMap.get(gNode.id);
        const keepHandPos =
          existing &&
          (draggingNodeIdsRef.current.has(gNode.id) || !graphStructureOrServerChanged);
        return {
          id: gNode.id,
          type: "pedal",
          // 固定中の機材から始めたドラッグを背景のパンに渡さない。
          className: "nopan",
          position: keepHandPos ? existing.position : { x: gNode.x, y: gNode.y },
          // 更新のたびに React Flow が未計測とみなしてノードを隠さないよう、実測値を引き継ぐ。
          measured: existing?.measured,
          selected: gNode.id === selectedNodeId,
          data: makeNodeData(gNode),
        };
      });
    });

    if (!didFitViewRef.current && graph.nodes.length > 0) {
      didFitViewRef.current = true;
      requestAnimationFrame(() => {
        // 箱が少ないときに大きくなりすぎないよう、等倍までにする
        void reactFlow.fitView({ padding: 0.25, maxZoom: 1, duration: 0 });
      });
    }
  }, [graph, makeNodeData, selectedNodeId, draggingNodeIdsRef, reactFlow]);

  // 消されたノード・ケーブルの選択状態を整理する
  useEffect(() => {
    if (selectedNodeId && !graph.nodes.some((n) => n.id === selectedNodeId)) {
      setSelectedNodeId(null);
    }
    if (modModal && !graph.nodes.some((n) => n.id === modModal.nodeId)) {
      setModModal(null);
    }
    if (selectedEdgeId && !graph.cables.some((c) => c.id === selectedEdgeId)) {
      setSelectedEdgeId(null);
    }
  }, [graph, selectedNodeId, modModal, selectedEdgeId]);

  const handleDisconnect = useCallback(
    (id: string) => {
      onSend({ t: "disconnect", id });
      setSelectedEdgeId((prev) => (prev === id ? null : prev));
    },
    [onSend],
  );

  const rfEdges = useMemo<CableFlowEdge[]>(() => {
    const kindOf = new Map(graph.nodes.map((n) => [n.id, n.kind]));
    return graph.cables.map((c) => {
      const isSelected = c.id === selectedEdgeId;
      const isInsertTarget = c.id === insertState?.edgeId;
      return {
        id: c.id,
        source: c.from,
        target: c.to,
        sourceHandle: handleIdOf(kindOf.get(c.from), c.from_port, "out"),
        targetHandle: handleIdOf(kindOf.get(c.to), c.to_port, "in"),
        type: "cable",
        selected: isSelected,
        zIndex: isInsertTarget ? 2000 : undefined,
        data:
          isSelected || isInsertTarget
            ? {
                tap: isSelected ? cableTap ?? undefined : undefined,
                onDisconnect: isSelected ? handleDisconnect : undefined,
                insertTarget: isInsertTarget,
              }
            : {},
      };
    });
  }, [graph.cables, graph.nodes, selectedEdgeId, insertState?.edgeId, cableTap, handleDisconnect]);

  const activeOrigin = useMemo<ConnectOrigin | null>(() => {
    if (dragFrom) return dragFrom;
    if (clickStartHandle) {
      return {
        nodeId: clickStartHandle.nodeId,
        handleId: clickStartHandle.id ?? null,
        handleType: clickStartHandle.type,
      };
    }
    return null;
  }, [dragFrom, clickStartHandle]);

  const insertNodeId = insertState?.nodeId ?? null;
  const deleteNodeId = trashHover ? draggingNodeId : null;
  const connectGuide = useMemo<ConnectGuide>(() => {
    if (!activeOrigin) {
      return { origin: null, insertNodeId, deleteNodeId, handleClass: () => "" };
    }
    const validTargets = new Set<string>();
    const originPort = portOf(activeOrigin.handleId);
    const handlesOf = (n: GraphNode): Array<{ id: string | null; type: "source" | "target" }> => {
      if (n.kind === "input") return [{ id: null, type: "source" }];
      if (n.kind === "output") return [{ id: null, type: "target" }];
      if (n.kind === "switcher") {
        return [
          { id: "in", type: "target" },
          { id: "out", type: "source" },
          ...Array.from({ length: LOOPS }, (_, l) => ({
            id: `send${l + 1}`,
            type: "source" as const,
          })),
          ...Array.from({ length: LOOPS }, (_, l) => ({
            id: `ret${l + 1}`,
            type: "target" as const,
          })),
        ];
      }
      return [
        { id: null, type: "target" },
        { id: null, type: "source" },
      ];
    };

    for (const n of graph.nodes) {
      for (const h of handlesOf(n)) {
        if (h.type === activeOrigin.handleType) continue;
        const ok =
          activeOrigin.handleType === "source"
            ? canConnectInGraph(
                graph,
                activeOrigin.nodeId,
                originPort,
                n.id,
                portOf(h.id),
                reconnectingEdgeId,
              )
            : canConnectInGraph(
                graph,
                n.id,
                portOf(h.id),
                activeOrigin.nodeId,
                originPort,
                reconnectingEdgeId,
              );
        if (ok) validTargets.add(`${n.id}:${h.type}:${portOf(h.id)}`);
      }
    }

    return {
      origin: activeOrigin,
      insertNodeId,
      deleteNodeId,
      handleClass: (nodeId, handleId, handleType) => {
        const p = portOf(handleId);
        if (
          nodeId === activeOrigin.nodeId &&
          p === originPort &&
          handleType === activeOrigin.handleType
        ) {
          return "is-connect-origin";
        }
        return validTargets.has(`${nodeId}:${handleType}:${p}`)
          ? "is-connect-valid"
          : "is-connect-invalid";
      },
    };
  }, [activeOrigin, deleteNodeId, graph, insertNodeId, reconnectingEdgeId]);

  const isInTrash = useCallback((e: React.MouseEvent | MouseEvent | TouchEvent) => {
    const rect = trashZoneRef.current?.getBoundingClientRect();
    const pos = pointerClientPos(e);
    if (!rect || !pos) return false;
    return pos.x >= rect.left && pos.x <= rect.right && pos.y >= rect.top && pos.y <= rect.bottom;
  }, []);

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
      trashHoverRef.current = false;
      setTrashHover(false);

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
      if (overTrash !== trashHoverRef.current) {
        trashHoverRef.current = overTrash;
        setTrashHover(overTrash);
      }
      if (overTrash) {
        if (insertTargetRef.current !== null) {
          insertTargetRef.current = null;
          setInsertState(null);
        }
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
      const start = dragStartPosRef.current.get(node.id);
      dragStartPosRef.current.delete(node.id);
      const droppedInTrash = trashHoverRef.current || isInTrash(e);
      const insertEdgeId = insertTargetRef.current;
      setDraggingNodeId(null);
      trashHoverRef.current = false;
      setTrashHover(false);
      dragCableSamplesRef.current = null;
      insertTargetRef.current = null;
      setInsertState(null);

      if (droppedInTrash) {
        onSend({ t: "remove_node", id: node.id });
        setSelectedNodeId((prev) => (prev === node.id ? null : prev));
        return;
      }

      if (insertEdgeId) {
        const targetCable = graph.cables.find((c) => c.id === insertEdgeId);
        onSend({
          t: "move_node",
          id: node.id,
          x: Math.round(node.position.x),
          y: Math.round(node.position.y),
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
      onSend({
        t: "move_node",
        id: node.id,
        x: Math.round(node.position.x),
        y: Math.round(node.position.y),
      });
    },
    [draggingNodeIdsRef, graph.cables, isInTrash, onSend],
  );

  const isValidConnection: IsValidConnection<CableFlowEdge> = useCallback(
    (conn) => {
      if (!conn.source || !conn.target) return false;
      return canConnectInGraph(
        graph,
        conn.source,
        portOf(conn.sourceHandle),
        conn.target,
        portOf(conn.targetHandle),
        reconnectingEdgeId,
      );
    },
    [graph, reconnectingEdgeId],
  );

  const onConnect = useCallback(
    (conn: FlowConnection) => {
      if (!conn.source || !conn.target) return;
      onSend({
        t: "connect",
        from: conn.source,
        to: conn.target,
        from_port: portOf(conn.sourceHandle),
        to_port: portOf(conn.targetHandle),
      });
    },
    [onSend],
  );

  const onConnectStart = useCallback(() => {
    updateConnectionClickStart(null);
  }, [updateConnectionClickStart]);

  const onConnectEnd = useCallback<OnConnectEnd>(
    (_e, connectionState) => {
      if (reconnectingRef.current) return;
      if (
        connectionState.isValid ||
        connectionState.toHandle ||
        !connectionState.fromHandle ||
        !connectionState.to
      ) {
        return;
      }
      const fh = connectionState.fromHandle;
      const x = fh.type === "source" ? connectionState.to.x : connectionState.to.x - 160;
      const y = connectionState.to.y - 50;
      setPendingDropLink({
        x: Math.round(x),
        y: Math.round(y),
        fromNodeId: fh.nodeId,
        fromHandleId: fh.id ?? null,
        fromHandleType: fh.type,
      });
      setBrowserOpen(true);
    },
    [],
  );

  const onReconnectStart = useCallback(
    (_e: React.MouseEvent, edge: CableFlowEdge) => {
      reconnectingRef.current = { edgeId: edge.id, succeeded: false };
      setReconnectingEdgeId(edge.id);
      setSelectedEdgeId((prev) => (prev === edge.id ? null : prev));
      updateConnectionClickStart(null);
    },
    [updateConnectionClickStart],
  );

  const onReconnect: OnReconnect<CableFlowEdge> = useCallback(
    (oldEdge, newConn) => {
      if (reconnectingRef.current) reconnectingRef.current.succeeded = true;
      if (!newConn.source || !newConn.target) return;
      const fromPort = portOf(newConn.sourceHandle);
      const toPort = portOf(newConn.targetHandle);
      if (
        newConn.source === oldEdge.source &&
        newConn.target === oldEdge.target &&
        fromPort === portOf(oldEdge.sourceHandle) &&
        toPort === portOf(oldEdge.targetHandle)
      ) {
        return;
      }
      onSend({
        t: "rewire",
        remove: [oldEdge.id],
        add: [
          {
            from: newConn.source,
            to: newConn.target,
            from_port: fromPort,
            to_port: toPort,
          },
        ],
      });
    },
    [onSend],
  );

  const onReconnectEnd = useCallback(
    (
      _e: MouseEvent | TouchEvent,
      edge: CableFlowEdge,
      _handleType: "source" | "target",
      connectionState: { toHandle: unknown },
    ) => {
      const rec = reconnectingRef.current;
      reconnectingRef.current = null;
      setReconnectingEdgeId(null);
      if (rec?.succeeded) return;
      if (!connectionState.toHandle) {
        onSend({ t: "disconnect", id: edge.id });
      }
    },
    [onSend],
  );

  const handleAddNode = useCallback(
    (kind: string) => {
      setSelectedNodeId(null);
      if (pendingDropLink) {
        const link: NodeLink =
          pendingDropLink.fromHandleType === "source"
            ? { from: pendingDropLink.fromNodeId, from_port: portOf(pendingDropLink.fromHandleId) }
            : { to: pendingDropLink.fromNodeId, to_port: portOf(pendingDropLink.fromHandleId) };
        onSend({
          t: "add_node",
          kind,
          x: pendingDropLink.x,
          y: pendingDropLink.y,
          link,
        });
        setPendingDropLink(null);
        setBrowserOpen(false);
        return;
      }

      const rect = canvasWrapRef.current?.getBoundingClientRect();
      const base = rect
        ? reactFlow.screenToFlowPosition({
            x: rect.left + rect.width / 2,
            y: rect.top + rect.height / 2,
          })
        : { x: 400, y: 200 };

      let x = base.x - 80;
      let y = base.y - 36;
      for (let i = 0; i < 8; i++) {
        const collides = graph.nodes.some(
          (n) => Math.abs(n.x - x) < 28 && Math.abs(n.y - y) < 28,
        );
        if (!collides) break;
        x += 32;
        y += 32;
      }

      onSend({
        t: "add_node",
        kind,
        x: Math.round(x),
        y: Math.round(y),
      });
      setBrowserOpen(false);
    },
    [graph.nodes, onSend, pendingDropLink, reactFlow],
  );

  const selectedNode = useMemo(
    () => (selectedNodeId ? graph.nodes.find((n) => n.id === selectedNodeId) ?? null : null),
    [graph.nodes, selectedNodeId],
  );

  const selectedProduct = selectedNode ? catalogMap.get(selectedNode.kind) : undefined;

  const modNode = useMemo(
    () => (modModal ? graph.nodes.find((n) => n.id === modModal.nodeId) ?? null : null),
    [graph.nodes, modModal],
  );
  const modProduct = modNode ? catalogMap.get(modNode.kind) : undefined;
  const modHasAdvanced = Boolean(modProduct?.params.some((p) => p.advanced));
  const modHasSchematic = Boolean(modProduct && getSchematic(modProduct.id));

  // タップ: エフェクトは ON/OFF、WAV の入力は再生/停止、ブラウザ出力は「この端末で聴く」の切り替え
  const handleNodeTap = useCallback(
    (id: string) => {
      const n = graph.nodes.find((x) => x.id === id);
      if (!n) return;
      if (n.kind === "input") {
        if (n.port === "wav") onPlayInput(id, !status?.node_meters?.[id]?.playing);
      } else if (n.kind === "output") {
        if (n.port === "browser") onListenOutput(id);
      } else if (n.kind === "switcher") {
        // ループはフットスイッチで切り替える。箱のタップでは何もしない
      } else {
        onSend({ t: "node_bypass", id, on: !n.bypass });
      }
    },
    [graph.nodes, onListenOutput, onPlayInput, onSend, status],
  );

  return (
    <>
      <TopBar
        state={state}
        graph={graph}
        status={status}
        connected={connected}
        debug={metricsDebug}
        hasRollback={Boolean(system?.update.rollback)}
        onOpenSettings={() => {
          setSettingsCategory(system?.update.rollback ? "update" : undefined);
          setSettingsOpen(true);
        }}
      />

      <div className="canvas-wrap" ref={canvasWrapRef}>
        <NodeLiveContext.Provider value={nodeLive}>
          <ConnectGuideContext.Provider value={connectGuide}>
            <PedalDefs />
            <ReactFlow
              nodesDraggable={placing}
              nodes={rfNodes}
              edges={rfEdges}
              nodeTypes={NODE_TYPES}
              edgeTypes={EDGE_TYPES}
              connectionLineComponent={CableConnectionLine}
              onNodesChange={onNodesChange}
              onNodeDragStart={onNodeDragStart}
              onNodeDrag={onNodeDrag}
              onNodeDragStop={onNodeDragStop}
              onNodeClick={(e, node) => {
                if ((e.target as Element).closest(".react-flow__handle")) return;
                if (clickStartHandle) {
                  updateConnectionClickStart(null);
                  return;
                }
                if (placing) return;
                const target = e.target as Element;
                if (target.closest(".is-pedal") && !target.closest(".pedal-footswitch")) {
                  openInspector(node.id);
                  return;
                }
                handleNodeTap(node.id);
              }}
              onEdgeClick={(e, edge) => {
                if (clickStartHandle) updateConnectionClickStart(null);
                setCableTap(reactFlow.screenToFlowPosition({ x: e.clientX, y: e.clientY }));
                setSelectedEdgeId(edge.id);
                setSelectedNodeId(null);
              }}
              onPaneClick={() => {
                setSelectedNodeId(null);
                setSelectedEdgeId(null);
              }}
              onConnect={onConnect}
              onConnectStart={onConnectStart}
              onConnectEnd={onConnectEnd}
              edgesReconnectable
              reconnectRadius={22}
              onReconnectStart={onReconnectStart}
              onReconnect={onReconnect}
              onReconnectEnd={onReconnectEnd}
              connectOnClick
              isValidConnection={isValidConnection}
              connectionRadius={32}
              connectionDragThreshold={8}
              nodeDragThreshold={6}
              panOnDrag
              zoomOnPinch
              zoomOnDoubleClick={false}
              deleteKeyCode={null}
              minZoom={0.35}
              maxZoom={2.5}
              className="dark"
              proOptions={{ hideAttribution: true }}
            />
          </ConnectGuideContext.Provider>
        </NodeLiveContext.Provider>

        {clickStartHandle && (
          <div className="tap-connect-hint" role="status">
            <span>つなぐ先の端子をタップ（同じ端子・空白で取消）</span>
            <button
              type="button"
              className="tap-connect-cancel"
              onClick={() => updateConnectionClickStart(null)}
            >
              取消
            </button>
          </div>
        )}

        <button
          type="button"
          className="placement-button"
          aria-label="配置モード"
          aria-pressed={placing}
          onClick={() => {
            setSelectedNodeId(null);
            setPlacing((prev) => !prev);
          }}
        >
          <Hand size={20} aria-hidden="true" />
        </button>

        <button
          type="button"
          className="fit-view-button"
          onClick={() => void reactFlow.fitView({ padding: 0.25, maxZoom: 1, duration: 250 })}
          aria-label="全体を表示"
          title="全体を表示"
        >
          <svg
            viewBox="0 0 24 24"
            className="fit-view-icon"
            aria-hidden="true"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            strokeLinejoin="round"
          >
            <path d="M4 9V5a1 1 0 0 1 1-1h4" />
            <path d="M15 4h4a1 1 0 0 1 1 1v4" />
            <path d="M20 15v4a1 1 0 0 1-1 1h-4" />
            <path d="M9 20H5a1 1 0 0 1-1-1v-4" />
          </svg>
        </button>

        {/* iOS Safari でタップが効かなくなるのを防ぐため、出し入れせずクラスで切り替える */}
        <div
          ref={trashZoneRef}
          className={`trash-zone ${draggingNodeId ? "is-visible" : ""} ${trashHover ? "is-over" : ""}`}
          aria-label="離すと消す"
          aria-hidden={!draggingNodeId}
        >
          <div className="trash-zone-inner">
            <svg
              viewBox="0 0 24 24"
              className="trash-zone-icon"
              aria-hidden="true"
              fill="none"
              stroke="currentColor"
              strokeWidth="2"
              strokeLinecap="round"
              strokeLinejoin="round"
            >
              <path d="M3 6h18" />
              <path d="M9 6V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2" />
              <path d="M5 6l1 14a2 2 0 0 0 2 2h8a2 2 0 0 0 2-2l1-14" />
              <line x1="10" y1="11" x2="10" y2="17" />
              <line x1="14" y1="11" x2="14" y2="17" />
            </svg>
          </div>
        </div>

        <button
          type="button"
          className="fab-add"
          onClick={() => {
            setPendingDropLink(null);
            setBrowserOpen(true);
          }}
          aria-label="機材を追加"
        >
          ＋
        </button>

        {selectedNode && (
          <InspectorPanel
            node={selectedNode}
            product={selectedProduct}
            state={state}
            status={status}
            paramValues={selectedNode.params}
            listeningOutId={listeningOutId}
            bufferMs={bufferMs}
            stats={stats}
            player={player}
            onClose={() => setSelectedNodeId(null)}
            onChangeParam={onChangeParam}
            onDraggingParam={onDraggingParam}
            onApplyPreset={onApplyPreset}
            onToggleBypass={(id, on) => onSend({ t: "node_bypass", id, on })}
            onRemoveNode={(id) => {
              onSend({ t: "remove_node", id });
              setSelectedNodeId(null);
            }}
            onSelectPort={(id, port) => onSend({ t: "node_port", id, port })}
            onTogglePlay={onPlayInput}
            onSelectSample={(id, sample) => onSend({ t: "node_sample", id, sample })}
            onSeek={(id, pos) => onSend({ t: "seek", id, pos })}
            onLoop={(id, start, end) => onSend({ t: "loop", id, start, end })}
            onListenOutput={onListenOutput}
            onChangeBufferMs={onChangeBufferMs}
            onOpenMod={(id) => setModModal({ nodeId: id, readOnly: false })}
            onOpenSchematic={(id) => setModModal({ nodeId: id, readOnly: true })}
          />
        )}
      </div>

      {browserOpen && (
        <GearBrowser
          catalog={state.catalog}
          linkDirection={
            pendingDropLink
              ? pendingDropLink.fromHandleType === "source"
                ? "from_source"
                : "from_target"
              : undefined
          }
          onSelect={handleAddNode}
          onClose={() => {
            setBrowserOpen(false);
            setPendingDropLink(null);
          }}
        />
      )}

      {settingsOpen && (
        <SettingsModal
          bufferSize={state.buffer_size}
          system={system}
          initialCategory={settingsCategory}
          isKiosk={isKiosk}
          isCaptiveLaunch={isCaptiveLaunch}
          onChangeBufferSize={(size) => onSend({ t: "set_buffer_size", size })}
          onSystemChange={onSystemChange}
          onClose={() => setSettingsOpen(false)}
        />
      )}

      {modModal &&
        modNode &&
        !modNode.missing &&
        modProduct &&
        (modModal.readOnly ? modHasSchematic : modHasAdvanced) && (
          <ModifyModal
            node={modNode}
            product={modProduct}
            paramValues={modNode.params}
            readOnly={modModal.readOnly}
            onClose={() => setModModal(null)}
            onChangeParam={onChangeParam}
            onDraggingParam={onDraggingParam}
            onApplyPreset={onApplyPreset}
          />
        )}
    </>
  );
}

function AppContent() {
  const toast = useToast();
  const isKiosk = useMemo(
    () => new URLSearchParams(window.location.search).has("kiosk") && window.parent !== window,
    [],
  );
  const [state, setState] = useState<ServerState | null>(null);
  const [graph, setGraph] = useState<Graph | null>(null);
  const [status, setStatus] = useState<Status | null>(null);
  const [systemState, setSystemState] = useState<SystemState | null>(null);
  const [connected, setConnected] = useState(false);
  const [synced, setSynced] = useState(false);
  const [stats, setStats] = useState<PlayerStats | null>(null);
  const [listeningOutId, setListeningOutId] = useState<string | null>(null);
  const [bufferMs, setBufferMs] = useState(150);

  const conn = useRef<Connection | null>(null);
  const readyOnceRef = useRef(false);
  const tapDebugRef = useRef<TapDebugController | null>(null);
  const player = useRef<PcmPlayer>(new PcmPlayer());
  const headerBytesRef = useRef<number>(4);
  const draggingNodeIdsRef = useRef<Set<string>>(new Set());
  const draggingParamsRef = useRef<Set<string>>(new Set());
  const pendingParamsRef = useRef<Map<string, { id: string; param: string; v: number }>>(
    new Map(),
  );
  const rafRef = useRef<number | null>(null);
  const lastToastRef = useRef<{ message: string; at: number } | null>(null);

  const showError = useCallback(
    (message: string) => {
      const now = Date.now();
      const last = lastToastRef.current;
      if (last && last.message === message && now - last.at < 5000) {
        return;
      }
      lastToastRef.current = { message, at: now };
      toast(message, "warn");
    },
    [toast],
  );

  useEffect(() => {
    player.current.onStats = setStats;
    const c = new Connection({
      onState: (s) => {
        headerBytesRef.current = s.audio?.header_bytes ?? 4;
        setState(s);
        setGraph((prev) =>
          mergeGraphWithDraggingParams(s.graph, prev, draggingParamsRef.current),
        );
        setSynced(true);
      },
      onGraph: (g) => {
        setGraph((prev) =>
          mergeGraphWithDraggingParams(g, prev, draggingParamsRef.current),
        );
      },
      onNodeParam: (id, param, v) => {
        if (draggingParamsRef.current.has(`${id}:${param}`)) return;
        setGraph((prev) => {
          if (!prev) return prev;
          return {
            ...prev,
            nodes: prev.nodes.map((n) =>
              n.id === id ? { ...n, params: { ...n.params, [param]: v } } : n,
            ),
          };
        });
      },
      onStatus: setStatus,
      onSystem: setSystemState,
      onAudio: (buf) => player.current.push(buf, headerBytesRef.current),
      onError: showError,
      onConnection: (isConnected) => {
        setConnected(isConnected);
        if (!isConnected) {
          setSynced(false);
        } else {
          fetchSystemState().then(setSystemState).catch(() => {});
        }
      },
    });
    conn.current = c;
    const tapDebug = createTapDebug((msg) => c.send({ t: "debug", msg }));
    tapDebugRef.current = tapDebug;
    if (hasDebugQueryParam()) {
      tapDebug.setEnabled(true);
    }
    return () => {
      if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
      tapDebug.destroy();
      tapDebugRef.current = null;
      c.close();
    };
  }, [showError]);

  useEffect(() => {
    tapDebugRef.current?.setEnabled(Boolean(systemState?.developer.metrics) || hasDebugQueryParam());
  }, [systemState?.developer.metrics]);

  useEffect(() => {
    if (!isKiosk) return;
    document.documentElement.classList.add("is-kiosk");
    window.parent.postMessage({ type: "vertfx-kiosk", status: "booting" }, "*");
    return () => {
      document.documentElement.classList.remove("is-kiosk");
    };
  }, [isKiosk]);

  useEffect(() => {
    if (!isKiosk) return;
    if (connected && synced && state && graph) {
      readyOnceRef.current = true;
      window.parent.postMessage({ type: "vertfx-kiosk", status: "ready" }, "*");
    } else if (!connected && readyOnceRef.current) {
      window.parent.postMessage({ type: "vertfx-kiosk", status: "reconnecting" }, "*");
    }
  }, [isKiosk, connected, synced, state, graph]);

  const send = useCallback((cmd: Parameters<Connection["send"]>[0]) => {
    conn.current?.send(cmd);
  }, []);

  // つまみ操作は描画フレームごとにまとめて送る
  const handleChangeParam = useCallback((nodeId: string, paramId: string, v: number) => {
    setGraph((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        nodes: prev.nodes.map((n) =>
          n.id === nodeId ? { ...n, params: { ...n.params, [paramId]: v } } : n,
        ),
      };
    });
    pendingParamsRef.current.set(`${nodeId}:${paramId}`, { id: nodeId, param: paramId, v });
    if (rafRef.current === null) {
      rafRef.current = requestAnimationFrame(() => {
        rafRef.current = null;
        for (const item of pendingParamsRef.current.values()) {
          conn.current?.send({ t: "node_param", id: item.id, param: item.param, v: item.v });
        }
        pendingParamsRef.current.clear();
      });
    }
  }, []);

  const handleDraggingParam = useCallback((nodeId: string, paramId: string, dragging: boolean) => {
    const key = `${nodeId}:${paramId}`;
    if (dragging) {
      draggingParamsRef.current.add(key);
    } else {
      window.setTimeout(() => draggingParamsRef.current.delete(key), 300);
    }
  }, []);

  const handleApplyPreset = useCallback((nodeId: string, values: Record<string, number>) => {
    setGraph((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        nodes: prev.nodes.map((n) =>
          n.id === nodeId ? { ...n, params: { ...n.params, ...values } } : n,
        ),
      };
    });
    for (const [param, v] of Object.entries(values)) {
      conn.current?.send({ t: "node_param", id: nodeId, param, v });
    }
  }, []);

  const startListen = useCallback(
    async (outId: string) => {
      try {
        await player.current.start(bufferMs);
        player.current.reset();
        conn.current?.listen(true, outId);
        setListeningOutId(outId);
      } catch (e) {
        showError(`音を出せない: ${e}`);
      }
    },
    [bufferMs, showError],
  );

  const stopListen = useCallback(async () => {
    conn.current?.listen(false);
    await player.current.suspend();
    setListeningOutId(null);
  }, []);

  const toggleListenOutput = useCallback(
    async (outId: string) => {
      if (listeningOutId === outId) {
        await stopListen();
      } else {
        await startListen(outId);
      }
    },
    [listeningOutId, startListen, stopListen],
  );

  // 最後に聴いた出力。再生を始めたときに、聴いていなければここ（無ければ最初のブラウザ出力）を聴き始める
  const lastOutRef = useRef<string | null>(null);
  useEffect(() => {
    if (listeningOutId) lastOutRef.current = listeningOutId;
  }, [listeningOutId]);

  const playInput = useCallback(
    (id: string, playing: boolean) => {
      conn.current?.send({ t: "play", id, playing });
      if (!playing || listeningOutId || !graph) return;
      const outs = graph.nodes.filter((n) => n.kind === "output" && n.port === "browser");
      const target = outs.find((n) => n.id === lastOutRef.current) ?? outs[0];
      // タップの中で呼ぶ（iOS は、画面に触れたときでないと音を鳴らし始められない）
      if (target) void startListen(target.id);
    },
    [graph, listeningOutId, startListen],
  );

  // 聴いている出力ノードが消えたりブラウザ出力でなくなったりしたら聴取を止める
  useEffect(() => {
    if (!listeningOutId || !graph) return;
    const target = graph.nodes.find((n) => n.id === listeningOutId);
    if (!target || target.kind !== "output" || target.port !== "browser") {
      conn.current?.listen(false);
      void player.current.suspend();
      setListeningOutId(null);
    }
  }, [graph, listeningOutId]);

  const handleChangeBufferMs = useCallback((ms: number) => {
    setBufferMs(ms);
    player.current.setTarget(ms);
  }, []);

  if (!state || !graph) {
    return (
      <div className="nui-app" data-theme="dark">
        <LoadingState
          fill
          message={connected ? "読み込み中…" : "サーバーに接続しています…"}
        />
      </div>
    );
  }

  return (
    <div className="nui-app" data-theme="dark">
      <ReactFlowProvider>
        <FlowWorkspace
          isKiosk={isKiosk}
          state={state}
          graph={graph}
          status={status}
          system={systemState}
          connected={connected}
          listeningOutId={listeningOutId}
          bufferMs={bufferMs}
          stats={stats}
          player={player.current}
          draggingNodeIdsRef={draggingNodeIdsRef}
          onSend={send}
          onSystemChange={setSystemState}
          onChangeParam={handleChangeParam}
          onDraggingParam={handleDraggingParam}
          onApplyPreset={handleApplyPreset}
          onPlayInput={playInput}
          onListenOutput={(id) => void toggleListenOutput(id)}
          onChangeBufferMs={handleChangeBufferMs}
        />
      </ReactFlowProvider>
    </div>
  );
}

export default function App() {
  return (
    <NuageUIProvider>
      <ToastProvider duration={5000}>
        <AppContent />
      </ToastProvider>
    </NuageUIProvider>
  );
}
