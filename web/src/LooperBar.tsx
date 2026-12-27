import { Alert, Button, usePrefersReducedMotion } from "@nuage/ui";
import { Circle, Clock, Layers, LogOut, Play, Square, VolumeX } from "lucide-react";
import { memo, type ReactNode, useCallback, useEffect, useMemo, useRef } from "react";
import type { LiveOp, LooperMeter, LooperTrack, LooperWaveUpdate } from "./api";
import { useT } from "./i18n/t";
import { buildDiscWavePath, type LooperWaveMap } from "./looperWaves";
import "./live.css";
import "./looper.css";

const DISC_VIEWBOX = 96;
const DISC_CENTER = DISC_VIEWBOX / 2;
const DISC_RING_R = 30;
const DISC_WAVE_MAX = 11;
const REC_FIRST_PERIOD_SEC = 2.0;

/** 状態アイコンを DOM の出し入れ無しで CSS 表示切替する（iOS Safari のタップ抜け防止） */
function DiscStateIcons() {
  return (
    <span className="looper-disc-icons" aria-hidden="true">
      <Play className="looper-disc-icon is-icon-play" strokeWidth={2.5} />
      <VolumeX className="looper-disc-icon is-icon-mute" strokeWidth={2.4} />
      <Circle className="looper-disc-icon is-icon-rec" fill="currentColor" strokeWidth={0} />
      <Layers className="looper-disc-icon is-icon-overdub" strokeWidth={2.4} />
      <Square className="looper-disc-icon is-icon-stop" fill="currentColor" strokeWidth={0} />
    </span>
  );
}

/** 待ち状態を点滅の瞬間によらず示す固定バッジ（DOM の出し入れをせず CSS で切替） */
function DiscWaitBadge() {
  return (
    <span className="looper-disc-wait-badge" aria-hidden="true">
      <Clock className="looper-disc-wait-icon" strokeWidth={2.6} />
      <VolumeX className="looper-disc-wait-target is-target-mute" strokeWidth={2.6} />
      <Play className="looper-disc-wait-target is-target-play" strokeWidth={2.6} />
    </span>
  );
}

/** 録音・重ね録り中に現在ミュート中であることを示す補助バッジ（DOM の出し入れ無し） */
function DiscMuteBadge() {
  return (
    <span className="looper-disc-mute-badge" aria-hidden="true">
      <VolumeX className="looper-disc-mute-badge-icon" strokeWidth={2.6} />
    </span>
  );
}

interface TrackDiscProps {
  id: number;
  number: number;
  muted: boolean;
  pendingMute: boolean;
  selected: boolean;
  state: LooperTrack["state"];
  wave?: LooperWaveUpdate;
  isStopped: boolean;
  onToggleMute: (trackNumber: number) => void;
  registerRotor: (key: string, el: HTMLDivElement | null) => void;
  registerMarker: (key: string, el: HTMLDivElement | null) => void;
}

