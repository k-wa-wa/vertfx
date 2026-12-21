import { Headphones, HeadphoneOff } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Catalog, Command, Live } from "./api";
import { useT } from "./i18n/t";
import { actionLabel, patchOf, resolveAction } from "./live";
import "./live.css";

/** 擬似の機器が送る番号（最初のスイッチと同じ CC 20〜23） */
const FIRST_CC = 20;
const PADS = [0, 1, 2, 3];

/**
 * 実際のスイッチャーの代わりに踏む 4 つの足元スイッチ（VERTFX_LIVE_DEMO=1 のときだけ）。
 * MIDI のメッセージを送るだけで、何が起きるかはサーバーの割り当てが決める
 */
export function DemoPedals({
  live,
  catalog,
  sounding,
  onSound,
  onSend,
}: {
  live: Live;
  catalog: Catalog;
  /** この端末で聴いているか */
  sounding: boolean;
  onSound: () => void;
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
        const label = (p: "short" | "long") =>
          sw ? actionLabel(resolveAction(live, sw, p), patch, catalog) : t("demoPedals.unregisteredText");
        return (
          <button
            key={i}
            type="button"
            className={`demo-pedal ${down.has(i) ? "is-down" : ""}`}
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
            <span className="demo-pedal-cap" aria-hidden="true">{i + 1}</span>
            <span className="demo-pedal-text">
              <span className="demo-pedal-short">{label("short")}</span>
              <span className="demo-pedal-long">
                {t("demoPedals.longText", { action: label("long") })}
              </span>
            </span>
          </button>
        );
      })}
      <button
        type="button"
        className={`demo-sound nui-pressable ${sounding ? "on" : ""}`}
        aria-pressed={sounding}
        onClick={onSound}
      >
        {sounding ? (
          <Headphones size={20} aria-hidden="true" />
        ) : (
          <HeadphoneOff size={20} aria-hidden="true" />
        )}
        <span>{sounding ? t("demoPedals.soundOffLabel") : t("demoPedals.soundOnLabel")}</span>
      </button>
    </div>
  );
}
