import { useIsExiting } from "@nuage/ui";
import { useEffect, useId, useRef, useSyncExternalStore } from "react";
import type { TunerReading } from "./api";
import { useT } from "./i18n/t";
import type { TunerStore } from "./tunerStore";

/** 合ったとみなすセントの幅（±5¢） */
export const IN_TUNE_CENTS = 5;

const noopSubscribe = () => () => {};
const getNull = () => null;

interface Props {
  /** 本番で 25Hz 更新を AppContent から切り離すためのストア */
  store?: TunerStore;
  /** Storybook など固定値を渡すときに使う */
  reading?: TunerReading | null;
  onClose: () => void;
}

function formatCents(cents: number): string {
  const rounded = Math.round(cents);
  if (rounded === 0) return "0¢";
  return rounded > 0 ? `+${rounded}¢` : `${rounded}¢`;
}

/** 全画面のクロマチックチューナー表示（`Presence` の中で描画し、タップまたはスイッチ押下で閉じる） */
export function TunerOverlay({ store, reading: staticReading, onClose }: Props) {
  const t = useT();
  const exiting = useIsExiting();
  const titleId = useId();
  const overlayRef = useRef<HTMLDivElement | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  const storeReading = useSyncExternalStore(
    store ? store.subscribe : noopSubscribe,
    store ? store.getSnapshot : getNull,
  );
  const reading = staticReading !== undefined ? staticReading : storeReading;

  useEffect(() => {
    if (exiting) return;
    if (
      document.activeElement instanceof HTMLElement &&
      document.activeElement !== overlayRef.current
    ) {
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
  }, [exiting]);

  const detected = reading?.detected === true;
  const cents = detected ? Math.max(-50, Math.min(50, reading.cents)) : 0;
  const inTune = detected && Math.abs(reading.cents) <= IN_TUNE_CENTS;
  const tone = !detected ? "idle" : inTune ? "in-tune" : cents < 0 ? "flat" : "sharp";
  const markerPct = `${(cents + 50).toFixed(2)}%`;

  const noteBase = detected ? reading.note.slice(0, 1) : "—";
  const noteAcc = detected ? reading.note.slice(1) : "";

  return (
    <div
      ref={overlayRef}
      className="tuner-overlay"
      data-tone={tone}
      role={exiting ? undefined : "dialog"}
      aria-modal={exiting ? undefined : true}
      aria-labelledby={exiting ? undefined : titleId}
      tabIndex={exiting ? undefined : -1}
      onClick={() => {
        if (!exiting) onClose();
      }}
    >
      <div className="tuner-top">
        <span id={titleId} className="tuner-title">
          {t("tuner.ariaLabel")}
        </span>
        <span className="tuner-ref">{t("tuner.referenceText")}</span>
      </div>

      <div className="tuner-center">
        <div className="tuner-note-wrap">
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
    </div>
  );
}
