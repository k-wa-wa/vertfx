import { Hand, Plus, Scan, Trash2 } from "lucide-react";
import {
  Alert,
  Button,
  IconButton,
  LoadingState,
  NuageUIProvider,
  Presence,
  ToastProvider,
  usePrefersReducedMotion,
  useToast,
} from "@nuage/ui";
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
  dismissSettingsError,
  fetchSystemState,
  normalizeSystemState,
  type Graph,
  type GraphNode,
  type Live,
  type LiveOp,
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
import { I18nProvider } from "./i18n/I18nProvider";
import { useT } from "./i18n/t";
import { InspectorPanel } from "./InspectorPanel";
import { LooperBar } from "./LooperBar";
import { LooperNode } from "./LooperNode";
import { mergeLooperWaves, replaceLooperWaves, type LooperWaveMap } from "./looperWaves";
import { ModifyModal } from "./ModifyModal";
import { DemoPedals } from "./DemoPedals";
import { SetlistModal } from "./SetlistModal";
import { currentScene, patchOf } from "./live";
import type { MidiSignal } from "./MidiSettings";
import { SceneBar, Stage } from "./SceneBar";
import { SceneListModal } from "./SceneList";
import { SceneEditor } from "./SceneEditor";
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
import { TunerOverlay } from "./TunerOverlay";
import { createTunerStore } from "./tunerStore";
import { createStatusStore, useStatusSelector, type StatusStore } from "./statusStore";
import {
  createTapDebug,
  hasDebugQueryParam,
  type TapDebugController,
} from "./tapdebug";

/** スイッチャーとルーパーは別の箱で描く（ノードの種類は 1 つのまま、中身で分ける） */
const AnyNode = memo(function AnyNode(props: NodeProps<PedalFlowNode>) {
  if (props.data.node.kind === "switcher") return <SwitcherNode {...props} />;
  if (props.data.node.kind === "looper") return <LooperNode {...props} />;
  return <PedalNode {...props} />;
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
  live: Live;
  midiSignal: MidiSignal | null;
  status?: Status | null;
  statusStore?: StatusStore;
  looperWaves?: LooperWaveMap;
  system: SystemState | null;
  saveError?: string | null;
  connected: boolean;
  listeningOutId: string | null;
  bufferMs: number;
  stats: PlayerStats | null;
  draggingNodeIdsRef: React.MutableRefObject<Set<string>>;
  onSend: (cmd: Parameters<Connection["send"]>[0]) => void;
  onSystemChange: (s: SystemState) => void;
  onDismissSettingsError?: () => void;
  onChangeParam: (nodeId: string, paramId: string, v: number) => void;
  onDraggingParam: (nodeId: string, paramId: string, dragging: boolean) => void;
  onApplyPreset: (nodeId: string, values: Record<string, number>) => void;
  onListenOutput: (nodeId: string) => void;
  onChangeBufferMs: (ms: number) => void;
}

function sameRtStatus(
  a: Status["audio_rt"],
  b: Status["audio_rt"],
): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  return (
    a.state === b.state &&
    a.priority === b.priority &&
    a.policy_ok === b.policy_ok &&
    a.affinity_configured === b.affinity_configured &&
    a.affinity_ok === b.affinity_ok &&
    a.policy_error === b.policy_error &&
    a.affinity_error === b.affinity_error &&
    a.cpus === b.cpus
  );
}

function topBarLimiterKey(status: Status | null, graph: Graph): string {
  if (!status?.node_meters) return "0";
  let limiterMin: number | undefined;
  for (const n of graph.nodes) {
    if (n.kind !== "output") continue;
    const m = status.node_meters[n.id];
    if (m?.limiter_db !== undefined && Number.isFinite(m.limiter_db)) {
      limiterMin = limiterMin === undefined ? m.limiter_db : Math.min(limiterMin, m.limiter_db);
    }
  }
  return limiterMin !== undefined && limiterMin < -0.1 ? limiterMin.toFixed(1) : "0";
}

