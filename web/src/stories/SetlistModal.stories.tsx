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
function SetlistHarness({
  initialLive,
  onOp,
  onClose,
}: {
  initialLive: Live;
  onOp: (op: LiveOp) => void;
  onClose: () => void;
}) {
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
        onClose={onClose}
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
    onClose: fn(),
  },
} satisfies Meta<typeof SetlistHarness>;

export default meta;
type Story = StoryObj<typeof meta>;

/** パッチの行: 機材の見本と、使っているセットリスト。名前変更・複製・削除は行の右のアイコン */
export const AllPatches: Story = {
  name: "パッチ（セットリストを開いていないとき）",
  play: async () => {
    const body = within(document.body);
    await body.findByRole("tab", { name: "パッチ", selected: true });
    const row = (await body.findByText("広がり（並列）")).closest(".nui-list-row") as HTMLElement;
    // 開く動きが終わるまでは透明である
    await waitFor(() => expect(within(row).getByText("1/12 下北沢 · 2/3 渋谷")).toBeVisible());
    const rename = within(row).getByRole("button", { name: "広がり（並列） の名前を変更" });
    const copy = within(row).getByRole("button", { name: "広がり（並列） を複製" });
    const remove = within(row).getByRole("button", { name: "広がり（並列） を削除" });
    await expect(rename).toBeVisible();
    await expect(copy).toBeVisible();
    await expect(remove).toBeVisible();
    // ごみ箱は他の画面と同じく赤
    await expect(remove).toHaveAttribute("data-variant", "danger");
  },
};

/** 開いたときから編集できる。名前は見出しで書き換え、削除は右上 */
export const InSetlist: Story = {
  name: "セットリストの曲順（セットリストを開いているとき）",
  args: {
    initialLive: liveInSetlist("l1", 1),
  },
  play: async ({ args }) => {
    const body = within(document.body);
    const name = await body.findByRole("textbox", { name: "セットリスト名" });
    await expect(name).toHaveValue("1/12 下北沢");
    // 中身の側で名前を出すのは見出しの 1 か所だけ（広い画面では左の一覧にも並ぶ）
    const detail = name.closest(".library-scroll") as HTMLElement;
    await expect(within(detail).queryByText("1/12 下北沢")).toBeNull();
    await waitFor(() => expect(body.getByRole("button", { name: "セットリストを削除" })).toBeVisible());
    await expect(body.queryByRole("button", { name: "編集" })).toBeNull();
    await userEvent.clear(name);
    await userEvent.type(name, "1/12 下北沢 SHELTER{Enter}");
    await expect(args.onOp).toHaveBeenCalledWith({ op: "setlist_rename", id: "l1", name: "1/12 下北沢 SHELTER" });
  },
};

/** パッチとセットリストのタブは同じ書き方にし、どちらの一覧にも見出しを付けない */
export const TopLevel: Story = {
  name: "セットリスト一覧 / パッチから直接移る",
  play: async () => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("tab", { name: "セットリスト" }));
    // シートが開く途中でも、タブの切り替え自体は先に完了する
    await waitFor(() => {
      expect(body.getByRole("tab", { name: "パッチ" })).toBeVisible();
      expect(body.getByText("1/12 下北沢")).toBeVisible();
      expect(body.getByText("2/3 渋谷")).toBeVisible();
    });
    await expect(document.querySelector(".library-scroll .nui-list-title")).toBeNull();
  },
};

/** パッチは複数のセットリストに入りうるので、パッチを選んで開いてもセットリストは選ばない */
export const OpenPatchFromAll: Story = {
  name: "パッチ / 押すとそのパッチを開いて一覧を閉じる",
  play: async ({ args }) => {
    const body = within(document.body);
    const target = await body.findByText("広がり（並列）");
    await waitFor(() => expect(target).toBeVisible());
    await userEvent.click(target);
    await expect(args.onOp).toHaveBeenCalledWith({ op: "goto_patch", patch: "p2" });
    await expect(args.onClose).toHaveBeenCalledTimes(1);
  },
};

/** 複製は開かずに一覧へ足す（演奏位置を変えない） */
export const CopyPatch: Story = {
  name: "パッチ / 行のアイコンで複製する",
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "歪み（直列） を複製" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "patch_add", name: "歪み（直列） のコピー", from: "p1" });
    await waitFor(() => expect(body.getByText("歪み（直列） のコピー")).toBeVisible());
    await expect(args.onOp).not.toHaveBeenCalledWith(expect.objectContaining({ op: "goto_patch" }));
  },
};

