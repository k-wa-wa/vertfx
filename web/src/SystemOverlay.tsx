import { Spinner, usePrefersReducedMotion } from "@nuage/ui";
import { Power } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { SystemState } from "./api";
import { useT } from "./i18n/t";

type OverlayMode = "shutting_down" | "running" | "rebooting";

export function resolveSystemOverlayMode(
  system: SystemState | null,
  shuttingDown: boolean,
): OverlayMode | null {
  if (shuttingDown || system?.poweroff?.state === "shutting_down") {
    return "shutting_down";
  }
  const updateState = system?.update.status.state;
  if (updateState === "running" || updateState === "rebooting") {
    return updateState;
  }
  return null;
}

interface Props {
  system: SystemState | null;
  shuttingDown: boolean;
}

/** 電源オフ中・ソフトウェアアップデート中の全画面ロックオーバーレイ */
export function SystemOverlay({ system, shuttingDown }: Props) {
  const t = useT();
  const mode = resolveSystemOverlayMode(system, shuttingDown);
  const message = system?.update.status.message ?? null;
  const reducedMotion = usePrefersReducedMotion();
  const titleId = useId();
  const overlayRef = useRef<HTMLDivElement | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);

  const [rendered, setRendered] = useState<{
    mode: OverlayMode;
    message: string | null;
  } | null>(mode ? { mode, message } : null);
  const exiting = mode === null && rendered !== null;
  const isShown = rendered !== null;
  const active = mode !== null;

  useEffect(() => {
    if (mode !== null) {
      setRendered((prev) =>
        prev && prev.mode === mode && prev.message === message
          ? prev
          : { mode, message },
      );
      return;
    }
    if (reducedMotion) {
      setRendered(null);
      return;
    }
    const timer = window.setTimeout(() => setRendered(null), 350);
    return () => window.clearTimeout(timer);
  }, [mode, message, reducedMotion]);

  useEffect(() => {
    if (!active || !isShown) return;
    if (document.activeElement instanceof HTMLElement && document.activeElement !== overlayRef.current) {
      previousFocusRef.current = document.activeElement;
    }
    overlayRef.current?.focus({ preventScroll: true });

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" || e.key === "Tab") {
        e.preventDefault();
        e.stopPropagation();
        overlayRef.current?.focus({ preventScroll: true });
        return;
      }
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      if (!overlayRef.current?.contains(document.activeElement)) {
        e.preventDefault();
        e.stopPropagation();
        overlayRef.current?.focus({ preventScroll: true });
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
  }, [active, isShown]);

  if (!rendered || typeof document === "undefined") return null;

  const title =
    rendered.mode === "shutting_down"
      ? t("systemOverlay.shuttingDown.title")
      : rendered.mode === "rebooting"
        ? t("update.status.rebootingTitle")
        : t("update.status.installingTitle");

  return createPortal(
    <div
      ref={overlayRef}
      className="system-overlay"
      data-mode={rendered.mode}
      data-state={exiting ? "exiting" : "open"}
      data-system-overlay={exiting ? undefined : "true"}
      role={exiting ? undefined : "dialog"}
      aria-modal={exiting ? undefined : true}
      aria-labelledby={exiting ? undefined : titleId}
      inert={exiting || undefined}
      aria-hidden={exiting || undefined}
      tabIndex={exiting ? undefined : -1}
      onAnimationEnd={(e) => {
        if (exiting && e.target === overlayRef.current) {
          setRendered(null);
        }
      }}
    >
      <div className="system-overlay-card">
        <div className="system-overlay-icon" aria-hidden="true">
          {rendered.mode === "shutting_down" ? <Power size={28} /> : <Spinner size={28} />}
        </div>
        <h2 id={titleId} className="system-overlay-title">
          {title}
        </h2>
        {rendered.mode === "shutting_down" ? (
          <p className="system-overlay-message">{t("systemOverlay.shuttingDown.text")}</p>
        ) : (
          rendered.message && <p className="system-overlay-message">{rendered.message}</p>
        )}
      </div>
    </div>,
    document.body,
  );
}
