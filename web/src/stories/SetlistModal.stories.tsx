import type { Meta, StoryObj } from "@storybook/react-vite";
import { useRef, useState } from "react";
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
  const [open, setOpen] = useState(true);
  return (
    <>
      <PedalDefs />
      {open ? (
        <SetlistModal
          live={live}
          catalog={BUNDLED_CATALOG}
          onOp={(op) => {
            onOp(op);
            setLive((prev) => applyLiveOp(prev, op));
          }}
          onClose={() => setOpen(false)}
        />
      ) : (
        <p>閉じました</p>
      )}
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

/** 2 列構成: 左に「すべてのパッチ」とセットリスト、右に番号付きパッチ。複製・削除・名前変更は下の操作バー */
export const AllPatches: Story = {
  name: "すべてのパッチ（2 列と下の操作バー）",
  play: async () => {
    const body = within(document.body);
    await body.findByRole("dialog", { name: "パッチとセットリスト" });
    const row = (await body.findByRole("button", { name: /2.*広がり（並列）/ })).closest(".nui-list-row") as HTMLElement;
    await waitFor(() => expect(row).toBeVisible());
    // 番号はゼロ埋めなしの 1 始まり
    await expect(row.querySelector(".library-number")).toHaveTextContent(/^2$/);
    // 行には複製・削除ボタンを並べない
    await expect(within(row).queryByRole("button", { name: /を複製/ })).toBeNull();
    await expect(within(row).queryByRole("button", { name: /を削除/ })).toBeNull();
    // 下の操作バーに名前変更・複製・削除がまとまる
    const bar = document.querySelector(".library-action-bar") as HTMLElement;
    await expect(within(bar).getByRole("button", { name: "歪み（直列） の名前を変更" })).toBeVisible();
    await expect(within(bar).getByRole("button", { name: "歪み（直列） を複製" })).toBeVisible();
    await expect(within(bar).getByRole("button", { name: "歪み（直列） を削除" })).toBeVisible();
  },
};

/** セットリスト内で鳴っているパッチを「すべてのパッチ」から押すと、セットリストから抜ける */
export const LeaveSetlistViaAllPatches: Story = {
  name: "すべてのパッチ / セットリスト中に同じパッチを押すと抜ける",
  args: {
    initialLive: liveInSetlist("l2", 0), // l2 の 1 は p2（すべてのパッチでは 2）
  },
  play: async ({ args }) => {
    const body = within(document.body);
    const sidebar = document.querySelector(".library-col-left") as HTMLElement;
    const back = document.querySelector(".library-back button") as HTMLButtonElement | null;
    if (back && getComputedStyle(back.parentElement!).display !== "none") {
      await userEvent.click(back);
    }
    await userEvent.click(await within(sidebar).findByRole("button", { name: /すべてのパッチ/ }));
    const row = await body.findByRole("button", { name: /2.*広がり（並列）/ });
    await userEvent.click(row);
    await expect(args.onOp).toHaveBeenCalledWith({ op: "goto_patch", patch: "p2" });
    await expect(args.onOp).toHaveBeenCalledTimes(1);
    // セットリストを抜けた後の再タップは送らない
    await userEvent.click(row);
    await expect(args.onOp).toHaveBeenCalledTimes(1);
  },
};

/** 鳴っているパッチ（先頭以外のシーン）を再タップしても、操作を送らず先頭シーンへ戻さない */
export const RetapCurrentPatchKeepsScene: Story = {
  name: "すべてのパッチ / 鳴っている行の再タップでシーンを戻さない",
  args: {
    initialLive: {
      ...MOCK_LIVE,
      position: { patch: "p1", scene: "s2", setlist: null, at: 0 },
    },
  },
  play: async ({ args }) => {
    const body = within(document.body);
    const current = await body.findByRole("button", { name: /1.*歪み（直列）/ });
    await userEvent.click(current);
    await expect(args.onOp).not.toHaveBeenCalled();
  },
};

/** セットリスト内で鳴っている行を再タップしても、操作を送らず先頭シーンへ戻さない */
export const RetapCurrentSetlistRowKeepsScene: Story = {
  name: "曲順 / 鳴っている行の再タップでシーンを戻さない",
  args: {
    initialLive: {
      ...liveInSetlist("l1", 1),
      position: { patch: "p2", scene: "s6", setlist: "l1", at: 1 },
    },
  },
  play: async ({ args }) => {
    const body = within(document.body);
    const current = await body.findByRole("button", { name: /2.*広がり（並列）/ });
    await userEvent.click(current);
    await expect(args.onOp).not.toHaveBeenCalled();
  },
};

/** セットリストを開いたまま「すべてのパッチ」を見ても、行と操作バーの番号が揃う */
export const ActionBarNumberMatchesAllPatches: Story = {
  name: "操作バー / すべてのパッチ表示中は行と番号が一致する",
  args: {
    initialLive: liveInSetlist("l2", 0), // l2 の 1 は p2（すべてのパッチでは 2）
  },
  play: async () => {
    const sidebar = document.querySelector(".library-col-left") as HTMLElement;
    const back = document.querySelector(".library-back button") as HTMLButtonElement | null;
    if (back && getComputedStyle(back.parentElement!).display !== "none") {
      await userEvent.click(back);
    }
    await userEvent.click(await within(sidebar).findByRole("button", { name: /すべてのパッチ/ }));
    const bar = document.querySelector(".library-action-bar") as HTMLElement;
    await waitFor(() => expect(bar.querySelector(".patch-number")).toHaveTextContent(/^2$/));
    await expect(within(bar).getByText("広がり（並列）")).toBeVisible();
  },
};

/** 開いたときから編集できる。セットリスト名は見出しで書き換え、削除は見出しの右端 */
export const InSetlist: Story = {
  name: "セットリストの曲順（セットリストを開いているとき）",
  args: {
    initialLive: liveInSetlist("l1", 1),
  },
  play: async ({ args }) => {
    const body = within(document.body);
    const name = await body.findByRole("textbox", { name: "セットリスト名" });
    await expect(name).toHaveValue("1/12 下北沢");
    await waitFor(() => expect(body.getByRole("button", { name: "セットリストを削除" })).toBeVisible());
    await userEvent.clear(name);
    await userEvent.type(name, "1/12 下北沢 SHELTER{Enter}");
    await expect(args.onOp).toHaveBeenCalledWith({
      op: "setlist_rename",
      id: "l1",
      name: "1/12 下北沢 SHELTER",
    });
  },
};

/** 行を押すと音が切り替わり、一覧は開いたままにする */
export const OpenPatchFromAll: Story = {
  name: "すべてのパッチ / 行を押すと切り替わり一覧は開いたまま",
  play: async ({ args }) => {
    const body = within(document.body);
    const row = await body.findByRole("button", { name: /2.*広がり（並列）/ });
    await userEvent.click(row);
    await expect(args.onOp).toHaveBeenCalledWith({ op: "goto_patch", patch: "p2" });
    // モーダルは開いたまま、選択中と下の操作バーが切り替わる
    await waitFor(() =>
      expect(body.getByRole("dialog", { name: "パッチとセットリスト" })).toBeVisible(),
    );
    const bar = document.querySelector(".library-action-bar") as HTMLElement;
    await waitFor(() => expect(within(bar).getByText("広がり（並列）")).toBeVisible());
    await expect(bar.querySelector(".patch-number")).toHaveTextContent(/^2$/);
  },
};

/** サーバーの返事が来る前の押し直し・要求の消失後の再送を通し、返事が届いた後の再タップだけ抑える */
function PendingSwitchHarness({
  initialLive,
  onOp,
}: {
  initialLive: Live;
  onOp: (op: LiveOp) => void;
}) {
  const [live, setLive] = useState(initialLive);
  const calls = useRef(0);
  return (
    <>
      <PedalDefs />
      <SetlistModal
        live={live}
        catalog={BUNDLED_CATALOG}
        onOp={(op) => {
          calls.current += 1;
          onOp(op);
          // 4 回目の送信でサーバーから p2 の応答が届いたことを模擬する
          if (calls.current === 4) {
            setLive((prev) => applyLiveOp(prev, op));
          }
        }}
        onClose={() => {}}
      />
    </>
  );
}

export const SwitchBackWhilePending: Story = {
  name: "すべてのパッチ / 切り替え中の押し直し・消失後の再送・応答後の抑止",
  render: ({ initialLive, onOp }) => <PendingSwitchHarness initialLive={initialLive} onOp={onOp} />,
  play: async ({ args }) => {
    const body = within(document.body);
    const row1 = await body.findByRole("button", { name: /1.*歪み（直列）/ });
    const row2 = await body.findByRole("button", { name: /2.*広がり（並列）/ });
    // 1. p1 発音中に p2 を押す（応答待ち）
    await userEvent.click(row2);
    await expect(args.onOp).toHaveBeenNthCalledWith(1, { op: "goto_patch", patch: "p2" });
    // 2. 要求が失われた想定で同じ p2 を押し直しても、詰まらずに送られる
    await userEvent.click(row2);
    await expect(args.onOp).toHaveBeenNthCalledWith(2, { op: "goto_patch", patch: "p2" });
    // 3. 返事待ちのまま元の p1 を押し直しても、捨てられずに送られる
    await userEvent.click(row1);
    await expect(args.onOp).toHaveBeenNthCalledWith(3, { op: "goto_patch", patch: "p1" });
    // 4. もう一度 p2 を押してサーバーの応答（p2）が届いた後、p2 を再タップすると抑止される
    await userEvent.click(row2);
    await expect(args.onOp).toHaveBeenNthCalledWith(4, { op: "goto_patch", patch: "p2" });
    await waitFor(() =>
      expect(body.getByRole("button", { name: /2.*広がり（並列）/ })).toHaveAttribute(
        "aria-pressed",
        "true",
      ),
    );
    await userEvent.click(row2);
    await expect(args.onOp).toHaveBeenCalledTimes(4);
  },
};

/** 下の操作バーから名前を変更する */
export const RenameSelectedPatch: Story = {
  name: "操作バー / 選択中のパッチの名前を変更する",
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "歪み（直列） の名前を変更" }));
    const dialog = await body.findByRole("dialog", { name: "パッチ名を変更" });
    const field = within(dialog).getByRole("textbox", { name: "パッチ名" }) as HTMLInputElement;
    await waitFor(() => {
      expect(field).toHaveValue("歪み（直列）");
      expect(field).toHaveFocus();
      expect(field.selectionStart).toBe(0);
      expect(field.selectionEnd).toBe("歪み（直列）".length);
    });
    await userEvent.clear(field);
    await userEvent.type(field, "メインの歪み");
    await userEvent.click(within(dialog).getByRole("button", { name: "変更" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "patch_rename", id: "p1", name: "メインの歪み" });
    const bar = document.querySelector(".library-action-bar") as HTMLElement;
    await waitFor(() => expect(within(bar).getByText("メインの歪み")).toBeVisible());
  },
};

