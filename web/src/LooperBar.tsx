import { Alert, Button, usePrefersReducedMotion } from "@nuage/ui";
import { Circle, Clock, Layers, LogOut, Play, Square, VolumeX } from "lucide-react";
import { memo, type ReactNode, useCallback, useEffect, useId, useMemo, useRef } from "react";
import type { LiveOp, LooperMeter, LooperTrack, LooperWaveUpdate } from "./api";
import { useT } from "./i18n/t";
import {
  buildDiscWavePath,
  expandStretchAt,
  firstRecWindowSec,
  loopFractionToNeedleDeg,
  type LooperWaveMap,
} from "./looperWaves";
import "./live.css";
import "./looper.css";

const DISC_VIEWBOX = 96;
const DISC_CENTER = DISC_VIEWBOX / 2;
const DISC_RING_R = 30.5;
const DISC_WAVE_MAX = 11.5;
/** マスク用の円弧（半径 27..45 の全波形とベース円を隙間なく覆う） */
const DISC_MASK_R = 36;
const DISC_MASK_STROKE = 19;
const DISC_HEAD_TICK_Y0 = DISC_CENTER + DISC_RING_R + DISC_WAVE_MAX + 0.5;
const DISC_HEAD_TICK_Y1 = DISC_VIEWBOX - 1.5;
/** 1 本目の録音終了時に波形を 1 周ぴったりへ広げる時間（ms） */
const REC_FIRST_EXPAND_MS = 220;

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

interface DiscSvgProps {
  wavePath: string;
  showHeadTick?: boolean;
  registerMask: (el: SVGCircleElement | null) => void;
  registerWaveDim?: (el: SVGPathElement | null) => void;
  registerWaveLit?: (el: SVGPathElement | null) => void;
  registerNeedle: (el: HTMLDivElement | null) => void;
}

/**
 * 固定した円盤・波形（暗層＋マスク付き明層）・6 時の頭目印・時計回りの針を描画する。
 * 針の角度とマスクの切り抜き位置はマウント時の ref 登録と rAF から直接 DOM を更新し、
 * React の再描画を 10Hz 更新中・毎フレームのどちらでも起こさない。
 */