/** 鳴っているパッチの名前を鉛筆ボタンから変更する */
export const RenameCurrentPatch: Story = {
  name: "パッチ / 鳴っているパッチの名前を変更する",
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "歪み（直列） の名前を変更" }));
    const dialog = await body.findByRole("dialog", { name: "パッチ名を変更" });
    const input = within(dialog).getByRole("textbox", { name: "パッチ名" });
    await waitFor(() => expect(input).toBeVisible());
    await expect(input).toHaveValue("歪み（直列）");
    await userEvent.clear(input);
    await userEvent.type(input, "メイン歪み");
    await userEvent.click(within(dialog).getByRole("button", { name: "変更" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "patch_rename", id: "p1", name: "メイン歪み" });
    await expect(args.onOp).not.toHaveBeenCalledWith(expect.objectContaining({ op: "goto_patch" }));
    await expect(args.onClose).not.toHaveBeenCalled();
    await waitFor(() => expect(body.getByText("メイン歪み")).toBeVisible());
  },
};

/** 鳴っていないパッチも音を変えずに名前を変更できる */
export const RenameOtherPatch: Story = {
  name: "パッチ / 鳴っていないパッチも音を変えずに名前を変更する",
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "広がり（並列） の名前を変更" }));
    const dialog = await body.findByRole("dialog", { name: "パッチ名を変更" });
    const input = within(dialog).getByRole("textbox", { name: "パッチ名" });
    await waitFor(() => expect(input).toBeVisible());
    await expect(input).toHaveValue("広がり（並列）");
    await userEvent.clear(input);
    await userEvent.type(input, "空間クリーン");
    await userEvent.click(within(dialog).getByRole("button", { name: "変更" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "patch_rename", id: "p2", name: "空間クリーン" });
    await expect(args.onOp).not.toHaveBeenCalledWith(expect.objectContaining({ op: "goto_patch" }));
    await expect(args.onClose).not.toHaveBeenCalled();
    await waitFor(() => expect(body.getByText("空間クリーン")).toBeVisible());
  },
};

/** 空欄では変更できず、Enter で確定する（前後の空白は除く） */
export const RenamePatchEnterAndTrim: Story = {
  name: "パッチ / 空欄では変更できず、Enter と前後空白除去で確定する",
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "歪み（直列） の名前を変更" }));
    const dialog = await body.findByRole("dialog", { name: "パッチ名を変更" });
    const input = within(dialog).getByRole("textbox", { name: "パッチ名" });
    await waitFor(() => expect(input).toBeVisible());
    await userEvent.clear(input);
    const submit = within(dialog).getByRole("button", { name: "変更" });
    await expect(submit).toBeDisabled();
    await userEvent.type(input, "   ");
    await expect(submit).toBeDisabled();
    await userEvent.clear(input);
    await userEvent.type(input, "  ソロ用  {Enter}");
    await expect(args.onOp).toHaveBeenCalledWith({ op: "patch_rename", id: "p1", name: "ソロ用" });
    await expect(args.onClose).not.toHaveBeenCalled();
    await waitFor(() => expect(body.getByText("ソロ用")).toBeVisible());
  },
};

/** キャンセル・Esc では名前を変えず、一覧は開いたままにする */
export const RenamePatchCancel: Story = {
  name: "パッチ / キャンセルと Esc で名前変更を取り消す",
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "歪み（直列） の名前を変更" }));
    let dialog = await body.findByRole("dialog", { name: "パッチ名を変更" });
    let input = within(dialog).getByRole("textbox", { name: "パッチ名" });
    await waitFor(() => expect(input).toBeVisible());
    await userEvent.clear(input);
    await userEvent.type(input, "取り消す名前");
    await userEvent.click(within(dialog).getByRole("button", { name: "キャンセル" }));
    await waitFor(() => expect(body.queryByRole("dialog", { name: "パッチ名を変更" })).toBeNull());
    await expect(args.onOp).not.toHaveBeenCalled();
    await expect(args.onClose).not.toHaveBeenCalled();

    await userEvent.click(await body.findByRole("button", { name: "歪み（直列） の名前を変更" }));
    dialog = await body.findByRole("dialog", { name: "パッチ名を変更" });
    input = within(dialog).getByRole("textbox", { name: "パッチ名" });
    await waitFor(() => expect(input).toBeVisible());
    await userEvent.clear(input);
    await userEvent.type(input, "Esc で閉じる");
    await userEvent.keyboard("{Escape}");
    await waitFor(() => expect(body.queryByRole("dialog", { name: "パッチ名を変更" })).toBeNull());
    await expect(args.onOp).not.toHaveBeenCalled();
    await expect(args.onClose).not.toHaveBeenCalled();
    await expect(body.getByText("歪み（直列）")).toBeVisible();
  },
};

