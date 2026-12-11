import { memo } from "react";
import { Handle, Position, type Node, type NodeProps } from "@xyflow/react";
import type { GraphNode, Product } from "./api";
import { genreToneClass } from "./params";

export interface PedalNodeData extends Record<string, unknown> {
  node: GraphNode;
  product?: Product;
  load?: number;
  inputLabel?: string;
  isWavInput?: boolean;
  playing?: boolean;
  outputLabel?: string;
  outPeakDb?: number;
  limiterDb?: number;
  listening?: boolean;
  isBrowserOutput?: boolean;
}

export type PedalFlowNode = Node<PedalNodeData, "pedal">;

function dbToPercent(db: number): number {
  if (!Number.isFinite(db)) return 0;
  return Math.min(100, Math.max(0, ((db + 60) / 60) * 100));
}

function formatLoad(load: number): string {
  const pct = load * 100;
  if (pct < 10) return `${pct.toFixed(1)}%`;
  return `${Math.round(pct)}%`;
}

export const PedalNode = memo(function PedalNode({ data, selected }: NodeProps<PedalFlowNode>) {
  const { node, product, load } = data;
  const isInput = node.id === "in" || node.kind === "input";
  const isOutput = node.id === "out" || node.kind === "output";
  const isEffect = !isInput && !isOutput;
  const isMissing = Boolean(node.missing);

  const genre = isInput || isOutput ? "io" : product?.genre;
  const toneClass = genreToneClass(genre);

  const title =
    product?.name ?? (isInput ? "入力" : isOutput ? "出力" : node.kind);

  const ledOn = isMissing
    ? false
    : isInput
      ? !data.isWavInput || Boolean(data.playing)
      : isOutput
        ? !node.bypass
        : !node.bypass;

  const peakDb = data.outPeakDb ?? -120;
  const limiterDb = data.limiterDb ?? 0;
  const limiting = limiterDb < -0.1;

  return (
    <div
      className={[
        "pedal-node",
        toneClass,
        node.bypass && isEffect ? "is-bypass" : "",
        isMissing ? "is-missing" : "",
        selected ? "is-selected" : "",
      ]
        .filter(Boolean)
        .join(" ")}
    >
      {!isInput && (
        <Handle
          type="target"
          position={Position.Left}
          className="pedal-handle pedal-handle-in"
          aria-label="入力端子"
        />
      )}

      <div className="pedal-node-head">
        <span
          className={`node-led ${ledOn ? "on" : ""} ${isInput || isOutput ? "io" : ""}`}
          title={node.bypass ? "OFF" : "ON"}
        />
        <span className="pedal-node-title">{title}</span>
        {load !== undefined && (
          <span className={`pedal-node-load ${load >= 0.3 ? "warn" : ""}`}>
            {formatLoad(load)}
          </span>
        )}
      </div>

      <div className="pedal-node-body">
        {isMissing ? (
          <div className="pedal-missing-tag">見つからない</div>
        ) : isInput ? (
          <div className="pedal-io-info">
            <div className="pedal-io-value" title={data.inputLabel}>
              {data.inputLabel ?? "入力未選択"}
            </div>
            <div className="pedal-io-sub">
              {data.isWavInput ? (data.playing ? "▶ 再生中" : "■ 停止中") : "ライブ入力"}
            </div>
          </div>
        ) : isOutput ? (
          <div className="pedal-io-info">
            <div className="pedal-io-value" title={data.outputLabel}>
              {data.outputLabel ?? "出力未選択"}
              {data.isBrowserOutput && (
                <span className={`listen-pill ${data.listening ? "on" : ""}`}>
                  {data.listening ? "聴取中" : "待機"}
                </span>
              )}
            </div>
            <div className="node-meter">
              <div className="node-meter-bar">
                <div
                  className={`node-meter-fill ${peakDb > -3 ? "hot" : ""}`}
                  style={{ width: `${dbToPercent(peakDb)}%` }}
                />
              </div>
              <div className="node-meter-text">
                <span>{peakDb > -90 ? `${peakDb.toFixed(1)} dB` : "-∞ dB"}</span>
                {limiting && <span className="node-limiter-badge">LIM {limiterDb.toFixed(1)}</span>}
              </div>
            </div>
          </div>
        ) : (
          <div className="pedal-node-sub">
            {node.bypass ? "OFF（バイパス）" : product?.subtitle ?? "エフェクト"}
          </div>
        )}
      </div>

      {!isOutput && (
        <Handle
          type="source"
          position={Position.Right}
          className="pedal-handle pedal-handle-out"
          aria-label="出力端子"
        />
      )}
    </div>
  );
});
