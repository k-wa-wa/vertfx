import { createContext, memo, useContext, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Headphones } from "lucide-react";
import { Knob } from "./Knob";
import { Handle, Position, type Node, type NodeProps } from "@xyflow/react";
import type { DeviceInfo, GraphNode, KnobTicks, ParamSpec, Product, Status } from "./api";
import { getAmpSkin, getCabSkin, getGearDisplayName, getGearNameParts } from "./gearLooks";
import { fmtParamValue, fromNorm, formatInputPort, formatOutputPort, genreToneClass, parsePort, toNorm } from "./params";

/**
 * 接続中（ドラッグ・差し替え・タップでつなぐ）の端子の案内。
 * 開始と終了のときだけ変わるので、10Hz の計測値とは別の Context に分ける
 */
export interface ConnectOrigin {
  nodeId: string;
  handleId: string | null;
  handleType: "source" | "target";
}

export interface ConnectGuide {
  origin: ConnectOrigin | null;
  /** 割り込み挿入でケーブルの上に重なっているドラッグ中のノード id */
  insertNodeId: string | null;
  /** ゴミ箱の上に重なっているドラッグ中のノード id */
  deleteNodeId: string | null;
  handleClass: (nodeId: string, handleId: string | null, handleType: "source" | "target") => string;
}

export const ConnectGuideContext = createContext<ConnectGuide>({
  origin: null,
  insertNodeId: null,
  deleteNodeId: null,
  handleClass: () => "",
});

/** 配線が変わったときだけ変わるもの（React Flow に渡す） */
export interface PedalNodeData extends Record<string, unknown> {
  node: GraphNode;
  product?: Product;
  /** 長押しで面板を開く */
  onLongPress?: (id: string) => void;
  onParam?: (id: string, param: string, v: number) => void;
  onDraggingParam?: (id: string, param: string, dragging: boolean) => void;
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

function visiblePedalParams(product: Product | undefined): ParamSpec[] {
  if (!product) return [];
  const visible = product.params.filter((p) => !p.advanced && p.display !== "switch");
  const order = product.knob_order;
  if (!order) return visible;
  const rank = new Map(order.map((id, i) => [id, i]));
  return [...visible].sort(
    (a, b) => (rank.get(a.id) ?? order.length) - (rank.get(b.id) ?? order.length),
  );
}

function pedalKnobGridClass(product: Product | undefined, count: number): string {
  if (product?.knob_layout === "tri") {
    return "pedal-knobs-tri";
  }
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
        <linearGradient id="cable-plug-cap" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#f3f6f9" />
          <stop offset="0.32" stopColor="#c4cdd6" />
          <stop offset="0.72" stopColor="#727c88" />
          <stop offset="1" stopColor="#a7b1bc" />
        </linearGradient>
      </defs>
    </svg>
  );
}

/** 270 度目盛り弧（7 時半〜4 時半、中心 18,18、半径 16.2） */
const KNOB_TICK_ARC = "M 6.54 29.46 A 16.2 16.2 0 1 1 29.46 29.46";

/** スカート上の目盛り数字（1〜10） */
const KNOB_DIAL_NUMBERS = Array.from({ length: 10 }, (_, i) => {
  const angle = -135 + (i / 9) * 270;
  const rad = ((angle - 90) * Math.PI) / 180;
  const r = 13.2;
  return { n: i + 1, x: 18 + r * Math.cos(rad), y: 18 + r * Math.sin(rad) };
});