const TrackDisc = memo(function TrackDisc({
  id,
  number,
  muted,
  pendingMute,
  selected,
  state,
  wave,
  isStopped,
  onToggleMute,
  registerRotor,
  registerMarker,
}: TrackDiscProps) {
  const t = useT();
  const rotorKey = String(id);
  const wavePath = useMemo(
    () => buildDiscWavePath(wave?.peaks, DISC_CENTER, DISC_CENTER, DISC_RING_R, DISC_WAVE_MAX),
    [wave],
  );

  // 表示状態の決定（待ちは点滅・破線リング・時計バッジ・アイコン・aria-label で区別する）
  const isRec = state === "recording";
  const isOverdub = state === "overdubbing";
  const isPendingMute = pendingMute && !isStopped;
  const pendingAction = isPendingMute ? (muted ? "play" : "mute") : "none";
  const visualState = isRec
    ? "recording"
    : isOverdub
      ? "overdubbing"
      : isPendingMute
        ? muted
          ? "pending-play"
          : "pending-mute"
        : muted
          ? "muted"
          : isStopped
            ? "stopped"
            : "playing";

  const stateText = isRec || isOverdub
    ? (() => {
        const primary = isRec ? t("looper.node.recordingText") : t("looper.node.overdubbingText");
        if (isPendingMute) {
          const secondary = muted
            ? t("looper.bar.pendingPlayStateText")
            : t("looper.bar.pendingMuteStateText");
          return t("looper.bar.combinedStateText", { primary, secondary });
        }
        if (muted) {
          return t("looper.bar.combinedStateText", {
            primary,
            secondary: t("looper.bar.mutedStateText"),
          });
        }
        return primary;
      })()
    : isPendingMute
      ? muted
        ? t("looper.bar.pendingPlayStateText")
        : t("looper.bar.pendingMuteStateText")
      : muted
        ? t("looper.bar.mutedStateText")
        : isStopped
          ? t("looper.node.stoppedText")
          : t("looper.node.playingText");

  const ariaLabel = selected
    ? t("looper.bar.trackChipSelectedAriaLabel", {
        number: String(number),
        state: stateText,
      })
    : t("looper.bar.trackChipAriaLabel", {
        number: String(number),
        state: stateText,
      });

  const handleRotorRef = useCallback(
    (el: HTMLDivElement | null) => registerRotor(rotorKey, el),
    [registerRotor, rotorKey],
  );
  const handleMarkerRef = useCallback(
    (el: HTMLDivElement | null) => registerMarker(rotorKey, el),
    [registerMarker, rotorKey],
  );

  return (
    <button
      type="button"
      data-selected={selected}
      data-track-id={id}
      data-track-number={number}
      data-visual-state={visualState}
      data-pending={pendingAction}
      aria-label={ariaLabel}
      aria-pressed={muted}
      className={`looper-disc nui-pressable is-${visualState} ${selected ? "is-selected" : ""} ${muted ? "is-muted" : ""} ${isPendingMute ? "is-pending" : ""}`}
      onClick={() => onToggleMute(number)}
    >
      <div className="looper-disc-rotor" ref={handleRotorRef} aria-hidden="true">
        <svg className="looper-disc-svg" viewBox={`0 0 ${DISC_VIEWBOX} ${DISC_VIEWBOX}`}>
          <circle
            className="looper-disc-base"
            cx={DISC_CENTER}
            cy={DISC_CENTER}
            r={DISC_RING_R}
          />
          <path className="looper-disc-wave" d={wavePath} />
          <circle
            className="looper-disc-head-dot"
            cx={DISC_CENTER}
            cy={DISC_CENTER - DISC_RING_R}
            r={2.8}
          />
        </svg>
      </div>
      <div className="looper-disc-marker-layer" ref={handleMarkerRef} aria-hidden="true">
        <span className="looper-disc-marker" />
      </div>
      <span className="looper-disc-center" aria-hidden="true">
        <span className="looper-disc-number">{number}</span>
        <DiscStateIcons />
      </span>
      <DiscMuteBadge />
      <DiscWaitBadge />
    </button>
  );
});

