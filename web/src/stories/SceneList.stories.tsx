import type { Meta, StoryObj } from "@storybook/react-vite";
import { useState } from "react";
import { expect, fn, userEvent, waitFor, within } from "storybook/test";
import type { Live, LiveOp } from "../api";
import { MOCK_LIVE } from "../mocks/fixtures";
import { applyLiveOp } from "../mocks/live";
import { SceneEditor } from "../SceneEditor";
import { SceneListModal } from "../SceneList";

/** 下のバーから開くシーンの一覧と、そこから開く名前・色の編集を、本体と同じ重ね方で出す */
function SceneListHarness({ initialLive, onOp }: { initialLive: Live; onOp: (op: LiveOp) => void }) {
  const [live, setLive] = useState(initialLive);
  const [edit, setEdit] = useState<string | null>(null);
  const send = (op: LiveOp) => {
    onOp(op);
    setLive((prev) => applyLiveOp(prev, op));
  };
  return (
    <>
      <SceneListModal live={live} onOp={send} onEditScene={setEdit} onClose={() => {}} />
      {edit && (
        <SceneEditor key={edit} live={live} sceneId={edit} onOp={send} onClose={() => setEdit(null)} />
      )}
    </>
  );
}

const meta = {
  title: "周辺画面/シーンの一覧 (SceneList)",
  component: SceneListHarness,
  args: {
    initialLive: MOCK_LIVE,
    onOp: fn(),
  },
} satisfies Meta<typeof SceneListHarness>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Default: Story = {
  name: "一覧（今のシーンの行を色で示す）",
};

export const EditScene: Story = {
  name: "鉛筆で名前と色を変える",
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "サビ を編集" }));
    const editor = await body.findByRole("dialog", { name: "シーンを編集" });
    await userEvent.click(within(editor).getByRole("button", { name: "赤" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "scene_update", id: "s3", color: "red" });
    await expect(within(editor).getByRole("button", { name: "赤" })).toHaveAttribute("aria-pressed", "true");
  },
};

export const ConfirmRemoval: Story = {
  name: "編集から確認して消す（最後の 1 つは消せない）",
  args: {
    initialLive: {
      ...MOCK_LIVE,
      patches: MOCK_LIVE.patches.map((p) => (p.id === "p1" ? { ...p, scenes: p.scenes.slice(0, 2) } : p)),
    },
  },
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "クランチ を編集" }));
    await userEvent.click(await body.findByRole("button", { name: "削除" }));
    await expect(args.onOp).not.toHaveBeenCalled();
    await expect(await body.findByText("「クランチ」を削除しますか？")).toBeInTheDocument();
    await userEvent.click(await body.findByRole("button", { name: "削除" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "scene_remove", id: "s2" });
    await waitFor(() => expect(body.queryByText("クランチ")).toBeNull());
    await userEvent.click(await body.findByRole("button", { name: "クリーン を編集" }));
    await expect(await body.findByRole("button", { name: "削除" })).toBeDisabled();
  },
};

export const AddScene: Story = {
  name: "シーンを足す",
  play: async ({ args }) => {
    const body = within(document.body);
    const dialog = await body.findByRole("dialog", { name: "歪み（直列） のシーン" });
    await userEvent.click(within(dialog).getByText("シーンを追加"));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "scene_add", patch: "p1" });
    const added = await within(dialog).findByRole("button", { name: "シーン 5" });
    await expect(added).toHaveAttribute("aria-pressed", "true");
  },
};
