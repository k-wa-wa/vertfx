import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Background,
  BackgroundVariant,
  ReactFlow,
  ReactFlowProvider,
  useReactFlow,
  type Connection as FlowConnection,
  type IsValidConnection,
  type NodeProps,
  type OnNodeDrag,
  type OnNodesChange,
} from "@xyflow/react";
import "@xyflow/react/dist/style.css";

import {
  Connection,
  type Graph,
  type GraphNode,
  type Product,
  type ServerState,
  type Status,
} from "./api";
import { PcmPlayer, type PlayerStats } from "./audio";
import { CableEdge, type CableFlowEdge } from "./CableEdge";
import { GearBrowser } from "./GearBrowser";
import { InspectorPanel } from "./InspectorPanel";
import {
  NodeLiveContext,
  PedalDefs,
  PedalNode,
  type NodeLive,
  type PedalFlowNode,
  type PedalNodeData,
} from "./PedalNode";
import { LOOPS, SwitcherNode, type SwitcherData } from "./SwitcherNode";
import { TopBar } from "./TopBar";
import { SettingsModal } from "./SettingsModal";
import { useSettings } from "./settings";
import { installTapDebug } from "./tapdebug";

/** スイッチャーだけ別の箱で描く（ノードの種類は 1 つのまま、中身で分ける） */
const AnyNode = memo(function AnyNode(props: NodeProps<PedalFlowNode>) {
  return props.data.node.kind === "switcher" ? <SwitcherNode {...props} /> : <PedalNode {...props} />;
});

const NODE_TYPES = { pedal: AnyNode };

/** ケーブルの端子を React Flow の端子の id にする（スイッチャーの普通の端子は in / out という id を持つ） */
function handleId(kind: string | undefined, port: string | undefined, dflt: "in" | "out") {
  if (port) return port;
  return kind === "switcher" ? dflt : undefined;
}

/** React Flow の端子の id を、ケーブルの端子にする（普通の端子は空） */
function portOf(handle: string | null | undefined): string {
  return !handle || handle === "in" || handle === "out" ? "" : handle;
}
const EDGE_TYPES = { cable: CableEdge };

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

interface WorkspaceProps {
  state: ServerState;
  graph: Graph;
  status: Status | null;
  connected: boolean;
  listeningOutId: string | null;
  bufferMs: number;
  stats: PlayerStats | null;
  player: PcmPlayer;
  error: string | null;
  draggingNodeIdsRef: React.MutableRefObject<Set<string>>;
  onSend: (cmd: Parameters<Connection["send"]>[0]) => void;
  onChangeParam: (nodeId: string, paramId: string, v: number) => void;
  onDraggingParam: (nodeId: string, paramId: string, dragging: boolean) => void;
  onApplyPreset: (nodeId: string, values: Record<string, number>) => void;
  onPlayInput: (nodeId: string, playing: boolean) => void;
  onListenOutput: (nodeId: string) => void;
  onChangeBufferMs: (ms: number) => void;
  onDismissError: () => void;
}

