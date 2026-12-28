import { memo, useContext } from "react";
import { Handle, Position, type NodeProps } from "@xyflow/react";
import type { GraphNode, LooperMeter, Product } from "./api";
import { useT } from "./i18n/t";
import { formatSec } from "./live";
import { ConnectGuideContext, NodeLiveContext, type PedalFlowNode, type PedalNodeData } from "./PedalNode";
import { useStatusSelector } from "./statusStore";
import { useLongPress } from "./useLongPress";
import "./looper.css";

interface LooperBoxProps {
  node: GraphNode;
  meter?: LooperMeter;
  onLongPress?: (id: string) => void;
  selected?: boolean;
  isDeleteTarget?: boolean;
  handleClass?: (handleId: string, handleType: "source" | "target") => string;
  preview?: boolean;
}

function phaseClass(phase: LooperMeter["phase"] | undefined): string {
  switch (phase) {
    case "rec_first":
    case "rec_track":
      return "is-rec";
    case "overdub":
      return "is-overdub";
    case "playing":
      return "is-play";
    default:
      return "";
  }
}

/**
 * ルーパー本体。位置やトラック状態は 10Hz の計測値（NodeLiveContext）から読み、
 * React Flow のノードデータには入れない
 */
function LooperBox({
  node,
  meter,
  onLongPress,
  selected = false,
  isDeleteTarget = false,
  handleClass,
  preview = false,
}: LooperBoxProps) {
  const t = useT();
  const pointerHandlers = useLongPress(onLongPress && (() => onLongPress(node.id)));
  const phase = meter?.phase ?? "empty";
  const hasPendingMute = Boolean(meter?.tracks.some((tr) => tr.pending_mute));
  const hasPendingRec = Boolean(meter?.rec_pending);
  const cls =
    phase === "rec_first" || phase === "rec_track"
      ? "is-rec"
      : phase === "overdub"
        ? "is-overdub"
        : hasPendingRec || hasPendingMute
          ? "is-pending"
          : phaseClass(phase);
  const stateLabel =
    phase === "rec_first" || phase === "rec_track"
      ? hasPendingMute
        ? t("looper.bar.combinedStateText", {
            primary: t("looper.node.recordingText"),
            secondary: t("looper.node.pendingMuteText"),
          })
        : t("looper.node.recordingText")
      : phase === "overdub"
        ? hasPendingMute
          ? t("looper.bar.combinedStateText", {
              primary: t("looper.node.overdubbingText"),
              secondary: t("looper.node.pendingMuteText"),
            })
          : t("looper.node.overdubbingText")
        : hasPendingRec
          ? t("looper.node.pendingRecText")
          : hasPendingMute
            ? t("looper.node.pendingMuteText")
            : phase === "playing"
              ? t("looper.node.playingText")
              : phase === "stopped"
                ? t("looper.node.stoppedText")
                : t("looper.node.emptyText");
  const loopLen = meter?.loop_len ?? 0;
  const pos = meter?.position ?? 0;
  const pct = loopLen > 0 ? Math.min(100, (pos / loopLen) * 100) : 0;
  const tracksCount = meter?.tracks.length ?? 0;
  const levelDb = node.params.level ?? 0;

  return (
    <div
      {...pointerHandlers}
      className={`looper-node ${isDeleteTarget ? "is-delete-target" : ""} ${selected ? "is-selected" : ""}`}
    >
      {!preview && (
        <>
          <Handle
            id="in"
            type="target"
            position={Position.Left}
            className={`pedal-handle pedal-handle-in ${handleClass?.("in", "target") ?? ""}`}
            aria-label={t("pedalNode.handle.inputAriaLabel")}
          />
          <Handle
            id="out"
            type="source"
            position={Position.Right}
            className={`pedal-handle pedal-handle-out ${handleClass?.("out", "source") ?? ""}`}
            aria-label={t("pedalNode.handle.outputAriaLabel")}
          />
        </>
      )}

      <div className="looper-head">
        <div className="looper-title-wrap">
          <span className={`looper-led ${cls}`} aria-hidden="true" />
          <span className="looper-title">{t("looper.node.title")}</span>
        </div>
        <span className={`looper-state-badge ${cls}`}>{stateLabel}</span>
      </div>

      <div className="looper-screen">
        <div className="looper-progress" aria-hidden="true">
          <div className={`looper-progress-fill ${cls}`} style={{ width: `${pct}%` }} />
        </div>
        <div className="looper-meta">
          <span>
            {formatSec(pos)} / {formatSec(loopLen)}
          </span>
          <span>
            {t("looper.node.tracksText", { count: String(tracksCount) })}
          </span>
        </div>
      </div>

      <div className="looper-foot-note">
        <span>
          {t("common.unit.db", {
            value: `${levelDb >= 0 ? "+" : ""}${levelDb.toFixed(1)}`,
          })}
        </span>
        {meter?.memory_full ? (
          <span className="looper-memory-warn">{t("looper.node.memoryFullText")}</span>
        ) : (
          <span>
            {meter?.selected
              ? t("looper.bar.trackChipLabel", { number: String(meter.selected) })
              : "—"}
          </span>
        )}
      </div>
    </div>
  );
}

/** 機材一覧で使う見本表示 */
export const LooperPreview = memo(function LooperPreview({ product }: { product: Product }) {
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
  return <LooperBox node={node} preview />;
});

function sameLooperMeter(a: LooperMeter | undefined, b: LooperMeter | undefined): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  if (
    a.phase !== b.phase ||
    a.loop_len !== b.loop_len ||
    a.position !== b.position ||
    a.rec_first_elapsed !== b.rec_first_elapsed ||
    a.rec_first_window !== b.rec_first_window ||
    a.selected !== b.selected ||
    a.rec_pending !== b.rec_pending ||
    a.rec_pending_number !== b.rec_pending_number ||
    a.memory_full !== b.memory_full ||
    a.tracks.length !== b.tracks.length
  ) {
    return false;
  }
  for (let i = 0; i < a.tracks.length; i++) {
    const ta = a.tracks[i];
    const tb = b.tracks[i];
    if (
      ta.id !== tb.id ||
      ta.number !== tb.number ||
      ta.muted !== tb.muted ||
      ta.pending_mute !== tb.pending_mute ||
      ta.selected !== tb.selected ||
      ta.state !== tb.state
    ) {
      return false;
    }
  }
  return true;
}

/** キャンバス上のルーパーノード */
export const LooperNode = memo(function LooperNode({ data, selected }: NodeProps<PedalFlowNode>) {
  const d = data as PedalNodeData;
  const { node } = d;
  const guide = useContext(ConnectGuideContext);
  const live = useContext(NodeLiveContext);
  const meter = useStatusSelector(
    live.statusStore,
    live.status,
    (s) => s?.node_meters?.[node.id]?.looper,
    sameLooperMeter,
  );

  return (
    <LooperBox
      node={node}
      meter={meter}
      onLongPress={d.onLongPress}
      selected={selected}
      isDeleteTarget={guide.deleteNodeId === node.id}
      handleClass={(id, type) => guide.handleClass(node.id, id, type)}
    />
  );
});
