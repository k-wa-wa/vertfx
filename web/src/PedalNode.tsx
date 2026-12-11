import { memo } from "react";
import { Handle, Position, type Node, type NodeProps } from "@xyflow/react";
import type { GraphNode, Product } from "./api";
import { genreToneClass } from "./params";

export interface PedalNodeData extends Record<string, unknown> {
  node: GraphNode;
  product?: Product;
  load?: number;
  portLabel?: string;
  subLabel?: string;
  ledActive?: boolean;
  peakDb?: number;
  limiterDb?: number;
  listening?: boolean;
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
  const isInput = node.kind === "input";
  const isOutput = node.kind === "output";
  const isEffect = !isInput && !isOutput;
  const isMissing = Boolean(node.missing);

  const genre = isInput || isOutput ? "io" : product?.genre;
  const toneClass = genreToneClass(genre);

  const title =
    product?.name ?? (isInput ? "入力" : isOutput ? "出力" : node.kind);

  const ledOn = isMissing
    ? false
    : isEffect
      ? !node.bypass
      : Boolean(data.ledActive);

  const peakDb = data.peakDb ?? -120;
  const limiterDb = data.limiterDb ?? 0;
  const limiting = limiterDb < -0.1;

  const ledTitle = isEffect ? (node.bypass ? "OFF" : "ON") : ledOn ? "有効" : "停止";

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
          title={ledTitle}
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
            <div className="pedal-io-value" title={data.portLabel}>
              <span className="pedal-io-port">{data.portLabel ?? "入力未設定"}</span>
              {data.subLabel && (
                <span className={`io-state-pill ${ledOn ? "on" : ""}`}>
                  {data.subLabel}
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
              </div>
            </div>
          </div>
        ) : isOutput ? (
          <div className="pedal-io-info">
            <div className="pedal-io-value" title={data.portLabel}>
              <span className="pedal-io-port">{data.portLabel ?? "出力未設定"}</span>
              {data.listening && (
                <span className="listen-pill on" title="この端末で聴いている">
                  🎧
                </span>
              )}
              {!data.listening && data.subLabel && (
                <span className="io-state-pill">{data.subLabel}</span>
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
