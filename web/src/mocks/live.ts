import type { Live, LiveOp, PatchInfo, Setlist } from "../api";

let nextId = 100;
const newId = (prefix: string) => `${prefix}${nextId++}`;

function move<T>(list: T[], from: number, to: number): T[] {
  if (from < 0 || from >= list.length || to < 0 || to >= list.length) return list;
  const next = [...list];
  const [item] = next.splice(from, 1);
  next.splice(to, 0, item);
  return next;
}

/** 今のパッチの保存した姿（下書きがあるときだけ）。Live には載らないので、次の Live へ持ち越す */
const savedOf = new WeakMap<Live, PatchInfo>();

const replace = (live: Live, patch: PatchInfo): Live => ({
  ...live,
  patches: live.patches.map((p) => (p.id === patch.id ? patch : p)),
});

/**
 * Storybook で触ったときに画面が応えるよう、サーバーの操作（src/control/live.rs）を手元でまねる。
 * 位置の細かい決まり（パッチを戻すと元のシーン・長押しの取り消し）はまねない。
 * 下書きは、シーンと割り当ての操作で始まり、保存か別のパッチへ移ると終わる（つまみは擬似サーバーを通らない）。
 * 別のパッチへ移るときは保存した姿に戻す
 */
export function applyLiveOp(live: Live, op: LiveOp): Live {
  const here = live.patches.find((p) => p.id === live.position.patch);
  // 下書きのまま渡された見本は、今の姿を保存した姿とみなす
  const saved = live.draft ? (savedOf.get(live) ?? here) : undefined;
  const keep = (next: Live, s: PatchInfo | undefined): Live => {
    if (next.draft && s) savedOf.set(next, s);
    return next;
  };

  if (op.op === "patch_save") {
    // 画面で開いていたパッチにだけ効く
    if (!here || op.patch !== here.id) return live;
    return saved ? { ...live, draft: false } : live;
  }

  const inHere = (scene: string) => Boolean(here?.scenes.some((s) => s.id === scene));
  const edits =
    (op.op === "scene_add" && op.patch === here?.id) ||
    ((op.op === "scene_update" || op.op === "scene_move" || op.op === "scene_remove") && inHere(op.id)) ||
    op.op === "scene_spread" ||
    (op.op === "switch_assign" && op.patch === here?.id);
  // 下書きのあるパッチの複製は、保存した姿から作る
  const copiesDraft = op.op === "patch_add" && saved && here && op.from === here.id;
  const next = copiesDraft ? replace(apply(replace(live, saved), op), here) : apply(live, op);
  // 名前とスイッチの削除は、保存した姿にも入れる（下書きにしない）
  let kept = saved;
  if (kept && op.op === "patch_rename" && op.id === kept.id) kept = { ...kept, name: op.name };
  if (kept && op.op === "switch_remove") {
    const { [op.id]: _, ...assignsLeft } = kept.assigns;
    kept = { ...kept, assigns: assignsLeft };
  }
  if (next.position.patch !== live.position.patch) {
    if (!kept) return { ...next, draft: false };
    // 保存せずに移ると下書きを捨てる
    return { ...replace(next, kept), draft: false };
  }
  if (edits) return keep({ ...next, draft: true }, kept ?? here);
  return keep(next, kept);
}

function apply(live: Live, op: LiveOp): Live {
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
        ? { ...from, id, name: op.name, scenes: from.scenes.map((s) => ({ ...s, id: newId("s") })) }
        : { id, name: op.name, scenes: [blank], nodes: [], assigns: {} };
      const next: Live = {
        ...live,
        patches: [...live.patches, patch],
        setlists: setlists((l) => (l.id === op.setlist ? { ...l, patches: [...l.patches, id] } : l)),
      };
      return next;
    }
    case "patch_rename":
      return {
        ...live,
        patches: live.patches.map((p) => (p.id === op.id ? { ...p, name: op.name } : p)),
      };
    case "patch_remove": {
      const i = live.patches.findIndex((p) => p.id === op.id);
      if (i < 0 || live.patches.length === 1) return live;
      // サーバー（src/control/live.rs）と同じく、1 つ前（先頭を消したときは次）へ移る
      const nearId = live.patches[i === 0 ? 1 : i - 1].id;
      const rest = live.patches.filter((p) => p.id !== op.id);
      const next = {
        ...live,
        patches: rest,
        setlists: setlists((l) => ({ ...l, patches: l.patches.filter((p) => p !== op.id) })),
      };
      return pos.patch === op.id ? applyLiveOp(next, { op: "goto_patch", patch: nearId }) : next;
    }
    case "scene_add": {
      const id = newId("s");
      return {
        ...live,
        position: pos.patch === op.patch ? { ...pos, scene: id } : pos,
        patches: live.patches.map((p) =>
          p.id === op.patch
            ? {
                ...p,
                scenes: [
                  ...p.scenes,
                  { id, name: `シーン ${p.scenes.length + 1}`, color: "gray" },
                ],
              }
            : p,
        ),
      };
    }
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
    case "tuner":
      return { ...live, tuner: op.open };
    case "looper_mode":
      return { ...live, looper_mode: op.on };
    // 見本は、今のパッチを並べたセットリスト 1 つで代える（本物はパッチ 4 つとセットリスト 2 つ）
    case "sample_add":
      if (live.samples) return live;
      return {
        ...live,
        samples: true,
        setlists: [
          ...live.setlists,
          { id: newId("l"), name: "見本", patches: [live.position.patch], sample: true },
        ],
      };
    case "sample_remove": {
      const removed = live.setlists.find((l) => l.sample && l.id === pos.setlist);
      return {
        ...live,
        samples: false,
        setlists: live.setlists.filter((l) => !l.sample),
        position: removed ? { ...pos, setlist: null, at: 0 } : pos,
      };
    }
    default:
      return live;
  }
}
