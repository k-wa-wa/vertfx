import { memo, useContext, useRef } from "react";
import { Handle, Position, type NodeProps } from "@xyflow/react";
import type { GraphNode, Product } from "./api";
import { ConnectGuideContext, type PedalFlowNode, type PedalNodeData } from "./PedalNode";
import "./switcher.css";

/** ループの数（サーバーの rig::LOOPS と同じ） */
export const LOOPS = 4;

/** スイッチャーの箱に渡すもの（配線が変わったときだけ変わる） */
export interface SwitcherData extends PedalNodeData {
  /** ループごとに、RETURN へケーブルがつながっているか */
  returns?: boolean[];
  /** ループを踏む（param は loop1..loop4、v は 0 か 1） */
  onParam?: (id: string, param: string, v: number) => void;
}

const LONG_PRESS_MS = 450;
const LONG_PRESS_SLOP_PX = 8;

/** 端子の横の位置（%）。ループ l（0 始まり）の列の真ん中を挟んで SEND と RETURN を並べる */
function jackLeft(l: number, ret: boolean): string {
  const col = (l + 0.5) / LOOPS;
  return `${(col * 100 + (ret ? 6 : -6)).toFixed(1)}%`;
}

interface SwitcherBoxProps {
  node: GraphNode;
  returns?: boolean[];
  onParam?: (id: string, param: string, v: number) => void;
  onLongPress?: (id: string) => void;
  selected?: boolean;
  isDeleteTarget?: boolean;
  handleClass?: (handleId: string, handleType: "source" | "target") => string;
  preview?: boolean;
}

/**
 * ループスイッチャー本体。キャンバスのノードと一覧の見本で共有する
 */
