import type { MidiAction, MidiTrigger, PatchSummary, SceneSummary } from "./api";

export interface SceneColorDef {
  id: string;
  label: string;
  hex: string;
  bg: string;
  border: string;
}

export const SCENE_COLORS: SceneColorDef[] = [
  { id: "blue", label: "ブルー", hex: "#3fa7ff", bg: "rgba(63, 167, 255, 0.18)", border: "rgba(63, 167, 255, 0.55)" },
  { id: "emerald", label: "エメラルド", hex: "#34c759", bg: "rgba(52, 199, 89, 0.18)", border: "rgba(52, 199, 89, 0.55)" },
  { id: "amber", label: "アンバー", hex: "#ff9f0a", bg: "rgba(255, 159, 10, 0.18)", border: "rgba(255, 159, 10, 0.55)" },
  { id: "rose", label: "レッド", hex: "#ff6961", bg: "rgba(255, 105, 97, 0.18)", border: "rgba(255, 105, 97, 0.55)" },
  { id: "violet", label: "バイオレット", hex: "#af7dff", bg: "rgba(175, 125, 255, 0.18)", border: "rgba(175, 125, 255, 0.55)" },
  { id: "cyan", label: "シアン", hex: "#38d4e8", bg: "rgba(56, 212, 232, 0.18)", border: "rgba(56, 212, 232, 0.55)" },
  { id: "slate", label: "スレート", hex: "#9aa6b2", bg: "rgba(154, 166, 178, 0.18)", border: "rgba(154, 166, 178, 0.5)" },
];

export function getSceneColor(color?: string): SceneColorDef {
  return SCENE_COLORS.find((c) => c.id === color) ?? SCENE_COLORS[0];
}

export function formatMidiTrigger(t: MidiTrigger): string {
  switch (t.t) {
    case "cc":
      return `CC ${t.number}${t.channel !== undefined ? ` (CH ${t.channel + 1})` : ""}`;
    case "pc":
      return `PC ${t.program}${t.channel !== undefined ? ` (CH ${t.channel + 1})` : ""}`;
    case "note":
      return `Note ${t.note}${t.channel !== undefined ? ` (CH ${t.channel + 1})` : ""}`;
  }
}

export function formatMidiAction(
  a: MidiAction | undefined | null,
  patch?: PatchSummary,
): string {
  if (!a) return "なし";
  switch (a.t) {
    case "none":
      return "なし";
    case "prev_scene":
      return "前のシーン";
    case "next_scene":
      return "次のシーン";
    case "prev_song":
      return "前の曲";
    case "next_song":
      return "次の曲";
    case "boost_toggle":
      return "ブースト (+3 dB)";
    case "tap_tempo":
      return "タップテンポ";
    case "select_scene": {
      const sc: SceneSummary | undefined = patch?.scenes.find((s) => s.id === a.scene_id);
      return sc ? `シーン: ${sc.name}` : `シーン (${a.scene_id})`;
    }
    case "toggle_bypass": {
      const n = patch?.nodes.find((nd) => nd.id === a.node_id);
      return n ? `ON/OFF: ${n.kind}` : `ON/OFF (${a.node_id})`;
    }
  }
}
