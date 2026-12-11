import { createContext, memo, useContext, useRef } from "react";
import { Handle, Position, type Node, type NodeProps } from "@xyflow/react";
import type { DeviceInfo, GraphNode, ParamSpec, Product, Status } from "./api";
import { formatInputPort, formatOutputPort, genreToneClass, parsePort, toNorm } from "./params";

/** 配線が変わったときだけ変わるもの（React Flow に渡す） */
export interface PedalNodeData extends Record<string, unknown> {
  node: GraphNode;
  product?: Product;
  /** 長押しで面板を開く */
  onLongPress?: (id: string) => void;
}

/**
 * 1 秒に 10 回変わる計測値と、聴いている出力。
 * React Flow のノードのデータに入れると、更新のたびに配線全体が描き直されてケーブルの要素が作り直される。
 * iOS の Safari はタップの直後に要素が現れるとタップを押したことにしないので、箱の中身だけがここから読む
 */
export interface NodeLive {
  status: Status | null;
  listeningOutId: string | null;
  /** 今開いているインターフェース（none は使っていない） */
  iface: string;
  devices: DeviceInfo[];
  /** デバッグモード（箱の処理負荷を見せる） */
  debug: boolean;
}

export const NodeLiveContext = createContext<NodeLive>({
  status: null,
  listeningOutId: null,
  iface: "none",
  devices: [],
  debug: false,
});