/** 複製は開かずに一覧へ足す（演奏位置を変えない） */
export const CopyPatch: Story = {
  name: "操作バー / 選択中のパッチを複製する",
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "歪み（直列） を複製" }));
    await expect(args.onOp).toHaveBeenCalledWith({
      op: "patch_add",
      name: "歪み（直列） のコピー",
      from: "p1",
    });
    await waitFor(() => expect(body.getByText("歪み（直列） のコピー")).toBeVisible());
    await expect(args.onOp).not.toHaveBeenCalledWith(expect.objectContaining({ op: "goto_patch" }));
  },
};

/** 選択中のパッチを消すと、サーバーと同じく 1 つ前（先頭を消したときは次）のパッチが選択される */
export const RemoveUsedPatch: Story = {
  name: "操作バー / パッチの削除で確認し、1 つ前のパッチへ移る",
  args: {
    initialLive: {
      ...MOCK_LIVE,
      patches: [
        ...MOCK_LIVE.patches,
        {
          ...MOCK_LIVE.patches[0],
          id: "p3",
          name: "クリーン（3番目）",
        },
      ],
      position: { patch: "p3", scene: MOCK_LIVE.patches[0].scenes[0].id, setlist: null, at: 0 },
    },
  },
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "クリーン（3番目） を削除" }));
    const confirm = await body.findByRole("dialog", { name: "パッチを削除しますか？" });
    await waitFor(() => expect(within(confirm).getByText("「クリーン（3番目）」")).toBeVisible());
    await userEvent.click(within(confirm).getByRole("button", { name: "削除" }));
    await expect(args.onOp).toHaveBeenCalledWith({
      op: "patch_remove",
      id: "p3",
      with_setlists: false,
    });
    const bar = document.querySelector(".library-action-bar") as HTMLElement;
    // 先頭（p1）ではなく 1 つ前（p2）へ移る
    await waitFor(() => expect(within(bar).getByText("広がり（並列）")).toBeVisible());
  },
};

