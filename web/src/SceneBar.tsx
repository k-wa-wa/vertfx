import { IconButton, usePrefersReducedMotion } from "@nuage/ui";
import { List, Plus } from "lucide-react";
import { useEffect, useRef, type ReactNode } from "react";
import type { Live, LiveOp } from "./api";
import { useT } from "./i18n/t";
import { patchOf, sceneColorClass } from "./live";
import { useLongPress } from "./useLongPress";
import "./live.css";

function SceneButton({
  name,
  color,
  current,
  onSelect,
  onEdit,
}: {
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
        className={`scene-button nui-pressable ${color} ${current ? "is-current" : ""}`}
        aria-current={current ? "step" : undefined}
        onClick={onSelect}
      >
        <span className="scene-button-name">{name}</span>
      </button>
    </div>
  );
}

/**
 * 画面の下のバー。左に開いているパッチのシーン、右にそのパッチを編集する道具を置く。
 * 固定している間は道具を隠し、シーンを大きくする（踏むのは足元スイッチ）
 */
export function SceneBar({
  live,
  locked,
  tools,
  onOp,
  onEditScene,
  onOpenList,
}: {
  live: Live;
  locked: boolean;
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
    list.scrollTo({
      left: cur.offsetLeft - (list.clientWidth - cur.offsetWidth) / 2,
      behavior: reducedMotion ? "auto" : "smooth",
    });
  }, [patch, scene, scenes.length, reducedMotion]);

  return (
    <div className={`scene-bar ${locked ? "is-locked" : ""}`}>
      <div
        className="scene-row"
        ref={listRef}
        inert={locked}
        role="group"
        aria-label={t("sceneBar.scenesAriaLabel")}
      >
        {scenes.map((s, i) => (
          <SceneButton
            key={s.id}
            name={s.name}
            color={sceneColorClass(s.color)}
            current={i === at}
            onSelect={() => onOp({ op: "goto_scene", scene: s.id })}
            onEdit={() => onEditScene(s.id)}
          />
        ))}
      </div>
      {!locked && (
        <div className="scene-bar-tools">
          <IconButton
            label={t("sceneBar.listAriaLabel")}
            icon={<List size={22} aria-hidden="true" />}
            onClick={onOpenList}
          />
          <IconButton
            label={t("sceneBar.addSceneAriaLabel")}
            icon={<Plus size={22} aria-hidden="true" />}
            onClick={() => onOp({ op: "scene_add", patch })}
          />
          {tools && <span className="scene-bar-divider" aria-hidden="true" />}
          {tools}
        </div>
      )}
    </div>
  );
}
