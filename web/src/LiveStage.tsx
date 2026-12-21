import { t } from "./i18n/t";
import { Chip } from "@nuage/ui";
import { X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Graph, GraphNode, Live } from "./api";
import { portOf, signalEdges } from "./cableGeometry";
import { GearPreview } from "./GearBrowser";
import { Footswitches, type LiveProps } from "./MidiSettings";

export const colors: Record<string, string> = {
  blue: "var(--accent)",
  green: "var(--success)",
  orange: "var(--blocked)",
  red: "var(--warn)",
  gray: "var(--muted)",
};

export function selection(live: Live) {
  const { position, patches, songs } = live;
  const patch = patches.find((p) => p.id === position.patch)!;
  const index = songs.findIndex((s) => s.id === position.song);
  const song = songs[index];
  const scene = patch.scenes.find((s) => s.id === position.scene)!;
  const flow = song ? song.flow.map((id) => patch.scenes.find((s) => s.id === id)!) : patch.scenes;
  const step = song ? position.step : flow.indexOf(scene);
  return { patch, song, scene, flow, step, index };
}

// 同じ段の機材を縦に並べる。スイッチャーは最初の段で一度だけ表示する。
function columns(graph: Graph) {
  const edges = signalEdges(graph, graph.cables.map(c => ({
    ...c,
    from_port: portOf(c.from_port),
    to_port: portOf(c.to_port),
  })));
  const incoming = new Map<string, number>();
  const gear = new Map(graph.nodes.map((n) => [n.id + ":0", n]));
  for (const id of gear.keys()) incoming.set(id, 0);
  for (const targets of edges.values()) {
    for (const id of targets) incoming.set(id, (incoming.get(id) ?? 0) + 1);
  }
  const result: GraphNode[][] = [];
  while (incoming.size) {
    const ready = [...incoming.keys()].filter((id) => !incoming.get(id));
    if (!ready.length) break;
    const group: GraphNode[] = [];
    for (const id of ready) {
      incoming.delete(id);
      const node = gear.get(id);
      if (node && !["input", "output"].includes(node.kind)) group.push(node);
      for (const target of edges.get(id) ?? []) incoming.set(target, incoming.get(target)! - 1);
    }
    if (group.length) result.push(group.sort((a, b) => a.y - b.y));
  }
  return result;
}

function Signal({ graph, catalog }: LiveProps) {
  const ref = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ w: 0, h: 0 });
  useLayoutEffect(() => {
    const observer = new ResizeObserver(([entry]) =>
      setSize({ w: entry.contentRect.width, h: entry.contentRect.height }),
    );
    observer.observe(ref.current!);
    return () => observer.disconnect();
  }, []);
  const stages = columns(graph);
  const rows = Math.max(1, ...stages.map((s) => s.length));
  const w = Math.min(160, size.w / Math.max(1, stages.length));
  const h = Math.min(170, size.h / rows);
  return (
    <div ref={ref} className="live-signal" inert>
      {stages.map((group, i) => (
        <div key={i} className="live-column" style={{ width: w }}>
          {group.map((n) => {
            const product = catalog.products.find((p) => p.id === n.kind);
            return (
              <div key={n.id} className="live-gear" style={{ height: h }}>
                {product ? (
                  <GearPreview
                    product={product}
                    node={n}
                    stageW={w * 0.86}
                    stageH={h * 0.9}
                    align="center"
                  />
                ) : (
                  n.kind
                )}
              </div>
            );
          })}
        </div>
      ))}
    </div>
  );
}

export function LiveStage({ props, close }: { props: LiveProps; close: () => void }) {
  const { live, edit } = props;
  const { patch, scene, song, flow, index, step } = selection(live);
  const next = flow[step + 1];
  const timer = useRef<number | undefined>(undefined);
  const cancel = () => clearTimeout(timer.current);
  useEffect(() => cancel, []);
  const current = useRef<HTMLButtonElement>(null);
  const stage = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    // showModal で背面を inert にし、閉じるときに元のフォーカスへ戻す。
    const dialog = stage.current!;
    dialog.showModal();
    current.current?.focus({ preventScroll: true });
    return () => dialog.close();
  }, []);
  useLayoutEffect(() => {
    current.current?.scrollIntoView({ block: "nearest", inline: "center", behavior: "instant" });
  }, [step, song?.id, patch.id]);
  return (
    <dialog
      ref={stage}
      closedby="none"
      onCancel={(event) => event.preventDefault()}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          return;
        }
        if (event.key !== "Tab") return;
        const buttons = event.currentTarget.querySelectorAll<HTMLButtonElement>("button:not([disabled]):not([inert] *)");
        const first = buttons[0];
        const last = buttons[buttons.length - 1];
        if (event.target === (event.shiftKey ? first : last)) {
          event.preventDefault();
          (event.shiftKey ? last : first).focus();
        }
      }}
      className="settings-overlay live-stage"
      role="dialog"
      aria-modal="true"
      aria-label={t("live.stageLabel")}
    >
      {live.save_failed && <div role="alert">{t("live.saveFailedText")}</div>}
      <div className="live-top">
        <div className="live-title">
          <small>
            {song
              ? String(index + 1).padStart(2, "0") + " / " + live.songs.length
              : t("live.patchTitle")}
          </small>
          <strong>{song?.name ?? patch.name}</strong>
        </div>
        {live.boost && <Chip tone="accent">{t("live.boostValueText")}</Chip>}
        <button
          className="live-close nui-pressable"
          aria-label={t("live.closeHoldLabel")}
          onContextMenu={(e) => e.preventDefault()}
          onPointerDown={(e) => {
            e.currentTarget.setPointerCapture(e.pointerId);
            cancel();
            timer.current = window.setTimeout(close, 600);
          }}
          onLostPointerCapture={cancel}
          onPointerCancel={cancel}
          onKeyDown={(e) => {
            if (!e.repeat && (e.key === "Enter" || e.key === " "))
              timer.current = window.setTimeout(close, 600);
          }}
          onKeyUp={cancel}
          onBlur={cancel}
        >
          <X size={18} />
          {t("live.closeHoldLabel")}
        </button>
      </div>
      <div className="live-main">
        <div className="live-now" style={{ borderColor: colors[scene.color] }}>
          <small>
            {song ? patch.name + "　" : ""}
            {step + 1} / {flow.length}
          </small>
          <strong
            style={{
              fontSize: "min(21dvh, " + Math.min(42, 98 / Math.max(1, [...scene.name].length)) + "cqw)",
            }}
          >
            {scene.name}
          </strong>
        </div>
        <div className="live-next">
          <div>
            <small>{t("live.nextSceneLabel")}</small>
            <b>{next?.name ?? "—"}</b>
          </div>
          <div>
            <small>{t("live.nextSongLabel")}</small>
            <b>{live.songs[index + 1]?.name ?? "—"}</b>
          </div>
        </div>
      </div>
      <div className="live-flow">
        {flow.map((s, i) => (
          <button
            key={i}
            ref={i === step ? current : null}
            aria-current={i === step ? "step" : undefined}
            style={{ borderBottomColor: colors[s.color] }}
            className="nui-pressable"
            onClick={() =>
              edit(song ? { op: "step", song: song.id, index: i } : { op: "select_scene", id: s.id })
            }
          >
            <small>{i + 1}</small>
            {s.name}
          </button>
        ))}
      </div>
      <Signal {...props} />
      <Footswitches props={props} initial />
    </dialog>
  );
}
