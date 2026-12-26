import { IconButton, Modal } from "@nuage/ui";
import { CopyPlus, Pencil } from "lucide-react";
import type { Live, LiveOp, PatchInfo } from "./api";
import { useT } from "./i18n/t";
import { formatNumber, patchOf, sceneColorClass } from "./live";
import { SortableList } from "./ui/SortableList";
import "./live.css";

/**
 * パッチのシーンを並べた一覧。下のバーや演奏画面と同じ番号と色のタイルで並べ、
 * 押すとそのシーンへ移り、鉛筆で名前と色を直し、「≡」で並べ替える
 */
export function SceneList({
  live,
  patch,
  onOp,
  onOpen,
  onEditScene,
}: {
  live: Live;
  patch: PatchInfo;
  onOp: (op: LiveOp) => void;
  onOpen: (id: string) => void;
  onEditScene: (id: string) => void;
}) {
  const t = useT();
  const current = patch.scenes.find((s) => s.id === live.position.scene);
  return (
    <div className="scene-list">
      <div className="section-caption">{t("sceneList.title")}</div>
      <div className="scene-list-rows" role="list">
        <SortableList
          items={patch.scenes}
          keyOf={(s) => s.id}
          handleLabel={(s) => t("sort.handleAriaLabel", { name: s.name })}
          onMove={(from, to) => onOp({ op: "scene_move", id: patch.scenes[from].id, to })}
        >
          {(s, i, sortable) => {
            const isCurrent = s.id === current?.id;
            return (
              <div
                ref={sortable.rowRef}
                className="scene-list-row nui-list-row"
                role="listitem"
                data-sorting={sortable.sorting ? "true" : undefined}
                data-lifted={sortable.lifted ? "true" : undefined}
                style={sortable.style}
              >
                {sortable.handle}
                <button
                  type="button"
                  className={`scene-list-tile scene-tile nui-pressable ${sceneColorClass(s.color)} ${isCurrent ? "is-current" : ""}`}
                  aria-current={isCurrent ? "step" : undefined}
                  aria-pressed={isCurrent}
                  onClick={() => onOpen(s.id)}
                >
                  <span className="scene-tile-number">{formatNumber(i)}</span>
                  <span className="scene-tile-name">{s.name}</span>
                </button>
                <IconButton
                  label={t("sceneList.editAriaLabel", { name: s.name })}
                  icon={<Pencil size={18} aria-hidden="true" />}
                  onClick={() => onEditScene(s.id)}
                />
              </div>
            );
          }}
        </SortableList>
      </div>
      <button
        type="button"
        className="scene-list-add nui-pressable"
        onClick={() => onOp({ op: "scene_add", patch: patch.id })}
      >
        <CopyPlus size={18} aria-hidden="true" />
        <span>{t("sceneList.addLabel")}</span>
      </button>
    </div>
  );
}

/** 下のバーから開く、開いているパッチのシーンの一覧 */
export function SceneListModal({
  live,
  onOp,
  onEditScene,
  onClose,
}: {
  live: Live;
  onOp: (op: LiveOp) => void;
  onEditScene: (id: string) => void;
  onClose: () => void;
}) {
  const t = useT();
  const patch = patchOf(live);
  if (!patch) return null;
  return (
    <Modal open size="sm" title={t("sceneList.modalTitle", { name: patch.name })} onClose={onClose}>
      <div className="scene-list-scroll nui-scroll">
        <SceneList
          live={live}
          patch={patch}
          onOp={onOp}
          onOpen={(scene) => {
            onOp({ op: "goto_scene", scene });
            onClose();
          }}
          onEditScene={onEditScene}
        />
      </div>
    </Modal>
  );
}
