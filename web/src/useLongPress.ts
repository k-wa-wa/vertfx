import {
  useEffect,
  useRef,
  type HTMLAttributes,
  type MouseEvent,
  type PointerEvent,
} from "react";

/** 長押しとみなす時間と、指が動いてもよい距離 */
const LONG_PRESS_MS = 450;
const LONG_PRESS_SLOP_PX = 8;
/** 指を離した直後に届く合成 click を抑える猶予 */
const SUPPRESS_CLICK_MS = 400;

/**
 * 機材の箱の長押し。指を置いたまま動かさなければ onLongPress を呼ぶ（動かしたらドラッグとして扱う）。
 * 長押しやドラッグの後に指を離しても、フットスイッチなどのクリックにはしない。
 * 長押しで開いた面板が指の下へ重なった場合にも合成 click を止めるため、同じ位置の click を window の capture で 1 回だけ抑える。
 * 端子とつまみ（.nodrag）の上では始めない
 */
export function useLongPress(onLongPress: (() => void) | undefined): HTMLAttributes<HTMLDivElement> {
  const press = useRef<{ timer: number; x: number; y: number } | null>(null);
  const suppressClick = useRef(false);
  const docGuard = useRef<{
    cleanup: () => void;
    timer: number | null;
  } | null>(null);

  const clearDocGuard = () => {
    const g = docGuard.current;
    if (!g) return;
    docGuard.current = null;
    if (g.timer !== null) clearTimeout(g.timer);
    g.cleanup();
  };

  const installDocGuard = (x: number, y: number) => {
    clearDocGuard();
    const onClick = (e: globalThis.MouseEvent) => {
      // キーボードからの操作（detail が 0）は通す
      if (e.detail === 0) return;
      clearDocGuard();
      if (Math.hypot(e.clientX - x, e.clientY - y) <= LONG_PRESS_SLOP_PX * 2) {
        suppressClick.current = false;
        e.stopPropagation();
        e.preventDefault();
      }
    };
    const onPointerDown = (e: globalThis.PointerEvent) => {
      // 新しい操作が始まったら前の抑止は捨てる
      if (e.isPrimary) clearDocGuard();
    };
    window.addEventListener("click", onClick, true);
    window.addEventListener("pointerdown", onPointerDown, true);
    docGuard.current = {
      timer: null,
      cleanup: () => {
        window.removeEventListener("click", onClick, true);
        window.removeEventListener("pointerdown", onPointerDown, true);
      },
    };
  };

  const scheduleDocGuardClear = () => {
    const g = docGuard.current;
    if (!g || g.timer !== null) return;
    g.timer = window.setTimeout(clearDocGuard, SUPPRESS_CLICK_MS);
  };

  const cancel = () => {
    if (press.current) clearTimeout(press.current.timer);
    press.current = null;
    scheduleDocGuardClear();
  };

  useEffect(() => () => {
    if (press.current) clearTimeout(press.current.timer);
    press.current = null;
    clearDocGuard();
  }, []);

  if (!onLongPress) return {};
  return {
    onPointerDownCapture: (e: PointerEvent) => {
      if (!e.isPrimary) return;
      cancel();
      suppressClick.current = false;
      if ((e.target as Element).closest(".react-flow__handle, .nodrag")) return;
      const x = e.clientX;
      const y = e.clientY;
      press.current = {
        x,
        y,
        timer: window.setTimeout(() => {
          press.current = null;
          suppressClick.current = true;
          installDocGuard(x, y);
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
        clearDocGuard();
        e.stopPropagation();
      }
    },
    onContextMenu: (e: MouseEvent) => e.preventDefault(),
  };
}
