import { useEffect, useRef, useState } from "react";
import type { Catalog, Command, Live, SwitchAction } from "./api";
import { useT } from "./i18n/t";
import { actionLabel, formatNumber, patchOf, resolveAction, sceneColorClass } from "./live";
import "./live.css";

/** 擬似の機器が送る番号（最初のスイッチと同じ CC 20〜23） */
const FIRST_CC = 20;
const PADS = [0, 1, 2, 3];

/** 割り当ての種類からタイルの色を決める */
function pedalColorClass(action: SwitchAction | undefined, live: Live): string {
  if (!action) return sceneColorClass("gray");
  if (action.do === "scene") {
    const color = patchOf(live)?.scenes.find((s) => s.id === action.scene)?.color;
    return sceneColorClass(color);
  }
  if (action.do === "boost") return sceneColorClass("orange");
  return sceneColorClass("gray");
}

/**
 * 実際のスイッチャーの代わりに踏む 4 つの足元スイッチ（開発者設定の foot_demo がオンの間に出す）。
 * MIDI のメッセージを送るだけで、何が起きるかはサーバーの割り当てが決める
 */
export function DemoPedals({
  live,
  catalog,
  onSend,
}: {
  live: Live;
  catalog: Catalog;
  onSend: (cmd: Command) => void;
}) {
  const t = useT();
  const [down, setDown] = useState<ReadonlySet<number>>(new Set());
  const downRef = useRef(new Set<number>());

  const press = (i: number, on: boolean) => {
    if (downRef.current.has(i) === on) return;
    if (on) downRef.current.add(i);
    else downRef.current.delete(i);
    setDown(new Set(downRef.current));
    onSend({ t: "midi_sim", bytes: [0xb0, FIRST_CC + i, on ? 127 : 0] });
  };
  // 踏んだまま帯を閉じても、踏みっぱなしにしない
  const pressRef = useRef(press);
  pressRef.current = press;
  useEffect(
    () => () => {
      for (const i of [...downRef.current]) pressRef.current(i, false);
    },
    [],
  );

  const patch = patchOf(live);
  return (
    <div className="demo-pedals" role="group" aria-label={t("demoPedals.ariaLabel")}>
      {PADS.map((i) => {
        const sw = live.switches.find(
          (s) => s.trigger.kind === "cc" && s.trigger.number === FIRST_CC + i,
        );
        const shortAction = sw ? resolveAction(live, sw, "short") : undefined;
        const longAction = sw ? resolveAction(live, sw, "long") : undefined;
        const shortLabel = shortAction
          ? actionLabel(shortAction, patch, catalog)
          : t("demoPedals.unregisteredText");
        const longLabel = longAction
          ? actionLabel(longAction, patch, catalog)
          : t("demoPedals.unregisteredText");
        const pressed = down.has(i);
        return (
          <button
            key={i}
            type="button"
            className={`demo-pedal scene-tile nui-pressable ${pedalColorClass(shortAction, live)} ${pressed ? "is-down is-current" : ""}`}
            aria-label={t("demoPedals.switchAriaLabel", { number: String(i + 1) })}
            onPointerDown={(e) => {
              if (e.button !== 0) return;
              try {
                e.currentTarget.setPointerCapture(e.pointerId);
              } catch {
                // 合成 PointerEvent ではポインターが無く、キャプチャできない
              }
              press(i, true);
            }}
            onPointerUp={() => press(i, false)}
            onPointerCancel={() => press(i, false)}
            onLostPointerCapture={() => press(i, false)}
            onContextMenu={(e) => e.preventDefault()}
            onKeyDown={(e) => {
              if (e.key !== "Enter" && e.key !== " ") return;
              e.preventDefault();
              press(i, true);
            }}
            onKeyUp={() => press(i, false)}
            onBlur={() => press(i, false)}
          >
            <span className="scene-tile-number">{formatNumber(i)}</span>
            <span className="demo-pedal-short">{shortLabel}</span>
            <span className="demo-pedal-long">
              {t("demoPedals.longText", { action: longLabel })}
            </span>
          </button>
        );
      })}
    </div>
  );
}