function SwitcherBox({
  node,
  returns,
  onParam,
  onLongPress,
  selected = false,
  isDeleteTarget = false,
  handleClass,
  preview = false,
}: SwitcherBoxProps) {
  const press = useRef<{ timer: number; x: number; y: number } | null>(null);
  const longPressed = useRef(false);
  const cancelPress = () => {
    if (press.current) clearTimeout(press.current.timer);
    press.current = null;
  };

  const pointerHandlers = !onLongPress
    ? {}
    : {
        onPointerDown: (e: React.PointerEvent<HTMLDivElement>) => {
          const t = e.target as Element;
          if (!e.isPrimary || t.closest(".react-flow__handle")) return;
          cancelPress();
          longPressed.current = false;
          press.current = {
            x: e.clientX,
            y: e.clientY,
            timer: window.setTimeout(() => {
              press.current = null;
              longPressed.current = true;
              onLongPress?.(node.id);
            }, LONG_PRESS_MS),
          };
        },
        onPointerMove: (e: React.PointerEvent<HTMLDivElement>) => {
          const p = press.current;
          if (p && Math.hypot(e.clientX - p.x, e.clientY - p.y) > LONG_PRESS_SLOP_PX) {
            cancelPress();
          }
        },
        onPointerUp: cancelPress,
        onPointerCancel: cancelPress,
        onClickCapture: (e: React.MouseEvent<HTMLDivElement>) => {
          // キーボードからの操作（detail が 0）は、長押しの後でも通す
          if (longPressed.current && e.detail !== 0) {
            longPressed.current = false;
            e.stopPropagation();
          }
        },
        onContextMenu: (e: React.MouseEvent<HTMLDivElement>) => e.preventDefault(),
      };

  return (
    <div
      {...pointerHandlers}
      className={`switcher-node ${isDeleteTarget ? "is-delete-target" : ""} ${selected ? "is-selected" : ""}`}
    >
      {!preview && (
        <>
          <Handle
            id="in"
            type="target"
            position={Position.Left}
            className={`pedal-handle pedal-handle-in ${handleClass?.("in", "target") ?? ""}`}
            aria-label="IN"
          />
          <Handle
            id="out"
            type="source"
            position={Position.Right}
            className={`pedal-handle pedal-handle-out ${handleClass?.("out", "source") ?? ""}`}
            aria-label="OUT"
          />
          {Array.from({ length: LOOPS }, (_, l) => (
            <span key={l}>
              <Handle
                id={`send${l + 1}`}
                type="source"
                position={Position.Top}
                className={`pedal-handle switcher-jack ${handleClass?.(`send${l + 1}`, "source") ?? ""}`}
                style={{ left: jackLeft(l, false) }}
                aria-label={`ループ ${l + 1} の SEND`}
              />
              <Handle
                id={`ret${l + 1}`}
                type="target"
                position={Position.Top}
                className={`pedal-handle switcher-jack ${handleClass?.(`ret${l + 1}`, "target") ?? ""}`}
                style={{ left: jackLeft(l, true) }}
                aria-label={`ループ ${l + 1} の RETURN`}
              />
            </span>
          ))}
        </>
      )}

      <div className="switcher-jack-labels" aria-hidden="true">
        {Array.from({ length: LOOPS }, (_, l) => (
          <div key={l} className="switcher-jack-label">
            <span>SEND</span>
            <span>RTN</span>
          </div>
        ))}
      </div>

      <div className="switcher-head">
        <span className="switcher-io">IN</span>
        <span className="switcher-title">LOOP SWITCHER</span>
        <span className="switcher-io">OUT</span>
      </div>

      <div className="switcher-loops">
        {Array.from({ length: LOOPS }, (_, l) => {
          const param = `loop${l + 1}`;
          const on = (node.params[param] ?? 0) >= 0.5;
          const open = !preview && on && !returns?.[l];
          return (
            <div key={l} className={`switcher-loop ${on ? "on" : ""}`}>
              <span className="switcher-led" />
              <span className="switcher-loop-name">LOOP {l + 1}</span>
              {/* 出し入れせず、いつも置いておく（iOS でタップが効かなくなるのを防ぐ） */}
              <span className={`switcher-open ${open ? "show" : ""}`}>RETURN 未接続</span>
              {!onParam ? (
                <div className="switcher-foot" aria-hidden="true">
                  <span className="switcher-foot-cap" />
                </div>
              ) : (
                <button
                  type="button"
                  className="switcher-foot"
                  aria-label={`ループ ${l + 1} を${on ? "切る" : "入れる"}`}
                  aria-pressed={on}
                  onClick={(e) => {
                    e.stopPropagation();
                    onParam?.(node.id, param, on ? 0 : 1);
                  }}
                >
                  <span className="switcher-foot-cap" />
                </button>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}

/** 機材一覧で使う、端子と操作を持たないスイッチャーの見本表示 */
export const SwitcherPreview = memo(function SwitcherPreview({ product }: { product: Product }) {
  const params: Record<string, number> = {};
  for (const p of product.params) params[p.id] = p.default;
  const node: GraphNode = {
    id: `preview-${product.id}`,
    kind: product.id,
    x: 0,
    y: 0,
    bypass: false,
    params,
    port: "",
    sample: "",
  };
  return <SwitcherBox node={node} preview />;
});

/**
 * ループスイッチャー。小型の 4 ループのルーパー（黒いアルミの箱に、ループごとの LED とフットスイッチ）をデフォルメした形。
 * IN は左、OUT は右、ループごとの SEND と RETURN は上の辺に並ぶ。
 * 箱のタップでは何もしない（ループごとのフットスイッチで切り替える）。フットスイッチの上も含めて、長押しで面板を開く
 */
export const SwitcherNode = memo(function SwitcherNode({ data, selected }: NodeProps<PedalFlowNode>) {
  const d = data as SwitcherData;
  const { node } = d;
  const guide = useContext(ConnectGuideContext);

  return (
    <SwitcherBox
      node={node}
      returns={d.returns}
      onParam={d.onParam}
      onLongPress={d.onLongPress}
      selected={selected}
      isDeleteTarget={guide.deleteNodeId === node.id}
      handleClass={(id, type) => guide.handleClass(node.id, id, type)}
    />
  );
});
