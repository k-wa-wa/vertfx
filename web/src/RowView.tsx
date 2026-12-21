import { IconButton, usePrefersReducedMotion } from "@nuage/ui";
import { Lock, LockOpen, Plus } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Catalog, Graph, GraphNode, Live, LiveOp, Product } from "./api";
import { previewRawSize } from "./GearBrowser";
import { useT } from "./i18n/t";
import { gearName, patchOf, sceneColorClass, songOf, stepsOf, currentScene } from "./live";
import { PedalTile, type PedalNodeData } from "./PedalNode";
import { CAPTION_H, layoutRow, TILE_H, type RowTile } from "./rowLayout";
import { SwitcherTile } from "./SwitcherNode";
import { useLongPress } from "./useLongPress";
import "./live.css";

/** 高さに合わせて大きさを変える範囲。これより小さくはせず、はみ出したら送る */
const MIN_SCALE = 0.6;
const MAX_SCALE = 1.35;
/** 錠を外すのに押し続ける時間 */
const UNLOCK_MS = 700;

interface Props {
  graph: Graph;
  live: Live;
  catalog: Catalog;
  selectedNodeId: string | null;
  locked: boolean;
  makeData: (node: GraphNode) => PedalNodeData;
  onPower: (node: GraphNode) => void;
  onDeselect: () => void;
  onLock: (locked: boolean) => void;
  onOp: (op: LiveOp) => void;
  onEditScene: (id: string) => void;
}

function rawSize(product: Product | undefined): { w: number; h: number } {
  return product ? previewRawSize(product) : { w: 184, h: 94 };
}

function Tile({
  tile,
  scale,
  data,
  selected,
  name,
  onPower,
}: {
  tile: RowTile;
  scale: number;
  data: PedalNodeData;
  selected: boolean;
  name: string;
  onPower: (node: GraphNode) => void;
}) {
  const t = useT();
  const { node } = tile;
  const raw = rawSize(data.product);
  const fit = Math.min(tile.w / raw.w, TILE_H / raw.h, 1) * scale;
  return (
    <div
      className={`row-tile ${tile.loose ? "is-loose" : ""}`}
      data-node={node.id}
      style={{
        left: tile.x * scale,
        top: tile.y * scale,
        width: tile.w * scale,
        height: (TILE_H + CAPTION_H) * scale,
      }}
      onClick={(e) => {
        e.stopPropagation();
        if ((e.target as Element).closest("[data-power]")) onPower(node);
      }}
    >
      <div className="row-tile-stage" style={{ height: TILE_H * scale }}>
        <div className="row-tile-scaler" style={{ transform: `translate(-50%, -50%) scale(${fit})` }}>
          {node.kind === "switcher" ? (
            <SwitcherTile data={data} selected={selected} />
          ) : (
            <PedalTile data={data} selected={selected} />
          )}
        </div>
      </div>
      <div className="row-tile-name">{tile.loose ? t("rowView.looseNameText", { name }) : name}</div>
    </div>
  );
}

/** なめらかな線の道筋 */
function wirePath(points: { x: number; y: number }[]): string {
  return points
    .map((p, i) => {
      if (i === 0) return `M ${p.x} ${p.y}`;
      const a = points[i - 1];
      const mid = (a.x + p.x) / 2;
      return `C ${mid} ${a.y} ${mid} ${p.y} ${p.x} ${p.y}`;
    })
    .join(" ");
}

function SceneButton({
  name,
  color,
  current,
  next,
  onSelect,
  onEdit,
}: {
  name: string;
  color: string;
  current: boolean;
  next: boolean;
  onSelect: () => void;
  onEdit: () => void;
}) {
  const t = useT();
  const longPress = useLongPress(onEdit);
  return (
    <div className="scene-slot" data-current={current} {...longPress}>
      <button
        type="button"
        className={`scene-button nui-pressable ${color} ${current ? "is-current" : ""} ${next ? "is-next" : ""}`}
        aria-current={current ? "step" : undefined}
        onClick={onSelect}
      >
        <span className="scene-button-mark">{current ? t("rowView.currentText") : next ? t("rowView.nextText") : "\u00a0"}</span>
        <span className="scene-button-name">{name}</span>
      </button>
    </div>
  );
}

function LockButton({ locked, onLock }: { locked: boolean; onLock: (v: boolean) => void }) {
  const t = useT();
  const [holding, setHolding] = useState(false);
  const timer = useRef<number | null>(null);
  const release = () => {
    if (timer.current !== null) window.clearTimeout(timer.current);
    timer.current = null;
    setHolding(false);
  };
  useEffect(() => release, []);
  if (!locked) {
    return (
      <IconButton
        label={t("rowView.lockAriaLabel")}
        icon={<LockOpen size={20} aria-hidden="true" />}
        onClick={() => onLock(true)}
      />
    );
  }
  const hold = () => {
    if (timer.current !== null) return;
    setHolding(true);
    timer.current = window.setTimeout(() => {
      release();
      onLock(false);
    }, UNLOCK_MS);
  };
  return (
    <button
      type="button"
      className={`row-unlock ${holding ? "is-holding" : ""}`}
      onPointerDown={hold}
      onPointerUp={release}
      onPointerLeave={release}
      onPointerCancel={release}
      onContextMenu={(e) => e.preventDefault()}
      onKeyDown={(e) => {
        if (e.key !== "Enter" && e.key !== " ") return;
        e.preventDefault();
        if (!e.repeat) hold();
      }}
      onKeyUp={release}
      onBlur={release}
    >
      <Lock size={18} aria-hidden="true" />
      {t("rowView.unlockLabel")}
    </button>
  );
}

