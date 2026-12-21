import { Footprints, X } from "lucide-react";
import { useState } from "react";
import type { Connection, LiveState, MidiSwitch } from "./api";
import { useT } from "./i18n/t";
import { formatMidiAction, formatMidiTrigger } from "./liveColors";

interface Props {
  live: LiveState;
  onSend: (cmd: Parameters<Connection["send"]>[0]) => void;
}

/** `VERTFX_LIVE_DEMO=1` 時に画面隅から開閉できる 4 つの擬似 MIDI スイッチ */
export function MidiDemoPad({ live, onSend }: Props) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const [pressed, setPressed] = useState<Set<number>>(() => new Set());
  const activePatch = live.patches.find((p) => p.id === live.position.patch_id);

  // 既定の 4 スイッチ（無ければ CC 20..23 を使う）
  const slots = Array.from({ length: 4 }, (_, i) => {
    const sw: MidiSwitch | undefined = live.midi_switches[i];
    const cc = sw?.trigger.t === "cc" ? sw.trigger.number : 20 + i;
    const ov = sw ? activePatch?.midi_overrides[sw.id] : undefined;
    const shortAct = ov?.short ?? sw?.short;
    const longAct = ov?.long ?? sw?.long;
    return {
      index: i,
      cc,
      triggerLabel: sw ? formatMidiTrigger(sw.trigger, t) : t("midi.trigger.ccText", { number: String(cc) }),
      shortLabel: formatMidiAction(shortAct, t, activePatch),
      longLabel: longAct && longAct.t !== "none" ? formatMidiAction(longAct, t, activePatch) : null,
      trigger: sw?.trigger ?? { t: "cc" as const, number: cc },
    };
  });

  const sendPress = (slot: (typeof slots)[number], down: boolean) => {
    setPressed((prev) => {
      const next = new Set(prev);
      if (down) next.add(slot.index);
      else next.delete(slot.index);
      return next;
    });
    const t = slot.trigger;
    if (t.t === "cc") {
      onSend({
        t: "midi_sim",
        message: { t: "cc", channel: t.channel ?? 0, number: t.number, value: down ? 127 : 0 },
      });
    } else if (t.t === "note") {
      onSend({
        t: "midi_sim",
        message: down
          ? { t: "note_on", channel: t.channel ?? 0, note: t.note, velocity: 100 }
          : { t: "note_off", channel: t.channel ?? 0, note: t.note },
      });
    } else if (down) {
      onSend({
        t: "midi_sim",
        message: { t: "pc", channel: t.channel ?? 0, program: t.program },
      });
    }
  };

  if (!open) {
    return (
      <button
        type="button"
        className="midi-demo-toggle nui-pressable"
        onClick={() => setOpen(true)}
        aria-label={t("midiDemo.openAriaLabel")}
      >
        <Footprints size={15} aria-hidden="true" />
        <span>{t("midiDemo.toggleLabel")}</span>
      </button>
    );
  }

  return (
    <div className="midi-demo-pad" role="region" aria-label={t("midiDemo.regionAriaLabel")}>
      <div className="midi-demo-head">
        <span className="midi-demo-title">
          <Footprints size={14} aria-hidden="true" />
          <span>{t("midiDemo.title")}</span>
        </span>
        <button
          type="button"
          className="midi-demo-close"
          onClick={() => setOpen(false)}
          aria-label={t("midiDemo.closeAriaLabel")}
        >
          <X size={15} aria-hidden="true" />
        </button>
      </div>
      <div className="midi-demo-grid">
        {slots.map((slot) => {
          const isDown = pressed.has(slot.index);
          return (
            <button
              key={slot.index}
              type="button"
              className={`midi-demo-btn ${isDown ? "is-down" : ""}`}
              onPointerDown={(e) => {
                e.currentTarget.setPointerCapture(e.pointerId);
                sendPress(slot, true);
              }}
              onPointerUp={() => sendPress(slot, false)}
              onPointerCancel={() => sendPress(slot, false)}
              onLostPointerCapture={() => {
                if (pressed.has(slot.index)) sendPress(slot, false);
              }}
              onContextMenu={(e) => e.preventDefault()}
            >
              <span className="midi-demo-num">
                {t("midiDemo.switchLabel", { index: String(slot.index + 1) })}
              </span>
              <span className="midi-demo-short">{slot.shortLabel}</span>
              {slot.longLabel && (
                <span className="midi-demo-long">
                  {t("midiDemo.longActionLabel", { label: slot.longLabel })}
                </span>
              )}
            </button>
          );
        })}
      </div>
    </div>
  );
}
