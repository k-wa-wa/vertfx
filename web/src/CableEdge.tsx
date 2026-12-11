import { memo } from "react";
import {
  BaseEdge,
  EdgeLabelRenderer,
  getBezierPath,
  useViewport,
  type Edge,
  type EdgeProps,
} from "@xyflow/react";

export interface CableEdgeData extends Record<string, unknown> {
  /** 選んだときにタップした所（キャンバスの座標）。✕ をその少し上に出す */
  tap?: { x: number; y: number };
  onDisconnect?: (id: string) => void;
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
      aria-label="ケーブルを外す"
    >
      ✕
    </button>
  );
}

/** パッチケーブル。タップで選ぶと、タップした所の真上に外す ✕ を出す */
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
  const [edgePath, labelX, labelY] = getBezierPath({
    sourceX,
    sourceY,
    sourcePosition,
    targetX,
    targetY,
    targetPosition,
  });
  const at = data?.tap ?? { x: labelX, y: labelY };

  return (
    <>
      <BaseEdge
        id={id}
        path={edgePath}
        interactionWidth={32}
        className={`cable-edge-path ${selected ? "is-selected" : ""}`}
      />
      {selected && (
        <EdgeLabelRenderer>
          <DeleteButton x={at.x} y={at.y} onClick={() => data?.onDisconnect?.(id)} />
        </EdgeLabelRenderer>
      )}
    </>
  );
});
