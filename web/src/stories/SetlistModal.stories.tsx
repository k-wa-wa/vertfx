import type { Meta, StoryObj } from "@storybook/react-vite";
import { useState } from "react";
import { expect, fireEvent, fn, userEvent, waitFor, within } from "storybook/test";
import type { Live, LiveOp } from "../api";
import { BUNDLED_CATALOG } from "../mocks/catalog";
import { liveInSetlist, MOCK_LIVE } from "../mocks/fixtures";
import { applyLiveOp } from "../mocks/live";
import { PedalDefs } from "../PedalNode";
import { SetlistModal } from "../SetlistModal";

/** 送った操作を手元でまねて、本体と同じように一覧を描き直す */
function SetlistHarness({ initialLive, onOp }: { initialLive: Live; onOp: (op: LiveOp) => void }) {
  const [live, setLive] = useState(initialLive);
  return (
    <>
      <PedalDefs />
      <SetlistModal
        live={live}
        catalog={BUNDLED_CATALOG}
        onOp={(op) => {
          onOp(op);
          setLive((prev) => applyLiveOp(prev, op));
        }}
        onClose={() => {}}
      />
    </>
  );
}

const meta = {
  title: "周辺画面/パッチとセットリスト (SetlistModal)",
  component: SetlistHarness,
  args: {
    initialLive: MOCK_LIVE,
    onOp: fn(),
  },
} satisfies Meta<typeof SetlistHarness>;

export default meta;
type Story = StoryObj<typeof meta>;

export const AllPatches: Story = {
  name: "すべてのパッチ（セットリストを開いていないとき）",
};

export const InSetlist: Story = {
  name: "セットリストの曲順（セットリストを開いているとき）",
  args: {
    initialLive: liveInSetlist("l1", 1),
  },
};

export const TopLevel: Story = {
  name: "セットリスト一覧 / パッチから直接移る",
  play: async () => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "セットリスト一覧" }));
    // シートが開く途中でも、タブの切り替え自体は先に完了する
    await waitFor(() => {
      expect(body.getByText("すべてのパッチ")).toBeVisible();
      expect(body.getByText("1/12 下北沢")).toBeVisible();
      expect(body.getByText("2/3 渋谷")).toBeVisible();
    });
  },
};

/** パッチは複数のセットリストに入りうるので、パッチを選んで開いてもセットリストは選ばない */
export const OpenPatchFromAll: Story = {
  name: "すべてのパッチ / 押すとそのパッチを開く",
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByText("広がり（並列）"));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "goto_patch", patch: "p2" });
  },
};

export const ReorderByKeyboard: Story = {
  name: "曲順 / ≡ で並べ替える（キーボードでは上下の矢印）",
  args: {
    initialLive: liveInSetlist("l1", 0),
  },
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "編集" }));
    // モーダルは開いた直後に中へ注目を移すので、≡ へ直に矢印キーを送る
    fireEvent.keyDown(await body.findByRole("button", { name: "歪み（直列） を並べ替え" }), { key: "ArrowDown" });
    await expect(args.onOp).toHaveBeenCalledWith({ op: "setlist_move", id: "l1", from: 0, to: 1 });
    // 演奏中の印は、動かしたパッチに付いたまま
    const order = () =>
      [...document.querySelectorAll(".nui-sort-handle")].map(
        (h) => h.closest(".nui-list-row")?.querySelector(".nui-list-item-title")?.textContent,
      );
    await waitFor(() => expect(order()).toEqual(["広がり（並列）", "歪み（直列）"]));
  },
};

export const AddBlankPatch: Story = {
  name: "曲順 / 空のパッチを作って最後に足し、名前を付ける",
  args: {
    initialLive: liveInSetlist("l1", 0),
  },
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "編集" }));
    await userEvent.click(await body.findByText("パッチを追加"));
    await userEvent.click(body.getByRole("button", { name: "空のパッチを作る" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "patch_add", name: "パッチ 3", setlist: "l1" });
    // 作ったパッチの編集が開く
    await expect(await body.findByLabelText("パッチ名")).toHaveValue("パッチ 3");
  },
};

export const DropFromSetlist: Story = {
  name: "曲順 / × で外す（パッチは残る）",
  args: {
    initialLive: liveInSetlist("l1", 0),
  },
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "編集" }));
    await userEvent.click(await body.findByRole("button", { name: "広がり（並列） をセットリストから外す" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "setlist_drop", id: "l1", at: 1 });
    // お知らせは現れる動きの間は透明である
    await waitFor(() =>
      expect(body.getByText("「広がり（並列）」をセットリストから外しました。パッチは残っています")).toBeVisible(),
    );
  },
};

export const RemoveUsedPatch: Story = {
  name: "パッチの削除 / 入っているセットリストを示して確かめる",
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "広がり（並列） を編集" }));
    await userEvent.click(await body.findByRole("button", { name: "パッチを削除" }));
    const confirm = await body.findByRole("dialog", { name: "パッチを削除しますか？" });
    // 開く動きが終わるまでは透明である
    await waitFor(() =>
      expect(within(confirm).getByText(/次のセットリストからも外れます: 1\/12 下北沢、2\/3 渋谷/)).toBeVisible(),
    );
    await userEvent.click(within(confirm).getByRole("button", { name: "削除する" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "patch_remove", id: "p2", with_setlists: true });
  },
};

export const OpenFromEditor: Story = {
  name: "曲順 / 編集から開いてもセットリスト内の位置を保つ",
  args: { initialLive: liveInSetlist("l2", 0) },
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "編集" }));
    await userEvent.click(await body.findByRole("button", { name: "歪み（直列） を編集" }));
    await userEvent.click(await body.findByRole("button", { name: "このパッチを開く" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "goto_setlist", setlist: "l2", at: 1 });
  },
};