function sameTopBarStatus(
  a: Status | null,
  b: Status | null,
  graph: Graph,
  debug: boolean,
): boolean {
  if (a === b) return true;
  const ap = a?.pipeline;
  const bp = b?.pipeline;
  if (!debug) {
    return (
      Boolean(ap?.stalled) === Boolean(bp?.stalled) &&
      (ap?.error ?? null) === (bp?.error ?? null)
    );
  }
  if (!a || !b) return false;
  if (
    Math.round(a.dsp_load * 100) !== Math.round(b.dsp_load * 100) ||
    topBarLimiterKey(a, graph) !== topBarLimiterKey(b, graph) ||
    (a.output_xruns_total ?? 0) !== (b.output_xruns_total ?? 0) ||
    (a.input_xruns_total ?? 0) !== (b.input_xruns_total ?? 0) ||
    (a.amp_failures ?? 0) !== (b.amp_failures ?? 0) ||
    (a.input_underruns ?? 0) !== (b.input_underruns ?? 0) ||
    !sameRtStatus(a.audio_rt, b.audio_rt) ||
    !sameRtStatus(a.audio_input_rt, b.audio_input_rt)
  ) {
    return false;
  }
  if (ap === bp) return true;
  if (!ap || !bp) return false;
  return (
    ap.cpu === bp.cpu &&
    Math.round(ap.main_load * 100) === Math.round(bp.main_load * 100) &&
    Math.round(ap.helper_load * 100) === Math.round(bp.helper_load * 100) &&
    ap.wait_misses === bp.wait_misses &&
    (ap.error ?? null) === (bp.error ?? null) &&
    Boolean(ap.stalled) === Boolean(bp.stalled)
  );
}

/** TopBar.tsx を変更せずに 10Hz 更新の表示差分だけを通す薄いラッパー */
function TopBarSlot({
  statusStore,
  fallbackStatus,
  ...props
}: Omit<React.ComponentProps<typeof TopBar>, "status"> & {
  statusStore?: StatusStore;
  fallbackStatus: Status | null;
}) {
  const status = useStatusSelector(
    statusStore,
    fallbackStatus,
    (s) => s,
    (a, b) => sameTopBarStatus(a, b, props.graph, props.debug),
  );
  return <TopBar {...props} status={status} />;
}

function InspectorPanelSlot({
  statusStore,
  fallbackStatus,
  ...props
}: Omit<React.ComponentProps<typeof InspectorPanel>, "status"> & {
  statusStore?: StatusStore;
  fallbackStatus: Status | null;
}) {
  const status = useStatusSelector(statusStore, fallbackStatus, (s) => s);
  return <InspectorPanel {...props} status={status} />;
}

function LooperBarSlot({
  statusStore,
  fallbackStatus,
  looperNodeId,
  ...props
}: Omit<React.ComponentProps<typeof LooperBar>, "meter"> & {
  statusStore?: StatusStore;
  fallbackStatus: Status | null;
  looperNodeId?: string;
}) {
  const meter = useStatusSelector(statusStore, fallbackStatus, (s) =>
    looperNodeId ? s?.node_meters?.[looperNodeId]?.looper : undefined,
  );
  return <LooperBar {...props} meter={meter} />;
}

function DemoPedalsSlot({
  statusStore,
  fallbackStatus,
  looperNodeId,
  ...props
}: Omit<React.ComponentProps<typeof DemoPedals>, "looperMeter"> & {
  statusStore?: StatusStore;
  fallbackStatus: Status | null;
  looperNodeId?: string;
}) {
  const looperMeter = useStatusSelector(statusStore, fallbackStatus, (s) =>
    looperNodeId ? s?.node_meters?.[looperNodeId]?.looper : undefined,
  );
  return <DemoPedals {...props} looperMeter={looperMeter} />;
}

