import { Button, Modal, Stack, TextField } from "@nuage/ui";
import { ArrowLeft, ArrowRight, Copy, Layers, Trash2 } from "lucide-react";
import { useState } from "react";
import type { SceneSummary } from "./api";
import { useT } from "./i18n/t";
import { SCENE_COLORS } from "./liveColors";

interface Props {
  scene: SceneSummary;
  sceneIndex: number;
  sceneCount: number;
  isCurrent: boolean;
  onRename: (name: string) => void;
  onSetColor: (color: string) => void;
  onMove: (delta: -1 | 1) => void;
  onDuplicate: () => void;
  onApplyToAll: () => void;
  onDelete: () => void;
  onClose: () => void;
}

export function SceneEditModal({
  scene,
  sceneIndex,
  sceneCount,
  isCurrent,
  onRename,
  onSetColor,
  onMove,
  onDuplicate,
  onApplyToAll,
  onDelete,
  onClose,
}: Props) {
  const t = useT();
  const [name, setName] = useState(scene.name);
  const [appliedMsg, setAppliedMsg] = useState(false);

  const commitName = () => {
    const trimmed = name.trim();
    if (trimmed && trimmed !== scene.name) {
      onRename(trimmed);
    }
  };

  return (
    <Modal open size="sm" title={t("sceneEdit.title", { name: scene.name })} onClose={onClose}>
      <Stack gap="md">
        <div className="scene-edit-name-row">
          <TextField
            label={t("sceneEdit.nameLabel")}
            value={name}
            onChange={(e) => setName(e.target.value)}
            onBlur={commitName}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                commitName();
              }
            }}
          />
          <Button
            variant="secondary"
            disabled={!name.trim() || name.trim() === scene.name}
            onClick={commitName}
          >
            {t("sceneEdit.renameLabel")}
          </Button>
        </div>

        <div className="scene-edit-group">
          <div className="scene-edit-label">{t("sceneEdit.colorLabel")}</div>
          <div className="scene-color-row">
            {SCENE_COLORS.map((c) => (
              <button
                key={c.id}
                type="button"
                className={`scene-color-swatch nui-pressable ${scene.color === c.id ? "is-selected" : ""}`}
                style={{ backgroundColor: c.hex }}
                aria-label={t(c.labelId)}
                aria-pressed={scene.color === c.id}
                onClick={() => onSetColor(c.id)}
              />
            ))}
          </div>
        </div>

        <div className="scene-edit-group">
          <div className="scene-edit-label">
            {isCurrent ? t("sceneEdit.orderAndCopyLabel") : t("sceneEdit.orderLabel")}
          </div>
          <div className="scene-edit-actions">
            <Button
              variant="secondary"
              disabled={sceneIndex <= 0}
              onClick={() => onMove(-1)}
            >
              <ArrowLeft size={15} aria-hidden="true" />
              <span>{t("sceneEdit.moveLeftLabel")}</span>
            </Button>
            <Button
              variant="secondary"
              disabled={sceneIndex >= sceneCount - 1}
              onClick={() => onMove(1)}
            >
              <span>{t("sceneEdit.moveRightLabel")}</span>
              <ArrowRight size={15} aria-hidden="true" />
            </Button>
            {isCurrent && (
              <Button
                variant="secondary"
                onClick={() => {
                  onDuplicate();
                  onClose();
                }}
              >
                <Copy size={15} aria-hidden="true" />
                <span>{t("sceneEdit.duplicateLabel")}</span>
              </Button>
            )}
          </div>
        </div>

        {isCurrent && (
          <div className="scene-edit-group">
            <Button
              variant="secondary"
              onClick={() => {
                onApplyToAll();
                setAppliedMsg(true);
              }}
            >
              <Layers size={15} aria-hidden="true" />
              <span>
                {appliedMsg ? t("sceneEdit.appliedAllLabel") : t("sceneEdit.applyAllLabel")}
              </span>
            </Button>
          </div>
        )}

        {sceneCount > 1 && (
          <div className="scene-edit-footer">
            <Button
              variant="danger"
              onClick={() => {
                onDelete();
                onClose();
              }}
            >
              <Trash2 size={15} aria-hidden="true" />
              <span>{t("sceneEdit.deleteLabel")}</span>
            </Button>
          </div>
        )}
      </Stack>
    </Modal>
  );
}