function DiscSvgAndNeedle({
  wavePath,
  showHeadTick = true,
  registerMask,
  registerWaveDim,
  registerWaveLit,
  registerNeedle,
}: DiscSvgProps) {
  const rawId = useId();
  const maskId = `looper-wave-mask-${rawId.replace(/[^a-zA-Z0-9_-]/g, "")}`;

  return (
    <>
      <svg
        className="looper-disc-svg"
        viewBox={`0 0 ${DISC_VIEWBOX} ${DISC_VIEWBOX}`}
        aria-hidden="true"
      >
        <defs>
          <mask
            id={maskId}
            maskUnits="userSpaceOnUse"
            x="0"
            y="0"
            width={DISC_VIEWBOX}
            height={DISC_VIEWBOX}
          >
            <rect x="0" y="0" width={DISC_VIEWBOX} height={DISC_VIEWBOX} fill="#000" />
            <circle
              ref={registerMask}
              cx={DISC_CENTER}
              cy={DISC_CENTER}
              r={DISC_MASK_R}
              fill="none"
              stroke="#fff"
              strokeWidth={DISC_MASK_STROKE}
              strokeLinecap="butt"
              pathLength={360}
              strokeDasharray="360 360"
              strokeDashoffset="360"
              transform={`rotate(90 ${DISC_CENTER} ${DISC_CENTER})`}
            />
          </mask>
        </defs>

        {/* これからの部分（暗い層） */}
        <g className="looper-disc-layer-dim">
          <circle
            className="looper-disc-base looper-disc-base-dim"
            cx={DISC_CENTER}
            cy={DISC_CENTER}
            r={DISC_RING_R}
          />
          <path
            ref={registerWaveDim}
            className="looper-disc-wave looper-disc-wave-dim"
            d={wavePath}
          />
        </g>

        {/* 今の周で鳴り終えた部分（明るい層・6 時から時計回りの扇形で切り抜く） */}
        <g className="looper-disc-layer-lit" mask={`url(#${maskId})`}>
          <circle
            className="looper-disc-base looper-disc-base-lit"
            cx={DISC_CENTER}
            cy={DISC_CENTER}
            r={DISC_RING_R}
          />
          <path
            ref={registerWaveLit}
            className="looper-disc-wave looper-disc-wave-lit"
            d={wavePath}
          />
        </g>

        {/* 6 時（ループの頭）の固定目印 */}
        {showHeadTick && (
          <line
            className="looper-disc-head-tick"
            x1={DISC_CENTER}
            y1={DISC_HEAD_TICK_Y0}
            x2={DISC_CENTER}
            y2={DISC_HEAD_TICK_Y1}
          />
        )}
      </svg>

      {/* 時計回りに回る針（初期向き 6 時 = 0deg） */}
      <div className="looper-disc-needle-layer" ref={registerNeedle} aria-hidden="true">
        <span className="looper-disc-needle" />
      </div>
    </>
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
  registerNeedle: (key: string, el: HTMLDivElement | null) => void;
  registerMask: (key: string, el: SVGCircleElement | null) => void;
  registerWavePaths: (
    key: string,
    dim: SVGPathElement | null,
    lit: SVGPathElement | null,
    latestPath: string,
    rev: number,
  ) => void;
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
  registerNeedle,
  registerMask,
  registerWavePaths,
}: TrackDiscProps) {
  const t = useT();
  const key = String(id);
  const wavePath = useMemo(
    () => buildDiscWavePath(wave?.peaks, DISC_CENTER, DISC_CENTER, DISC_RING_R, DISC_WAVE_MAX),
    [wave],
  );
  const waveRev = wave?.rev ?? 0;
  const dimPathRef = useRef<SVGPathElement | null>(null);
  const litPathRef = useRef<SVGPathElement | null>(null);
  const wavePathRef = useRef(wavePath);
  const waveRevRef = useRef(waveRev);
  wavePathRef.current = wavePath;
  waveRevRef.current = waveRev;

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

  const stateText =
    isRec || isOverdub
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

  const handleNeedleRef = useCallback(
    (el: HTMLDivElement | null) => registerNeedle(key, el),
    [registerNeedle, key],
  );
  const handleMaskRef = useCallback(
    (el: SVGCircleElement | null) => registerMask(key, el),
    [registerMask, key],
  );
  const syncWavePaths = useCallback(() => {
    registerWavePaths(
      key,
      dimPathRef.current,
      litPathRef.current,
      wavePathRef.current,
      waveRevRef.current,
    );
  }, [registerWavePaths, key]);
  const handleWaveDimRef = useCallback(
    (el: SVGPathElement | null) => {
      dimPathRef.current = el;
      syncWavePaths();
    },
    [syncWavePaths],
  );
  const handleWaveLitRef = useCallback(
    (el: SVGPathElement | null) => {
      litPathRef.current = el;
      syncWavePaths();
    },
    [syncWavePaths],
  );
  useEffect(() => {
    syncWavePaths();
  }, [wavePath, waveRev, syncWavePaths]);

  return (
    <button
      type="button"
      data-selected={selected}
      data-active-rec={isRec || isOverdub ? "true" : undefined}
      data-track-id={id}
      data-track-number={number}
      data-visual-state={visualState}
      data-pending={pendingAction}
      aria-label={ariaLabel}
      aria-pressed={muted}
      className={`looper-disc nui-pressable is-${visualState} ${selected ? "is-selected" : ""} ${muted ? "is-muted" : ""} ${isPendingMute ? "is-pending" : ""}`}
      onClick={() => onToggleMute(number)}
    >
      <DiscSvgAndNeedle
        wavePath={wavePath}
        registerMask={handleMaskRef}
        registerWaveDim={handleWaveDimRef}
        registerWaveLit={handleWaveLitRef}
        registerNeedle={handleNeedleRef}
      />
      <span className="looper-disc-center" aria-hidden="true">
        <span className="looper-disc-number">{number}</span>
        <DiscStateIcons />
      </span>
      <DiscMuteBadge />
      <DiscWaitBadge />
    </button>
  );
});

