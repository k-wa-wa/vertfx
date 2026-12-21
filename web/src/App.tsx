import { Hand, LayoutList, Trash2 } from "lucide-react";
import { LoadingState, NuageUIProvider, Presence, ToastProvider, usePrefersReducedMotion, useToast } from "@nuage/ui";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ReactFlow,
  ReactFlowProvider,
  useConnection,
  useConnectionStore,
  useOptionsStore,
  useReactFlow,
  useUpdateNodeInternals,
  type Connection as FlowConnection,
  type IsValidConnection,
  type OnConnectEnd,
  type OnNodeDrag,
  type OnNodesChange,
  type OnReconnect,
} from "@xyflow/react";

import {
  Connection,
  fetchSystemState,
  normalizeSystemState,
  type Graph,
  type GraphNode,
  type LiveState,
  type MidiStatus,
  type NodeLink,
  type Product,
  type ServerState,
  type Status,
  type SystemState,
} from "./api";
import { AlignedBoard } from "./AlignedBoard";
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
import { I18nProvider } from "./i18n/I18nProvider";
import { useT } from "./i18n/t";
import { InspectorPanel } from "./InspectorPanel";
import { MidiDemoPad } from "./MidiDemoPad";
import { ModifyModal } from "./ModifyModal";
import { PatchSetlistModal } from "./PatchSetlistModal";
import { SceneBar } from "./SceneBar";
import { SceneEditModal } from "./SceneEditModal";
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
import { SystemOverlay, resolveSystemOverlayMode } from "./SystemOverlay";
import {
  createTapDebug,
  hasDebugQueryParam,
  type TapDebugController,
} from "./tapdebug";

const NODE_TYPES = { pedal: PedalNode, switcher: SwitcherNode };
const EDGE_TYPES = { cable: CableEdge };

interface PendingDropLink {
  x: number;
  y: number;
  fromNodeId: string;
  fromHandleId: string | null;
  fromHandleType: "source" | "target";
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
  live?: LiveState | null;
  midi?: MidiStatus | null;
  status: Status | null;
  system: SystemState | null;
  connected: boolean;
  listeningOutId: string | null;
  bufferMs: number;
  stats: PlayerStats | null;
  draggingNodeIdsRef: React.MutableRefObject<Set<string>>;
  onSend: (cmd: Parameters<Connection["send"]>[0]) => void;
  onSystemChange: (s: SystemState) => void;
  onChangeParam: (nodeId: string, paramId: string, v: number) => void;
  onDraggingParam: (nodeId: string, paramId: string, dragging: boolean) => void;
  onApplyPreset: (nodeId: string, values: Record<string, number>) => void;
  onListenOutput: (nodeId: string) => void;
  onChangeBufferMs: (ms: number) => void;
}

