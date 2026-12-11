// 指で上下にドラッグして回すつまみ。ダブルタップで既定値に戻す。
import { useRef } from "react";

interface Props {
  label: string;
  value: number; // 0..1
  defaultValue: number;
  display: string;
  onChange: (v: number) => void;
  onDragging?: (dragging: boolean) => void;
}

const SWEEP = 270; // 回転角（度）

export function Knob({ label, value, defaultValue, display, onChange, onDragging }: Props) {
  const drag = useRef<{ y: number; v: number } | null>(null);
  const lastTap = useRef(0);

  const angle = -SWEEP / 2 + value * SWEEP;
  const r = 34;
  const arc = (a0: number, a1: number) => {
    const p = (a: number) => {
      const rad = ((a - 90) * Math.PI) / 180;
      return [40 + r * Math.cos(rad), 40 + r * Math.sin(rad)];
    };
    const [x0, y0] = p(a0);
    const [x1, y1] = p(a1);
    const large = a1 - a0 > 180 ? 1 : 0;
    return `M ${x0} ${y0} A ${r} ${r} 0 ${large} 1 ${x1} ${y1}`;
  };

  return (
    <div className="knob">
      <svg
        viewBox="0 0 80 80"
        className="knob-svg"
        onPointerDown={(e) => {
          const now = Date.now();
          if (now - lastTap.current < 300) {
            onChange(defaultValue);
            lastTap.current = 0;
            return;
          }
          lastTap.current = now;
          (e.target as Element).setPointerCapture(e.pointerId);
          drag.current = { y: e.clientY, v: value };
          onDragging?.(true);
        }}
        onPointerMove={(e) => {
          if (!drag.current) return;
          // 200px で全範囲。指の移動量に比例させる
          const dv = (drag.current.y - e.clientY) / 200;
          onChange(Math.min(1, Math.max(0, drag.current.v + dv)));
        }}
        onPointerUp={() => {
          drag.current = null;
          onDragging?.(false);
        }}
        onPointerCancel={() => {
          drag.current = null;
          onDragging?.(false);
        }}
      >
        <path d={arc(-SWEEP / 2, SWEEP / 2)} className="knob-track" />
        {value > 0.001 && <path d={arc(-SWEEP / 2, angle)} className="knob-value" />}
        <circle cx="40" cy="40" r="25" className="knob-body" />
        <line
          x1="40"
          y1="40"
          x2={40 + 20 * Math.cos(((angle - 90) * Math.PI) / 180)}
          y2={40 + 20 * Math.sin(((angle - 90) * Math.PI) / 180)}
          className="knob-pointer"
        />
      </svg>
      <div className="knob-label">{label}</div>
      <div className="knob-display">{display}</div>
    </div>
  );
}