/** 入出力の箱に出すもの */
function ioView(node: GraphNode, live: NodeLive) {
  const meter = live.status?.node_meters?.[node.id];
  const p = parsePort(node.port);
  // 選んだインターフェースを開けていない（見つからない・開けない）と、無音になる
  const unavailable = p !== null && p.dev !== live.iface;
  if (node.kind === "input") {
    const isWav = node.port === "wav";
    const playing = Boolean(meter?.playing);
    return {
      portLabel: formatInputPort(node.port, node.sample, live.devices),
      subLabel: isWav ? (playing ? "▶ 再生中" : "■ 停止") : unavailable ? "未接続" : "ライブ",
      ledActive: isWav ? playing : !unavailable,
      peakDb: meter?.peak_db,
      limiterDb: undefined,
      listening: false,
    };
  }
  const isBrowser = node.port === "browser";
  return {
    portLabel: formatOutputPort(node.port, live.devices),
    subLabel: unavailable ? "未接続" : undefined,
    ledActive: isBrowser || !unavailable,
    peakDb: meter?.peak_db,
    limiterDb: meter?.limiter_db,
    listening: isBrowser && live.listeningOutId === node.id,
  };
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

/** 実機の並び順に合わせてつまみを並べる（未指定の製品や未知の項目は定義順） */
const PEDAL_KNOB_ORDER: Record<string, readonly string[]> = {
  bd2: ["level", "gain", "tone"],
  ts808: ["drive", "level", "tone"],
  janray: ["volume", "gain", "bass", "treble"],
};

function visiblePedalParams(product: Product | undefined): ParamSpec[] {
  if (!product) return [];
  const visible = product.params.filter((p) => !p.advanced);
  const order = PEDAL_KNOB_ORDER[product.id];
  if (!order) return visible;
  const rank = new Map(order.map((id, i) => [id, i]));
  return [...visible].sort(
    (a, b) => (rank.get(a.id) ?? order.length) - (rank.get(b.id) ?? order.length),
  );
}

function pedalKnobGridClass(productId: string, count: number): string {
  if (productId === "ts808" || productId === "bd2") return "pedal-knobs-tri";
  if (count <= 1) return "pedal-knobs-1";
  if (count === 2 || count === 4) return "pedal-knobs-2";
  return "pedal-knobs-3";
}

/**
 * ペダルのつまみの立体感に使うグラデーション。文書に 1 つだけ置き、CSS の fill: url(#…) で指す
 */
export function PedalDefs() {
  return (
    <svg width="0" height="0" style={{ position: "absolute" }} aria-hidden="true">
      <defs>
        <radialGradient id="pedal-knob-black" cx="38%" cy="32%" r="75%">
          <stop offset="0" stopColor="#5a6069" />
          <stop offset="0.45" stopColor="#1d2024" />
          <stop offset="1" stopColor="#08090a" />
        </radialGradient>
        <radialGradient id="pedal-knob-cream" cx="38%" cy="32%" r="75%">
          <stop offset="0" stopColor="#fffdf6" />
          <stop offset="0.55" stopColor="#efe8d4" />
          <stop offset="1" stopColor="#cdbf9c" />
        </radialGradient>
        <linearGradient id="pedal-knob-gold" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stopColor="#fff1b8" />
          <stop offset="0.5" stopColor="#c99a2e" />
          <stop offset="1" stopColor="#7a5512" />
        </linearGradient>
        <radialGradient id="pedal-knob-brass" cx="40%" cy="35%" r="70%">
          <stop offset="0" stopColor="#f5e6ba" />
          <stop offset="0.55" stopColor="#cbb06d" />
          <stop offset="1" stopColor="#8f7236" />
        </radialGradient>
      </defs>
    </svg>
  );
}

type KnobTicks = "none" | "dots" | "numbers";

/** 270 度目盛り弧（7 時半〜4 時半、中心 18,18、半径 16.2） */
const KNOB_TICK_ARC = "M 6.54 29.46 A 16.2 16.2 0 1 1 29.46 29.46";

/** スカート上の目盛り数字（1〜10） */
const KNOB_DIAL_NUMBERS = Array.from({ length: 10 }, (_, i) => {
  const angle = -135 + (i / 9) * 270;
  const rad = ((angle - 90) * Math.PI) / 180;
  const r = 13.2;
  return { n: i + 1, x: 18 + r * Math.cos(rad), y: 18 + r * Math.sin(rad) };
});

/** キャンバス上のペダル・アンプに描く表示専用の小さなつまみ（Knob.tsx と同じ 270 度回転） */
function PedalKnob({
  label,
  norm,
  ticks = "none",
}: {
  label: string;
  norm: number;
  ticks?: KnobTicks;
}) {
  const angle = -135 + norm * 270;
  const rad = ((angle - 90) * Math.PI) / 180;
  const cos = Math.cos(rad);
  const sin = Math.sin(rad);

  return (
    <div className="pedal-knob">
      <svg viewBox="0 0 36 36" className="pedal-knob-svg" aria-hidden="true">
        {ticks === "dots" && (
          <path d={KNOB_TICK_ARC} pathLength={10} className="pedal-knob-ticks" />
        )}
        <circle cx="18" cy="18" r="14.5" className="pedal-knob-skirt" />
        {ticks === "numbers" && (
          <g className="pedal-knob-nums">
            {KNOB_DIAL_NUMBERS.map((d) => (
              <text key={d.n} x={d.x} y={d.y} textAnchor="middle" dominantBaseline="central">
                {d.n}
              </text>
            ))}
          </g>
        )}
        <circle cx="18" cy="18" r="11" className="pedal-knob-cap" />
        <line
          x1={18 + 2.5 * cos}
          y1={18 + 2.5 * sin}
          x2={18 + 10.5 * cos}
          y2={18 + 10.5 * sin}
          className="pedal-knob-pointer"
        />
      </svg>
      <span className="pedal-knob-label">{label}</span>
    </div>
  );
}

export const PedalNode = memo(function PedalNode({ data: d, selected }: NodeProps<PedalFlowNode>) {
  const live = useContext(NodeLiveContext);
  const { node, product } = d;
  const isInput = node.kind === "input";
  const isOutput = node.kind === "output";
  const isEffect = !isInput && !isOutput;
  const load = live.status?.node_loads?.[node.id];
  const data = { ...d, ...(isEffect ? {} : ioView(node, live)) };
  const isMissing = Boolean(node.missing);

  const genre = isInput || isOutput ? "io" : product?.genre;
  const toneClass = genreToneClass(genre);
  const isPedal = !isMissing && (genre === "drive" || genre === "space");
  const isAmp = !isMissing && genre === "amp";
  const isCab = !isMissing && genre === "cab";
  const productId = product?.id ?? "";
  const productClass =
    (isPedal || productId === "deluxe") && productId
      ? `product-${productId.replace(/[^a-z0-9_-]/gi, "-")}`
      : "";
  const knobParams = isPedal || isAmp ? visiblePedalParams(product) : [];
  const knobTicks: KnobTicks =
    productId === "ts808" ? "dots" : productId === "deluxe" ? "numbers" : "none";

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
        isPedal ? "is-pedal" : "",
        isAmp ? "is-amp" : "",
        isCab ? "is-cab" : "",
        productClass,
        live.debug ? "is-debug" : "",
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
        ) : isPedal ? (
          <div className="pedal-stomp">
            <div className="pedal-face">
              <div className={`pedal-knobs ${pedalKnobGridClass(productId, knobParams.length)}`}>
                {knobParams.map((p) => (
                  <PedalKnob
                    key={p.id}
                    label={p.label}
                    norm={toNorm(p, node.params[p.id] ?? p.default)}
                    ticks={knobTicks}
                  />
                ))}
              </div>
            </div>
            <div className="pedal-footswitch" aria-hidden="true">
              <div className="pedal-footswitch-cap" />
            </div>
          </div>
        ) : isAmp ? (
          <div className="amp-face">
            <div className="amp-panel">
              <div className="amp-panel-knobs">
                {knobParams.map((p) => (
                  <PedalKnob
                    key={p.id}
                    label={p.label}
                    norm={toNorm(p, node.params[p.id] ?? p.default)}
                    ticks={knobTicks}
                  />
                ))}
              </div>
            </div>
            <div className="amp-grille" aria-hidden="true" />
          </div>
        ) : isCab ? (
          <div className="cab-grille" aria-hidden="true">
            <div className="cab-speaker" />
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
