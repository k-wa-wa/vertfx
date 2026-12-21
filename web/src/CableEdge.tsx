import { memo } from "react";
import {
  BaseEdge,
  EdgeLabelRenderer,
  useViewport,
  type ConnectionLineComponentProps,
  type Edge,
  type EdgeProps,
} from "@xyflow/react";
import { getPatchCablePath } from "./cableGeometry";
import { useT } from "./i18n/t";

export interface CableEdgeData extends Record<string, unknown> {
  /** 選んだときにタップした所（キャンバスの座標）。✕ をその少し上に出す */
  tap?: { x: number; y: number };
  onDisconnect?: (id: string) => void;
  /** 割り込み挿入で重ねている間だけ true */
  insertTarget?: boolean;
}

export type CableFlowEdge = Edge<CableEdgeData, "cable">;

/** ✕ をタップした所からずらす量 [画面の px]（指で隠れないよう上に出す） */
const DELETE_OFFSET_Y = 44;

/** ケーブルを外す ✕。拡大率によらず、画面の上で同じ大きさ・同じずれで出す */
function DeleteButton({
  x,
  y,
  onClick,
}: {
  x: number;
  y: number;
  onClick: () => void;
}) {
  const t = useT();
  const { zoom } = useViewport();
  return (
    <button
      type="button"
      className="cable-delete-btn nodrag nopan"
      style={{
        transform: `translate(${x}px, ${y}px) scale(${1 / zoom}) translate(-50%, calc(-50% - ${DELETE_OFFSET_Y}px))`,
      }}
      onPointerDown={(e) => e.stopPropagation()}
      onClick={(e) => {
        e.stopPropagation();
        onClick();
      }}
      aria-label={t("cable.deleteAriaLabel")}
    >
      ✕
    </button>
  );
}

/** ジャックに挿すソルダーレス風の一体金属プラグ（原点がジャック中心、+x 方向へ伸びてケーブルへ細くなる） */
export function CablePlug({ x, y, angle }: { x: number; y: number; angle: number }) {
  return (
    <g
      className="cable-plug"
      transform={`translate(${x}, ${y}) rotate(${angle})`}
      pointerEvents="none"
    >
      <path
        d="M 3 -5.5 L 7.5 -5.5 C 10.5 -5.5 11.5 -3.6 13.5 -3.6 L 13.5 3.6 C 11.5 3.6 10.5 5.5 7.5 5.5 L 3 5.5 C -1 5.5 -2 3.5 -2 0 C -2 -3.5 -1 -5.5 3 -5.5 Z"
        className="cable-plug-cap"
      />
    </g>
  );
}

/** ドラッグ中に描くパッチケーブル（垂れ曲線 + 金属プラグ） */
export function CableConnectionLine({
  fromX,
  fromY,
  toX,
  toY,
  fromPosition,
  toPosition,
  connectionStatus,
  toHandle,
}: ConnectionLineComponentProps) {
  const geom = getPatchCablePath({
    sourceX: fromX,
    sourceY: fromY,
    sourcePosition: fromPosition,
    targetX: toX,
    targetY: toY,
    targetPosition: toPosition,
    hasSourcePlug: true,
    hasTargetPlug: Boolean(toHandle),
  });
  const statusClass =
    connectionStatus === "valid"
      ? "is-valid"
      : connectionStatus === "invalid"
        ? "is-invalid"
        : "";
  const floatingAngle =
    (Math.atan2(geom.c2.y - geom.p1.y, geom.c2.x - geom.p1.x) * 180) / Math.PI;

  return (
    <g className={`cable-connection-line ${statusClass}`} pointerEvents="none">
      {statusClass && <path d={geom.path} className="cable-edge-halo" />}
      <path d={geom.path} className="cable-edge-outline" />
      <path d={geom.path} className="react-flow__edge-path cable-edge-path" />
      <path d={geom.path} className="cable-edge-gloss" />
      <CablePlug x={fromX} y={fromY} angle={geom.sourceAngle} />
      <CablePlug
        x={toX}
        y={toY}
        angle={toHandle ? geom.targetAngle : floatingAngle}
      />
    </g>
  );
}

/** パッチケーブル。垂れ曲線と両端のプラグを描き、タップで選ぶと外す ✕ を出す */
export const CableEdge = memo(function CableEdge({
  id,
  sourceX,
  sourceY,
  targetX,
  targetY,
  sourcePosition,
  targetPosition,
  selected,
  data,
}: EdgeProps<CableFlowEdge>) {
  const geom = getPatchCablePath({
    sourceX,
    sourceY,
    sourcePosition,
    targetX,
    targetY,
    targetPosition,
  });
  const at = data?.tap ?? { x: geom.labelX, y: geom.labelY };
  const insertTarget = Boolean(data?.insertTarget);
  const stateClass = [
    selected ? "is-selected" : "",
    insertTarget ? "is-insert-target" : "",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <>
      {(selected || insertTarget) && (
        <path
          d={geom.path}
          className={`cable-edge-halo ${stateClass}`}
          pointerEvents="none"
        />
      )}
      <path d={geom.path} className="cable-edge-outline" pointerEvents="none" />
      <BaseEdge
        id={id}
        path={geom.path}
        interactionWidth={32}
        className={`cable-edge-path ${stateClass}`}
      />
      <path d={geom.path} className="cable-edge-gloss" pointerEvents="none" />
      <CablePlug x={sourceX} y={sourceY} angle={geom.sourceAngle} />
      <CablePlug x={targetX} y={targetY} angle={geom.targetAngle} />
      {selected && (
        <EdgeLabelRenderer>
          <DeleteButton x={at.x} y={at.y} onClick={() => data?.onDisconnect?.(id)} />
        </EdgeLabelRenderer>
      )}
    </>
  );
});
