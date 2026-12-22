"use client";

import { GripVertical } from "lucide-react";
import { Fragment, useRef, useState, type CSSProperties, type ReactNode } from "react";
import type { SortableRowProps } from "./ListActionItem";
import "./ui.css";

interface Drag {
  from: number;
  to: number;
  dy: number;
  startY: number;
  tops: number[];
  heights: number[];
}

/**
 * 左の「≡」をつかんで上下にドラッグし、並べ替える行の並び。ListSection の中に置き、
 * 各行は ListActionItem に sortable を渡して描く。離したときに 1 回だけ onMove を呼ぶ。
 * キーボードでは「≡」で上下の矢印キーを押すと 1 つずつ動く（@nuage/ui に取り込む予定）
 */
export function SortableList<T>({
  items,
  keyOf,
  handleLabel,
  onMove,
  children,
}: {
  items: T[];
  keyOf: (item: T, i: number) => string;
  /** 「≡」の読み上げラベル（例: 「○○ を並べ替え」） */
  handleLabel: (item: T) => string;
  onMove: (from: number, to: number) => void;
  children: (item: T, i: number, sortable: SortableRowProps) => ReactNode;
}) {
  const rows = useRef<(HTMLDivElement | null)[]>([]);
  const [drag, setDrag] = useState<Drag | null>(null);

  const start = (i: number, e: React.PointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    try {
      e.currentTarget.setPointerCapture(e.pointerId);
    } catch {
      // 合成 PointerEvent ではポインターが無く、キャプチャできない
    }
    const els = rows.current.slice(0, items.length);
    setDrag({
      from: i,
      to: i,
      dy: 0,
      startY: e.clientY,
      tops: els.map((el) => el?.offsetTop ?? 0),
      heights: els.map((el) => el?.offsetHeight ?? 0),
    });
  };

  const move = (e: React.PointerEvent) => {
    if (!drag) return;
    const dy = e.clientY - drag.startY;
    const center = drag.tops[drag.from] + drag.heights[drag.from] / 2 + dy;
    let to = drag.tops.findIndex((top, i) => center < top + drag.heights[i]);
    if (to < 0) to = items.length - 1;
    setDrag({ ...drag, dy, to });
  };

  const end = () => {
    if (!drag) return;
    if (drag.to !== drag.from) onMove(drag.from, drag.to);
    setDrag(null);
  };

  const styleOf = (i: number): CSSProperties | undefined => {
    if (!drag) return undefined;
    if (i === drag.from) return { transform: `translateY(${drag.dy}px)` };
    const h = drag.heights[drag.from];
    let y = 0;
    if (drag.from < drag.to && i > drag.from && i <= drag.to) y = -h;
    if (drag.from > drag.to && i >= drag.to && i < drag.from) y = h;
    return { transform: `translateY(${y}px)` };
  };

  return (
    <>
      {items.map((item, i) => (
        <Fragment key={keyOf(item, i)}>
          {children(item, i, {
            rowRef: (el: HTMLDivElement | null) => {
              rows.current[i] = el;
            },
            style: styleOf(i),
            sorting: drag !== null,
            lifted: drag?.from === i,
            handle: (
              <button
                type="button"
                className="nui-sort-handle"
                aria-label={handleLabel(item)}
                onPointerDown={(e) => start(i, e)}
                onPointerMove={move}
                onPointerUp={end}
                onPointerCancel={() => setDrag(null)}
                onContextMenu={(e) => e.preventDefault()}
                onKeyDown={(e) => {
                  const to = e.key === "ArrowUp" ? i - 1 : e.key === "ArrowDown" ? i + 1 : -1;
                  if (to < 0 || to >= items.length) return;
                  e.preventDefault();
                  onMove(i, to);
                }}
              >
                <GripVertical size={18} aria-hidden="true" />
              </button>
            ),
          })}
        </Fragment>
      ))}
    </>
  );
}
