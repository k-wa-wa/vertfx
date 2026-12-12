import type { ParamSpec } from "./api";
import { fmtParamValue, fromNorm, toNorm } from "./params";

interface Props {
  nodeId: string;
  spec: ParamSpec;
  value: number;
  onChangeParam: (nodeId: string, paramId: string, v: number) => void;
  onDraggingParam: (nodeId: string, paramId: string, dragging: boolean) => void;
}

/** 改造パラメータなどの微調整用スライダー。ダブルクリックで純正値に戻す */
export function ParamSlider({ nodeId, spec, value, onChangeParam, onDraggingParam }: Props) {
  return (
    <label className="slider">
      <span className="slider-label">{spec.label}</span>
      <input
        type="range"
        min={0}
        max={1000}
        value={Math.round(toNorm(spec, value) * 1000)}
        onPointerDown={() => onDraggingParam(nodeId, spec.id, true)}
        onPointerUp={() => onDraggingParam(nodeId, spec.id, false)}
        onPointerCancel={() => onDraggingParam(nodeId, spec.id, false)}
        onChange={(e) => onChangeParam(nodeId, spec.id, fromNorm(spec, Number(e.target.value) / 1000))}
        onDoubleClick={() => onChangeParam(nodeId, spec.id, spec.default)}
      />
      <span className="slider-value">{fmtParamValue(spec, value)}</span>
    </label>
  );
}