/**
 * 機材を信号の順に同じ大きさで並べた、もう 1 つの見方。
 * 下に流れ（曲を開いていないときはシーン）を並べ、演奏中もこのまま使う
 */
export function RowView({
  graph,
  live,
  catalog,
  selectedNodeId,
  locked,
  makeData,
  onPower,
  onDeselect,
  onLock,
  onOp,
  onEditScene,
}: Props) {
  const t = useT();
  const reducedMotion = usePrefersReducedMotion();
  const areaRef = useRef<HTMLDivElement | null>(null);
  const stepsRef = useRef<HTMLDivElement | null>(null);
  const [areaH, setAreaH] = useState(0);

  useLayoutEffect(() => {
    const el = areaRef.current;
    if (!el) return;
    const update = () => setAreaH(el.clientHeight);
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const layout = useMemo(() => layoutRow(graph), [graph]);
  const scale = Math.min(MAX_SCALE, Math.max(MIN_SCALE, areaH / layout.height));

  const song = songOf(live);
  const scene = currentScene(live);
  const steps = stepsOf(live);
  const songAt = live.songs.findIndex((s) => s.id === song?.id);
  const nextSong = song ? live.songs[songAt + 1] : undefined;
  const inFlow = Boolean(song && song.flow.length > 0);

  // 踏んで進めたときも、今の位置がいつも見えるようにする
  const { patch, step, scene: sceneId } = live.position;
  useEffect(() => {
    const list = stepsRef.current;
    const at = list?.querySelector<HTMLElement>('[data-current="true"]');
    if (!list || !at) return;
    list.scrollTo({
      left: at.offsetLeft - (list.clientWidth - at.offsetWidth) / 2,
      behavior: reducedMotion ? "auto" : "smooth",
    });
  }, [patch, step, sceneId, song?.id, steps.length, reducedMotion]);

  return (
    <section className={`row-view ${locked ? "is-locked" : ""}`} aria-label={t("rowView.ariaLabel")}>
      <div className="row-head">
        <div className="row-head-text">
          <div className="row-head-song">
            {song ? song.name : (patchOf(live)?.name ?? "")}
            {song && <span className="row-head-count">{songAt + 1} / {live.songs.length}</span>}
          </div>
          <div className={`row-head-scene ${sceneColorClass(scene?.color)}`}>
            <span className="scene-dot" aria-hidden="true" />
            <span className="row-head-scene-name">{scene?.name}</span>
          </div>
          <div className="row-head-next">
            {song
              ? nextSong
                ? t("rowView.nextSongText", { name: nextSong.name })
                : t("rowView.lastSongText")
              : ""}
          </div>
        </div>
        <span className={`row-boost ${live.boost ? "on" : ""}`} aria-hidden={!live.boost}>
          BOOST
        </span>
        <LockButton locked={locked} onLock={onLock} />
      </div>

      <div
        className="row-area nui-scroll"
        ref={areaRef}
        inert={locked}
        onClick={onDeselect}
      >
        <div
          className="row-board"
          style={{ width: layout.width * scale, height: layout.height * scale }}
        >
          <svg
            className="row-wires"
            viewBox={`0 0 ${layout.width} ${layout.height}`}
            aria-hidden="true"
          >
            {layout.wires.map((w) => (
              <path key={w.id} d={wirePath(w.points)} />
            ))}
          </svg>
          {layout.tiles.map((tile) => (
            <Tile
              key={tile.node.id}
              tile={tile}
              scale={scale}
              data={makeData(tile.node)}
              selected={tile.node.id === selectedNodeId}
              name={
                tile.node.kind === "input"
                  ? t("rowView.inputText")
                  : tile.node.kind === "output"
                    ? t("rowView.outputText")
                    : gearName(catalog, tile.node.kind)
              }
              onPower={onPower}
            />
          ))}
        </div>
      </div>

      <div
        className="scene-row"
        ref={stepsRef}
        inert={locked}
        role="group"
        aria-label={inFlow ? t("rowView.flowAriaLabel") : t("rowView.scenesAriaLabel")}
      >
        {steps.map((s, i) => (
          <SceneButton
            key={s.key}
            name={s.scene.name}
            color={sceneColorClass(s.scene.color)}
            current={s.current}
            next={s.next}
            onSelect={() =>
              onOp(inFlow ? { op: "goto_step", step: i } : { op: "goto_scene", scene: s.scene.id })
            }
            onEdit={() => onEditScene(s.scene.id)}
          />
        ))}
        {!inFlow && !locked && (
          <button
            type="button"
            className="scene-button is-add nui-pressable"
            aria-label={t("rowView.addSceneAriaLabel")}
            onClick={() => onOp({ op: "scene_add", patch: live.position.patch })}
          >
            <Plus size={22} aria-hidden="true" />
          </button>
        )}
      </div>
    </section>
  );
}
