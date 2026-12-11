import { memo, useRef } from "react";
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
  /** 長押しで面板を開く */
  onLongPress?: (id: string) => void;
}

/** 長押しとみなす時間と、指が動いてもよい距離 */
const LONG_PRESS_MS = 450;
const LONG_PRESS_SLOP_PX = 8;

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

  // 長押し: 指を置いたまま動かさなければ面板を開く（動かしたらドラッグとして扱い、開かない）
  const press = useRef<{ timer: number; x: number; y: number } | null>(null);
  // 長押しで面板を開いたら、指を離したときのクリックをタップ（ON/OFF など）として扱わない
  const longPressed = useRef(false);
  const cancelPress = () => {
    if (press.current) clearTimeout(press.current.timer);
    press.current = null;
  };

  return (
    <div
      onPointerDown={(e) => {
        if (!e.isPrimary || (e.target as Element).closest(".react-flow__handle")) return;
        cancelPress();
        longPressed.current = false;
        press.current = {
          x: e.clientX,
          y: e.clientY,
          timer: window.setTimeout(() => {
            press.current = null;
            longPressed.current = true;
            data.onLongPress?.(node.id);
          }, LONG_PRESS_MS),
        };
      }}
      onPointerMove={(e) => {
        const p = press.current;
        if (p && Math.hypot(e.clientX - p.x, e.clientY - p.y) > LONG_PRESS_SLOP_PX) cancelPress();
      }}
      onPointerUp={cancelPress}
      onPointerCancel={cancelPress}
      onClickCapture={(e) => {
        if (longPressed.current) {
          longPressed.current = false;
          e.stopPropagation();
        }
      }}
      onContextMenu={(e) => e.preventDefault()}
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
        {/* 計測値で出し入れせず、いつも置いておく（iOS でタップが効かなくなるのを防ぐ） */}
        {isEffect && (
          <span className={`pedal-node-load ${load !== undefined && load >= 0.3 ? "warn" : ""}`}>
            {load !== undefined ? formatLoad(load) : "—"}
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
                  style={{ transform: `scaleX(${dbToPercent(peakDb) / 100})` }}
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
                  style={{ transform: `scaleX(${dbToPercent(peakDb) / 100})` }}
                />
              </div>
              <div className="node-meter-text">
                <span>{peakDb > -90 ? `${peakDb.toFixed(1)} dB` : "-∞ dB"}</span>
                <span className={`node-limiter-badge ${limiting ? "on" : ""}`}>
                  LIM {limiting ? limiterDb.toFixed(1) : "0"}
                </span>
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
