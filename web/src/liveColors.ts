import type { MidiAction, MidiTrigger, PatchSummary, SceneSummary } from "./api";
import type { NoArgMessageId, TFunction } from "./i18n/t";

export interface SceneColorDef {
  id: string;
  labelId: NoArgMessageId;
  hex: string;
  bg: string;
  border: string;
}

export const SCENE_COLORS: SceneColorDef[] = [
  { id: "blue", labelId: "sceneColor.blueLabel", hex: "#3fa7ff", bg: "rgba(63, 167, 255, 0.18)", border: "rgba(63, 167, 255, 0.55)" },
  { id: "emerald", labelId: "sceneColor.emeraldLabel", hex: "#34c759", bg: "rgba(52, 199, 89, 0.18)", border: "rgba(52, 199, 89, 0.55)" },
  { id: "amber", labelId: "sceneColor.amberLabel", hex: "#ff9f0a", bg: "rgba(255, 159, 10, 0.18)", border: "rgba(255, 159, 10, 0.55)" },
  { id: "rose", labelId: "sceneColor.roseLabel", hex: "#ff6961", bg: "rgba(255, 105, 97, 0.18)", border: "rgba(255, 105, 97, 0.55)" },
  { id: "violet", labelId: "sceneColor.violetLabel", hex: "#af7dff", bg: "rgba(175, 125, 255, 0.18)", border: "rgba(175, 125, 255, 0.55)" },
  { id: "cyan", labelId: "sceneColor.cyanLabel", hex: "#38d4e8", bg: "rgba(56, 212, 232, 0.18)", border: "rgba(56, 212, 232, 0.55)" },
  { id: "slate", labelId: "sceneColor.slateLabel", hex: "#9aa6b2", bg: "rgba(154, 166, 178, 0.18)", border: "rgba(154, 166, 178, 0.5)" },
];

export function getSceneColor(color?: string): SceneColorDef {
  return SCENE_COLORS.find((c) => c.id === color) ?? SCENE_COLORS[0];
}

export function formatMidiTrigger(trigger: MidiTrigger, t: TFunction): string {
  switch (trigger.t) {
    case "cc":
      return trigger.channel !== undefined
        ? t("midi.trigger.ccChannelText", {
            number: String(trigger.number),
            channel: String(trigger.channel + 1),
          })
        : t("midi.trigger.ccText", { number: String(trigger.number) });
    case "pc":
      return trigger.channel !== undefined
        ? t("midi.trigger.pcChannelText", {
            program: String(trigger.program),
            channel: String(trigger.channel + 1),
          })
        : t("midi.trigger.pcText", { program: String(trigger.program) });
    case "note":
      return trigger.channel !== undefined
        ? t("midi.trigger.noteChannelText", {
            note: String(trigger.note),
            channel: String(trigger.channel + 1),
          })
        : t("midi.trigger.noteText", { note: String(trigger.note) });
  }
}

export function formatMidiAction(
  a: MidiAction | undefined | null,
  t: TFunction,
  patch?: PatchSummary,
): string {
  if (!a) return t("midi.action.noneLabel");
  switch (a.t) {
    case "none":
      return t("midi.action.noneLabel");
    case "prev_scene":
      return t("midi.action.prevSceneLabel");
    case "next_scene":
      return t("midi.action.nextSceneLabel");
    case "prev_song":
      return t("midi.action.prevSongLabel");
    case "next_song":
      return t("midi.action.nextSongLabel");
    case "boost_toggle":
      return t("midi.action.boostToggleLabel");
    case "tap_tempo":
      return t("midi.action.tapTempoLabel");
    case "select_scene": {
      const sc: SceneSummary | undefined = patch?.scenes.find((s) => s.id === a.scene_id);
      return sc
        ? t("midi.action.selectSceneLabel", { name: sc.name })
        : t("midi.action.selectSceneFallbackLabel", { id: a.scene_id });
    }
    case "toggle_bypass": {
      const n = patch?.nodes.find((nd) => nd.id === a.node_id);
      return n
        ? t("midi.action.toggleBypassLabel", { target: n.kind })
        : t("midi.action.toggleBypassFallbackLabel", { id: a.node_id });
    }
  }
}
