import { Chip, IconButton, ListItem, ListSection, Modal, useToast } from "@nuage/ui";
import { Pencil, Plus, X } from "lucide-react";
import type { Live, LiveOp, PatchInfo } from "./api";
import { useT } from "./i18n/t";
import { patchOf, sceneColorClass } from "./live";
import { ListActionItem } from "./ui/ListActionItem";
import { SortableList } from "./ui/SortableList";
import "./live.css";

/**
 * パッチのシーンを並べた一覧。セットリストの曲順と同じ作りで、行を押すとそのシーンへ移り、
 * 鉛筆で名前と色を直し、× で消す。「≡」で並べ替える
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
  const toast = useToast();
  const current = live.position.patch === patch.id ? live.position.scene : null;
  const last = patch.scenes.length === 1;
  return (
    <ListSection title={t("sceneList.title")}>
      <SortableList
        items={patch.scenes}
        keyOf={(s) => s.id}
        handleLabel={(s) => t("sort.handleAriaLabel", { name: s.name })}
        onMove={(from, to) => onOp({ op: "scene_move", id: patch.scenes[from].id, to })}
      >
        {(s, _i, sortable) => (
          <ListActionItem
            sortable={sortable}
            selected={s.id === current}
            start={<span className={`scene-dot ${sceneColorClass(s.color)}`} />}
            title={s.name}
            end={s.id === current ? <Chip tone="accent">{t("sceneList.playingText")}</Chip> : undefined}
            onClick={() => onOpen(s.id)}
            actions={
              <>
                <IconButton
                  label={t("sceneList.editAriaLabel", { name: s.name })}
                  icon={<Pencil size={16} aria-hidden="true" />}
                  onClick={() => onEditScene(s.id)}
                />
                {/* 最後の 1 つはサーバーが消させないので、押せなくする */}
                <IconButton
                  label={t("sceneList.removeAriaLabel", { name: s.name })}
                  icon={<X size={16} aria-hidden="true" />}
                  disabled={last}
                  onClick={() => {
                    onOp({ op: "scene_remove", id: s.id });
                    toast(t("sceneList.removedToast", { name: s.name }));
                  }}
                />
              </>
            }
          />
        )}
      </SortableList>
      <ListItem
        start={<Plus size={18} aria-hidden="true" />}
        title={t("sceneList.addLabel")}
        onClick={() => onOp({ op: "scene_add", patch: patch.id })}
      />
    </ListSection>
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
      <div className="library-scroll nui-scroll">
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
