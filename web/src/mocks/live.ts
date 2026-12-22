import type { Live, LiveOp, Setlist } from "../api";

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
 * 位置の細かい決まり（パッチを戻すと元のシーン・長押しの取り消し）はまねない
 */
export function applyLiveOp(live: Live, op: LiveOp): Live {
  const { position: pos } = live;
  const patchOfScene = (scene: string) => live.patches.find((p) => p.scenes.some((s) => s.id === scene));
  const firstScene = (patch: string, setlist: string | null = null, at = 0): Live => {
    const p = live.patches.find((x) => x.id === patch);
    return p ? { ...live, position: { patch: p.id, scene: p.scenes[0].id, setlist, at } } : live;
  };
  const setlists = (f: (l: Setlist) => Setlist) => live.setlists.map(f);
  switch (op.op) {
    case "goto_patch":
      return firstScene(op.patch);
    case "goto_scene": {
      const p = patchOfScene(op.scene);
      if (!p) return live;
      return p.id === pos.patch
        ? { ...live, position: { ...pos, scene: op.scene } }
        : { ...live, position: { patch: p.id, scene: op.scene, setlist: null, at: 0 } };
    }
    case "goto_setlist": {
      const id = live.setlists.find((l) => l.id === op.setlist)?.patches[op.at];
      return id ? firstScene(id, op.setlist, op.at) : live;
    }
    case "patch_add": {
      const from = live.patches.find((p) => p.id === op.from);
      const id = newId("p");
      const blank = { id: newId("s"), name: "シーン 1", color: "gray" as const };
      const patch = from
        ? { ...from, id, name: op.name }
        : { id, name: op.name, scenes: [blank], nodes: [], assigns: {} };
      const next: Live = {
        ...live,
        patches: [...live.patches, patch],
        setlists: setlists((l) => (l.id === op.setlist ? { ...l, patches: [...l.patches, id] } : l)),
      };
      const at = (next.setlists.find((l) => l.id === op.setlist)?.patches.length ?? 0) - 1;
      return op.setlist
        ? applyLiveOp(next, { op: "goto_setlist", setlist: op.setlist, at })
        : applyLiveOp(next, { op: "goto_patch", patch: id });
    }
    case "patch_rename":
      return {
        ...live,
        patches: live.patches.map((p) => (p.id === op.id ? { ...p, name: op.name } : p)),
      };
    case "patch_remove": {
      const rest = live.patches.filter((p) => p.id !== op.id);
      if (rest.length === live.patches.length || rest.length === 0) return live;
      const next = {
        ...live,
        patches: rest,
        setlists: setlists((l) => ({ ...l, patches: l.patches.filter((p) => p !== op.id) })),
      };
      return pos.patch === op.id ? applyLiveOp(next, { op: "goto_patch", patch: rest[0].id }) : next;
    }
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
        position: pos.scene === op.id ? { ...pos, scene: rest[0].id } : pos,
      };
    }
    case "setlist_add":
      return { ...live, setlists: [...live.setlists, { id: newId("l"), name: op.name, patches: [] }] };
    case "setlist_rename":
      return { ...live, setlists: setlists((l) => (l.id === op.id ? { ...l, name: op.name } : l)) };
    case "setlist_remove":
      return {
        ...live,
        setlists: live.setlists.filter((l) => l.id !== op.id),
        position: pos.setlist === op.id ? { ...pos, setlist: null, at: 0 } : pos,
      };
    case "setlist_push":
      return {
        ...live,
        setlists: setlists((l) => (l.id === op.id ? { ...l, patches: [...l.patches, op.patch] } : l)),
      };
    case "setlist_move": {
      const next = {
        ...live,
        setlists: setlists((l) => (l.id === op.id ? { ...l, patches: move(l.patches, op.from, op.to) } : l)),
      };
      if (pos.setlist !== op.id) return next;
      // 開いている項目が動いても、同じ項目を指し続ける
      let at = pos.at;
      if (at === op.from) at = op.to;
      else if (op.from < at && at <= op.to) at -= 1;
      else if (op.to <= at && at < op.from) at += 1;
      return { ...next, position: { ...pos, at } };
    }
    case "setlist_drop": {
      const next = {
        ...live,
        setlists: setlists((l) =>
          l.id === op.id ? { ...l, patches: l.patches.filter((_, i) => i !== op.at) } : l,
        ),
      };
      if (pos.setlist !== op.id) return next;
      if (pos.at === op.at) return { ...next, position: { ...pos, setlist: null, at: 0 } };
      return { ...next, position: { ...pos, at: pos.at > op.at ? pos.at - 1 : pos.at } };
    }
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