/** ルーパーモード中に画面下のシーンバーを置き換えるトラック円盤バー */
export function LooperBar({
  meter,
  waves,
  locked = false,
  onOp,
}: {
  meter?: LooperMeter;
  waves?: LooperWaveMap;
  locked?: boolean;
  onOp: (op: LiveOp) => void;
}) {
  const t = useT();
  const phase = meter?.phase ?? "empty";
  const isRecFirst = phase === "rec_first";
  const isStopped = phase === "stopped" || phase === "empty";
  const tracks = meter?.tracks ?? [];
  const recPending = Boolean(meter?.rec_pending && !isRecFirst);
  const recPendingNum = meter?.rec_pending_number ?? tracks.length + 1;
  const trackRowRef = useRef<HTMLDivElement | null>(null);
  const trackRowInnerRef = useRef<HTMLDivElement | null>(null);
  const reducedMotion = usePrefersReducedMotion();
  const selectedTrackId = tracks.find((tr) => tr.selected)?.id ?? meter?.selected ?? 0;

  // 回転用 DOM の ref を保持し、React の再描画を毎フレーム起こさずに角度を更新する
  const rotorElsRef = useRef<Map<string, HTMLDivElement>>(new Map());
  const markerElsRef = useRef<Map<string, HTMLDivElement>>(new Map());
  const registerRotor = useCallback((key: string, el: HTMLDivElement | null) => {
    if (el) rotorElsRef.current.set(key, el);
    else rotorElsRef.current.delete(key);
  }, []);
  const registerMarker = useCallback((key: string, el: HTMLDivElement | null) => {
    if (el) markerElsRef.current.set(key, el);
    else markerElsRef.current.delete(key);
  }, []);

  const motionRef = useRef({
    phase,
    loopLen: meter?.loop_len ?? 0,
    position: meter?.position ?? 0,
    recFirstElapsed: meter?.rec_first_elapsed ?? 0,
    receivedAtMs: performance.now(),
    reducedMotion,
  });
  useEffect(() => {
    motionRef.current = {
      phase,
      loopLen: meter?.loop_len ?? 0,
      position: meter?.position ?? 0,
      recFirstElapsed: meter?.rec_first_elapsed ?? 0,
      receivedAtMs: performance.now(),
      reducedMotion,
    };
  }, [phase, meter?.loop_len, meter?.position, meter?.rec_first_elapsed, reducedMotion]);

  // 届いた位置の間を補間して全円盤を同じ位相で回す（ずれをためない）
  useEffect(() => {
    let rafId = 0;
    const applyAngles = (nowMs: number) => {
      const m = motionRef.current;
      const dt = Math.min(0.25, Math.max(0, (nowMs - m.receivedAtMs) / 1000));
      let deg = 0;
      if (m.phase === "rec_first") {
        deg = (((m.recFirstElapsed + dt) % REC_FIRST_PERIOD_SEC) / REC_FIRST_PERIOD_SEC) * 360;
      } else if (m.phase !== "stopped" && m.phase !== "empty" && m.loopLen > 0) {
        const estPos = (m.position + dt) % m.loopLen;
        deg = (estPos / m.loopLen) * 360;
      }
      if (m.reducedMotion) {
        for (const el of rotorElsRef.current.values()) {
          el.style.transform = "rotate(0deg)";
        }
        for (const el of markerElsRef.current.values()) {
          el.style.transform = `rotate(${deg.toFixed(2)}deg)`;
        }
      } else {
        for (const el of rotorElsRef.current.values()) {
          el.style.transform = `rotate(${(-deg).toFixed(2)}deg)`;
        }
        for (const el of markerElsRef.current.values()) {
          el.style.transform = "rotate(0deg)";
        }
      }
    };

    const tick = (nowMs: number) => {
      applyAngles(nowMs);
      rafId = requestAnimationFrame(tick);
    };

    applyAngles(performance.now());
    if (phase !== "stopped" && phase !== "empty") {
      rafId = requestAnimationFrame(tick);
    }
    return () => {
      if (rafId) cancelAnimationFrame(rafId);
    };
  }, [phase, reducedMotion, tracks.length, recPending]);

  // トラック数が多くても録音待ち・選択中の円盤を見える位置へ寄せる
  useEffect(() => {
    const row = trackRowRef.current;
    const inner = trackRowInnerRef.current;
    const cur =
      row?.querySelector<HTMLElement>('[data-pending-rec="true"]') ??
      row?.querySelector<HTMLElement>('[data-selected="true"]');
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
  }, [selectedTrackId, tracks.length, recPending, recPendingNum, reducedMotion]);

  const handleToggleMute = useCallback(
    (trackNumber: number) => {
      onOp({ op: "looper_action", action: { do: "looper_track_mute", track: trackNumber } });
    },
    [onOp],
  );

  const showEmpty = !isRecFirst && tracks.length === 0 && !recPending;

  const pendingRecDisc = recPending ? (
    <div
      key="__rec_pending__"
      className="looper-disc looper-disc-virtual is-pending-rec is-pending"
      role="status"
      data-pending-rec="true"
      data-pending="rec"
      data-visual-state="pending-rec"
      aria-label={t("looper.bar.pendingRecAriaLabel", {
        number: String(recPendingNum),
      })}
    >
      <div
        className="looper-disc-rotor"
        ref={(el) => registerRotor("__rec_pending__", el)}
        aria-hidden="true"
      >
        <svg className="looper-disc-svg" viewBox={`0 0 ${DISC_VIEWBOX} ${DISC_VIEWBOX}`}>
          <circle
            className="looper-disc-base"
            cx={DISC_CENTER}
            cy={DISC_CENTER}
            r={DISC_RING_R}
          />
        </svg>
      </div>
      <div
        className="looper-disc-marker-layer"
        ref={(el) => registerMarker("__rec_pending__", el)}
        aria-hidden="true"
      >
        <span className="looper-disc-marker" />
      </div>
      <span className="looper-disc-center" aria-hidden="true">
        <span className="looper-disc-number">{recPendingNum}</span>
        <DiscStateIcons />
      </span>
      <DiscWaitBadge />
    </div>
  ) : null;

  // 録音待ちの円盤を予定番号順の位置に差し込み、録音開始時の位置跳びを防ぐ
  const trackItems: ReactNode[] = [];
  if (!isRecFirst) {
    let insertedPending = !pendingRecDisc;
    for (const tr of tracks) {
      if (!insertedPending && tr.number > recPendingNum) {
        trackItems.push(pendingRecDisc);
        insertedPending = true;
      }
      trackItems.push(
        <TrackDisc
          key={tr.id}
          id={tr.id}
          number={tr.number}
          muted={tr.muted}
          pendingMute={tr.pending_mute}
          selected={tr.selected}
          state={tr.state}
          wave={waves?.[String(tr.id)]}
          isStopped={isStopped}
          onToggleMute={handleToggleMute}
          registerRotor={registerRotor}
          registerMarker={registerMarker}
        />,
      );
    }
    if (!insertedPending && pendingRecDisc) {
      trackItems.push(pendingRecDisc);
    }
  }

  return (
    <div
      className={`looper-bar ${locked ? "is-locked" : ""} ${reducedMotion ? "is-reduced-motion" : ""}`}
      role="region"
      aria-label={t("looper.bar.ariaLabel")}
    >
      {/* 10Hz の計測値で要素を出し入れしないよう、常に置いたままクラスで切り替える */}
      <div
        className={`looper-bar-alert ${meter?.memory_full ? "is-visible" : ""}`}
        aria-hidden={!meter?.memory_full}
      >
        <Alert tone="warn">{t("looper.bar.memoryFullNote")}</Alert>
      </div>

      <div className="looper-bar-main">
        {/* 固定中も円盤をタップして次からミュート / 再生を切り替えられるようにする */}
        <div className="looper-track-row" ref={trackRowRef}>
          <div className="looper-track-row-inner" ref={trackRowInnerRef}>
            {showEmpty && (
              <span className="looper-track-empty">{t("looper.bar.noTracksText")}</span>
            )}

            {isRecFirst && (
              <div
                className="looper-disc looper-disc-virtual is-recording is-selected"
                role="status"
                aria-label={t("looper.bar.recFirstAriaLabel")}
              >
                <div
                  className="looper-disc-rotor"
                  ref={(el) => registerRotor("__rec_first__", el)}
                  aria-hidden="true"
                >
                  <svg className="looper-disc-svg" viewBox={`0 0 ${DISC_VIEWBOX} ${DISC_VIEWBOX}`}>
                    <circle
                      className="looper-disc-base"
                      cx={DISC_CENTER}
                      cy={DISC_CENTER}
                      r={DISC_RING_R}
                    />
                    <circle
                      className="looper-disc-rec-arc"
                      cx={DISC_CENTER}
                      cy={DISC_CENTER}
                      r={DISC_RING_R + 5.5}
                    />
                  </svg>
                </div>
                <div
                  className="looper-disc-marker-layer"
                  ref={(el) => registerMarker("__rec_first__", el)}
                  aria-hidden="true"
                >
                  <span className="looper-disc-marker" />
                </div>
                <span className="looper-disc-center" aria-hidden="true">
                  <span className="looper-disc-number">1</span>
                  <DiscStateIcons />
                </span>
                <DiscWaitBadge />
              </div>
            )}

            {trackItems}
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
    </div>
  );
}
