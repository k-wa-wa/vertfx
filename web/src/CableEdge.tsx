import { memo } from "react";
import {
  BaseEdge,
  EdgeLabelRenderer,
  getBezierPath,
  type Edge,
  type EdgeProps,
} from "@xyflow/react";

export interface CableEdgeData extends Record<string, unknown> {
  onDisconnect: (id: string) => void;
}

export type CableFlowEdge = Edge<CableEdgeData, "cable">;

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
          <button
            type="button"
            className="cable-delete-btn nodrag nopan"
            style={{
              transform: `translate(-50%, -50%) translate(${labelX}px, ${labelY}px)`,
            }}
            onPointerDown={(e) => e.stopPropagation()}
            onClick={(e) => {
              e.stopPropagation();
              data?.onDisconnect(id);
            }}
            aria-label="ケーブルを外す"
          >
            ✕
          </button>
        </EdgeLabelRenderer>
      )}
    </>
  );
});
