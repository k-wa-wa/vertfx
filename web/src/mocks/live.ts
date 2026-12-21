import type { Live, LiveOp } from "../api";

let nextId = 100;
const newId = (prefix: string) => `${prefix}${nextId++}`;

function move<T>(list: T[], from: number, to: number): T[] {
  if (from < 0 || from >= list.length || to < 0 || to >= list.length) return list;
  const next = [...list];
  const [item] = next.splice(from, 1);
  next.splice(to, 0, item);
  return next;
}

/**
 * Storybook で触ったときに画面が応えるよう、サーバーの操作（src/control/live.rs）を手元でまねる。
 * 位置の細かい決まり（曲を戻すと元のシーン・長押しの取り消し）はまねない
 */
export function applyLiveOp(live: Live, op: LiveOp): Live {
  const { position: pos } = live;
  const patchOfScene = (scene: string) => live.patches.find((p) => p.scenes.some((s) => s.id === scene));
  switch (op.op) {
    case "goto_patch": {
      const p = live.patches.find((x) => x.id === op.patch);
      return p ? { ...live, position: { patch: p.id, scene: p.scenes[0].id, song: null, step: 0 } } : live;
    }
    case "goto_scene": {
      const p = patchOfScene(op.scene);
      if (!p) return live;
      return p.id === pos.patch
        ? { ...live, position: { ...pos, scene: op.scene } }
        : { ...live, position: { patch: p.id, scene: op.scene, song: null, step: 0 } };
    }
    case "goto_song":
    case "goto_step": {
      const id = op.op === "goto_song" ? op.song : pos.song;
      const step = op.op === "goto_step" ? op.step : 0;
      const song = live.songs.find((s) => s.id === id);
      const patch = live.patches.find((p) => p.id === song?.patch);
      if (!song || !patch) return live;
      const scene = song.flow[step] ?? patch.scenes[0].id;
      return { ...live, position: { patch: patch.id, scene, song: song.id, step } };
    }
    case "close_song":
      return { ...live, position: { ...pos, song: null, step: 0 } };
    case "patch_rename":
      return {
        ...live,
        patches: live.patches.map((p) => (p.id === op.id ? { ...p, name: op.name } : p)),
      };
    case "scene_add":
      return {
        ...live,
        patches: live.patches.map((p) =>
          p.id === op.patch
            ? {
                ...p,
                scenes: [
                  ...p.scenes,
                  { id: newId("s"), name: `シーン ${p.scenes.length + 1}`, color: "gray" },
                ],
              }
            : p,
        ),
      };
    case "scene_update":
      return {
        ...live,
        patches: live.patches.map((p) => ({
          ...p,
          scenes: p.scenes.map((s) =>
            s.id === op.id
              ? { ...s, ...(op.name ? { name: op.name } : {}), ...(op.color ? { color: op.color } : {}) }
              : s,
          ),
        })),
      };
    case "scene_move":
      return {
        ...live,
        patches: live.patches.map((p) =>
          p.scenes.some((s) => s.id === op.id)
            ? { ...p, scenes: move(p.scenes, p.scenes.findIndex((s) => s.id === op.id), op.to) }
            : p,
        ),
      };
    case "scene_remove": {
      const p = patchOfScene(op.id);
      if (!p || p.scenes.length === 1) return live;
      const rest = p.scenes.filter((s) => s.id !== op.id);
      return {
        ...live,
        patches: live.patches.map((x) => (x.id === p.id ? { ...x, scenes: rest } : x)),
        songs: live.songs.map((s) => ({ ...s, flow: s.flow.filter((f) => f !== op.id) })),
        position: pos.scene === op.id ? { ...pos, scene: rest[0].id } : pos,
      };
    }
    case "song_add": {
      const patch = live.patches.find((p) => p.id === op.patch);
      if (!patch) return live;
      const flow = patch.scenes.map((s) => s.id);
      return { ...live, songs: [...live.songs, { id: newId("g"), name: op.name, patch: op.patch, flow }] };
    }
    case "song_update":
      return {
        ...live,
        songs: live.songs.map((s) => {
          if (s.id !== op.id) return s;
          const patch = op.patch ? live.patches.find((p) => p.id === op.patch) : undefined;
          return {
            ...s,
            ...(op.name ? { name: op.name } : {}),
            ...(patch ? { patch: patch.id, flow: patch.scenes.map((x) => x.id) } : {}),
          };
        }),
      };
    case "song_move":
      return { ...live, songs: move(live.songs, live.songs.findIndex((s) => s.id === op.id), op.to) };
    case "song_remove":
      return {
        ...live,
        songs: live.songs.filter((s) => s.id !== op.id),
        position: pos.song === op.id ? { ...pos, song: null, step: 0 } : pos,
      };
    case "flow_add":
      return {
        ...live,
        songs: live.songs.map((s) => (s.id === op.song ? { ...s, flow: [...s.flow, op.scene] } : s)),
      };
    case "flow_move":
      return {
        ...live,
        songs: live.songs.map((s) => (s.id === op.song ? { ...s, flow: move(s.flow, op.from, op.to) } : s)),
      };
    case "flow_remove":
      return {
        ...live,
        songs: live.songs.map((s) =>
          s.id === op.song ? { ...s, flow: s.flow.filter((_, i) => i !== op.at) } : s,
        ),
      };
    case "switch_assign":
      if (op.patch) {
        return {
          ...live,
          patches: live.patches.map((p) =>
            p.id === op.patch
              ? { ...p, assigns: { ...p.assigns, [op.id]: { ...p.assigns[op.id], [op.press]: op.action } } }
              : p,
          ),
        };
      }
      return {
        ...live,
        switches: live.switches.map((w) =>
          w.id === op.id ? { ...w, [op.press]: op.action ?? { do: "none" } } : w,
        ),
      };
    case "switch_remove":
      return { ...live, switches: live.switches.filter((w) => w.id !== op.id) };
    case "learn":
      return { ...live, learning: op.on };
    default:
      return live;
  }
}
