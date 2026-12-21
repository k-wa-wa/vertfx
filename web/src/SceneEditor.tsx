import { Button, Modal, Stack } from "@nuage/ui";
import { Check } from "lucide-react";
import { useState } from "react";
import type { Live, LiveOp } from "./api";
import { SCENE_COLORS, sceneColorClass } from "./live";
import { NameField } from "./NameField";
import "./live.css";

/** シーンの名前・色・削除 */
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
  const [confirming, setConfirming] = useState(false);
  const patch = live.patches.find((p) => p.scenes.some((s) => s.id === sceneId));
  const scene = patch?.scenes.find((s) => s.id === sceneId);
  if (!patch || !scene) return null;
  const songs = live.songs.filter((s) => s.flow.includes(sceneId));
  return (
    <Modal
      open
      elevated
      size="sm"
      title="シーンを編集"
      onClose={onClose}
      footer={
        confirming ? (
          <>
            <Button variant="secondary" onClick={() => setConfirming(false)}>
              キャンセル
            </Button>
            <Button
              variant="danger"
              onClick={() => {
                onOp({ op: "scene_remove", id: sceneId });
                onClose();
              }}
            >
              削除する
            </Button>
          </>
        ) : (
          <>
            <Button
              variant="danger"
              disabled={patch.scenes.length === 1}
              onClick={() => setConfirming(true)}
            >
              削除
            </Button>
            <Button onClick={onClose}>完了</Button>
          </>
        )
      }
    >
      {confirming ? (
        <p className="settings-confirm-text">
          「{scene.name}」を削除する。
          {songs.length > 0 && `曲の流れからも外れる: ${songs.map((s) => s.name).join("、")}`}
        </p>
      ) : (
        <Stack gap="md">
          <NameField
            label="名前"
            value={scene.name}
            onCommit={(name) => onOp({ op: "scene_update", id: sceneId, name })}
          />
          <div className="scene-colors" role="group" aria-label="色">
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
