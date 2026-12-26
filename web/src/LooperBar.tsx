import { Alert, Button, IconButton, usePrefersReducedMotion } from "@nuage/ui";
import {
  ChevronLeft,
  ChevronRight,
  Circle,
  Disc,
  LogOut,
  Play,
  Redo2,
  Square,
  Trash2,
  Undo2,
  VolumeX,
} from "lucide-react";
import { useEffect, useRef } from "react";
import type { LiveOp, LooperMeter, LooperTrack, SwitchAction } from "./api";
import { useT, type NoArgMessageId } from "./i18n/t";
import { formatSec } from "./live";
import "./live.css";
import "./looper.css";

const TRACK_STATE_LABEL_IDS = {
  playing: "looper.node.playingText",
  stopped: "looper.node.stoppedText",
  muted: "looper.bar.mutedStateText",
  recording: "looper.node.recordingText",
  overdubbing: "looper.node.overdubbingText",
} as const satisfies Record<LooperTrack["state"], NoArgMessageId>;

/** ルーパーモード中に画面下のシーンバーを置き換える操作バー */
export function LooperBar({
  meter,
  locked = false,
  onOp,
}: {
  meter?: LooperMeter;
  locked?: boolean;
  onOp: (op: LiveOp) => void;
}) {
  const t = useT();
  const phase = meter?.phase ?? "empty";
  const isRec = phase === "rec_first" || phase === "rec_track";
  const isOverdub = phase === "overdub";
  const isPlaying = phase === "playing";
  const loopLen = meter?.loop_len ?? 0;
  const pos = meter?.position ?? 0;
  const pct = loopLen > 0 ? Math.min(100, (pos / loopLen) * 100) : 0;
  const fillCls = isRec ? "is-rec" : isOverdub ? "is-overdub" : isPlaying ? "is-play" : "";
  const tracks = meter?.tracks ?? [];
  const hasUndoRedo = Boolean(meter?.can_undo || meter?.can_redo);
  const act = (action: SwitchAction) => onOp({ op: "looper_action", action });
  const trackRowRef = useRef<HTMLDivElement | null>(null);
  const trackRowInnerRef = useRef<HTMLDivElement | null>(null);
  const reducedMotion = usePrefersReducedMotion();
  const selectedTrackId = tracks.find((tr) => tr.selected)?.id ?? meter?.selected ?? 0;

  // トラック数が多くても（固定中の inert や Web フォント読み込み後の幅変化を含む）、
  // 選択中・録音中のトラックを見える位置へ寄せる
  useEffect(() => {
    const row = trackRowRef.current;
    const inner = trackRowInnerRef.current;
    const cur = row?.querySelector<HTMLElement>('[data-selected="true"]');
    if (!row || !inner || !cur) return;
    let lastClientWidth = -1;
    let lastScrollWidth = -1;
    let lastCurLeft = -1;
    let lastCurWidth = -1;
    const measure = () => {
      const rowRect = row.getBoundingClientRect();
      const curRect = cur.getBoundingClientRect();
      return {
        clientWidth: row.clientWidth,
        scrollWidth: row.scrollWidth,
        curLeft: curRect.left - rowRect.left + row.scrollLeft,
        curWidth: curRect.width,
      };
    };
    const reveal = (behavior: ScrollBehavior, force = false) => {
      const m = measure();
      if (
        !force &&
        m.clientWidth === lastClientWidth &&
        m.scrollWidth === lastScrollWidth &&
        Math.abs(m.curLeft - lastCurLeft) < 0.5 &&
        Math.abs(m.curWidth - lastCurWidth) < 0.5
      ) {
        return;
      }
      lastClientWidth = m.clientWidth;
      lastScrollWidth = m.scrollWidth;
      lastCurLeft = m.curLeft;
      lastCurWidth = m.curWidth;
      const targetLeft = m.curLeft - (m.clientWidth - m.curWidth) / 2;
      row.scrollTo({ left: Math.max(0, targetLeft), behavior });
    };
    reveal(reducedMotion ? "auto" : "smooth", true);
    const resize = new ResizeObserver(() => reveal("auto"));
    resize.observe(row);
    resize.observe(inner);
    let cancelled = false;
    void document.fonts?.ready.then(() => {
      if (!cancelled) reveal("auto");
    });
    return () => {
      cancelled = true;
      resize.disconnect();
    };
  }, [selectedTrackId, tracks.length, reducedMotion]);

  return (
    <div className={`looper-bar ${locked ? "is-locked" : ""}`} role="region" aria-label={t("looper.bar.ariaLabel")}>
      {/* 10Hz の計測値で要素を出し入れしないよう、常に置いたままクラスで切り替える */}
      <div
        className={`looper-bar-alert ${meter?.memory_full ? "is-visible" : ""}`}
        aria-hidden={!meter?.memory_full}
      >
        <Alert tone="warn">{t("looper.bar.memoryFullNote")}</Alert>
      </div>

      <div className="looper-bar-top">
        <div className="looper-bar-progress-wrap">
          <div className="looper-bar-progress" aria-hidden="true">
            <div className={`looper-progress-fill ${fillCls}`} style={{ width: `${pct}%` }} />
          </div>
          <span className="looper-bar-time">
            {formatSec(pos)} / {formatSec(loopLen)}
          </span>
        </div>

        <div className="looper-track-row" ref={trackRowRef} inert={locked}>
          <div className="looper-track-row-inner" ref={trackRowInnerRef}>
            {tracks.length === 0 ? (
              <span className="looper-track-empty">{t("looper.bar.noTracksText")}</span>
            ) : (
              tracks.map((tr) => {
                const stateText = t(TRACK_STATE_LABEL_IDS[tr.state]);
                const ariaLabel = tr.selected
                  ? t("looper.bar.trackChipSelectedAriaLabel", {
                      number: String(tr.number),
                      state: stateText,
                    })
                  : t("looper.bar.trackChipAriaLabel", {
                      number: String(tr.number),
                      state: stateText,
                    });
                return (
                  <button
                    key={tr.id}
                    type="button"
                    disabled={locked}
                    data-selected={tr.selected}
                    aria-label={ariaLabel}
                    aria-pressed={tr.muted}
                    className={`looper-track-chip nui-pressable is-${tr.state} ${tr.selected ? "is-selected" : ""} ${tr.muted ? "is-muted" : ""}`}
                    onClick={() => act({ do: "looper_track_mute", track: tr.number })}
                  >
                    <span>{t("looper.bar.trackChipLabel", { number: String(tr.number) })}</span>
                  </button>
                );
              })
            )}
          </div>
        </div>

        <Button
          size="sm"
          variant="secondary"
          className="looper-bar-exit"
          icon={<LogOut size={16} aria-hidden="true" />}
          onClick={() => onOp({ op: "looper_mode", on: false })}
        >
          {t("looper.bar.exitLabel")}
        </Button>
      </div>

      <div className="looper-bar-actions" inert={locked}>
        <Button
          size="sm"
          disabled={locked}
          variant={isRec ? "danger" : "secondary"}
          icon={<Circle size={15} aria-hidden="true" />}
          onClick={() => act({ do: "looper_rec" })}
        >
          {t("looper.bar.recLabel")}
        </Button>
        <Button
          size="sm"
          disabled={locked}
          variant={isOverdub ? "primary" : "secondary"}
          icon={<Disc size={15} aria-hidden="true" />}
          onClick={() => act({ do: "looper_overdub" })}
        >
          {t("looper.bar.overdubLabel")}
        </Button>
        <Button
          size="sm"
          disabled={locked}
          variant="secondary"
          icon={isPlaying ? <Square size={14} aria-hidden="true" /> : <Play size={14} aria-hidden="true" />}
          onClick={() => act({ do: "looper_play_stop" })}
        >
          {t(isPlaying ? "looper.bar.stopLabel" : "looper.bar.playLabel")}
        </Button>
        <Button
          size="sm"
          disabled={locked}
          variant="secondary"
          icon={<VolumeX size={15} aria-hidden="true" />}
          onClick={() => act({ do: "looper_mute" })}
        >
          {t("looper.bar.muteLabel")}
        </Button>
        <IconButton
          label={t("looper.bar.prevTrackAriaLabel")}
          disabled={locked}
          icon={<ChevronLeft size={18} aria-hidden="true" />}
          onClick={() => act({ do: "looper_prev_track" })}
        />
        <IconButton
          label={t("looper.bar.nextTrackAriaLabel")}
          disabled={locked}
          icon={<ChevronRight size={18} aria-hidden="true" />}
          onClick={() => act({ do: "looper_next_track" })}
        />
        <Button
          size="sm"
          disabled={locked || !hasUndoRedo}
          variant="secondary"
          icon={meter?.can_redo ? <Redo2 size={15} aria-hidden="true" /> : <Undo2 size={15} aria-hidden="true" />}
          onClick={() => act({ do: "looper_undo" })}
        >
          {t(meter?.can_redo ? "looper.bar.redoLabel" : "looper.bar.undoLabel")}
        </Button>
        <span className="looper-bar-spacer" />
        <Button
          size="sm"
          disabled={locked}
          variant="secondary"
          icon={<Trash2 size={15} aria-hidden="true" />}
          onClick={() => act({ do: "looper_clear_track" })}
        >
          {t("looper.bar.clearTrackLabel")}
        </Button>
        <Button
          size="sm"
          disabled={locked}
          variant="secondary"
          className="looper-bar-clear-all"
          onClick={() => act({ do: "looper_clear_all" })}
        >
          {t("looper.bar.clearAllLabel")}
        </Button>
      </div>
    </div>
  );
}