export function FlowWorkspace({
  isKiosk = false,
  state,
  graph,
  live,
  midiSignal,
  status = null,
  statusStore,
  looperWaves,
  system,
  saveError = null,
  connected,
  listeningOutId,
  bufferMs,
  stats,
  draggingNodeIdsRef,
  onSend,
  onSystemChange,
  onDismissSettingsError,
  onChangeParam,
  onDraggingParam,
  onApplyPreset,
  onListenOutput,
  onChangeBufferMs,
}: WorkspaceProps) {
  const t = useT();
  const reducedMotion = usePrefersReducedMotion();
  const reactFlow = useReactFlow<PedalFlowNode, CableFlowEdge>();

  const toggleBypass = (id: string, bypass: boolean) => {
    onSend({ t: "node_bypass", id, on: bypass });
  };

  const canvasWrapRef = useRef<HTMLDivElement | null>(null);
  /** 全体が入るように合わせたパッチ */
  const fittedPatchRef = useRef<string | null>(null);
  const dragStartPosRef = useRef<Map<string, { x: number; y: number }>>(new Map());
  /** 直前の move_node の応答待ち（古い座標の通知でドラッグ後の箱が戻らないようにする） */
  const pendingNodeMovesRef = useRef<Map<string, { x: number; y: number; until: number }>>(
    new Map(),
  );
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
  const [locked, setLocked] = useState(false);
  const [libraryOpen, setLibraryOpen] = useState(false);
  const [sceneListOpen, setSceneListOpen] = useState(false);
  const [editSceneId, setEditSceneId] = useState<string | null>(null);
  const [modNodeId, setModNodeId] = useState<string | null>(null);
  // 足元スイッチ（試用）は開発者設定で出す（試用モードの起動では最初からオン）
  const footDemo = Boolean(system?.developer.foot_demo);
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
      status: statusStore ? null : status,
      statusStore,
      listeningOutId,
      iface: state.interface,
      devices: state.devices,
      debug: metricsDebug,
    }),
    [listeningOutId, metricsDebug, state.devices, state.interface, status, statusStore],
  );

  const patchId = live.position.patch;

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
  }, [reactFlow]);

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

  // 他の端末で消されたシーンの編集は閉じる
  useEffect(() => {
    if (editSceneId && !live.patches.some((p) => p.scenes.some((s) => s.id === editSceneId))) {
      setEditSceneId(null);
    }
  }, [live, editSceneId]);

  const sendLive = useCallback((op: LiveOp) => onSend({ t: "live", op }), [onSend]);

  /** 踏む。ブラウザ出力の ON / OFF は、この端末で聴くかどうか */
  const pressPower = (n: GraphNode) => {
    if (n.kind === "output" && n.port === "browser") onListenOutput(n.id);
    else toggleBypass(n.id, !n.bypass);
  };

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
    () => (modNodeId ? graph.nodes.find((n) => n.id === modNodeId) ?? null : null),
    [graph.nodes, modNodeId],
  );
  const modProduct = modNode ? catalogMap.get(modNode.kind) : undefined;
  const modSchematic = modProduct ? getSchematic(modProduct.id) : undefined;

  return (
    <>
      <TopBarSlot
        state={state}
        graph={graph}
        live={live}
        locked={locked}
        statusStore={statusStore}
        fallbackStatus={status}
        connected={connected}
        debug={metricsDebug}
        hasRollback={Boolean(system?.update.rollback)}
        onOpenSettings={() => {
          setSettingsCategory(system?.update.rollback ? "update" : undefined);
          setSettingsOpen(true);
        }}
        onOpenLibrary={() => {
          setSelectedNodeId(null);
          setLibraryOpen(true);
        }}
        onSave={() => sendLive({ op: "patch_save", patch: live.position.patch })}
        onLock={(on) => {
          setSelectedNodeId(null);
          setSelectedEdgeId(null);
          setPlacing(false);
          updateConnectionClickStart(null);
          setLocked(on);
        }}
      />

      {(saveError || system?.settings_error) && (
        <div className="storage-alerts" role="status" aria-live="polite">
          {saveError && (
            <Alert tone="warn" title={t("storage.saveErrorTitle")}>
              {t("storage.saveErrorSubtitle", { detail: saveError })}
            </Alert>
          )}
          {system?.settings_error && (
            <Alert tone="warn" title={t("storage.settingsErrorTitle")}>
              <div className="settings-alert-row">
                <span>{system.settings_error}</span>
                {onDismissSettingsError && (
                  <Button size="sm" variant="ghost" onClick={onDismissSettingsError}>
                    {t("common.action.dismiss")}
                  </Button>
                )}
              </div>
            </Alert>
          )}
        </div>
      )}

      <div className="canvas-wrap" ref={canvasWrapRef}>
        <NodeLiveContext.Provider value={nodeLive}>
          {/* 固定している間は、キャンバスに触れない（踏むのは足元スイッチ） */}
          <div className="wire-view" inert={locked}>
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
                if ((e.target as Element).closest(".react-flow__handle")) return;
                if (clickStartHandle) {
                  updateConnectionClickStart(null);
                  return;
                }
                // ルーパーは箱をタップして面板を開く（仕様）。
                // それ以外の機材はスイッチだけ反応し、面板は長押しで開く
                if (node.data.node.kind === "looper") {
                  if (!placing) openInspector(node.id);
                  return;
                }
                if ((e.target as Element).closest("[data-power]")) pressPower(node.data.node);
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
              minZoom={0.1}
              maxZoom={2.5}
              className="dark"
              proOptions={{ hideAttribution: true }}
            />
          </ConnectGuideContext.Provider>

        {clickStartHandle && (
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

        {/* iOS Safari でタップが効かなくなるのを防ぐため、出し入れせずクラスで切り替える */}
        <div
          ref={trashZoneRef}
          className={`trash-zone ${trashEnabled && draggingNodeId ? "is-visible" : ""} ${deleteNodeId ? "is-over" : ""}`}
          aria-hidden="true"
        >
          <div className="trash-zone-inner">
            <Trash2 size={28} />
          </div>
        </div>

          </div>
        </NodeLiveContext.Provider>

        <Presence>
          {selectedNode && (
            <InspectorPanelSlot
              node={selectedNode}
              product={selectedProduct}
              state={state}
              statusStore={statusStore}
              fallbackStatus={status}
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
              sceneName={
                (patchOf(live)?.scenes.length ?? 0) > 1 ? currentScene(live)?.name : undefined
              }
              onSpreadScene={(id) => sendLive({ op: "scene_spread", node: id })}
              live={live}
              onLiveOp={sendLive}
            />
          )}
        </Presence>
        {locked && <Stage live={live} />}
      </div>

      {live.looper_mode ? (
        <LooperBarSlot
          locked={locked}
          statusStore={statusStore}
          fallbackStatus={status}
          looperNodeId={graph.nodes.find((n) => n.kind === "looper")?.id}
          waves={looperWaves}
          onOp={sendLive}
        />
      ) : (
        !locked && (
          <SceneBar
            live={live}
            onOp={sendLive}
            onEditScene={setEditSceneId}
            onOpenList={() => {
              setSelectedNodeId(null);
              setSceneListOpen(true);
            }}
            tools={
              <>
                <IconButton
                  label={t("app.controls.placementAriaLabel")}
                  icon={<Hand size={22} aria-hidden="true" />}
                  aria-pressed={placing}
                  onClick={() => {
                    setSelectedNodeId(null);
                    setPlacing((prev) => !prev);
                  }}
                />
                <IconButton
                  label={t("app.controls.fitViewAriaLabel")}
                  icon={<Scan size={22} aria-hidden="true" />}
                  onClick={() =>
                    void reactFlow.fitView({ padding: 0.25, maxZoom: 1, duration: reducedMotion ? 0 : 250 })
                  }
                />
                <IconButton
                  variant="filled"
                  label={t("app.controls.addGearAriaLabel")}
                  icon={<Plus size={24} aria-hidden="true" />}
                  onClick={() => {
                    setPendingDropLink(null);
                    setBrowserOpen(true);
                  }}
                />
              </>
            }
          />
        )
      )}

      {footDemo && (
        <DemoPedalsSlot
          live={live}
          catalog={state.catalog}
          statusStore={statusStore}
          fallbackStatus={status}
          looperNodeId={graph.nodes.find((n) => n.kind === "looper")?.id}
          onSend={onSend}
        />
      )}

      <Presence>
        {libraryOpen && (
          <SetlistModal
            live={live}
            catalog={state.catalog}
            onOp={sendLive}
            onClose={() => setLibraryOpen(false)}
          />
        )}
      </Presence>

      <Presence>
        {sceneListOpen && (
          <SceneListModal
            live={live}
            onOp={sendLive}
            onEditScene={setEditSceneId}
            onClose={() => setSceneListOpen(false)}
          />
        )}
      </Presence>

      <Presence>
        {editSceneId && (
          <SceneEditor
            key={editSceneId}
            live={live}
            sceneId={editSceneId}
            onOp={sendLive}
            onClose={() => setEditSceneId(null)}
          />
        )}
      </Presence>

      <Presence>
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
      </Presence>

      <Presence>
        {settingsOpen && (
          <SettingsModal
            key={settingsCategory ?? "top"}
            bufferSize={state.buffer_size}
            live={live}
            catalog={state.catalog}
            midiSignal={midiSignal}
            onLiveOp={sendLive}
            system={system}
            initialCategory={settingsCategory}
            isKiosk={isKiosk}
            onChangeBufferSize={(size) => onSend({ t: "set_buffer_size", size })}
            onSystemChange={onSystemChange}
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
  const [live, setLive] = useState<Live | null>(null);
  const [midiSignal, setMidiSignal] = useState<MidiSignal | null>(null);
  const statusStoreRef = useRef<StatusStore | null>(null);
  if (!statusStoreRef.current) statusStoreRef.current = createStatusStore();
  const statusStore = statusStoreRef.current;
  const [looperWaves, setLooperWaves] = useState<LooperWaveMap>({});
  const [systemState, setSystemState] = useState<SystemState | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [connected, setConnected] = useState(false);
  const [synced, setSynced] = useState(false);
  const [shuttingDown, setShuttingDown] = useState(false);
  const [stats, setStats] = useState<PlayerStats | null>(null);
  const [listeningOutId, setListeningOutId] = useState<string | null>(null);
  const [bufferMs, setBufferMs] = useState(150);

  const applySystemState = useCallback((next: SystemState) => {
    const normalized = normalizeSystemState(next);
    setSystemState(normalized);
    setShuttingDown(normalized.poweroff.state === "shutting_down");
  }, []);

  const conn = useRef<Connection | null>(null);
  const tunerStoreRef = useRef(createTunerStore());
  const tunerVisibleRef = useRef(false);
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
        setLive(s.live);
        setSaveError(s.save_error ?? null);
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
      onLive: (next, g) => {
        setLive(next);
        setGraph((prev) =>
          mergeGraphWithDraggingParams(g, prev, draggingParamsRef.current),
        );
      },
      onMidiIn: (trigger, value) => setMidiSignal({ trigger, value }),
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
      onStatus: (next) => {
        statusStore.set(next);
        const meters = next.node_meters;
        if (meters) {
          for (const m of Object.values(meters)) {
            if (!m.looper) continue;
            const lp = m.looper;
            if (lp.wave_updates && Object.keys(lp.wave_updates).length > 0) {
              const liveIds = new Set(lp.tracks.map((tr) => String(tr.id)));
              setLooperWaves((prev) => mergeLooperWaves(prev, lp.wave_updates, liveIds));
            } else {
              const liveIds = new Set(lp.tracks.map((tr) => String(tr.id)));
              setLooperWaves((prev) => mergeLooperWaves(prev, undefined, liveIds));
            }
            return;
          }
        }
        setLooperWaves((prev) => (Object.keys(prev).length === 0 ? prev : {}));
      },
      onLooperWaves: (_node, waves) => {
        setLooperWaves(replaceLooperWaves(waves));
      },
      onTuner: (reading) => {
        if (tunerVisibleRef.current) tunerStoreRef.current.set(reading);
      },
      onSystem: applySystemState,
      onSaveError: setSaveError,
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
  }, [showError, applySystemState, statusStore]);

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
        showError(t("app.audio.playErrorToast", { error: String(e) }));
      }
    },
    [bufferMs, showError, t],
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

  const heardPatchRef = useRef<string | null>(null);
  // 聴いている出力ノードが消えたりブラウザ出力でなくなったりしたら聴取を止める
  useEffect(() => {
    if (!graph || !live) return;
    const switched = heardPatchRef.current !== live.position.patch;
    heardPatchRef.current = live.position.patch;
    if (!listeningOutId) return;
    const target = graph.nodes.find((n) => n.id === listeningOutId);
    if (!target || target.kind !== "output" || target.port !== "browser") {
      // パッチが替わったら、サーバーと同じ決まりで、最初のブラウザ出力を続けて聴く
      const next = graph.nodes.find((n) => n.kind === "output" && n.port === "browser");
      if (switched && next) {
        conn.current?.followListen(next.id);
        setListeningOutId(next.id);
        return;
      }
      conn.current?.listen(false);
      void player.current.suspend();
      setListeningOutId(null);
    }
  }, [graph, live, listeningOutId]);

  const handleChangeBufferMs = useCallback((ms: number) => {
    setBufferMs(ms);
    player.current.setTarget(ms);
  }, []);

  const tunerOpen = Boolean(live?.tuner) && connected;
  const systemLocked = resolveSystemOverlayMode(systemState, shuttingDown) !== null;
  const showTuner = tunerOpen && !systemLocked;
  tunerVisibleRef.current = showTuner;

  const prevShowTunerRef = useRef(false);
  useEffect(() => {
    // 次に開く直前にリセットし、フェードアウト中は最後の値を残す
    if (showTuner && !prevShowTunerRef.current) {
      tunerStoreRef.current.set(null);
    }
    prevShowTunerRef.current = showTuner;
  }, [showTuner]);

  const handleDismissSettingsError = useCallback(() => {
    dismissSettingsError()
      .then((res) => applySystemState(res.system))
      .catch((e) => showError(e instanceof Error ? e.message : String(e)));
  }, [applySystemState, showError]);

  const overlayLocked = systemLocked || showTuner;

  return (
    <div className="nui-app" data-theme="dark">
      <div className="app-shell" inert={overlayLocked || undefined}>
        {!state || !graph || !live ? (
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
              midiSignal={midiSignal}
              statusStore={statusStore}
              looperWaves={looperWaves}
              system={systemState}
              saveError={saveError}
              connected={connected}
              listeningOutId={listeningOutId}
              bufferMs={bufferMs}
              stats={stats}
              draggingNodeIdsRef={draggingNodeIdsRef}
              onSend={send}
              onSystemChange={applySystemState}
              onDismissSettingsError={handleDismissSettingsError}
              onChangeParam={handleChangeParam}
              onDraggingParam={handleDraggingParam}
              onApplyPreset={handleApplyPreset}
              onListenOutput={(id) => void toggleListenOutput(id)}
              onChangeBufferMs={handleChangeBufferMs}
            />
          </ReactFlowProvider>
        )}
      </div>
      <Presence>
        {showTuner && (
          <TunerOverlay
            store={tunerStoreRef.current}
            onClose={() => send({ t: "live", op: { op: "tuner", open: false } })}
          />
        )}
      </Presence>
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
