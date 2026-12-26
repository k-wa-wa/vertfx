import { Button, IconButton, Modal, Stack } from "@nuage/ui";
import { Check, Trash2 } from "lucide-react";
import { useState } from "react";
import type { Live, LiveOp } from "./api";
import { useT } from "./i18n/t";
import { SCENE_COLORS, sceneColorClass } from "./live";
import { CommitTextField } from "./ui/CommitTextField";
import "./live.css";

/** シーンの名前・色・削除（並べ替えはシーンの一覧で行う） */
export function SceneEditor({
  live,
  sceneId,
  onOp,
  onClose,
}: {
  live: Live;
  sceneId: string;
  onOp: (op: LiveOp) => void;
  onClose: () => void;
}) {
  const t = useT();
  const [confirming, setConfirming] = useState(false);
  const patch = live.patches.find((p) => p.scenes.some((s) => s.id === sceneId));
  const scene = patch?.scenes.find((s) => s.id === sceneId);
  if (!patch || !scene) return null;
  return (
    <Modal
      open
      elevated
      size="sm"
      title={t("sceneEditor.title")}
      onClose={onClose}
      footer={
        confirming ? (
          <>
            <Button variant="secondary" onClick={() => setConfirming(false)}>
              {t("common.action.cancel")}
            </Button>
            <Button
              variant="danger"
              onClick={() => {
                onOp({ op: "scene_remove", id: sceneId });
                onClose();
              }}
            >
              {t("sceneEditor.confirm.submitLabel")}
            </Button>
          </>
        ) : (
          <div className="library-actions">
            <IconButton
              label={t("sceneEditor.deleteLabel")}
              icon={<Trash2 size={20} aria-hidden="true" />}
              variant="danger"
              disabled={patch.scenes.length === 1}
              onClick={() => setConfirming(true)}
            />
            <IconButton
              label={t("sceneEditor.doneLabel")}
              icon={<Check size={20} aria-hidden="true" />}
              variant="filled"
              onClick={onClose}
            />
          </div>
        )
      }
    >
      {confirming ? (
        <p className="settings-confirm-text">
          {t("sceneEditor.confirm.title", { name: scene.name })}
        </p>
      ) : (
        <Stack gap="md">
          <CommitTextField
            label={t("sceneEditor.nameLabel")}
            value={scene.name}
            onCommit={(name) => onOp({ op: "scene_update", id: sceneId, name })}
          />
          <div className="scene-colors" role="group" aria-label={t("sceneEditor.colorAriaLabel")}>
            {SCENE_COLORS.map((c) => (
              <button
                key={c.id}
                type="button"
                className={`scene-color nui-pressable ${sceneColorClass(c.id)}`}
                aria-label={c.label}
                aria-pressed={c.id === scene.color}
                onClick={() => onOp({ op: "scene_update", id: sceneId, color: c.id })}
              >
                {c.id === scene.color && <Check size={18} strokeWidth={3} aria-hidden="true" />}
              </button>
            ))}
          </div>
        </Stack>
      )}
    </Modal>
  );
}
