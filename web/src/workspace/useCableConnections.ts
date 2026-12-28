import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  useConnection,
  useConnectionStore,
  useOptionsStore,
  type Connection as FlowConnection,
  type IsValidConnection,
  type OnConnectEnd,
  type OnReconnect,
} from "@xyflow/react";

import type { Connection, Graph, GraphNode } from "../api";
import type { CableFlowEdge } from "../CableEdge";
import { canConnectInGraph, handleIdOf, portOf } from "../cableGeometry";
import type { ConnectGuide, ConnectOrigin } from "../PedalNode";
import { LOOPS } from "../SwitcherNode";

export interface PendingDropLink {
  x: number;
  y: number;
  fromNodeId: string;
  fromHandleId: string | null;
  fromHandleType: "source" | "target";
}

interface UseCableConnectionsOptions {
  graph: Graph;
  selectedEdgeId: string | null;
  setSelectedEdgeId: React.Dispatch<React.SetStateAction<string | null>>;
  cableTap: { x: number; y: number } | null;
  insertEdgeId: string | null;
  insertNodeId: string | null;
  deleteNodeId: string | null;
  onSend: (cmd: Parameters<Connection["send"]>[0]) => void;
  onDropOpenBrowser: (link: PendingDropLink) => void;
}

/** @xyflow/react の EdgeUpdater は onMouseDown しか持たないため、タッチ操作でもプラグを掴めるようにする */
export function useEdgeUpdaterTouch(canvasWrapRef: React.RefObject<HTMLDivElement | null>) {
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
  }, [canvasWrapRef]);
}

/** ケーブルの描画・接続・つなぎ替え・接続ガイドを管理する */
export function useCableConnections({
  graph,
  selectedEdgeId,
  setSelectedEdgeId,
  cableTap,
  insertEdgeId,
  insertNodeId,
  deleteNodeId,
  onSend,
  onDropOpenBrowser,
}: UseCableConnectionsOptions) {
  const reconnectingRef = useRef<{ edgeId: string; succeeded: boolean } | null>(null);
  const [reconnectingEdgeId, setReconnectingEdgeId] = useState<string | null>(null);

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

  const handleDisconnect = useCallback(
    (id: string) => {
      onSend({ t: "disconnect", id });
      setSelectedEdgeId((prev) => (prev === id ? null : prev));
    },
    [onSend, setSelectedEdgeId],
  );

  const rfEdges = useMemo<CableFlowEdge[]>(() => {
    const kindOf = new Map(graph.nodes.map((n) => [n.id, n.kind]));
    return graph.cables.map((c) => {
      const isSelected = c.id === selectedEdgeId;
      const isInsertTarget = c.id === insertEdgeId;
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
  }, [graph.cables, graph.nodes, selectedEdgeId, insertEdgeId, cableTap, handleDisconnect]);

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
      onDropOpenBrowser({
        x: Math.round(x),
        y: Math.round(y),
        fromNodeId: fh.nodeId,
        fromHandleId: fh.id ?? null,
        fromHandleType: fh.type,
      });
    },
    [onDropOpenBrowser],
  );

  const onReconnectStart = useCallback(
    (_e: React.MouseEvent, edge: CableFlowEdge) => {
      reconnectingRef.current = { edgeId: edge.id, succeeded: false };
      setReconnectingEdgeId(edge.id);
      setSelectedEdgeId((prev) => (prev === edge.id ? null : prev));
      updateConnectionClickStart(null);
    },
    [setSelectedEdgeId, updateConnectionClickStart],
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

  return {
    clickStartHandle,
    updateConnectionClickStart,
    rfEdges,
    connectGuide,
    isValidConnection,
    onConnect,
    onConnectStart,
    onConnectEnd,
    onReconnectStart,
    onReconnect,
    onReconnectEnd,
  };
}
