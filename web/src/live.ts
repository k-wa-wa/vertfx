import type {
  Catalog,
  FootSwitch,
  Live,
  PatchInfo,
  Press,
  Scene,
  SceneColor,
  Setlist,
  SwitchAction,
  Trigger,
} from "./api";
import { getGearDisplayName } from "./gearLooks";
import { t, type NoArgMessageId } from "./i18n/t";

const COLOR_LABEL_IDS = {
  blue: "live.color.blueLabel",
  green: "live.color.greenLabel",
  orange: "live.color.orangeLabel",
  red: "live.color.redLabel",
  gray: "live.color.grayLabel",
} as const satisfies Record<SceneColor, NoArgMessageId>;

export const SCENE_COLORS: { id: SceneColor; label: string }[] = (
  ["blue", "green", "orange", "red", "gray"] as const
).map((id) => ({ id, label: t(COLOR_LABEL_IDS[id]) }));

/** シーンの色を `--scene-color` に入れるクラス */
export const sceneColorClass = (color: SceneColor | undefined) => `scene-color-${color ?? "gray"}`;

export const patchOf = (live: Live, id = live.position.patch): PatchInfo | undefined =>
  live.patches.find((p) => p.id === id);

export const setlistOf = (live: Live): Setlist | undefined =>
  live.setlists.find((l) => l.id === live.position.setlist);

export const currentScene = (live: Live): Scene | undefined =>
  patchOf(live)?.scenes.find((s) => s.id === live.position.scene);

/** セットリストで次に弾くパッチ（開いていない・最後なら無し） */
/** 長押しで次に進むパッチ。セットリストを開いていればその順、開いていなければパッチの一覧の順（サーバーの step_patch と同じ） */
export function nextPatchOf(live: Live): PatchInfo | undefined {
  const setlist = setlistOf(live);
  if (setlist) {
    const id = setlist.patches[live.position.at + 1];
    return id ? patchOf(live, id) : undefined;
  }
  const i = live.patches.findIndex((p) => p.id === live.position.patch);
  return i < 0 ? undefined : live.patches[i + 1];
}

export function triggerLabel(trigger: Trigger): string {
  const number = String(trigger.number);
  switch (trigger.kind) {
    case "cc":
      return t("live.trigger.ccText", { number });
    case "pc":
      return t("live.trigger.pcText", { number });
    case "note":
      return t("live.trigger.noteText", { number });
  }
}

/** 全パッチで使える機能 */
export const COMMON_ACTIONS: { action: SwitchAction; label: string }[] = [
  { action: { do: "none" }, label: t("live.action.noneLabel") },
  { action: { do: "prev_scene" }, label: t("live.action.prevSceneLabel") },
  { action: { do: "next_scene" }, label: t("live.action.nextSceneLabel") },
  { action: { do: "prev_patch" }, label: t("live.action.prevPatchLabel") },
  { action: { do: "next_patch" }, label: t("live.action.nextPatchLabel") },
  { action: { do: "boost" }, label: t("live.action.boostLabel") },
  { action: { do: "tap" }, label: t("live.action.tapLabel") },
  { action: { do: "tuner" }, label: t("live.action.tunerLabel") },
];

export function gearName(catalog: Catalog, kind: string): string {
  const p = catalog.products.find((x) => x.id === kind);
  return p ? getGearDisplayName(p) : kind;
}

export function actionLabel(
  action: SwitchAction,
  patch: PatchInfo | undefined,
  catalog: Catalog,
): string {
  if (action.do === "scene") {
    return patch?.scenes.find((s) => s.id === action.scene)?.name ?? t("live.action.missingSceneText");
  }
  if (action.do === "node") {
    const node = patch?.nodes.find((n) => n.id === action.node);
    if (!node) return t("live.action.missingGearText");
    return action.param
      ? t("live.action.loopText", { number: action.param.replace("loop", "") })
      : t("live.action.gearPowerText", { name: gearName(catalog, node.kind) });
  }
  return COMMON_ACTIONS.find((a) => a.action.do === action.do)?.label ?? action.do;
}

/** 開いているパッチでの割り当て（パッチごとの上書きが先） */
export function resolveAction(live: Live, sw: FootSwitch, press: Press): SwitchAction {
  return patchOf(live)?.assigns[sw.id]?.[press] ?? sw[press];
}
