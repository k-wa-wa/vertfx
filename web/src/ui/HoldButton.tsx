"use client";

import { Button } from "@nuage/ui";
import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import "./ui.css";

/**
 * 押し続けたときだけ効くボタン（演奏中の画面固定を外すなど、うっかり押しを防ぐ場面）。
 * 押している間は左から満ちていき、満ちたら onHold を呼ぶ。途中で離すと何もしない。
 * 見た目は Button と同じ（@nuage/ui に取り込む予定）
 */
export function HoldButton({
  holdMs = 700,
  variant = "secondary",
  icon,
  onHold,
  children,
}: {
  /** 押し続ける時間（ミリ秒） */
  holdMs?: number;
  variant?: "primary" | "secondary" | "danger";
  icon?: ReactNode;
  onHold: () => void;
  children: ReactNode;
}) {
  const [holding, setHolding] = useState(false);
  const timer = useRef<number | null>(null);
  const release = () => {
    if (timer.current !== null) window.clearTimeout(timer.current);
    timer.current = null;
    setHolding(false);
  };
  useEffect(() => release, []);
  const hold = () => {
    if (timer.current !== null) return;
    setHolding(true);
    timer.current = window.setTimeout(() => {
      release();
      onHold();
    }, holdMs);
  };
  return (
    <Button
      variant={variant}
      icon={icon}
      className="nui-hold-button"
      data-holding={holding ? "true" : "false"}
      style={{ "--hold-ms": `${holdMs}ms` } as CSSProperties}
      onPointerDown={hold}
      onPointerUp={release}
      onPointerLeave={release}
      onPointerCancel={release}
      onContextMenu={(e) => e.preventDefault()}
      onKeyDown={(e) => {
        if (e.key !== "Enter" && e.key !== " ") return;
        e.preventDefault();
        if (!e.repeat) hold();
      }}
      onKeyUp={release}
      onBlur={release}
    >
      {children}
    </Button>
  );
}
