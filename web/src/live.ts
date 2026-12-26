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

export const PRESSES: Press[] = ["short", "double", "long"];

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

/** 秒数を M:SS 形式に整形する */
export function formatSec(sec: number): string {
  const s = Math.max(0, Math.floor(sec));
  const m = Math.floor(s / 60);
  const rem = s % 60;
  return `${m}:${String(rem).padStart(2, "0")}`;
}

/** 1 始まりの番号 */
export const formatNumber = (index: number): string => String(index + 1);

/** 今のパッチの番号（セットリストを開いていればその中の位置、開いていなければパッチ一覧の順） */
export function patchPositionOf(live: Live): {
  number: string;
  index: number;
  setlist: Setlist | undefined;
} {
  const setlist = setlistOf(live);
  if (setlist) {
    return { number: formatNumber(live.position.at), index: live.position.at, setlist };
  }
  const index = Math.max(
    0,
    live.patches.findIndex((p) => p.id === live.position.patch),
  );
  return { number: formatNumber(index), index, setlist: undefined };
}

/** 長押しで次に進むパッチとその番号（セットリストを開いていればその順、開いていなければパッチの一覧の順。サーバーの step_patch と同じ） */
export function nextPatchEntryOf(live: Live): { patch: PatchInfo; number: string } | undefined {
  const setlist = setlistOf(live);
  if (setlist) {
    const at = live.position.at + 1;
    const id = setlist.patches[at];
    const patch = id ? patchOf(live, id) : undefined;
    return patch ? { patch, number: formatNumber(at) } : undefined;
  }
  const i = live.patches.findIndex((p) => p.id === live.position.patch);
  if (i < 0 || !live.patches[i + 1]) return undefined;
  return { patch: live.patches[i + 1], number: formatNumber(i + 1) };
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

/** 通常の操作（全パッチで使える） */
export const COMMON_ACTIONS: { action: SwitchAction; label: string }[] = [
  { action: { do: "none" }, label: t("live.action.noneLabel") },
  { action: { do: "prev_scene" }, label: t("live.action.prevSceneLabel") },
  { action: { do: "next_scene" }, label: t("live.action.nextSceneLabel") },
  { action: { do: "prev_patch" }, label: t("live.action.prevPatchLabel") },
  { action: { do: "next_patch" }, label: t("live.action.nextPatchLabel") },
  { action: { do: "boost" }, label: t("live.action.boostLabel") },
  { action: { do: "tap" }, label: t("live.action.tapLabel") },
  { action: { do: "tuner" }, label: t("live.action.tunerLabel") },
  { action: { do: "looper" }, label: t("live.action.looperEnterLabel") },
];

/** 番号指定で選べるトラック番号（UI の一覧候補。同じ番号を複数ボタンに置いてよい） */
export const LOOPER_TRACK_NUMBERS = [1, 2, 3, 4];

/** ルーパーの操作一覧（グループ別） */
export const LOOPER_ACTION_GROUPS: {
  label: string;
  actions: { action: SwitchAction; label: string }[];
}[] = [
  {
    label: t("looper.group.recordLabel"),
    actions: [
      { action: { do: "looper_rec" }, label: t("live.action.looperRecLabel") },
      { action: { do: "looper_overdub" }, label: t("live.action.looperOverdubLabel") },
      ...LOOPER_TRACK_NUMBERS.map((track) => ({
        action: { do: "looper_track_rec" as const, track },
        label: t("live.action.looperTrackRecText", { number: String(track) }),
      })),
    ],
  },
  {
    label: t("looper.group.playbackLabel"),
    actions: [
      { action: { do: "looper_play_stop" }, label: t("live.action.looperPlayStopLabel") },
      { action: { do: "looper_mute" }, label: t("live.action.looperMuteLabel") },
      ...LOOPER_TRACK_NUMBERS.map((track) => ({
        action: { do: "looper_track_mute" as const, track },
        label: t("live.action.looperTrackMuteText", { number: String(track) }),
      })),
    ],
  },
  {
    label: t("looper.group.selectLabel"),
    actions: [
      { action: { do: "looper_next_track" }, label: t("live.action.looperNextTrackLabel") },
      { action: { do: "looper_prev_track" }, label: t("live.action.looperPrevTrackLabel") },
    ],
  },
  {
    label: t("looper.group.clearLabel"),
    actions: [
      { action: { do: "looper_undo" }, label: t("live.action.looperUndoLabel") },
      { action: { do: "looper_clear_track" }, label: t("live.action.looperClearTrackLabel") },
      { action: { do: "looper_clear_all" }, label: t("live.action.looperClearAllLabel") },
    ],
  },
  {
    label: t("looper.group.modeLabel"),
    actions: [{ action: { do: "looper_exit" }, label: t("live.action.looperExitLabel") }],
  },
];

export const LOOPER_ACTIONS_FLAT: { action: SwitchAction; label: string }[] =
  LOOPER_ACTION_GROUPS.flatMap((g) => g.actions);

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
  if (action.do === "looper_track_rec") {
    return t("live.action.looperTrackRecText", { number: String(action.track) });
  }
  if (action.do === "looper_track_mute") {
    return t("live.action.looperTrackMuteText", { number: String(action.track) });
  }
  return (
    COMMON_ACTIONS.find((a) => a.action.do === action.do)?.label ??
    LOOPER_ACTIONS_FLAT.find((a) => a.action.do === action.do)?.label ??
    action.do
  );
}

/** 開いているパッチでの割り当て（パッチごとの上書きが先） */
export function resolveAction(
  live: Live,
  sw: FootSwitch,
  press: Press,
  looperMode = live.looper_mode,
): SwitchAction {
  const assign = patchOf(live)?.assigns[sw.id];
  if (looperMode) {
    return assign?.looper?.[press] ?? sw.looper?.[press] ?? { do: "none" };
  }
  return assign?.[press] ?? sw[press] ?? { do: "none" };
}

/** ルーパー中の割り当てに「抜ける」がどこか 1 つでもあるか（離さない機器の長押しは除く） */
export function hasLooperExit(live: Live, patch?: PatchInfo): boolean {
  return live.switches.some((sw) =>
    PRESSES.some((press) => {
      if (press === "long" && !sw.releases) return false;
      const action = patch
        ? (patch.assigns[sw.id]?.looper?.[press] ?? sw.looper?.[press])
        : sw.looper?.[press];
      return action?.do === "looper_exit";
    }),
  );
}