/** 一覧では表示のみ。配線画面ではズームにかかわらず上下 200px で全域を動かす。 */
function PedalKnob({
  node,
  spec,
  ticks,
  onParam,
  onDraggingParam,
}: Pick<PedalNodeData, "node" | "onParam" | "onDraggingParam"> & {
  spec: ParamSpec;
  ticks: KnobTicks;
}) {
  const { label, id } = spec;
  const value = node.params[id] ?? spec.default;
  const norm = toNorm(spec, value);
  const display = fmtParamValue(spec, value);
  const [drag, setDrag] = useState<{
    pointer: number; y: number; start: number; left: number; top: number;
  } | null>(null);
  const draggingCbRef = useRef(onDraggingParam);
  draggingCbRef.current = onDraggingParam;

  // 配置モード切替等で onParam が無くなったときは、ドラッグ中状態と拡大表示を確実に閉じる
  useEffect(() => {
    if (!onParam && drag) setDrag(null);
  }, [onParam, drag]);

  // ドラッグ終了（通常終了・onParam 消失・アンマウント）で必ず親へ終了を伝える
  const isDragging = drag !== null;
  useEffect(() => {
    if (!isDragging) return;
    return () => {
      draggingCbRef.current?.(node.id, id, false);
    };
  }, [isDragging, node.id, id]);

  const finishDrag = (pointerId: number) => {
    if (drag?.pointer !== pointerId) return;
    setDrag(null);
  };
  const change = (n: number) => onParam?.(node.id, id, fromNorm(spec, n));
  const controls: React.HTMLAttributes<HTMLDivElement> = onParam ? {
    role: "slider",
    tabIndex: 0,
    "aria-label": label,
    "aria-valuemin": spec.min,
    "aria-valuemax": spec.max,
    "aria-valuenow": value,
    "aria-valuetext": display,
    onClick: (e) => e.stopPropagation(),
    onKeyDown: (e) => {
      const next: Record<string, number> = {
        ArrowUp: norm + 0.01, ArrowRight: norm + 0.01,
        ArrowDown: norm - 0.01, ArrowLeft: norm - 0.01,
        Home: 0, End: 1,
      };
      if (!Object.hasOwn(next, e.key)) return;
      e.preventDefault();
      e.stopPropagation();
      change(next[e.key]);
    },
    onPointerDown: (e) => {
      if (!e.isPrimary || e.button !== 0) return;
      e.stopPropagation();
      try {
        e.currentTarget.setPointerCapture(e.pointerId);
      } catch {
        // 合成 PointerEvent 等でアクティブなポインターが無い場合はキャプチャをスキップする
      }
      setDrag({
        pointer: e.pointerId, y: e.clientY, start: norm,
        left: Math.max(76, Math.min(window.innerWidth - 76, e.clientX)),
        top: e.clientY > 190 ? e.clientY - 182 : Math.min(window.innerHeight - 170, e.clientY + 36),
      });
      onDraggingParam?.(node.id, id, true);
    },
    onPointerMove: (e) => {
      if (drag?.pointer === e.pointerId) change(drag.start + (drag.y - e.clientY) / 200);
    },
  } : {};
  const angle = -135 + norm * 270;
  const rad = ((angle - 90) * Math.PI) / 180;
  const cos = Math.cos(rad);
  const sin = Math.sin(rad);

  return (
    <div
      className={onParam ? "pedal-knob nodrag nopan" : "pedal-knob"}
      {...controls}
      onPointerUp={(e) => finishDrag(e.pointerId)}
      onPointerCancel={(e) => finishDrag(e.pointerId)}
      onLostPointerCapture={(e) => finishDrag(e.pointerId)}
    >
      {drag && onParam && createPortal(
        <div className="knob-zoom" style={{ left: drag.left, top: drag.top }} aria-hidden="true">
          <Knob
            label={label}
            value={norm}
            display={display}
            defaultValue={toNorm(spec, spec.default)}
            onChange={change}
          />
        </div>,
        document.body,
      )}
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

interface PedalBoxIo {
  portLabel: string;
  subLabel?: string;
  ledActive: boolean;
  peakDb?: number;
  limiterDb?: number;
  listening: boolean;
  load?: number;
}

interface PedalBoxProps extends Pick<PedalNodeData, "onParam" | "onDraggingParam"> {
  node: GraphNode;
  product?: Product;
  selected?: boolean;
  isInsertReady?: boolean;
  isDeleteTarget?: boolean;
  inHandleClass?: string;
  outHandleClass?: string;
  debug?: boolean;
  ioData?: PedalBoxIo;
  preview?: boolean;
  onLongPress?: (id: string) => void;
}

function defaultNodeForProduct(product: Product): GraphNode {
  const params: Record<string, number> = {};
  for (const p of product.params) params[p.id] = p.default;
  return {
    id: `preview-${product.id}`,
    kind: product.id,
    x: 0,
    y: 0,
    bypass: false,
    params,
    port: product.id === "input" ? "wav" : product.id === "output" ? "browser" : "",
    sample: "",
  };
}

/** キャンバスの箱と一覧の見本で共有するペダル・アンプ・キャビ・入出力の描画 */
function PedalBox({
  node,
  product,
  selected = false,
  isInsertReady = false,
  isDeleteTarget = false,
  inHandleClass = "",
  outHandleClass = "",
  debug = false,
  ioData,
  preview = false,
  onLongPress,
  onParam,
  onDraggingParam,
}: PedalBoxProps) {
  const isInput = node.kind === "input";
  const isOutput = node.kind === "output";
  const isEffect = !isInput && !isOutput;
  const isMissing = Boolean(node.missing);

  const genre = isInput || isOutput ? "io" : product?.genre;
  const toneClass = genreToneClass(genre);
  const isPedal = !isMissing && (genre === "drive" || genre === "space");
  const isAmp = !isMissing && genre === "amp";
  const isCab = !isMissing && genre === "cab";
  const productId = product?.id ?? "";
  const ampSkin = isAmp ? getAmpSkin(product) : "default";
  const cabSkin = isCab ? getCabSkin(product) : "default";
  const skinClass =
    ampSkin !== "default" ? `amp-${ampSkin}` : cabSkin !== "default" ? `cab-${cabSkin}` : "";
  const productClass =
    (isPedal || isAmp) && productId
      ? `product-${productId.replace(/[^a-z0-9_-]/gi, "-")}`
      : "";
  const knobParams = isPedal || isAmp ? visiblePedalParams(product) : [];
  const switchParams = isPedal
    ? (product?.params ?? []).filter((p) => !p.advanced && p.display === "switch")
    : [];
  const knobTicks: KnobTicks =
    product?.knob_ticks ?? (ampSkin === "fender" ? "numbers" : "none");

  const nameParts = product ? getGearNameParts(product) : undefined;
  const title =
    product?.face_title ??
    (product
      ? getGearDisplayName(product)
      : isInput
        ? "入力"
        : isOutput
          ? "出力"
          : node.kind);
  const hasTopHandle = isAmp || cabSkin === "marshall";
  const hasAmpBadge = ampSkin === "fender" || ampSkin === "marshall";
  const headLabel =
    hasAmpBadge
      ? nameParts?.variant ?? ""
      : cabSkin === "marshall"
        ? nameParts?.variant ?? title
        : title;

  const ledOn = isMissing
    ? false
    : isEffect
      ? !node.bypass
      : Boolean(ioData?.ledActive);

  const peakDb = ioData?.peakDb ?? -120;
  const limiterDb = ioData?.limiterDb ?? 0;
  const limiting = limiterDb < -0.1;

  const ledTitle = isEffect ? (node.bypass ? "OFF" : "ON") : ledOn ? "有効" : "停止";

  // 長押し: 指を置いたまま動かさなければ面板を開く（動かしたらドラッグとして扱い、開かない）
  const press = useRef<{ timer: number; x: number; y: number } | null>(null);
  // 長押しやドラッグの後は、指を離したときのクリックをタップ（ON/OFF など）として扱わない
  const suppressClick = useRef(false);
  const cancelPress = () => {
    if (press.current) clearTimeout(press.current.timer);
    press.current = null;
  };

  const pointerHandlers = !onLongPress
    ? {}
    : {
        onPointerDownCapture: (e: React.PointerEvent<HTMLDivElement>) => {
          if (!e.isPrimary) return;
          cancelPress();
          suppressClick.current = false;
          if ((e.target as Element).closest(".react-flow__handle, .nodrag")) return;
          // フットスイッチは長押しで面板を開かない（タップで ON/OFF、ドラッグで移動）
          if ((e.target as Element).closest(".pedal-footswitch")) return;
          press.current = {
            x: e.clientX,
            y: e.clientY,
            timer: window.setTimeout(() => {
              press.current = null;
              suppressClick.current = true;
              onLongPress?.(node.id);
            }, LONG_PRESS_MS),
          };
        },
        onPointerMove: (e: React.PointerEvent<HTMLDivElement>) => {
          const p = press.current;
          if (p && Math.hypot(e.clientX - p.x, e.clientY - p.y) > LONG_PRESS_SLOP_PX) {
            suppressClick.current = true;
            cancelPress();
          }
        },
        onPointerUp: cancelPress,
        onPointerCancel: cancelPress,
        onClickCapture: (e: React.MouseEvent<HTMLDivElement>) => {
          if (suppressClick.current && e.detail !== 0) {
            suppressClick.current = false;
            e.stopPropagation();
          }
        },
        onContextMenu: (e: React.MouseEvent<HTMLDivElement>) => e.preventDefault(),
      };

  return (
    <div
      {...pointerHandlers}
      className={[
        "pedal-node",
        toneClass,
        isPedal ? "is-pedal" : "",
        isAmp ? "is-amp" : "",
        isCab ? "is-cab" : "",
        skinClass,
        productClass,
        debug ? "is-debug" : "",
        node.bypass && isEffect ? "is-bypass" : "",
        isMissing ? "is-missing" : "",
        isInsertReady ? "is-insert-ready" : "",
        isDeleteTarget ? "is-delete-target" : "",
        selected ? "is-selected" : "",
      ]
        .filter(Boolean)
        .join(" ")}
    >
      {!preview && !isInput && (
        <Handle
          type="target"
          position={Position.Left}
          className={`pedal-handle pedal-handle-in ${inHandleClass}`}
          aria-label="入力端子"
        />
      )}

      {hasTopHandle && <div className="gear-handle" aria-hidden="true" />}
      {cabSkin === "marshall" && (
        <div className="cab-corners" aria-hidden="true">
          <span className="cab-corner tl" />
          <span className="cab-corner tr" />
          <span className="cab-corner bl" />
          <span className="cab-corner br" />
        </div>
      )}

      <div className="pedal-node-head">
        <span
          className={`node-led ${ledOn ? "on" : ""} ${isInput || isOutput ? "io" : ""}`}
          title={ledTitle}
        />
        <span className="pedal-node-title">{isInput ? "INPUT" : isOutput ? "OUTPUT" : headLabel}</span>
        {/* 計測値で出し入れせず、いつも置いておく（iOS でタップが効かなくなるのを防ぐ） */}
        {!preview && isEffect && (
          <span className={`pedal-node-load ${ioData?.load !== undefined && ioData.load >= 0.3 ? "warn" : ""}`}>
            {ioData?.load !== undefined ? formatLoad(ioData.load) : "—"}
          </span>
        )}
      </div>

      <div className="pedal-node-body">
        {isMissing ? (
          <div className="pedal-missing-tag">見つからない</div>
        ) : isInput ? (
          <div className="pedal-io-info">
            <div className="pedal-io-value" title={ioData?.portLabel}>
              <span className="pedal-io-port">{ioData?.portLabel ?? "WAV"}</span>
              {ioData?.subLabel && (
                <span className={`io-state-pill ${ledOn ? "on" : ""}`}>
                  {ioData.subLabel}
                </span>
              )}
            </div>
            <div className="node-meter">
              <div className="node-meter-bar">
                <div
                  className="node-meter-mask"
                  style={{ transform: `translateX(${dbToPercent(peakDb)}%)` }}
                />
              </div>
              <div className="node-meter-text">
                <span>{peakDb > -90 ? `${peakDb.toFixed(1)} dB` : "-∞ dB"}</span>
              </div>
            </div>
          </div>
        ) : isOutput ? (
          <div className="pedal-io-info">
            <div className="pedal-io-value" title={ioData?.portLabel}>
              <span className="pedal-io-port">{ioData?.portLabel ?? "ブラウザ"}</span>
              {ioData?.listening && (
                <span className="listen-pill on" title="この端末で聴いている">
                  <Headphones size={13} aria-label="この端末で聴いている" />
                </span>
              )}
              {!ioData?.listening && ioData?.subLabel && (
                <span className="io-state-pill">{ioData.subLabel}</span>
              )}
            </div>
            <div className="node-meter">
              <div className="node-meter-bar">
                <div
                  className="node-meter-mask"
                  style={{ transform: `translateX(${dbToPercent(peakDb)}%)` }}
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
              <div className={`pedal-knobs ${pedalKnobGridClass(product, knobParams.length)}`}>
                {knobParams.map((p) => (
                  <PedalKnob
                    key={p.id}
                    spec={p}
                    node={node}
                    onParam={onParam}
                    onDraggingParam={onDraggingParam}
                    ticks={knobTicks}
                  />
                ))}
              </div>
              {switchParams.length > 0 && (
                <div className="pedal-switches">
                  {switchParams.map((p) => {
                    const on = (node.params[p.id] ?? p.default) >= 0.5;
                    return (
                      <div key={p.id} className={`pedal-toggle ${on ? "on" : ""}`}>
                        <span className={`pedal-toggle-end ${!on ? "active" : ""}`}>ROCK</span>
                        <span className="pedal-toggle-body" aria-hidden="true">
                          <span className="pedal-toggle-bat" />
                        </span>
                        <span className={`pedal-toggle-end ${on ? "active" : ""}`}>JAZZ</span>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
            <div
              className={!onParam ? "pedal-footswitch" : "pedal-footswitch is-active"}
              role={!onParam ? undefined : "button"}
              tabIndex={!onParam ? undefined : 0}
              aria-label={!onParam ? undefined : title + " ON/OFF"}
              aria-pressed={onParam ? !node.bypass : undefined}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  e.stopPropagation();
                  if (!e.repeat) e.currentTarget.click();
                }
              }}
            >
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
                    spec={p}
                    node={node}
                    onParam={onParam}
                    onDraggingParam={onDraggingParam}
                    ticks={knobTicks}
                  />
                ))}
              </div>
            </div>
            <div className="amp-grille" aria-hidden="true">
              {hasAmpBadge && <span className="amp-badge">{nameParts?.modelName ?? title}</span>}
            </div>
          </div>
        ) : isCab ? (
          <div className="cab-grille" aria-hidden="true">
            {cabSkin === "marshall" ? (
              <>
                <span className="amp-badge">{nameParts?.modelName ?? "1960AX"}</span>
                <div className="cab-speakers-4">
                  <div className="cab-speaker" />
                  <div className="cab-speaker" />
                  <div className="cab-speaker" />
                  <div className="cab-speaker" />
                </div>
              </>
            ) : (
              <div className="cab-speaker" />
            )}
          </div>
        ) : (
          <div className="pedal-node-sub">
            {node.bypass ? "OFF（バイパス）" : product?.subtitle ?? "エフェクト"}
          </div>
        )}
      </div>

      {!preview && !isOutput && (
        <Handle
          type="source"
          position={Position.Right}
          className={`pedal-handle pedal-handle-out ${outHandleClass}`}
          aria-label="出力端子"
        />
      )}
    </div>
  );
}

/** 機材一覧で使う、端子と計測値を持たない見本表示 */
export const PedalPreview = memo(function PedalPreview({
  product,
  bypass = false,
}: {
  product: Product;
  bypass?: boolean;
}) {
  const node = { ...defaultNodeForProduct(product), bypass };
  const ioData =
    product.id === "input"
      ? {
          portLabel: "WAV",
          subLabel: "入力",
          ledActive: false,
          peakDb: -120,
          limiterDb: undefined,
          listening: false,
        }
      : product.id === "output"
        ? {
            portLabel: "ブラウザ",
            subLabel: "出力",
            ledActive: false,
            peakDb: -120,
            limiterDb: 0,
            listening: false,
          }
        : undefined;
  return <PedalBox node={node} product={product} ioData={ioData} preview />;
});

export const PedalNode = memo(function PedalNode({ data: d, selected }: NodeProps<PedalFlowNode>) {
  const live = useContext(NodeLiveContext);
  const guide = useContext(ConnectGuideContext);
  const { node, product } = d;
  const isEffect = node.kind !== "input" && node.kind !== "output";
  const io = isEffect ? undefined : ioView(node, live);
  const load = live.status?.node_loads?.[node.id];

  return (
    <PedalBox
      node={node}
      product={product}
      selected={selected}
      isInsertReady={guide.insertNodeId === node.id}
      isDeleteTarget={guide.deleteNodeId === node.id}
      inHandleClass={guide.handleClass(node.id, null, "target")}
      outHandleClass={guide.handleClass(node.id, null, "source")}
      debug={live.debug}
      ioData={io ? { ...io, load } : { portLabel: "", subLabel: undefined, ledActive: false, peakDb: undefined, limiterDb: undefined, listening: false, load }}
      onLongPress={d.onLongPress}
      onParam={d.onParam}
      onDraggingParam={d.onDraggingParam}
    />
  );
});