function FlowWorkspace({
  state,
  graph,
  status,
  connected,
  listeningOutId,
  bufferMs,
  stats,
  player,
  error,
  draggingNodeIdsRef,
  onSend,
  onChangeParam,
  onDraggingParam,
  onApplyPreset,
  onPlayInput,
  onListenOutput,
  onChangeBufferMs,
  onDismissError,
}: WorkspaceProps) {
  const reactFlow = useReactFlow<PedalFlowNode, CableFlowEdge>();
  const canvasWrapRef = useRef<HTMLDivElement | null>(null);
  const didFitViewRef = useRef(false);
  const dragStartPosRef = useRef<Map<string, { x: number; y: number }>>(new Map());
  const lastServerGraphRef = useRef<Graph | null>(null);

  const [rfNodes, setRfNodes] = useState<PedalFlowNode[]>([]);
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [selectedEdgeId, setSelectedEdgeId] = useState<string | null>(null);
  const [cableTap, setCableTap] = useState<{ x: number; y: number } | null>(null);
  const [browserOpen, setBrowserOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settings, updateSettings] = useSettings();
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
        onLongPress: openInspector,
      };
      if (gNode.kind === "switcher") {
        data.returns = Array.from({ length: LOOPS }, (_, l) =>
          graph.cables.some((c) => c.to === gNode.id && c.to_port === `ret${l + 1}`),
        );
        data.onParam = onChangeParam;
      }
      return data;
    },
    [catalogMap, openInspector, graph.cables, onChangeParam],
  );

  const nodeLive = useMemo<NodeLive>(
    () => ({
      status,
      listeningOutId,
      iface: state.interface,
      devices: state.devices,
      debug: settings.debug,
    }),
    [listeningOutId, settings.debug, state.devices, state.interface, status],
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
          position: keepHandPos ? existing.position : { x: gNode.x, y: gNode.y },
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
    if (selectedEdgeId && !graph.cables.some((c) => c.id === selectedEdgeId)) {
      setSelectedEdgeId(null);
    }
  }, [graph, selectedNodeId, selectedEdgeId]);

  const handleDisconnect = useCallback(
    (id: string) => {
      onSend({ t: "disconnect", id });
      setSelectedEdgeId((prev) => (prev === id ? null : prev));
    },
    [onSend],
  );

  const rfEdges = useMemo<CableFlowEdge[]>(() => {
    const kindOf = new Map(graph.nodes.map((n) => [n.id, n.kind]));
    return graph.cables.map((c) => ({
      id: c.id,
      source: c.from,
      target: c.to,
      sourceHandle: handleId(kindOf.get(c.from), c.from_port, "out"),
      targetHandle: handleId(kindOf.get(c.to), c.to_port, "in"),
      type: "cable",
      selected: c.id === selectedEdgeId,
      data:
        c.id === selectedEdgeId
          ? { tap: cableTap ?? undefined, onDisconnect: handleDisconnect }
          : {},
    }));
  }, [graph.cables, graph.nodes, selectedEdgeId, cableTap, handleDisconnect]);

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
    },
    [draggingNodeIdsRef],
  );

  const onNodeDragStop: OnNodeDrag<PedalFlowNode> = useCallback(
    (_e, node) => {
      draggingNodeIdsRef.current.delete(node.id);
      const start = dragStartPosRef.current.get(node.id);
      dragStartPosRef.current.delete(node.id);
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
    [draggingNodeIdsRef, onSend],
  );

  const isValidConnection: IsValidConnection<CableFlowEdge> = useCallback(
    (conn) => {
      if (!conn.source || !conn.target) return false;
      const src = graph.nodes.find((n) => n.id === conn.source);
      const dst = graph.nodes.find((n) => n.id === conn.target);
      // スイッチャーは、自分の SEND から RETURN へつなげる（ループになるかはサーバーが確かめる）
      if (conn.source === conn.target && src?.kind !== "switcher") return false;
      if (src?.kind === "output" || dst?.kind === "input") return false;
      const fromPort = portOf(conn.sourceHandle);
      const toPort = portOf(conn.targetHandle);
      return !graph.cables.some(
        (c) =>
          c.from === conn.source &&
          c.to === conn.target &&
          (c.from_port ?? "") === fromPort &&
          (c.to_port ?? "") === toPort,
      );
    },
    [graph.cables, graph.nodes],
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

  const handleAddNode = useCallback(
    (kind: string) => {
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
    [graph.nodes, onSend, reactFlow],
  );

  const selectedNode = useMemo(
    () => (selectedNodeId ? graph.nodes.find((n) => n.id === selectedNodeId) ?? null : null),
    [graph.nodes, selectedNodeId],
  );

  const selectedProduct = selectedNode ? catalogMap.get(selectedNode.kind) : undefined;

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
    <div className="app-shell" data-theme="dark">
      <TopBar
        state={state}
        graph={graph}
        status={status}
        connected={connected}
        debug={settings.debug}
        onOpenSettings={() => setSettingsOpen(true)}
      />

      <div className="canvas-wrap" ref={canvasWrapRef}>
        <NodeLiveContext.Provider value={nodeLive}>
          <PedalDefs />
          <ReactFlow
            nodes={rfNodes}
            edges={rfEdges}
            nodeTypes={NODE_TYPES}
            edgeTypes={EDGE_TYPES}
            onNodesChange={onNodesChange}
            onNodeDragStart={onNodeDragStart}
            onNodeDragStop={onNodeDragStop}
            onNodeClick={(_e, node) => handleNodeTap(node.id)}
            onEdgeClick={(e, edge) => {
              setCableTap(reactFlow.screenToFlowPosition({ x: e.clientX, y: e.clientY }));
              setSelectedEdgeId(edge.id);
              setSelectedNodeId(null);
            }}
            onPaneClick={() => {
              setSelectedNodeId(null);
              setSelectedEdgeId(null);
            }}
            onConnect={onConnect}
            isValidConnection={isValidConnection}
            connectionRadius={32}
            nodeDragThreshold={6}
            panOnDrag
            zoomOnPinch
            zoomOnDoubleClick={false}
            deleteKeyCode={null}
            minZoom={0.35}
            maxZoom={2.5}
            className="dark"
            proOptions={{ hideAttribution: true }}
          >
            <Background variant={BackgroundVariant.Dots} gap={24} size={1.5} color="#26303b" />
          </ReactFlow>
        </NodeLiveContext.Provider>

        <button
          type="button"
          className="fit-view-button"
          onClick={() => void reactFlow.fitView({ padding: 0.25, maxZoom: 1, duration: 250 })}
          aria-label="置いた機材が全部見えるところへ戻る"
        >
          ◎ 中心へ
        </button>

        <button
          type="button"
          className="fab-add"
          onClick={() => setBrowserOpen(true)}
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
          />
        )}
      </div>

      {browserOpen && (
        <GearBrowser
          catalog={state.catalog}
          onSelect={handleAddNode}
          onClose={() => setBrowserOpen(false)}
        />
      )}

      {settingsOpen && (
        <SettingsModal
          settings={settings}
          onChange={updateSettings}
          onClose={() => setSettingsOpen(false)}
        />
      )}

      {error && (
        <div className="error-toast" role="alert" onClick={onDismissError}>
          {error}
        </div>
      )}
    </div>
  );
}

