import type { Meta, StoryObj } from "@storybook/react-vite";
import { useState } from "react";
import { PatchSetlistModal } from "../PatchSetlistModal";
import { SceneEditModal } from "../SceneEditModal";
import { LIVE_DEMO_STATE } from "../mocks/fixtures";

const noop = () => {};

const meta = {
  title: "周辺画面/ライブ・パッチ編集",
} satisfies Meta;

export default meta;
type Story = StoryObj<typeof meta>;

export const PatchAndSetlistSheet: Story = {
  name: "パッチとセットリスト一覧（スマホ下シート・PC小窓）",
  render: () => {
    const [live, setLive] = useState(LIVE_DEMO_STATE);
    return (
      <PatchSetlistModal
        live={live}
        onOpenPatchMidi={noop}
        onClose={noop}
        onSend={(cmd) => {
          if (cmd.t === "select_song") {
            setLive((prev) => ({
              ...prev,
              position: { ...prev.position, song_id: cmd.song_id, flow_index: cmd.flow_index ?? 0 },
            }));
          } else if (cmd.t === "select_patch") {
            setLive((prev) => ({
              ...prev,
              position: { ...prev.position, song_id: null, patch_id: cmd.patch_id },
            }));
          }
        }}
      />
    );
  },
};

export const SceneEditor: Story = {
  name: "シーン編集モーダル（長押し）",
  render: () => {
    const [scene, setScene] = useState(LIVE_DEMO_STATE.patches[0].scenes[1]);
    return (
      <SceneEditModal
        scene={scene}
        sceneIndex={1}
        sceneCount={4}
        isCurrent
        onRename={(name) => setScene((prev) => ({ ...prev, name }))}
        onSetColor={(color) => setScene((prev) => ({ ...prev, color }))}
        onMove={noop}
        onDuplicate={noop}
        onApplyToAll={noop}
        onDelete={noop}
        onClose={noop}
      />
    );
  },
};
