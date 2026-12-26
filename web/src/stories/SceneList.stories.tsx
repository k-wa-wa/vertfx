import type { Meta, StoryObj } from "@storybook/react-vite";
import { useState } from "react";
import { expect, fireEvent, fn, userEvent, waitFor, within } from "storybook/test";
import type { Live, LiveOp, SceneColor } from "../api";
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

const COLORS: SceneColor[] = ["blue", "green", "orange", "red", "gray"];

const EIGHT_SCENES_LIVE: Live = {
  ...MOCK_LIVE,
  patches: MOCK_LIVE.patches.map((p) =>
    p.id === "p1"
      ? {
          ...p,
          scenes: [
            "イントロ（クリーン）",
            "Aメロ（アルペジオ）",
            "Bメロ（クランチ）",
            "サビ（ドライブリズム）",
            "間奏（ファズ＆ディレイ）",
            "落ちサビ（深いリバーブ）",
            "ギターソロ（ブースト）",
            "アウトロ（余韻フェード）",
          ].map((name, i) => ({
            id: `s${i + 1}`,
            name,
            color: COLORS[i % COLORS.length],
          })),
        }
      : p,
  ),
};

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
  name: "一覧（番号と色のタイルで示す）",
  play: async () => {
    const body = within(document.body);
    const current = await body.findByRole("button", { name: /01.*クリーン/ });
    await expect(current).toHaveAttribute("aria-current", "step");
    await expect(current).toHaveClass("scene-tile", "is-current");
  },
};

export const ManyScenes: Story = {
  name: "シーンが多い（8 個・長い名前）",
  args: {
    initialLive: EIGHT_SCENES_LIVE,
  },
};

export const SingleScene: Story = {
  name: "シーンが 1 個だけ",
  args: {
    initialLive: {
      ...MOCK_LIVE,
      patches: MOCK_LIVE.patches.map((p) =>
        p.id === "p1" ? { ...p, scenes: p.scenes.slice(0, 1) } : p,
      ),
    },
  },
};

export const EditScene: Story = {
  name: "鉛筆で名前と色を変える",
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "サビ を編集" }));
    const editor = await body.findByRole("dialog", { name: "シーンを編集" });
    await userEvent.click(within(editor).getByRole("button", { name: "赤" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "scene_update", id: "s3", color: "red" });
    await expect(within(editor).getByRole("button", { name: "赤" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await expect(editor.querySelector(".scene-editor-preview")).toHaveClass("scene-color-red");
  },
};

export const ConfirmRemoval: Story = {
  name: "編集から確認して消す（最後の 1 つは消せない）",
  args: {
    initialLive: {
      ...MOCK_LIVE,
      patches: MOCK_LIVE.patches.map((p) =>
        p.id === "p1" ? { ...p, scenes: p.scenes.slice(0, 2) } : p,
      ),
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
    const added = await within(dialog).findByRole("button", { name: /05.*シーン 5/ });
    await expect(added).toHaveAttribute("aria-pressed", "true");
  },
};

export const ReorderSceneByKeyboard: Story = {
  name: "≡ でシーンを並べ替える（キーボードでは上下の矢印）",
  play: async ({ args }) => {
    const body = within(document.body);
    fireEvent.keyDown(await body.findByRole("button", { name: "クリーン を並べ替え" }), {
      key: "ArrowDown",
    });
    await expect(args.onOp).toHaveBeenCalledWith({ op: "scene_move", id: "s1", to: 1 });
    const order = () =>
      [...document.querySelectorAll(".scene-list-tile .scene-tile-name")].map((el) => el.textContent);
    await waitFor(() => expect(order()).toEqual(["クランチ", "クリーン", "サビ", "ソロ"]));
  },
};
