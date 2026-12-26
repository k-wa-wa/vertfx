import { IconButton, usePrefersReducedMotion } from "@nuage/ui";
import { ListMusic } from "lucide-react";
import { useEffect, useRef, type ReactNode } from "react";
import type { Live, LiveOp } from "./api";
import { useT } from "./i18n/t";
import { formatNumber, nextPatchEntryOf, patchOf, patchPositionOf, sceneColorClass } from "./live";
import { useLongPress } from "./useLongPress";
import "./live.css";

function SceneButton({
  index,
  name,
  color,
  current,
  onSelect,
  onEdit,
}: {
  index: number;
  name: string;
  color: string;
  current: boolean;
  onSelect: () => void;
  onEdit: () => void;
}) {
  const longPress = useLongPress(onEdit);
  return (
    <div className="scene-slot" data-current={current} {...longPress}>
      <button
        type="button"
        className={`scene-button scene-tile nui-pressable ${color} ${current ? "is-current" : ""}`}
        aria-current={current ? "step" : undefined}
        onClick={onSelect}
      >
        <span className="scene-tile-number">{formatNumber(index)}</span>
        <span className="scene-tile-name">{name}</span>
      </button>
    </div>
  );
}

/**
 * 画面の下のバー。左に開いているパッチのシーンをタイルで等幅に並べ、右にそのパッチを編集する道具を置く。
 * 演奏中（固定時）は Stage がシーンのタイルを全画面で出すため、このバーは描かない
 */
export function SceneBar({
  live,
  tools,
  onOp,
  onEditScene,
  onOpenList,
}: {
  live: Live;
  /** 編集の道具（配線の表示のときだけ渡す） */
  tools?: ReactNode;
  onOp: (op: LiveOp) => void;
  onEditScene: (id: string) => void;
  /** シーンを一覧で見る・編集する */
  onOpenList: () => void;
}) {
  const t = useT();
  const reducedMotion = usePrefersReducedMotion();
  const listRef = useRef<HTMLDivElement | null>(null);
  const scenes = patchOf(live)?.scenes ?? [];
  const at = scenes.findIndex((s) => s.id === live.position.scene);

  // 踏んで進めたときも、今のシーンがいつも見えるようにする
  const { patch, scene } = live.position;
  useEffect(() => {
    const list = listRef.current;
    const cur = list?.querySelector<HTMLElement>('[data-current="true"]');
    if (!list || !cur) return;
    const center = (behavior: ScrollBehavior) => {
      list.scrollTo({
        left: cur.offsetLeft - (list.clientWidth - cur.offsetWidth) / 2,
        behavior,
      });
    };
    center(reducedMotion ? "auto" : "smooth");
    // 端末を回して表示幅が変わったときも、選択中のシーンを見失わないようにする
    let width = list.clientWidth;
    const resize = new ResizeObserver(() => {
      if (width === list.clientWidth) return;
      width = list.clientWidth;
      center("auto");
    });
    resize.observe(list);
    return () => resize.disconnect();
  }, [patch, scene, at, scenes.length, reducedMotion]);

  return (
    <div className="scene-bar">
      <div
        className="scene-row"
        ref={listRef}
        role="group"
        aria-label={t("sceneBar.scenesAriaLabel")}
      >
        {scenes.map((s, i) => (
          <SceneButton
            key={s.id}
            index={i}
            name={s.name}
            color={sceneColorClass(s.color)}
            current={i === at}
            onSelect={() => onOp({ op: "goto_scene", scene: s.id })}
            onEdit={() => onEditScene(s.id)}
          />
        ))}
      </div>
      <div className="scene-bar-tools">
        <IconButton
          label={t("sceneBar.listAriaLabel")}
          icon={<ListMusic size={22} aria-hidden="true" />}
          onClick={onOpenList}
        />
        {tools && <span className="scene-bar-divider" aria-hidden="true" />}
        {tools}
      </div>
    </div>
  );
}

/** 固定中の演奏画面。上にパッチ番号と名前、中央いっぱいにシーンのタイル、下に次のパッチを出す */
export function Stage({ live }: { live: Live }) {
  const t = useT();
  const reducedMotion = usePrefersReducedMotion();
  const gridRef = useRef<HTMLDivElement | null>(null);
  const patch = patchOf(live);
  const { number: patchNumber, setlist } = patchPositionOf(live);
  const next = nextPatchEntryOf(live);
  const scenes = patch?.scenes ?? [];
  const index = scenes.findIndex((s) => s.id === live.position.scene);
  const current = scenes[index];

  // 足元の踏みで位置が動いたとき、および画面の寸法が変わったときに、今のシーンのタイルが見える位置へ寄せる
  const { patch: patchId, scene: sceneId } = live.position;
  useEffect(() => {
    const grid = gridRef.current;
    const cur = grid?.querySelector<HTMLElement>('[data-current="true"]');
    if (!grid || !cur) return;
    const scrollToCurrent = (behavior: ScrollBehavior) => {
      cur.scrollIntoView({
        block: "nearest",
        inline: "nearest",
        behavior,
      });
    };
    scrollToCurrent(reducedMotion ? "auto" : "smooth");
    let width = grid.clientWidth;
    let height = grid.clientHeight;
    const resize = new ResizeObserver(() => {
      if (width === grid.clientWidth && height === grid.clientHeight) return;
      width = grid.clientWidth;
      height = grid.clientHeight;
      scrollToCurrent("auto");
    });
    resize.observe(grid);
    return () => resize.disconnect();
  }, [patchId, sceneId, index, scenes.length, reducedMotion]);

  if (!patch || !current) return null;

  const layout =
    scenes.length === 1
      ? "1"
      : scenes.length === 2
        ? "2"
        : scenes.length === 3
          ? "3"
          : scenes.length === 4
            ? "4"
            : scenes.length <= 6
              ? "6"
              : "many";

  return (
    <section className={`stage ${sceneColorClass(current.color)}`}>
      <span className="stage-sr-only" aria-live="polite">
        {`${patchNumber} ${patch.name} / ${t("sceneBar.scenesAriaLabel")} ${formatNumber(index)} ${current.name}`}
      </span>
      <div className="stage-song">
        {setlist && <span className="stage-setlist">{setlist.name}</span>}
        <strong className="stage-patch-heading" data-draft={live.draft ? "true" : undefined}>
          <span className="patch-number">{patchNumber}</span>
          <span className="stage-patch-name">{patch.name}</span>
        </strong>
      </div>
      <div
        className="stage-grid nui-scroll"
        ref={gridRef}
        data-layout={layout}
        role="group"
        aria-label={t("sceneBar.scenesAriaLabel")}
      >
        {scenes.map((s, i) => (
          <div
            key={s.id}
            className={`stage-tile scene-tile ${sceneColorClass(s.color)} ${i === index ? "is-current" : ""}`}
            data-current={i === index}
            aria-current={i === index ? "step" : undefined}
          >
            <span className="scene-tile-number">{formatNumber(i)}</span>
            <span className="scene-tile-name">{s.name}</span>
          </div>
        ))}
      </div>
      <div className="stage-next">
        <span className="stage-next-label">{t("stage.nextPatchLabel")}</span>
        <strong className="stage-next-name">
          {next ? (
            <>
              <span className="patch-number">{next.number}</span>
              <span>{next.patch.name}</span>
            </>
          ) : (
            t("stage.lastPatchText")
          )}
        </strong>
      </div>
    </section>
  );
}
