import { memo } from "react";
import { BaseEdge, getBezierPath, type Edge, type EdgeProps } from "@xyflow/react";

export type CableFlowEdge = Edge<Record<string, never>, "cable">;

/** パッチケーブル。外す操作は、選んだときに画面の下に出す帯で行う（ケーブルの上にボタンを出すと、箱や他のケーブルに重なる） */
export const CableEdge = memo(function CableEdge({
  id,
  sourceX,
  sourceY,
  targetX,
  targetY,
  sourcePosition,
  targetPosition,
  selected,
}: EdgeProps<CableFlowEdge>) {
  const [edgePath] = getBezierPath({
    sourceX,
    sourceY,
    sourcePosition,
    targetX,
    targetY,
    targetPosition,
  });

  return (
    <BaseEdge
      id={id}
      path={edgePath}
      interactionWidth={32}
      className={`cable-edge-path ${selected ? "is-selected" : ""}`}
    />
  );
});