export const ReorderByKeyboard: Story = {
  name: "曲順 / ≡ で並べ替える（キーボードでは上下の矢印）",
  args: {
    initialLive: liveInSetlist("l1", 0),
  },
  play: async ({ args }) => {
    const body = within(document.body);
    fireEvent.keyDown(await body.findByRole("button", { name: "歪み（直列） を並べ替え" }), {
      key: "ArrowDown",
    });
    await expect(args.onOp).toHaveBeenCalledWith({ op: "setlist_move", id: "l1", from: 0, to: 1 });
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
    await waitFor(() =>
      expect(body.queryByRole("button", { name: "広がり（並列） をセットリストから外す" })).toBeNull(),
    );
  },
};

export const RemoveSetlist: Story = {
  name: "セットリストの削除 / 右上のアイコンから確かめて消し、すべてのパッチへ戻る",
  args: { initialLive: liveInSetlist("l2", 0) },
  play: async ({ args }) => {
    const body = within(document.body);
    await userEvent.click(await body.findByRole("button", { name: "セットリストを削除" }));
    const confirm = await body.findByRole("dialog", { name: "セットリストを削除しますか？" });
    await waitFor(() => expect(within(confirm).getByText("「2/3 渋谷」")).toBeVisible());
    await expect(confirm.querySelector(".settings-confirm-note")).toBeNull();
    await userEvent.click(within(confirm).getByRole("button", { name: "削除" }));
    await expect(args.onOp).toHaveBeenCalledWith({ op: "setlist_remove", id: "l2" });
    await waitFor(() => expect(body.queryByRole("textbox", { name: "セットリスト名" })).toBeNull());
    await expect(document.querySelector(".library-heading-title")).toHaveTextContent("すべてのパッチ");
  },
};