export default function App() {
  const [state, setState] = useState<ServerState | null>(null);
  const [graph, setGraph] = useState<Graph | null>(null);
  const [status, setStatus] = useState<Status | null>(null);
  const [connected, setConnected] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [stats, setStats] = useState<PlayerStats | null>(null);
  const [listeningOutId, setListeningOutId] = useState<string | null>(null);
  const [bufferMs, setBufferMs] = useState(150);

  const conn = useRef<Connection | null>(null);
  const player = useRef<PcmPlayer>(new PcmPlayer());
  const headerBytesRef = useRef<number>(4);
  const draggingNodeIdsRef = useRef<Set<string>>(new Set());
  const draggingParamsRef = useRef<Set<string>>(new Set());
  const pendingParamsRef = useRef<Map<string, { id: string; param: string; v: number }>>(
    new Map(),
  );
  const rafRef = useRef<number | null>(null);
  const errorTimerRef = useRef<number | null>(null);

  const showError = useCallback((message: string) => {
    if (errorTimerRef.current !== null) clearTimeout(errorTimerRef.current);
    setError(message);
    errorTimerRef.current = window.setTimeout(() => {
      setError(null);
      errorTimerRef.current = null;
    }, 5000);
  }, []);

  useEffect(() => {
    player.current.onStats = setStats;
    const c = new Connection({
      onState: (s) => {
        headerBytesRef.current = s.audio?.header_bytes ?? 4;
        setState(s);
        setGraph((prev) =>
          mergeGraphWithDraggingParams(s.graph, prev, draggingParamsRef.current),
        );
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
      onAudio: (buf) => player.current.push(buf, headerBytesRef.current),
      onError: showError,
      onConnection: setConnected,
    });
    conn.current = c;
    installTapDebug((msg) => c.send({ t: "debug", msg }));
    return () => {
      if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
      if (errorTimerRef.current !== null) clearTimeout(errorTimerRef.current);
      c.close();
    };
  }, [showError]);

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
      <div className="loading">
        {connected ? "読み込み中…" : "サーバーに接続しています…"}
      </div>
    );
  }

  return (
    <ReactFlowProvider>
      <FlowWorkspace
        state={state}
        graph={graph}
        status={status}
        connected={connected}
        listeningOutId={listeningOutId}
        bufferMs={bufferMs}
        stats={stats}
        player={player.current}
        error={error}
        draggingNodeIdsRef={draggingNodeIdsRef}
        onSend={send}
        onChangeParam={handleChangeParam}
        onDraggingParam={handleDraggingParam}
        onApplyPreset={handleApplyPreset}
        onPlayInput={playInput}
        onListenOutput={(id) => void toggleListenOutput(id)}
        onChangeBufferMs={handleChangeBufferMs}
        onDismissError={() => setError(null)}
      />
    </ReactFlowProvider>
  );
}
