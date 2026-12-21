import { useRef, type HTMLAttributes, type MouseEvent, type PointerEvent } from "react";

/** 長押しとみなす時間と、指が動いてもよい距離 */
const LONG_PRESS_MS = 450;
const LONG_PRESS_SLOP_PX = 8;

/**
 * 機材の箱の長押し。指を置いたまま動かさなければ onLongPress を呼ぶ（動かしたらドラッグとして扱う）。
 * 長押しやドラッグの後に指を離しても、フットスイッチなどのクリックにはしない。
 * 端子とつまみ（.nodrag）の上では始めない
 */
export function useLongPress<T extends HTMLElement = HTMLDivElement>(
  onLongPress: (() => void) | undefined,
): HTMLAttributes<T> {
  const press = useRef<{ timer: number; x: number; y: number } | null>(null);
  const suppressClick = useRef(false);
  const cancel = () => {
    if (press.current) clearTimeout(press.current.timer);
    press.current = null;
  };

  if (!onLongPress) return {};
  return {
    onPointerDownCapture: (e: PointerEvent) => {
      if (!e.isPrimary) return;
      cancel();
      suppressClick.current = false;
      if ((e.target as Element).closest(".react-flow__handle, .nodrag")) return;
      press.current = {
        x: e.clientX,
        y: e.clientY,
        timer: window.setTimeout(() => {
          press.current = null;
          suppressClick.current = true;
          onLongPress();
        }, LONG_PRESS_MS),
      };
    },
    onPointerMove: (e: PointerEvent) => {
      const p = press.current;
      if (p && Math.hypot(e.clientX - p.x, e.clientY - p.y) > LONG_PRESS_SLOP_PX) {
        suppressClick.current = true;
        cancel();
      }
    },
    onPointerUp: cancel,
    onPointerCancel: cancel,
    onClickCapture: (e: MouseEvent) => {
      // キーボードからの操作（detail が 0）は、長押しの後でも通す
      if (suppressClick.current && e.detail !== 0) {
        suppressClick.current = false;
        e.stopPropagation();
      }
    },
    onContextMenu: (e: MouseEvent) => e.preventDefault(),
  };
}
