import type {
  Catalog,
  FootSwitch,
  Live,
  PatchInfo,
  Press,
  Scene,
  SceneColor,
  Song,
  SwitchAction,
  Trigger,
} from "./api";
import { getGearDisplayName } from "./gearLooks";

export const SCENE_COLORS: { id: SceneColor; label: string }[] = [
  { id: "blue", label: "青" },
  { id: "green", label: "緑" },
  { id: "orange", label: "オレンジ" },
  { id: "red", label: "赤" },
  { id: "gray", label: "グレー" },
];

/** シーンの色を `--scene-color` に入れるクラス */
export const sceneColorClass = (color: SceneColor | undefined) => `scene-color-${color ?? "gray"}`;

export const patchOf = (live: Live, id = live.position.patch): PatchInfo | undefined =>
  live.patches.find((p) => p.id === id);

export const songOf = (live: Live): Song | undefined =>
  live.songs.find((s) => s.id === live.position.song);

export const currentScene = (live: Live): Scene | undefined =>
  patchOf(live)?.scenes.find((s) => s.id === live.position.scene);

/** 一列の表示の下に並べるもの。曲を開いていれば流れ、開いていなければシーン */
export interface Step {
  key: string;
  scene: Scene;
  current: boolean;
  next: boolean;
}

export function stepsOf(live: Live): Step[] {
  const { position } = live;
  const scenes = patchOf(live)?.scenes ?? [];
  const song = songOf(live);
  if (song && song.flow.length > 0) {
    return song.flow.flatMap((id, i) => {
      const scene = scenes.find((s) => s.id === id);
      if (!scene) return [];
      return [{
        key: `${i}:${id}`,
        scene,
        // 流れに無いシーンへ寄り道している間は、流れのどこも「今」にしない
        current: i === position.step && id === position.scene,
        next: i === position.step + 1,
      }];
    });
  }
  const at = scenes.findIndex((s) => s.id === position.scene);
  return scenes.map((scene, i) => ({
    key: scene.id,
    scene,
    current: i === at,
    next: i === at + 1,
  }));
}

const TRIGGER_NAMES = { cc: "CC", pc: "PC", note: "ノート" };
export const triggerLabel = (t: Trigger) => `${TRIGGER_NAMES[t.kind]} ${t.number}`;

/** 全パッチで使える機能 */
export const COMMON_ACTIONS: { action: SwitchAction; label: string }[] = [
  { action: { do: "none" }, label: "なし" },
  { action: { do: "prev_scene" }, label: "前のシーン" },
  { action: { do: "next_scene" }, label: "次のシーン" },
  { action: { do: "prev_song" }, label: "前の曲" },
  { action: { do: "next_song" }, label: "次の曲" },
  { action: { do: "boost" }, label: "ブースト（+3 dB）" },
  { action: { do: "tap" }, label: "タップテンポ" },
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
    return patch?.scenes.find((s) => s.id === action.scene)?.name ?? "（無いシーン）";
  }
  if (action.do === "node") {
    const node = patch?.nodes.find((n) => n.id === action.node);
    if (!node) return "（無い機材）";
    return action.param
      ? `ループ ${action.param.replace("loop", "")}`
      : `${gearName(catalog, node.kind)} ON/OFF`;
  }
  return COMMON_ACTIONS.find((a) => a.action.do === action.do)?.label ?? action.do;
}

/** 開いているパッチでの割り当て（パッチごとの上書きが先） */
export function resolveAction(live: Live, sw: FootSwitch, press: Press): SwitchAction {
  return patchOf(live)?.assigns[sw.id]?.[press] ?? sw[press];
}