/** ルーパーの再生・録音状態から針の回転角（0..360）とマスクのオフセットを求める */
function computeNeedleState(
  phase: LooperMeter["phase"],
  loopLen: number,
  position: number,
  recFirstElapsed: number,
  recFirstWindow: number,
  dtSec: number,
): { deg: number; maskOffset: number } {
  if (phase === "rec_first") {
    const elapsed = Math.max(0, recFirstElapsed + dtSec);
    const win = recFirstWindow > 0 ? recFirstWindow : firstRecWindowSec(recFirstElapsed);
    const frac = Math.min(1, Math.max(0, elapsed / win));
    const deg = loopFractionToNeedleDeg(frac);
    return { deg, maskOffset: 360 - deg };
  }
  if (phase === "stopped" || phase === "empty" || loopLen <= 0) {
    // 停止中は針を 6 時（真下）に止め、波形は全周同じ明るさにする
    return { deg: 0, maskOffset: 0 };
  }
  const estPos = (position + dtSec) % loopLen;
  const frac = Math.min(1, Math.max(0, estPos / loopLen));
  const deg = loopFractionToNeedleDeg(frac);
  return { deg, maskOffset: 360 - deg };
}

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
  const firstTrack = tracks[0];
  const firstWave = firstTrack ? waves?.[String(firstTrack.id)] : undefined;
  const recPending = Boolean(meter?.rec_pending && !isRecFirst);
  const recPendingNum = meter?.rec_pending_number ?? tracks.length + 1;
  const trackRowRef = useRef<HTMLDivElement | null>(null);
  const trackRowInnerRef = useRef<HTMLDivElement | null>(null);
  const reducedMotion = usePrefersReducedMotion();
  const selectedTrackId = tracks.find((tr) => tr.selected)?.id ?? meter?.selected ?? 0;
  const activeRecTrackId =
    tracks.find((tr) => tr.state === "recording" || tr.state === "overdubbing")?.id ?? 0;

  // 最新の針角・マスク位置を ref に保持し、マウント時登録と rAF のみで DOM を書き換える（memo を壊さない）
  const latestNeedleRef = useRef(
    computeNeedleState(
      phase,
      meter?.loop_len ?? 0,
      meter?.position ?? 0,
      meter?.rec_first_elapsed ?? 0,
      meter?.rec_first_window ?? 0,
      0,
    ),
  );
  latestNeedleRef.current = computeNeedleState(
    phase,
    meter?.loop_len ?? 0,
    meter?.position ?? 0,
    meter?.rec_first_elapsed ?? 0,
    meter?.rec_first_window ?? 0,
    0,
  );

  // 針とマスクの DOM ref を保持し、React の再描画を毎フレーム起こさずに角度と明暗を更新する
  const needleElsRef = useRef<Map<string, HTMLDivElement>>(new Map());
  const maskElsRef = useRef<Map<string, SVGCircleElement>>(new Map());
  const wavePathsRef = useRef<
    Map<
      string,
      {
        dim: SVGPathElement | null;
        lit: SVGPathElement | null;
        latestPath: string;
        rev: number;
      }
    >
  >(new Map());

  const registerNeedle = useCallback((key: string, el: HTMLDivElement | null) => {
    if (el) {
      el.style.transform = `rotate(${latestNeedleRef.current.deg.toFixed(2)}deg)`;
      needleElsRef.current.set(key, el);
    } else {
      needleElsRef.current.delete(key);
    }
  }, []);
  const registerMask = useCallback((key: string, el: SVGCircleElement | null) => {
    if (el) {
      el.style.strokeDashoffset = latestNeedleRef.current.maskOffset.toFixed(2);
      maskElsRef.current.set(key, el);
    } else {
      maskElsRef.current.delete(key);
    }
  }, []);
  const registerWavePaths = useCallback(
    (
      key: string,
      dim: SVGPathElement | null,
      lit: SVGPathElement | null,
      latestPath: string,
      rev: number,
    ) => {
      if (dim || lit) {
        wavePathsRef.current.set(key, { dim, lit, latestPath, rev });
      } else {
        wavePathsRef.current.delete(key);
      }
    },
    [],
  );

  const handlePendingNeedleRef = useCallback(
    (el: HTMLDivElement | null) => registerNeedle("__rec_pending__", el),
    [registerNeedle],
  );
  const handlePendingMaskRef = useCallback(
    (el: SVGCircleElement | null) => registerMask("__rec_pending__", el),
    [registerMask],
  );
  const handleFirstRecNeedleRef = useCallback(
    (el: HTMLDivElement | null) => registerNeedle("__rec_first__", el),
    [registerNeedle],
  );
  const handleFirstRecMaskRef = useCallback(
    (el: SVGCircleElement | null) => registerMask("__rec_first__", el),
    [registerMask],
  );

  // 1 本目の録音終了時に縮んでいた波形を 1 周ぴったりへ広げるための状態
  const lastRecFirstRef = useRef<{
    id: number;
    rev: number;
    peaks: readonly number[];
    frac: number;
  } | null>(null);
  const expandAnimRef = useRef<{
    key: string;
    sourceRev: number;
    peaks: readonly number[];
    startFrac: number;
    startMs: number;
    expandedPath: string;
  } | null>(null);
  const prevPhaseRef = useRef(phase);

  useEffect(() => {
    if (phase === "rec_first" && firstTrack) {
      const elapsed = meter?.rec_first_elapsed ?? 0;
      const win =
        meter?.rec_first_window && meter.rec_first_window > 0
          ? meter.rec_first_window
          : firstRecWindowSec(elapsed);
      const frac = Math.min(1, Math.max(0, elapsed / win));
      if (firstWave?.peaks && firstWave.peaks.length > 0) {
        lastRecFirstRef.current = {
          id: firstTrack.id,
          rev: firstWave.rev,
          peaks: firstWave.peaks,
          frac,
        };
      }
    } else if (prevPhaseRef.current === "rec_first" && phase !== "rec_first" && phase !== "empty") {
      const last = lastRecFirstRef.current;
      lastRecFirstRef.current = null;
      if (!reducedMotion && last && last.frac > 0.02 && last.frac < 0.99) {
        const expandedPath = buildDiscWavePath(
          last.peaks,
          DISC_CENTER,
          DISC_CENTER,
          DISC_RING_R,
          DISC_WAVE_MAX,
          expandStretchAt(last.frac, 1),
        );
        expandAnimRef.current = {
          key: String(last.id),
          sourceRev: last.rev,
          peaks: last.peaks,
          startFrac: last.frac,
          startMs: performance.now(),
          expandedPath,
        };
      }
    } else if (phase === "empty") {
      lastRecFirstRef.current = null;
      expandAnimRef.current = null;
    }
    prevPhaseRef.current = phase;
  }, [
    phase,
    firstTrack,
    firstWave,
    meter?.rec_first_elapsed,
    meter?.rec_first_window,
    reducedMotion,
  ]);

  const motionRef = useRef({
    phase,
    loopLen: meter?.loop_len ?? 0,
    position: meter?.position ?? 0,
    recFirstElapsed: meter?.rec_first_elapsed ?? 0,
    recFirstWindow: meter?.rec_first_window ?? 0,
    receivedAtMs: performance.now(),
    reducedMotion,
  });
  useEffect(() => {
    motionRef.current = {
      phase,
      loopLen: meter?.loop_len ?? 0,
      position: meter?.position ?? 0,
      recFirstElapsed: meter?.rec_first_elapsed ?? 0,
      recFirstWindow: meter?.rec_first_window ?? 0,
      receivedAtMs: performance.now(),
      reducedMotion,
    };
  }, [
    phase,
    meter?.loop_len,
    meter?.position,
    meter?.rec_first_elapsed,
    meter?.rec_first_window,
    reducedMotion,
  ]);

  // 届いた位置の間を補間して全トラックの針と明暗をそろえる（reduced-motion 時は受信位置のみ）
  useEffect(() => {
    let rafId = 0;
    const applyExpand = (nowMs: number): boolean => {
      const anim = expandAnimRef.current;
      if (!anim) return false;
      const entry = wavePathsRef.current.get(anim.key);
      if (!entry?.dim || !entry?.lit) {
        if (nowMs - anim.startMs >= REC_FIRST_EXPAND_MS) {
          expandAnimRef.current = null;
          return false;
        }
        return true;
      }
      // サーバーから新しい波形（即時引き伸ばし・再計算）が届いたら即座に差し替えて終了する
      if (entry.rev !== anim.sourceRev) {
        entry.dim.setAttribute("d", entry.latestPath);
        entry.lit.setAttribute("d", entry.latestPath);
        expandAnimRef.current = null;
        return false;
      }
      const rawT = (nowMs - anim.startMs) / REC_FIRST_EXPAND_MS;
      if (rawT >= 1) {
        // 新しい rev が未到着なら広げた形を保ち、縮んだ旧波形へ戻さない
        entry.dim.setAttribute("d", anim.expandedPath);
        entry.lit.setAttribute("d", anim.expandedPath);
        return false;
      }
      const eased = 1 - (1 - Math.max(0, rawT)) ** 3;
      const stretch = expandStretchAt(anim.startFrac, eased);
      const d = buildDiscWavePath(
        anim.peaks,
        DISC_CENTER,
        DISC_CENTER,
        DISC_RING_R,
        DISC_WAVE_MAX,
        stretch,
      );
      entry.dim.setAttribute("d", d);
      entry.lit.setAttribute("d", d);
      return true;
    };

    const applyFrame = (nowMs: number) => {
      const m = motionRef.current;
      const dt = m.reducedMotion ? 0 : Math.min(0.25, Math.max(0, (nowMs - m.receivedAtMs) / 1000));
      const { deg, maskOffset } = computeNeedleState(
        m.phase,
        m.loopLen,
        m.position,
        m.recFirstElapsed,
        m.recFirstWindow,
        dt,
      );
      const transform = `rotate(${deg.toFixed(2)}deg)`;
      const offsetStr = maskOffset.toFixed(2);
      for (const el of needleElsRef.current.values()) {
        el.style.transform = transform;
      }
      for (const el of maskElsRef.current.values()) {
        el.style.strokeDashoffset = offsetStr;
      }
    };

    const tick = (nowMs: number) => {
      applyFrame(nowMs);
      const expanding = !motionRef.current.reducedMotion && applyExpand(nowMs);
      if ((phase !== "stopped" && phase !== "empty" && !motionRef.current.reducedMotion) || expanding) {
        rafId = requestAnimationFrame(tick);
      } else {
        rafId = 0;
      }
    };

    const now = performance.now();
    applyFrame(now);
    const shouldAnimate =
      !reducedMotion &&
      ((phase !== "stopped" && phase !== "empty") || Boolean(expandAnimRef.current));
    if (shouldAnimate) {
      rafId = requestAnimationFrame(tick);
    }
    return () => {
      if (rafId) cancelAnimationFrame(rafId);
    };
  }, [
    phase,
    meter?.loop_len,
    meter?.position,
    meter?.rec_first_elapsed,
    meter?.rec_first_window,
    reducedMotion,
    tracks.length,
    recPending,
  ]);

  // トラック数が多くても録音待ち・録音中/重ね録り中・選択中の円盤を見える位置へ寄せる
  useEffect(() => {
    const row = trackRowRef.current;
    const inner = trackRowInnerRef.current;
    const cur =
      row?.querySelector<HTMLElement>('[data-pending-rec="true"]') ??
      row?.querySelector<HTMLElement>('[data-active-rec="true"]') ??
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
  }, [selectedTrackId, activeRecTrackId, tracks.length, recPending, recPendingNum, reducedMotion]);

  const handleToggleMute = useCallback(
    (trackNumber: number) => {
      onOp({ op: "looper_action", action: { do: "looper_track_mute", track: trackNumber } });
    },
    [onOp],
  );

  const firstRecWavePath = useMemo(
    () =>
      isRecFirst
        ? buildDiscWavePath(firstWave?.peaks, DISC_CENTER, DISC_CENTER, DISC_RING_R, DISC_WAVE_MAX)
        : "",
    [isRecFirst, firstWave],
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
      <DiscSvgAndNeedle
        wavePath=""
        registerMask={handlePendingMaskRef}
        registerNeedle={handlePendingNeedleRef}
      />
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
          registerNeedle={registerNeedle}
          registerMask={registerMask}
          registerWavePaths={registerWavePaths}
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
                data-active-rec="true"
                data-visual-state="recording"
                role="status"
                aria-label={t("looper.bar.recFirstAriaLabel")}
              >
                <DiscSvgAndNeedle
                  wavePath={firstRecWavePath}
                  registerMask={handleFirstRecMaskRef}
                  registerNeedle={handleFirstRecNeedleRef}
                />
                <span className="looper-disc-center" aria-hidden="true">
                  <span className="looper-disc-number">{firstTrack?.number ?? 1}</span>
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