export function FlowWorkspace({
  isKiosk = false,
  state,
  graph,
  live = null,
  midi = null,
  status,
  system,
  connected,
  listeningOutId,
  bufferMs,
  stats,
  draggingNodeIdsRef,
  onSend,
  onSystemChange,
  onChangeParam,
  onDraggingParam,
  onApplyPreset,
  onListenOutput,
  onChangeBufferMs,
}: WorkspaceProps) {
  const t = useT();
  const reducedMotion = usePrefersReducedMotion();
  const reactFlow = useReactFlow<PedalFlowNode, CableFlowEdge>();
  const updateNodeInternals = useUpdateNodeInternals();
  const updateNodeInternalsRef = useRef(updateNodeInternals);
  updateNodeInternalsRef.current = updateNodeInternals;

  const toggleBypass = (id: string, bypass: boolean) => {
    onSend({ t: "node_bypass", id, on: bypass });
  };

  const canvasWrapRef = useRef<HTMLDivElement | null>(null);
  const didFitViewRef = useRef(false);
  const dragStartPosRef = useRef<Map<string, { x: number; y: number }>>(new Map());
  const lastServerGraphRef = useRef<Graph | null>(null);
  const reconnectingRef = useRef<{ edgeId: string; succeeded: boolean } | null>(null);
  const dragCableSamplesRef = useRef<CableSample[] | null>(null);
  const dragNodeSizeRef = useRef<{ width: number; height: number }>({ width: 160, height: 100 });
  const insertTargetRef = useRef<string | null>(null);
  const trashZoneRef = useRef<HTMLDivElement | null>(null);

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
  const [settingsMidiPatchId, setSettingsMidiPatchId] = useState<string | undefined>(undefined);
  const [modNodeId, setModNodeId] = useState<string | null>(null);
  const [liveMode, setLiveMode] = useState(false);
  const [alignedView, setAlignedView] = useState(false);
  const [liveSheetOpen, setLiveSheetOpen] = useState(false);
  const [editingSceneId, setEditingSceneId] = useState<string | null>(null);
  const prevPatchIdRef = useRef<string | undefined>(live?.position.patch_id);
  const lastRfPatchIdRef = useRef<string | undefined>(live?.position.patch_id);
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
      const locked = placing || liveMode;
      const data: SwitcherData = {
        node: gNode,
        product: catalogMap.get(gNode.kind),
        onLongPress: locked ? undefined : openInspector,
        onParam: locked ? undefined : onChangeParam,
        // 配置・ライブモードへ切り替えたときに、ドラッグ中のつまみから終了通知を受け取るため常に渡す
        onDraggingParam,
      };
      if (gNode.kind === "switcher") {
        data.returns = Array.from({ length: LOOPS }, (_, l) =>
          graph.cables.some((c) => c.to === gNode.id && c.to_port === `ret${l + 1}`),
        );
      }
      return data;
    },
    [catalogMap, openInspector, graph.cables, onChangeParam, onDraggingParam, placing, liveMode],
  );

  // パッチが切り替わったらキャンバスを再フィットし、シーン編集や選択を整理する
  useEffect(() => {
    const pid = live?.position.patch_id;
    if (prevPatchIdRef.current !== pid) {
      prevPatchIdRef.current = pid;
      didFitViewRef.current = false;
      setSelectedNodeId(null);
      setSelectedEdgeId(null);
      setModNodeId(null);
      setEditingSceneId(null);
    }
  }, [live?.position.patch_id]);

  // ライブモード切り替え時は編集系の状態を閉じる
  const toggleLiveMode = useCallback(() => {
    setLiveMode((prev) => {
      const next = !prev;
      if (next) {
        setSelectedNodeId(null);
        setSelectedEdgeId(null);
        setPlacing(false);
        setBrowserOpen(false);
        setEditingSceneId(null);
        updateConnectionClickStart(null);
      }
      return next;
    });
  }, [updateConnectionClickStart]);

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
    const curPatchId = live?.position.patch_id;
    const samePatch = lastRfPatchIdRef.current === curPatchId;
    lastRfPatchIdRef.current = curPatchId;
    if (!samePatch) {
      didFitViewRef.current = false;
    }

    setRfNodes((prev) => {
      const prevMap = new Map(prev.map((n) => [n.id, n]));
      return graph.nodes.map((gNode) => {
        const existing = prevMap.get(gNode.id);
        const sameKind = existing?.data.node.kind === gNode.kind;
        const keepHandPos =
          samePatch &&
          sameKind &&
          (draggingNodeIdsRef.current.has(gNode.id) || !graphStructureOrServerChanged);
        return {
          id: gNode.id,
          type: gNode.kind === "switcher" ? "switcher" : "pedal",
          position: keepHandPos ? existing.position : { x: gNode.x, y: gNode.y },
          // パッチが替わったときや箱の種類が替わったときは端子・寸法を測り直す
          measured: samePatch && sameKind ? existing?.measured : undefined,
          selected: gNode.id === selectedNodeId,
          data: makeNodeData(gNode),
        };
      });
    });

    if (!samePatch && graph.nodes.length > 0) {
      const ids = graph.nodes.map((n) => n.id);
      requestAnimationFrame(() => {
        updateNodeInternalsRef.current(ids);
      });
    }

    if (!didFitViewRef.current && graph.nodes.length > 0) {
      didFitViewRef.current = true;
      requestAnimationFrame(() => {
        requestAnimationFrame(() => {
          // 箱が少ないときに大きくなりすぎないよう、等倍までにする
          void reactFlow.fitView({ padding: 0.25, maxZoom: 1, duration: 0 });
        });
      });
    }
  }, [graph, live?.position.patch_id, makeNodeData, selectedNodeId, draggingNodeIdsRef, reactFlow]);

  // 消されたノード・ケーブルの選択状態を整理する
  useEffect(() => {
    if (selectedNodeId && !graph.nodes.some((n) => n.id === selectedNodeId)) {
      setSelectedNodeId(null);
    }
    if (modNodeId && !graph.nodes.some((n) => n.id === modNodeId)) {
      setModNodeId(null);
    }
    if (selectedEdgeId && !graph.cables.some((c) => c.id === selectedEdgeId)) {
      setSelectedEdgeId(null);
    }
  }, [graph, selectedNodeId, modNodeId, selectedEdgeId]);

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
  // 長押しで面板を開いたまま動かしたときは、面板から消せるのでゴミ箱を出さない
  const trashEnabled = selectedNodeId === null;
  const deleteNodeId = trashEnabled && trashHover ? draggingNodeId : null;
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

  const isInTrash = useCallback(
    (e: React.MouseEvent | MouseEvent | TouchEvent) => {
      const rect = trashZoneRef.current?.getBoundingClientRect();
      const pos = "touches" in e ? (e.touches[0] ?? e.changedTouches[0]) : e;
      if (!trashEnabled || !rect || !pos) return false;
      const { clientX: x, clientY: y } = pos;
      return x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom;
    },
    [trashEnabled],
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
        onSend({ t: "remove_node", id: node.id });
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
      if (liveMode) return;
      if (!conn.source || !conn.target) return;
      onSend({
        t: "connect",
        from: conn.source,
        to: conn.target,
        from_port: portOf(conn.sourceHandle),
        to_port: portOf(conn.targetHandle),
      });
    },
    [liveMode, onSend],
  );

  const onConnectStart = useCallback(() => {
    if (liveMode) return;
    updateConnectionClickStart(null);
  }, [liveMode, updateConnectionClickStart]);

  const onConnectEnd = useCallback<OnConnectEnd>(
    (_e, connectionState) => {
      if (liveMode) return;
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
    [liveMode],
  );

  const onReconnectStart = useCallback(
    (_e: React.MouseEvent, edge: CableFlowEdge) => {
      if (liveMode) return;
      reconnectingRef.current = { edgeId: edge.id, succeeded: false };
      setReconnectingEdgeId(edge.id);
      setSelectedEdgeId((prev) => (prev === edge.id ? null : prev));
      updateConnectionClickStart(null);
    },
    [liveMode, updateConnectionClickStart],
  );

  const onReconnect: OnReconnect<CableFlowEdge> = useCallback(
    (oldEdge, newConn) => {
      if (liveMode) return;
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
    [liveMode, onSend],
  );

  const onReconnectEnd = useCallback(
    (
      _e: MouseEvent | TouchEvent,
      edge: CableFlowEdge,
      _handleType: "source" | "target",
      connectionState: { toHandle: unknown },
    ) => {
      if (liveMode) return;
      const rec = reconnectingRef.current;
      reconnectingRef.current = null;
      setReconnectingEdgeId(null);
      if (rec?.succeeded) return;
      if (!connectionState.toHandle) {
        onSend({ t: "disconnect", id: edge.id });
      }
    },
    [liveMode, onSend],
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
    () => (modNodeId ? graph.nodes.find((n) => n.id === modNodeId) ?? null : null),
    [graph.nodes, modNodeId],
  );
  const modProduct = modNode ? catalogMap.get(modNode.kind) : undefined;
  const modSchematic = modProduct ? getSchematic(modProduct.id) : undefined;

  const activePatch = useMemo(
    () => (live ? live.patches.find((p) => p.id === live.position.patch_id) ?? null : null),
    [live],
  );
  const editingSceneIdx = useMemo(
    () =>
      activePatch && editingSceneId
        ? activePatch.scenes.findIndex((s) => s.id === editingSceneId)
        : -1,
    [activePatch, editingSceneId],
  );
  const editingScene =
    activePatch && editingSceneIdx >= 0 ? activePatch.scenes[editingSceneIdx] : null;

  return (
    <>
      <TopBar
        state={state}
        graph={graph}
        status={status}
        connected={connected}
        debug={metricsDebug}
        hasRollback={Boolean(system?.update.rollback)}
        live={live}
        liveMode={liveMode}
        onToggleLiveMode={live ? toggleLiveMode : undefined}
        onOpenLiveSheet={live ? () => setLiveSheetOpen(true) : undefined}
        onOpenSettings={() => {
          setSettingsMidiPatchId(undefined);
          setSettingsCategory(system?.update.rollback ? "update" : undefined);
          setSettingsOpen(true);
        }}
      />

      <div className={`canvas-wrap ${liveMode ? "is-live-mode" : ""}`} ref={canvasWrapRef}>
        <NodeLiveContext.Provider value={nodeLive}>
          <ConnectGuideContext.Provider value={connectGuide}>
            <PedalDefs />
            <ReactFlow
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
                if (liveMode) return;
                if ((e.target as Element).closest(".react-flow__handle")) return;
                if (clickStartHandle) {
                  updateConnectionClickStart(null);
                  return;
                }
                // タップで動くのはスイッチ（ペダルの踏む部分・アンプ・キャビ・入出力のランプ）だけ。面板は長押しで開く
                if ((e.target as Element).closest("[data-power]")) {
                  // ブラウザ出力の ON / OFF は、この端末で聴くかどうか
                  const n = node.data.node;
                  if (n.kind === "output" && n.port === "browser") onListenOutput(node.id);
                  else toggleBypass(node.id, !n.bypass);
                }
              }}
              onEdgeClick={(e, edge) => {
                if (liveMode) return;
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
              edgesReconnectable={!liveMode}
              nodesDraggable={!liveMode}
              nodesConnectable={!liveMode}
              elementsSelectable={!liveMode}
              reconnectRadius={22}
              onReconnectStart={onReconnectStart}
              onReconnect={onReconnect}
              onReconnectEnd={onReconnectEnd}
              connectOnClick={!liveMode}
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
            {alignedView && <AlignedBoard graph={graph} catalogMap={catalogMap} />}
          </ConnectGuideContext.Provider>
        </NodeLiveContext.Provider>

        {clickStartHandle && !liveMode && !alignedView && (
          <div className="tap-connect-hint" role="status">
            <span>{t("app.tapConnect.hintText")}</span>
            <button
              type="button"
              className="tap-connect-cancel"
              onClick={() => updateConnectionClickStart(null)}
            >
              {t("app.tapConnect.cancelLabel")}
            </button>
          </div>
        )}

        {live?.demo_mode && <MidiDemoPad live={live} onSend={onSend} />}

        {!liveMode && !alignedView && (
          <button
            type="button"
            className="placement-button"
            aria-label={t("app.controls.placementAriaLabel")}
            aria-pressed={placing}
            onClick={() => {
              setSelectedNodeId(null);
              setPlacing((prev) => !prev);
            }}
          >
            <Hand size={20} aria-hidden="true" />
          </button>
        )}

        <button
          type="button"
          className="align-view-button"
          aria-label={t("app.controls.alignViewAriaLabel")}
          aria-pressed={alignedView}
          title={
            alignedView
              ? t("app.controls.alignViewFreeTitle")
              : t("app.controls.alignViewAlignedTitle")
          }
          onClick={() => setAlignedView((prev) => !prev)}
        >
          <LayoutList size={20} aria-hidden="true" />
        </button>

        {!alignedView && (
          <button
            type="button"
            className="fit-view-button"
            onClick={() =>
              void reactFlow.fitView({ padding: 0.25, maxZoom: 1, duration: reducedMotion ? 0 : 250 })
            }
            aria-label={t("app.controls.fitViewAriaLabel")}
            title={t("app.controls.fitViewAriaLabel")}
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
        )}

        {live && (
          <SceneBar
            live={live}
            liveMode={liveMode}
            onSelectScene={(scene_id) => onSend({ t: "select_scene", scene_id })}
            onSelectFlowIndex={(flow_index) => onSend({ t: "select_flow_index", flow_index })}
            onStepScene={(delta) => onSend({ t: "step_scene", delta })}
            onStepSong={(delta) => onSend({ t: "step_song", delta })}
            onAddScene={() => onSend({ t: "add_scene" })}
            onEditScene={(sceneId) => {
              if (!liveMode) setEditingSceneId(sceneId);
            }}
            onToggleBoost={() => onSend({ t: "toggle_boost" })}
          />
        )}

        {/* iOS Safari でタップが効かなくなるのを防ぐため、出し入れせずクラスで切り替える */}
        <div
          ref={trashZoneRef}
          className={`trash-zone ${!liveMode && !alignedView && trashEnabled && draggingNodeId ? "is-visible" : ""} ${deleteNodeId ? "is-over" : ""}`}
          aria-hidden="true"
        >
          <div className="trash-zone-inner">
            <Trash2 size={28} />
          </div>
        </div>

        {!liveMode && !alignedView && (
          <button
            type="button"
            className="fab-add"
            onClick={() => {
              setPendingDropLink(null);
              setBrowserOpen(true);
            }}
            aria-label={t("app.controls.addGearAriaLabel")}
          >
            ＋
          </button>
        )}

        <Presence>
          {selectedNode && !liveMode && !alignedView && (
            <InspectorPanel
              node={selectedNode}
              product={selectedProduct}
              state={state}
              status={status}
              paramValues={selectedNode.params}
              listeningOutId={listeningOutId}
              bufferMs={bufferMs}
              stats={stats}
              debug={metricsDebug}
              onClose={() => setSelectedNodeId(null)}
              onChangeParam={onChangeParam}
              onDraggingParam={onDraggingParam}
              onApplyPreset={onApplyPreset}
              onToggleBypass={toggleBypass}
              onRemoveNode={(id) => {
                onSend({ t: "remove_node", id });
                setSelectedNodeId(null);
              }}
              onSelectPort={(id, port) => onSend({ t: "node_port", id, port })}
              onSelectSample={(id, sample) => onSend({ t: "node_sample", id, sample })}
              onSeek={(id, pos) => onSend({ t: "seek", id, pos })}
              onListenOutput={onListenOutput}
              onChangeBufferMs={onChangeBufferMs}
              onOpenMod={setModNodeId}
            />
          )}
        </Presence>
      </div>

      <Presence>
        {browserOpen && !liveMode && (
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
      </Presence>

      <Presence>
        {live && liveSheetOpen && (
          <PatchSetlistModal
            live={live}
            onSend={onSend}
            onOpenPatchMidi={(patchId) => {
              setSettingsMidiPatchId(patchId);
              setSettingsCategory("midi");
              setSettingsOpen(true);
            }}
            onClose={() => setLiveSheetOpen(false)}
          />
        )}
      </Presence>

      <Presence>
        {editingScene && activePatch && (
          <SceneEditModal
            key={editingScene.id}
            scene={editingScene}
            sceneIndex={editingSceneIdx}
            sceneCount={activePatch.scenes.length}
            isCurrent={live?.position.scene_id === editingScene.id}
            onRename={(name) =>
              onSend({ t: "rename_scene", scene_id: editingScene.id, name })
            }
            onSetColor={(color) =>
              onSend({ t: "set_scene_color", scene_id: editingScene.id, color })
            }
            onMove={(delta) => {
              const ids = activePatch.scenes.map((s) => s.id);
              const next = editingSceneIdx + delta;
              if (next < 0 || next >= ids.length) return;
              [ids[editingSceneIdx], ids[next]] = [ids[next], ids[editingSceneIdx]];
              onSend({ t: "reorder_scenes", scene_ids: ids });
            }}
            onDuplicate={() => onSend({ t: "add_scene" })}
            onApplyToAll={() => onSend({ t: "apply_scene_to_all" })}
            onDelete={() => onSend({ t: "delete_scene", scene_id: editingScene.id })}
            onClose={() => setEditingSceneId(null)}
          />
        )}
      </Presence>

      <Presence>
        {settingsOpen && (
          <SettingsModal
            key={`${settingsCategory ?? "top"}-${settingsMidiPatchId ?? ""}`}
            bufferSize={state.buffer_size}
            system={system}
            live={live}
            midi={midi}
            catalog={state.catalog}
            initialCategory={settingsCategory}
            initialMidiPatchId={settingsMidiPatchId}
            isKiosk={isKiosk}
            onChangeBufferSize={(size) => onSend({ t: "set_buffer_size", size })}
            onSystemChange={onSystemChange}
            onSend={onSend}
            onClose={() => setSettingsOpen(false)}
          />
        )}
      </Presence>

      <Presence>
        {modNode && !modNode.missing && modProduct && modSchematic && (
          <ModifyModal
            key={modNode.id}
            node={modNode}
            product={modProduct}
            schematic={modSchematic}
            paramValues={modNode.params}
            onClose={() => setModNodeId(null)}
            onChangeParam={onChangeParam}
            onDraggingParam={onDraggingParam}
            onApplyPreset={onApplyPreset}
          />
        )}
      </Presence>
    </>
  );
}

function AppContent() {
  const t = useT();
  const toast = useToast();
  const isKiosk = useMemo(
    () => new URLSearchParams(window.location.search).has("kiosk") && window.parent !== window,
    [],
  );
  const [state, setState] = useState<ServerState | null>(null);
  const [graph, setGraph] = useState<Graph | null>(null);
  const [live, setLive] = useState<LiveState | null>(null);
  const [midi, setMidi] = useState<MidiStatus | null>(null);
  const [status, setStatus] = useState<Status | null>(null);
  const [systemState, setSystemState] = useState<SystemState | null>(null);
  const [connected, setConnected] = useState(false);
  const [synced, setSynced] = useState(false);
  const [shuttingDown, setShuttingDown] = useState(false);
  const [stats, setStats] = useState<PlayerStats | null>(null);
  const [listeningOutId, setListeningOutId] = useState<string | null>(null);
  const [bufferMs, setBufferMs] = useState(150);
  const listeningPatchRef = useRef<string | null>(null);

  const applySystemState = useCallback((next: SystemState) => {
    const normalized = normalizeSystemState(next);
    setSystemState(normalized);
    setShuttingDown(normalized.poweroff.state === "shutting_down");
  }, []);

  const conn = useRef<Connection | null>(null);
  const readyOnceRef = useRef(false);
  const tapDebugRef = useRef<TapDebugController | null>(null);
  const player = useRef<PcmPlayer>(new PcmPlayer());
  const headerBytesRef = useRef<number>(4);
  const draggingNodeIdsRef = useRef<Set<string>>(new Set());
  const draggingParamsRef = useRef<Set<string>>(new Set());
  const dragTimersRef = useRef<Map<string, number>>(new Map());
  const activeSceneKeyRef = useRef<string>("");
  const pendingParamsRef = useRef<
    Map<string, { id: string; param: string; v: number; sceneKey: string }>
  >(new Map());
  const rafRef = useRef<number | null>(null);
  const lastToastRef = useRef<{ message: string; at: number } | null>(null);

  const clearPendingDragParams = useCallback(() => {
    if (rafRef.current !== null) {
      cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
    pendingParamsRef.current.clear();
    draggingParamsRef.current.clear();
    for (const tid of dragTimersRef.current.values()) {
      window.clearTimeout(tid);
    }
    dragTimersRef.current.clear();
  }, []);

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
        const nextKey = s.live
          ? `${s.live.position.patch_id}:${s.live.position.scene_id}`
          : "";
        if (nextKey !== activeSceneKeyRef.current) {
          activeSceneKeyRef.current = nextKey;
          clearPendingDragParams();
        }
        setState(s);
        setLive(s.live ?? null);
        setMidi(s.midi ?? null);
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
      onLive: (nextLive) => {
        const nextKey = `${nextLive.position.patch_id}:${nextLive.position.scene_id}`;
        if (nextKey !== activeSceneKeyRef.current) {
          activeSceneKeyRef.current = nextKey;
          clearPendingDragParams();
        }
        setLive(nextLive);
      },
      onMidi: (nextMidi) => {
        setMidi(nextMidi);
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
      onSystem: applySystemState,
      onAudio: (buf) => player.current.push(buf, headerBytesRef.current),
      onError: showError,
      onConnection: (isConnected) => {
        setConnected(isConnected);
        if (!isConnected) {
          setSynced(false);
        } else {
          fetchSystemState().then(applySystemState).catch(() => {});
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
  }, [showError, applySystemState]);

  const updatePhase = systemState?.update.status.state ?? "idle";
  const isUpdating = updatePhase === "running" || updatePhase === "rebooting";

  // 更新中・終了中のあいだは接続中のみ定期的にシステム状態を取得し、設定画面を閉じても進捗とロックに追従させる
  useEffect(() => {
    if ((!isUpdating && !shuttingDown) || !connected) return;
    let cancelled = false;
    let timerId: number | null = null;
    let currentController: AbortController | null = null;

    const poll = async () => {
      const controller = new AbortController();
      currentController = controller;
      const timeoutId = window.setTimeout(() => controller.abort(), 3000);
      try {
        const next = await fetchSystemState({ signal: controller.signal });
        if (!cancelled) applySystemState(next);
      } catch {
        // 再起動中や電源オフ中の一時的な通信切断は無視し、次の接続回復を待つ
      } finally {
        window.clearTimeout(timeoutId);
        if (currentController === controller) currentController = null;
        if (!cancelled) {
          timerId = window.setTimeout(() => {
            void poll();
          }, 600);
        }
      }
    };

    timerId = window.setTimeout(() => {
      void poll();
    }, 600);

    return () => {
      cancelled = true;
      if (timerId !== null) window.clearTimeout(timerId);
      currentController?.abort();
    };
  }, [isUpdating, shuttingDown, connected, applySystemState]);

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
    if (shuttingDown) {
      window.parent.postMessage({ type: "vertfx-kiosk", status: "shutting_down" }, "*");
      return;
    }
    if (connected && synced && state && graph) {
      readyOnceRef.current = true;
      window.parent.postMessage({ type: "vertfx-kiosk", status: "ready" }, "*");
    } else if (!connected && readyOnceRef.current) {
      window.parent.postMessage({ type: "vertfx-kiosk", status: "reconnecting" }, "*");
    }
  }, [isKiosk, shuttingDown, connected, synced, state, graph]);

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
    const sceneKey = activeSceneKeyRef.current;
    pendingParamsRef.current.set(`${nodeId}:${paramId}`, {
      id: nodeId,
      param: paramId,
      v,
      sceneKey,
    });
    if (rafRef.current === null) {
      rafRef.current = requestAnimationFrame(() => {
        rafRef.current = null;
        for (const item of pendingParamsRef.current.values()) {
          if (item.sceneKey === activeSceneKeyRef.current) {
            conn.current?.send({ t: "node_param", id: item.id, param: item.param, v: item.v });
          }
        }
        pendingParamsRef.current.clear();
      });
    }
  }, []);

  const handleDraggingParam = useCallback((nodeId: string, paramId: string, dragging: boolean) => {
    const key = `${nodeId}:${paramId}`;
    const prevTimer = dragTimersRef.current.get(key);
    if (prevTimer !== undefined) {
      window.clearTimeout(prevTimer);
      dragTimersRef.current.delete(key);
    }
    if (dragging) {
      draggingParamsRef.current.add(key);
    } else {
      const tid = window.setTimeout(() => {
        dragTimersRef.current.delete(key);
        draggingParamsRef.current.delete(key);
      }, 300);
      dragTimersRef.current.set(key, tid);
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
        listeningPatchRef.current = live?.position.patch_id ?? null;
        setListeningOutId(outId);
      } catch (e) {
        showError(t("app.audio.playErrorToast", { error: String(e) }));
      }
    },
    [bufferMs, live?.position.patch_id, showError, t],
  );

  const stopListen = useCallback(async () => {
    conn.current?.listen(false);
    await player.current.suspend();
    listeningPatchRef.current = null;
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

  // 聴いている出力ノードが同じパッチ内で消えたりブラウザ出力でなくなったら止め、パッチ切替時は新パッチのブラウザ出力に追従する
  useEffect(() => {
    if (!listeningOutId || !graph) return;
    const curPatchId = live?.position.patch_id ?? null;
    const patchChanged = curPatchId !== listeningPatchRef.current;
    const target = graph.nodes.find((n) => n.id === listeningOutId);
    const targetValid = Boolean(target && target.kind === "output" && target.port === "browser");
    if (patchChanged) {
      if (targetValid) {
        listeningPatchRef.current = curPatchId;
        return;
      }
      const nextOut = graph.nodes.find(
        (n) => n.kind === "output" && n.port === "browser",
      );
      if (nextOut) {
        listeningPatchRef.current = curPatchId;
        conn.current?.listen(true, nextOut.id);
        setListeningOutId(nextOut.id);
        return;
      }
      conn.current?.listen(false);
      void player.current.suspend();
      listeningPatchRef.current = null;
      setListeningOutId(null);
      return;
    }
    listeningPatchRef.current = curPatchId;
    if (!targetValid) {
      conn.current?.listen(false);
      void player.current.suspend();
      listeningPatchRef.current = null;
      setListeningOutId(null);
    }
  }, [graph, listeningOutId, live?.position.patch_id]);

  const handleChangeBufferMs = useCallback((ms: number) => {
    setBufferMs(ms);
    player.current.setTarget(ms);
  }, []);

  const systemLocked = resolveSystemOverlayMode(systemState, shuttingDown) !== null;

  return (
    <div className="nui-app" data-theme="dark">
      <div className="app-shell" inert={systemLocked || undefined}>
        {!state || !graph ? (
          <LoadingState
            fill
            message={t(connected ? "app.loading.loadingText" : "app.loading.connectingText")}
          />
        ) : (
          <ReactFlowProvider>
            <FlowWorkspace
              isKiosk={isKiosk}
              state={state}
              graph={graph}
              live={live}
              midi={midi}
              status={status}
              system={systemState}
              connected={connected}
              listeningOutId={listeningOutId}
              bufferMs={bufferMs}
              stats={stats}
              draggingNodeIdsRef={draggingNodeIdsRef}
              onSend={send}
              onSystemChange={applySystemState}
              onChangeParam={handleChangeParam}
              onDraggingParam={handleDraggingParam}
              onApplyPreset={handleApplyPreset}
              onListenOutput={(id) => void toggleListenOutput(id)}
              onChangeBufferMs={handleChangeBufferMs}
            />
          </ReactFlowProvider>
        )}
      </div>
      <SystemOverlay system={systemState} shuttingDown={shuttingDown} />
    </div>
  );
}

export default function App() {
  return (
    <I18nProvider>
      <NuageUIProvider>
        <ToastProvider duration={5000}>
          <AppContent />
        </ToastProvider>
      </NuageUIProvider>
    </I18nProvider>
  );
}