export const ReorderByKeyboard: Story = {
  name: "曲順 / ≡ で並べ替える（キーボードでは上下の矢印）",
  args: {
    initialLive: liveInSetlist("l1", 0),
  },
  play: async ({ args }) => {
    const body = within(document.body);
    // モーダルは開いた直後に中へ注目を移すので、≡ へ直に矢印キーを送る
    fireEvent.keyDown(await body.findByRole("button", { name: "歪み（直列） を並べ替え" }), { key: "ArrowDown" });
    await expect(args.onOp).toHaveBeenCalledWith({ op: "setlist_move", id: "l1", from: 0, to: 1 });
    // 並べ替えた順に並ぶ
    const order = () =>
      [...document.querySelectorAll(".nui-sort-handle")].map(
        (h) => h.closest(".nui-list-row")?.querySelector(".nui-list-item-title")?.textContent,
      );
    await waitFor(() => expect(order()).toEqual(["広がり（並列）", "歪み（直列）"]));
  },
};

export const AddBlankPatch: Story = {
  name: "曲順 / 空のパッチを作って最後に足す",
  args: {
    initialLive: liveInSetlist("l1", 0),
  },
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByText("パッチを追加"));
    await userEvent.click(body.getByRole("button", { name: "空のパッチを作る" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "patch_add", name: "パッチ 3", setlist: "l1" });
    // 曲順の最後に並ぶ
    const titles = () =>
      [...document.querySelectorAll(".nui-sort-handle")].map(
        (h) => h.closest(".nui-list-row")?.querySelector(".nui-list-item-title")?.textContent,
      );
    await waitFor(() => expect(titles()).toEqual(["歪み（直列）", "広がり（並列）", "パッチ 3"]));
  },
};

export const DropFromSetlist: Story = {
  name: "曲順 / × で外す（パッチは残る）",
  args: {
    initialLive: liveInSetlist("l1", 0),
  },
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "広がり（並列） をセットリストから外す" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "setlist_drop", id: "l1", at: 1 });
    // 知らせは出さず、曲順から消えることで分かる
    await waitFor(() =>
      expect(body.queryByRole("button", { name: "広がり（並列） をセットリストから外す" })).toBeNull(),
    );
  },
};

export const RemoveUsedPatch: Story = {
  name: "パッチの削除 / 入っているセットリストを示して確かめる",
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "広がり（並列） を削除" }));
    const confirm = await body.findByRole("dialog", { name: "パッチを削除しますか？" });
    // 開く動きが終わるまでは透明である
    await waitFor(() => expect(within(confirm).getByText("「広がり（並列）」")).toBeVisible());
    await expect(within(confirm).getByText("1/12 下北沢、2/3 渋谷 からも外れます。")).toBeVisible();
    await userEvent.click(within(confirm).getByRole("button", { name: "削除" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "patch_remove", id: "p2", with_setlists: true });
  },
};

export const RemoveSetlist: Story = {
  name: "セットリストの削除 / 右上のアイコンから確かめて消し、一覧へ戻る",
  args: { initialLive: liveInSetlist("l2", 0) },
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "セットリストを削除" }));
    const confirm = await body.findByRole("dialog", { name: "セットリストを削除しますか？" });
    // 本文は名前だけ（知らせることが無ければ添えない）
    await waitFor(() => expect(within(confirm).getByText("「2/3 渋谷」")).toBeVisible());
    await expect(confirm.querySelector(".settings-confirm-note")).toBeNull();
    await userEvent.click(within(confirm).getByRole("button", { name: "削除" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "setlist_remove", id: "l2" });
    await waitFor(() => expect(body.queryByRole("textbox", { name: "セットリスト名" })).toBeNull());
    await expect(body.getByText("1/12 下北沢")).toBeVisible();
    await expect(body.queryByText("2/3 渋谷")).toBeNull();
  },
};

/** 同じパッチが 2 回並んでも、押した行の位置で開く */
export const OpenFromSetlist: Story = {
  name: "曲順 / 押した行の位置で開く",
  args: { initialLive: liveInSetlist("l2", 0) },
  play: async ({ args }) => {
    const body = within(document.body);
    const target = await body.findByText("歪み（直列）");
    await waitFor(() => expect(target).toBeVisible());
    await userEvent.click(target);
    await expect(args.onOp).toHaveBeenCalledWith({ op: "goto_setlist", setlist: "l2", at: 1 });
    await expect(args.onClose).toHaveBeenCalledTimes(1);
  },
};
