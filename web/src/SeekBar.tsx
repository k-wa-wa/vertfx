// WAV の再生位置。押すか、左右にドラッグして動かす。指を離した位置へ移る。
import { useEffect, useRef, useState } from "react";

interface Props {
  /** 再生位置（秒） */
  position: number;
  /** 音源の長さ（秒） */
  duration: number;
  onSeek: (pos: number) => void;
}

/** 離した後、サーバーの位置が追いつくまで指の位置を出しておく時間 */
const HOLD_MS = 300;
const KEY_STEP_SEC = 1;

export function SeekBar({ position, duration, onSeek }: Props) {
  const [held, setHeld] = useState<number | null>(null);
  const dragging = useRef(false);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);

  const clamp = (v: number) => Math.min(duration, Math.max(0, v));
  const pos = clamp(held ?? position);

  const posAt = (e: React.PointerEvent<HTMLElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    return clamp(((e.clientX - r.left) / r.width) * duration);
  };
  const commit = (v: number) => {
    setHeld(v);
    onSeek(v);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setHeld(null), HOLD_MS);
  };

  return (
    <div
      className="seek-bar"
      role="slider"
      tabIndex={0}
      aria-label="再生位置"
      aria-valuemin={0}
      aria-valuemax={Number(duration.toFixed(1))}
      aria-valuenow={Number(pos.toFixed(1))}
      aria-valuetext={`${pos.toFixed(1)} 秒`}
      onPointerDown={(e) => {
        if (!e.isPrimary || e.button !== 0) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        window.clearTimeout(timer.current);
        dragging.current = true;
        setHeld(posAt(e));
      }}
      onPointerMove={(e) => {
        if (dragging.current && e.isPrimary) setHeld(posAt(e));
      }}
      onPointerUp={(e) => {
        if (!dragging.current || !e.isPrimary) return;
        dragging.current = false;
        commit(posAt(e));
      }}
      onPointerCancel={() => {
        dragging.current = false;
        setHeld(null);
      }}
      onKeyDown={(e) => {
        const step = { ArrowLeft: -KEY_STEP_SEC, ArrowRight: KEY_STEP_SEC }[e.key];
        if (step === undefined) return;
        e.preventDefault();
        commit(clamp(pos + step));
      }}
    >
      <div className="seek-bar-track">
        <div className="seek-bar-fill" style={{ width: `${(pos / duration) * 100}%` }} />
      </div>
      <div className="seek-bar-thumb" style={{ left: `${(pos / duration) * 100}%` }} />
    </div>
  );
}
