import type { Meta, StoryObj } from "@storybook/react-vite";
import { useState } from "react";
import { expect, fn, userEvent, waitFor, within } from "storybook/test";
import type { Live, LiveOp } from "../api";
import { LibraryModal } from "../LibraryModal";
import { BUNDLED_CATALOG } from "../mocks/catalog";
import { liveInSong, MOCK_LIVE } from "../mocks/fixtures";
import { applyLiveOp } from "../mocks/live";
import { PedalDefs } from "../PedalNode";
import { SceneEditor } from "../SceneEditor";

/** 一覧と、そこから開くシーンの編集を、本体と同じ重ね方で出す */
function LibraryHarness({
  initialLive,
  onOp,
}: {
  initialLive: Live;
  onOp: (op: LiveOp) => void;
}) {
  const [live, setLive] = useState(initialLive);
  const [editScene, setEditScene] = useState<string | null>(null);
  const send = (op: LiveOp) => {
    onOp(op);
    setLive((prev) => applyLiveOp(prev, op));
  };
  return (
    <>
      <PedalDefs />
      <LibraryModal
        live={live}
        catalog={BUNDLED_CATALOG}
        onOp={send}
        onEditScene={setEditScene}
        onClose={() => {}}
      />
      {editScene && (
        <SceneEditor
          key={editScene}
          live={live}
          sceneId={editScene}
          onOp={send}
          onClose={() => setEditScene(null)}
        />
      )}
    </>
  );
}

const meta = {
  title: "周辺画面/パッチと曲 (LibraryModal)",
  component: LibraryHarness,
  args: {
    initialLive: MOCK_LIVE,
    onOp: fn(),
  },
} satisfies Meta<typeof LibraryHarness>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Patches: Story = {
  name: "パッチの一覧（曲を開いていないとき）",
};

export const Setlist: Story = {
  name: "セットリスト（曲を開いているとき）",
  args: {
    initialLive: liveInSong("g1", 3),
  },
};

export const EditSongFlow: Story = {
  name: "曲の編集 / 流れにシーンを足し、並べ替え、外す",
  args: {
    initialLive: liveInSong("g1", 0),
  },
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "遠い灯 を編集" }));
    const dialog = await body.findByRole("dialog", { name: /遠い灯/ });
    const modal = within(dialog);
    await userEvent.click(modal.getByRole("button", { name: "山場" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "flow_add", song: "g2", scene: "s7" });
    await modal.findByText("5. 山場");
    await userEvent.click(modal.getByRole("button", { name: "5 番目の 山場 を前へ" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "flow_move", song: "g2", from: 4, to: 3 });
    await modal.findByText("4. 山場");
    await userEvent.click(modal.getByRole("button", { name: "1 番目の しずか を外す" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "flow_remove", song: "g2", at: 0 });
    await waitFor(() => expect(modal.getByText("1. ひろがり")).toBeVisible());
  },
};

export const RemoveUsedPatch: Story = {
  name: "パッチの削除 / 曲で使っていれば、一緒に消える曲を示して確かめる",
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "広がり（並列） を編集" }));
    await userEvent.click(await body.findByRole("button", { name: "パッチを削除" }));
    const confirm = await body.findByRole("dialog", { name: "パッチを削除しますか？" });
    // 開く動きが終わるまでは透明である
    await waitFor(() => expect(within(confirm).getByText(/次の曲も一緒に削除されます: 遠い灯/)).toBeVisible());
    await userEvent.click(within(confirm).getByRole("button", { name: "削除する" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "patch_remove", id: "p2", with_songs: true });
  },
};

export const EditScene: Story = {
  name: "シーンの編集 / 名前と色を変える",
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "歪み（直列） を編集" }));
    await userEvent.click(await body.findByRole("button", { name: "サビ" }));
    const editor = await body.findByRole("dialog", { name: "シーンを編集" });
    await userEvent.click(within(editor).getByRole("button", { name: "赤" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "scene_update", id: "s3", color: "red" });
    await expect(within(editor).getByRole("button", { name: "赤" })).toHaveAttribute("aria-pressed", "true");
  },
};
