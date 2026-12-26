import { usePrefersReducedMotion } from "@nuage/ui";
import { useEffect, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { TunerReading } from "./api";
import { useT } from "./i18n/t";

/** 合ったとみなすセントの幅（±5¢） */
export const IN_TUNE_CENTS = 5;

interface Props {
  open: boolean;
  reading: TunerReading | null;
  onClose: () => void;
}

function formatCents(cents: number): string {
  const rounded = Math.round(cents);
  if (rounded === 0) return "0¢";
  return rounded > 0 ? `+${rounded}¢` : `${rounded}¢`;
}

/** 全画面のクロマチックチューナー表示（タップまたはスイッチ押下で閉じる） */
export function TunerOverlay({ open, reading, onClose }: Props) {
  const t = useT();
  const reducedMotion = usePrefersReducedMotion();
  const titleId = useId();
  const overlayRef = useRef<HTMLDivElement | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  const [mounted, setMounted] = useState(open);
  const exiting = !open && mounted;

  useEffect(() => {
    if (open) {
      setMounted(true);
      return;
    }
    if (reducedMotion) {
      setMounted(false);
      return;
    }
    const timer = window.setTimeout(() => setMounted(false), 350);
    return () => window.clearTimeout(timer);
  }, [open, reducedMotion]);

  useEffect(() => {
    if (!open || !mounted) return;
    if (document.activeElement instanceof HTMLElement && document.activeElement !== overlayRef.current) {
      previousFocusRef.current = document.activeElement;
    }
    overlayRef.current?.focus({ preventScroll: true });

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" || e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        e.stopPropagation();
        onCloseRef.current();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      const prev = previousFocusRef.current;
      previousFocusRef.current = null;
      if (prev?.isConnected && !prev.closest("[inert]")) {
        prev.focus({ preventScroll: true });
      }
    };
  }, [open, mounted]);

  if (!mounted || typeof document === "undefined") return null;

  const detected = reading?.detected === true;
  const cents = detected ? Math.max(-50, Math.min(50, reading.cents)) : 0;
  const inTune = detected && Math.abs(reading.cents) <= IN_TUNE_CENTS;
  const tone = !detected ? "idle" : inTune ? "in-tune" : cents < 0 ? "flat" : "sharp";
  const markerPct = `${(cents + 50).toFixed(2)}%`;

  const noteBase = detected ? reading.note.slice(0, 1) : "—";
  const noteAcc = detected ? reading.note.slice(1) : "";

  return createPortal(
    <div
      ref={overlayRef}
      className="tuner-overlay"
      data-tone={tone}
      data-state={exiting ? "exiting" : "open"}
      role={exiting ? undefined : "dialog"}
      aria-modal={exiting ? undefined : true}
      aria-labelledby={exiting ? undefined : titleId}
      inert={exiting || undefined}
      aria-hidden={exiting || undefined}
      tabIndex={exiting ? undefined : -1}
      onClick={() => {
        if (open) onClose();
      }}
      onAnimationEnd={(e) => {
        if (exiting && e.target === overlayRef.current) {
          setMounted(false);
        }
      }}
    >
      <div className="tuner-top">
        <span id={titleId} className="tuner-title">
          {t("tuner.ariaLabel")}
        </span>
        <span className="tuner-ref">{t("tuner.referenceText")}</span>
      </div>

      <div className="tuner-center">
        <div className="tuner-note-wrap" aria-live="polite">
          <span className="tuner-note">{noteBase}</span>
          {noteAcc && <span className="tuner-acc">{noteAcc}</span>}
          {detected && <span className="tuner-octave">{reading.octave}</span>}
        </div>

        <div className="tuner-meter" aria-hidden="true">
          <div className="tuner-meter-track">
            <div className="tuner-meter-zone" />
            <div className="tuner-meter-tick is-edge" style={{ left: "0%" }} />
            <div className="tuner-meter-tick" style={{ left: "25%" }} />
            <div className="tuner-meter-tick is-center" style={{ left: "50%" }} />
            <div className="tuner-meter-tick" style={{ left: "75%" }} />
            <div className="tuner-meter-tick is-edge" style={{ left: "100%" }} />
            {detected && <div className="tuner-meter-needle" style={{ left: markerPct }} />}
          </div>
          <div className="tuner-meter-labels">
            <span>-50</span>
            <span>0</span>
            <span>+50</span>
          </div>
        </div>

        <div className="tuner-readout">
          {detected ? (
            <>
              <span className="tuner-cents">{formatCents(reading.cents)}</span>
              <span className="tuner-freq">
                {t("tuner.freqText", { freq: reading.freq.toFixed(1) })}
              </span>
              {inTune && <span className="tuner-badge">{t("tuner.inTuneText")}</span>}
            </>
          ) : (
            <span className="tuner-waiting">{t("tuner.waitingText")}</span>
          )}
        </div>
      </div>

      <p className="tuner-hint">{t("tuner.closeHintText")}</p>
    </div>,
    document.body,
  );
}