/** 同じパッチが 2 回並んでも、押した行の位置で開く（一覧は開いたまま） */
export const OpenFromSetlist: Story = {
  name: "曲順 / 押した行の位置で開き一覧は開いたまま",
  args: { initialLive: liveInSetlist("l2", 0) },
  play: async ({ args }) => {
    const body = within(document.body);
    const rightCol = document.querySelector(".library-col-right") as HTMLElement;
    const second = (await within(rightCol).findByText("2")).closest("button") as HTMLElement;
    await userEvent.click(second);
    await expect(args.onOp).toHaveBeenCalledWith({ op: "goto_setlist", setlist: "l2", at: 1 });
    await waitFor(() =>
      expect(body.getByRole("dialog", { name: "パッチとセットリスト" })).toBeVisible(),
    );
  },
};

/** 名前が長いパッチとセットリストが混在する状態 */
export const LongNames: Story = {
  name: "長い名前が混在した状態",
  args: {
    initialLive: {
      ...MOCK_LIVE,
      setlists: MOCK_LIVE.setlists.map((l) =>
        l.id === "l1" ? { ...l, name: "2026/12/26 下北沢 SHELTER 年末ワンマンライブ" } : l,
      ),
      patches: MOCK_LIVE.patches.map((p) =>
        p.id === "p1"
          ? { ...p, name: "イントロのクリーントーンから激しい歪みリフへ切り替えるパッチ" }
          : p,
      ),
      draft: true,
    },
  },
};

/** 狭い画面では戻るボタンで左列へ戻り、セットリストを選んで右列へ進む */
export const SidebarNavigation: Story = {
  name: "左列と右列の切り替え（セットリストを選ぶ）",
  play: async () => {
    const body = within(document.body);
    const root = document.querySelector(".library-body") as HTMLElement;
    const leftCol = document.querySelector(".library-col-left") as HTMLElement;
    const rightCol = document.querySelector(".library-col-right") as HTMLElement;
    const back = document.querySelector(".library-back button") as HTMLButtonElement | null;
    if (back && getComputedStyle(back.parentElement!).display !== "none") {
      await expect(leftCol).toHaveAttribute("inert");
      await expect(rightCol).not.toHaveAttribute("inert");
      await userEvent.click(back);
      await waitFor(() => expect(root).toHaveAttribute("data-detail", "false"));
      await expect(rightCol).toHaveAttribute("inert");
      await expect(leftCol).not.toHaveAttribute("inert");
    }
    const sidebar = document.querySelector(".library-col-left") as HTMLElement;
    await userEvent.click(await within(sidebar).findByRole("button", { name: /2\/3 渋谷/ }));
    await waitFor(() => expect(root).toHaveAttribute("data-detail", "true"));
    if (back && getComputedStyle(back.parentElement!).display !== "none") {
      await expect(leftCol).toHaveAttribute("inert");
      await expect(rightCol).not.toHaveAttribute("inert");
    }
    await expect(await body.findByRole("textbox", { name: "セットリスト名" })).toHaveValue("2/3 渋谷");
  },
};
