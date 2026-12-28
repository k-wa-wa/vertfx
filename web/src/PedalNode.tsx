import { createContext, memo, useContext, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Headphones, Play } from "lucide-react";
import { Knob } from "./Knob";
import { Handle, Position, type Node, type NodeProps } from "@xyflow/react";
import type { DeviceInfo, GraphNode, KnobTicks, ParamSpec, Product, Status } from "./api";
import { getCabSkin, getGearDisplayName, getGearNameParts } from "./gearLooks";
import { fmtParamValue, fromNorm, formatInputPort, formatOutputPort, genreToneClass, parsePort, toNorm } from "./params";
import { useT, type TFunction } from "./i18n/t";
import { useLongPress } from "./useLongPress";
import { useStatusSelector, type StatusStore } from "./statusStore";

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
  /** 10Hz 更新をノード単位で購読するためのストア（アプリ本体から渡す） */
  statusStore?: StatusStore;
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
function ioView(node: GraphNode, live: NodeLive, t: TFunction) {
  const meter = live.status?.node_meters?.[node.id];
  const p = parsePort(node.port);
  // 選んだインターフェースを開けていない（見つからない・開けない）と、無音になる
  const unavailable = p !== null && p.dev !== live.iface;
  if (node.kind === "input") {
    const isWav = node.port === "wav";
    const on = !node.bypass;
    return {
      portLabel: formatInputPort(node.port, node.sample, live.devices),
      subLabel: isWav
        ? undefined
        : unavailable
          ? t("pedalNode.io.unavailableText")
          : on
            ? t("pedalNode.io.liveText")
            : t("common.powerState.off"),
      stateIcon: isWav && on ? ("playing" as const) : undefined,
      ledActive: on && !unavailable,
      peakDb: meter?.peak_db,
      limiterDb: undefined,
    };
  }
  const isBrowser = node.port === "browser";
  const listening = isBrowser && live.listeningOutId === node.id;
  return {
    portLabel: formatOutputPort(node.port, live.devices),
    subLabel: unavailable
      ? t("pedalNode.io.unavailableText")
      : node.bypass && !isBrowser
        ? t("common.powerState.off")
        : undefined,
    // ブラウザ出力のランプは、この端末で聴いているかどうかを出す
    ledActive: isBrowser ? listening : !node.bypass && !unavailable,
    peakDb: meter?.peak_db,
    limiterDb: meter?.limiter_db,
    stateIcon: listening ? ("listening" as const) : undefined,
  };
}

const IO_STATE_ICONS = {
  playing: { Icon: Play, labelId: "pedalNode.io.playingAriaLabel" as const },
  listening: { Icon: Headphones, labelId: "pedalNode.io.listeningAriaLabel" as const },
};

/** 入出力の箱の状態。アイコンで表せるものはアイコンだけ、それ以外は文字で出す */
function IoState({ io, on }: { io?: PedalBoxIo; on: boolean }) {
  const t = useT();
  if (io?.stateIcon) {
    const { Icon, labelId } = IO_STATE_ICONS[io.stateIcon];
    const label = t(labelId);
    return (
      <span className={`io-state-icon ${on ? "on" : ""}`} title={label}>
        <Icon size={13} aria-label={label} />
      </span>
    );
  }
  if (!io?.subLabel) return null;
  return <span className={`io-state-pill ${on ? "on" : ""}`}>{io.subLabel}</span>;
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
  stateIcon?: keyof typeof IO_STATE_ICONS;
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

/** NAMのチャンネル。押すたびにもう一方へ替わる。一覧と配置モードでは表示だけにする */
function AmpChannel({
  node,
  spec,
  ends,
  title,
  onParam,
}: Pick<PedalNodeData, "node" | "onParam"> & {
  spec: ParamSpec;
  ends: [string, string];
  title: string;
}) {
  const t = useT();
  const current = (node.params[spec.id] ?? spec.default) >= 0.5 ? 1 : 0;
  const next = 1 - current;
  const labels = ends.map((label, i) => (
    <span key={label} className={i === current ? "active" : ""}>
      {label}
    </span>
  ));
  if (!onParam) return <div className="amp-channel">{labels}</div>;
  return (
    <button
      type="button"
      className="amp-channel"
      aria-label={t("pedalNode.channelAriaLabel", { title, channel: ends[next] })}
      onClick={(e) => {
        e.stopPropagation();
        onParam(node.id, spec.id, next);
      }}
    >
      {labels}
    </button>
  );
}

/** キャンバスの箱と一覧の見本で共有するペダル・NAM・キャビ・入出力の描画 */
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
  const t = useT();
  const isInput = node.kind === "input";
  const isOutput = node.kind === "output";
  const isEffect = !isInput && !isOutput;
  const isMissing = Boolean(node.missing);

  const genre = isInput || isOutput ? "io" : product?.genre;
  const toneClass = genreToneClass(genre);
  const isPedal = !isMissing && (genre === "drive" || genre === "space");
  const isNam = !isMissing && genre === "amp";
  const isCab = !isMissing && genre === "cab";
  const productId = product?.id ?? "";
  const cabSkin = isCab ? getCabSkin(product) : "default";
  const skinClass = cabSkin !== "default" ? `cab-${cabSkin}` : "";
  const productClass =
    (isPedal || isNam) && productId
      ? `product-${productId.replace(/[^a-z0-9_-]/gi, "-")}`
      : "";
  const knobParams = isPedal || isNam ? visiblePedalParams(product) : [];
  const switchParams = isPedal
    ? (product?.params ?? []).filter((p) => !p.advanced && p.display === "switch")
    : [];
  const ampChannel = isNam ? product?.params.find((p) => p.ends) : undefined;
  const knobTicks: KnobTicks = product?.knob_ticks ?? "none";
  const namFile = product?.variants?.[Math.round(node.params.variant ?? 0)];

  const nameParts = product ? getGearNameParts(product) : undefined;
  const title =
    product?.face_title ??
    (product
      ? getGearDisplayName(product)
      : isInput
        ? t("common.node.inputTitle")
        : isOutput
          ? t("common.node.outputTitle")
          : node.kind);
  const hasTopHandle = cabSkin === "marshall";
  const headLabel = hasTopHandle ? nameParts?.variant ?? title : title;

  const ledOn = isMissing
    ? false
    : isEffect
      ? !node.bypass
      : Boolean(ioData?.ledActive);

  const peakDb = ioData?.peakDb ?? -120;
  const limiterDb = ioData?.limiterDb ?? 0;
  const limiting = limiterDb < -0.1;

  const isBrowserOut = isOutput && node.port === "browser";
  // ブラウザ出力は、この端末で聴いていなければ OFF として暗くする（見本は端末の状態を持たないので暗くしない）
  const isOff = isBrowserOut && !preview ? !ledOn : node.bypass;
  const ledTitle = isBrowserOut
    ? ledOn
      ? t("common.powerState.listening")
      : t("common.powerState.off")
    : node.bypass
      ? t("common.powerState.off")
      : t("common.powerState.on");

  // ON/OFF のスイッチ。ペダルは踏む部分、NAM・キャビ・入出力は電源ランプに付ける（切り替えは App の onNodeClick）。
  // ブラウザ出力の ON / OFF は、この端末で聴くかどうかである
  const powerProps: (React.HTMLAttributes<HTMLElement> & { "data-power": true }) | undefined =
    onParam && !isMissing
      ? {
          "data-power": true,
          role: "button",
          tabIndex: 0,
          "aria-label": t("pedalNode.powerAriaLabel", { title }),
          "aria-pressed": isBrowserOut ? ledOn : !node.bypass,
          onKeyDown: (e) => {
            if (e.key === "Enter" || e.key === " ") {
              e.preventDefault();
              e.stopPropagation();
              if (!e.repeat) e.currentTarget.click();
            }
          },
        }
      : undefined;

  const pointerHandlers = useLongPress(onLongPress && (() => onLongPress(node.id)));

  return (
    <div
      {...pointerHandlers}
      className={[
        "pedal-node",
        toneClass,
        isPedal ? "is-pedal" : "",
        isNam ? "is-nam" : "",
        isCab ? "is-cab" : "",
        skinClass,
        productClass,
        debug ? "is-debug" : "",
        isOff ? "is-bypass" : "",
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
          aria-label={t("pedalNode.handle.inputAriaLabel")}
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
          {...(isPedal ? undefined : powerProps)}
        />
        <span className="pedal-node-title">{headLabel}</span>
        {/* 計測値で出し入れせず、いつも置いておく（iOS でタップが効かなくなるのを防ぐ） */}
        {!preview && isEffect && (
          <span className={`pedal-node-load ${ioData?.load !== undefined && ioData.load >= 0.3 ? "warn" : ""}`}>
            {ioData?.load !== undefined ? formatLoad(ioData.load) : "—"}
          </span>
        )}
      </div>

      <div className="pedal-node-body">
        {isMissing ? (
          <div className="pedal-missing-tag">{t("pedalNode.missingText")}</div>
        ) : isInput ? (
          <div className="pedal-io-info">
            <div className="pedal-io-value" title={ioData?.portLabel}>
              <span className="pedal-io-port">{ioData?.portLabel ?? t("common.wav")}</span>
              <IoState io={ioData} on={ledOn} />
            </div>
            <div className="node-meter">
              <div className="node-meter-bar">
                <div
                  className="node-meter-mask"
                  style={{ transform: `translateX(${dbToPercent(peakDb)}%)` }}
                />
              </div>
              <div className="node-meter-text">
                <span>
                  {peakDb > -90
                    ? t("common.unit.db", { value: peakDb.toFixed(1) })
                    : t("common.unit.dbNegativeInfinity")}
                </span>
              </div>
            </div>
          </div>
        ) : isOutput ? (
          <div className="pedal-io-info">
            <div className="pedal-io-value" title={ioData?.portLabel}>
              <span className="pedal-io-port">{ioData?.portLabel ?? t("common.browser")}</span>
              <IoState io={ioData} on={ledOn} />
            </div>
            <div className="node-meter">
              <div className="node-meter-bar">
                <div
                  className="node-meter-mask"
                  style={{ transform: `translateX(${dbToPercent(peakDb)}%)` }}
                />
              </div>
              <div className="node-meter-text">
                <span>
                  {peakDb > -90
                    ? t("common.unit.db", { value: peakDb.toFixed(1) })
                    : t("common.unit.dbNegativeInfinity")}
                </span>
                <span className={`node-limiter-badge ${limiting ? "on" : ""}`}>
                  {t("common.limiterValue", { value: limiting ? limiterDb.toFixed(1) : "0" })}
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
              className={powerProps ? "pedal-footswitch is-active" : "pedal-footswitch"}
              {...powerProps}
            >
              <div className="pedal-footswitch-cap" />
            </div>
          </div>
        ) : isNam ? (
          <>
            <div className="nam-controls">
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
              {ampChannel?.ends && (
                <AmpChannel
                  node={node}
                  spec={ampChannel}
                  ends={ampChannel.ends}
                  title={title}
                  onParam={onParam}
                />
              )}
            </div>
            {namFile && (
              <div className="nam-filename" title={namFile}>
                {namFile}
              </div>
            )}
          </>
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
            {node.bypass
              ? t("common.powerState.bypass")
              : product?.subtitle ?? t("pedalNode.fallbackEffectSubtitle")}
          </div>
        )}
      </div>

      {!preview && !isOutput && (
        <Handle
          type="source"
          position={Position.Right}
          className={`pedal-handle pedal-handle-out ${outHandleClass}`}
          aria-label={t("pedalNode.handle.outputAriaLabel")}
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
  const t = useT();
  const node = { ...defaultNodeForProduct(product), bypass };
  const ioData =
    product.id === "input"
      ? {
          portLabel: t("common.wav"),
          subLabel: t("pedalNode.preview.inputLabel"),
          ledActive: false,
          peakDb: -120,
          limiterDb: undefined,
        }
      : product.id === "output"
        ? {
            portLabel: t("common.browser"),
            subLabel: t("pedalNode.preview.outputLabel"),
            ledActive: false,
            peakDb: -120,
            limiterDb: 0,
          }
        : undefined;
  return <PedalBox node={node} product={product} ioData={ioData} preview />;
});

interface NodeStatusSlice {
  load?: number;
  loadText: string;
  loadWarn: boolean;
  peakDb?: number;
  peakText: string;
  barPct: number;
  limiterDb?: number;
  limiterText: string;
  limiting: boolean;
}

const EMPTY_STATUS_SLICE: NodeStatusSlice = {
  load: undefined,
  loadText: "—",
  loadWarn: false,
  peakDb: undefined,
  peakText: "-inf",
  barPct: 0,
  limiterDb: undefined,
  limiterText: "0",
  limiting: false,
};

function sameNodeStatusSlice(a: NodeStatusSlice, b: NodeStatusSlice): boolean {
  return (
    a.loadText === b.loadText &&
    a.loadWarn === b.loadWarn &&
    a.peakText === b.peakText &&
    a.barPct === b.barPct &&
    a.limiterText === b.limiterText &&
    a.limiting === b.limiting
  );
}

function selectNodeStatus(
  status: Status | null,
  nodeId: string,
  isEffect: boolean,
  debug: boolean,
): NodeStatusSlice {
  if (!status) return EMPTY_STATUS_SLICE;
  const load = debug && isEffect ? status.node_loads?.[nodeId] : undefined;
  const loadText = load !== undefined ? formatLoad(load) : "—";
  const loadWarn = load !== undefined && load >= 0.3;
  if (isEffect) {
    if (!debug) return EMPTY_STATUS_SLICE;
    return {
      load,
      loadText,
      loadWarn,
      peakDb: undefined,
      peakText: "-inf",
      barPct: 0,
      limiterDb: undefined,
      limiterText: "0",
      limiting: false,
    };
  }
  const meter = status.node_meters?.[nodeId];
  const peakDb = meter?.peak_db;
  const peakVal = peakDb ?? -120;
  const peakText = peakVal > -90 ? peakVal.toFixed(1) : "-inf";
  const barPct = dbToPercent(peakVal);
  const limiterDb = meter?.limiter_db;
  const limVal = limiterDb ?? 0;
  const limiting = limVal < -0.1;
  const limiterText = limiting ? limVal.toFixed(1) : "0";
  return {
    load,
    loadText,
    loadWarn,
    peakDb,
    peakText,
    barPct,
    limiterDb,
    limiterText,
    limiting,
  };
}

export const PedalNode = memo(function PedalNode({ data: d, selected }: NodeProps<PedalFlowNode>) {
  const t = useT();
  const live = useContext(NodeLiveContext);
  const guide = useContext(ConnectGuideContext);
  const { node, product } = d;
  const isEffect = node.kind !== "input" && node.kind !== "output";
  const slice = useStatusSelector(
    live.statusStore,
    live.status,
    (s) => selectNodeStatus(s, node.id, isEffect, live.debug),
    sameNodeStatusSlice,
  );
  const scopedLive: NodeLive = isEffect
    ? live
    : {
        ...live,
        status:
          slice.peakDb !== undefined || slice.limiterDb !== undefined
            ? ({
                node_meters: {
                  [node.id]: {
                    peak_db: slice.peakDb,
                    limiter_db: slice.limiterDb,
                  },
                },
              } as Status)
            : null,
      };
  const io = isEffect ? undefined : ioView(node, scopedLive, t);
  const load = slice.load;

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
      ioData={io ? { ...io, load } : { portLabel: "", subLabel: undefined, ledActive: false, peakDb: undefined, limiterDb: undefined, load }}
      onLongPress={d.onLongPress}
      onParam={d.onParam}
      onDraggingParam={d.onDraggingParam}
    />
  );
});
