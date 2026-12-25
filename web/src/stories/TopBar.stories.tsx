import type { Meta, StoryObj } from "@storybook/react-vite";
import { expect, fn, userEvent, within } from "storybook/test";
import { TopBar } from "../TopBar";
import {
  GRAPH_SERIAL,
  liveInSetlist,
  makeServerState,
  MOCK_LIVE,
  MOCK_DEVICES,
  STATUS_NORMAL,
  STATUS_WARN,
} from "../mocks/fixtures";

const noop = () => {};

const meta = {
  title: "周辺画面/上部バー (TopBar)",
  component: TopBar,
  args: {
    state: makeServerState(),
    graph: GRAPH_SERIAL,
    status: STATUS_NORMAL,
    connected: true,
    debug: false,
    hasRollback: false,
    live: MOCK_LIVE,
    locked: false,
    footDemo: false,
    demoOpen: false,
    onOpenSettings: noop,
    onLock: noop,
    onOpenLibrary: fn(),
    onRename: fn(),
    onSave: fn(),
    onToggleDemo: noop,
  },
} satisfies Meta<typeof TopBar>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Normal: Story = {
  name: "通常（計測バーなし）",
};

export const DebugNormal: Story = {
  name: "計測バーあり（通常値）",
  args: {
    debug: true,
    state: makeServerState({ interface: "usb-audio", devices: MOCK_DEVICES }),
    status: STATUS_NORMAL,
  },
};

export const DebugWarn: Story = {
  name: "計測バーあり（警告状態）",
  args: {
    debug: true,
    state: makeServerState({ interface: "usb-audio", devices: MOCK_DEVICES }),
    status: STATUS_WARN,
  },
};

export const DebugRtFailed: Story = {
  name: "計測バーあり（RT 優先度無効）",
  args: {
    debug: true,
    state: makeServerState({ interface: "usb-audio", devices: MOCK_DEVICES }),
    status: {
      ...STATUS_NORMAL,
      audio_rt: {
        state: "failed",
        thread: "device",
        policy_ok: false,
        priority: null,
        policy_error: "Operation not permitted (os error 1)",
        affinity_configured: true,
        affinity_ok: false,
        affinity_error: "Invalid argument (os error 22)",
        cpus: "2",
      },
    },
  },
};

export const DebugRtAffinityFailed: Story = {
  name: "計測バーあり（コア固定のみ失敗）",
  args: {
    debug: true,
    state: makeServerState({ interface: "usb-audio", devices: MOCK_DEVICES }),
    status: {
      ...STATUS_NORMAL,
      audio_rt: {
        state: "failed",
        thread: "device",
        policy_ok: true,
        priority: 70,
        policy_error: null,
        affinity_configured: true,
        affinity_ok: false,
        affinity_error: "Invalid argument (os error 22)",
        cpus: "2",
      },
    },
  },
};

export const DebugInputRtFailed: Story = {
  name: "計測バーあり（入力 RT 無効）",
  args: {
    debug: true,
    state: makeServerState({ interface: "usb-audio", devices: MOCK_DEVICES }),
    status: {
      ...STATUS_NORMAL,
      audio_input_rt: {
        state: "failed",
        thread: "input",
        policy_ok: false,
        priority: null,
        policy_error: "Operation not permitted (os error 1)",
        affinity_configured: true,
        affinity_ok: true,
        affinity_error: null,
        cpus: "2",
      },
    },
  },
};

export const RollbackDot: Story = {
  name: "ロールバック通知ドットあり",
  args: {
    hasRollback: true,
  },
};

export const Disconnected: Story = {
  name: "サーバー未接続",
  args: {
    connected: false,
    status: null,
  },
};

/** セットリストを開いていないときは、パッチ名の上に「パッチ」とだけ出す */
/** 何曲目かはパッチ名の頭に番号で出す（名前の日付「1/12」と見分けられるよう分数にしない） */
export const InSetlist: Story = {
  name: "セットリストの中（名前と何曲目か）",
  args: {
    live: liveInSetlist("l1", 1),
  },
  play: async ({ canvasElement }) => {
    const patch = canvasElement.querySelector(".topbar-patch") as HTMLElement;
    await expect(within(patch).getByText("1/12 下北沢")).toBeVisible();
    await expect(within(patch).getByRole("textbox", { name: "パッチ名" })).toHaveValue("広がり（並列）");
    await expect(patch.querySelector(".patch-number")).toHaveTextContent(/^2$/);
    await expect(patch).not.toHaveTextContent("2/2");
  },
};

/** セットリストの外では番号を付けない */
export const OutsideSetlist: Story = {
  name: "セットリストの外（パッチ名だけ）",
  play: async ({ canvasElement }) => {
    const patch = canvasElement.querySelector(".topbar-patch") as HTMLElement;
    await expect(within(patch).getByRole("textbox", { name: "パッチ名" })).toHaveValue("歪み（直列）");
    await expect(patch.querySelector(".patch-number")).toBeNull();
    await expect(patch.querySelector(".topbar-patch-where")).toBeNull();
  },
};

/** 保存ボタンはいつもパッチ名の隣にあり、保存していない変更が無いあいだは押せない */
export const NoDraft: Story = {
  name: "保存していない変更なし（保存ボタンは押せない）",
  play: async ({ canvasElement }) => {
    await expect(within(canvasElement).getByRole("button", { name: "保存" })).toBeDisabled();
  },
};

/** 保存していない変更があると、保存ボタンが強調されて押せるようになる */
export const Draft: Story = {
  name: "保存していない変更あり（保存ボタンを押せる）",
  args: {
    live: { ...MOCK_LIVE, draft: true },
  },
  play: async ({ canvasElement, args }) => {
    await userEvent.click(within(canvasElement).getByRole("button", { name: "保存" }));
    await expect(args.onSave).toHaveBeenCalledTimes(1);
  },
};

/** 固定中は保存ボタンを隠す（演奏中に押さない。パッチ名も「演奏中」に変わる） */
export const LockedWithDraft: Story = {
  name: "画面を固定中（保存していない変更があっても保存ボタンを隠す）",
  args: {
    locked: true,
    live: { ...MOCK_LIVE, draft: true },
  },
  play: async ({ canvasElement }) => {
    await expect(within(canvasElement).queryByRole("button", { name: "保存" })).toBeNull();
  },
};

export const Locked: Story = {
  name: "画面を固定中（設定を隠し、長押しで解除）",
  args: {
    locked: true,
    live: liveInSetlist("l1", 0),
  },
};

export const LockedAtLast: Story = {
  name: "画面を固定中（セットリストの最後）",
  args: {
    locked: true,
    live: liveInSetlist("l1", 1),
  },
};

export const LiveDemo: Story = {
  name: "試用モード（足元スイッチの開閉ボタン）",
  args: {
    footDemo: true,
    demoOpen: true,
  },
  play: async ({ canvasElement }) => {
    await expect(within(canvasElement).getByRole("button", { name: "足元スイッチ（試用）" })).toBeVisible();
  },
};

/** 足元スイッチ（試用）を使えないときは、開閉ボタンを出さない */
export const NoLiveDemo: Story = {
  name: "試用でないとき（足元スイッチの開閉ボタンなし）",
  play: async ({ canvasElement }) => {
    await expect(within(canvasElement).queryByRole("button", { name: "足元スイッチ（試用）" })).toBeNull();
  },
};

/** パッチ名はいつも入力欄で、その場で書き換えて Enter で確定する。一覧は ⌄ で開く */
export const RenamePatch: Story = {
  name: "パッチ名をその場で書き換える（一覧は ⌄ で開く）",
  play: async ({ canvasElement, args }) => {
    const canvas = within(canvasElement);
    const field = canvas.getByRole("textbox", { name: "パッチ名" });
    await expect(field).toHaveValue("歪み（直列）");
    await userEvent.clear(field);
    await userEvent.type(field, " クランチ {Enter}");
    await expect(args.onRename).toHaveBeenCalledWith("クランチ");
    await expect(field).not.toHaveFocus();
    await expect(args.onOpenLibrary).not.toHaveBeenCalled();
    await userEvent.click(canvas.getByRole("button", { name: "パッチとセットリスト" }));
    await expect(args.onOpenLibrary).toHaveBeenCalledTimes(1);
  },
};

/** Esc では書いた分を捨てて元の名前に戻す */
export const RenameCancelled: Story = {
  name: "パッチ名の書き換えを Esc で取り消す",
  play: async ({ canvasElement, args }) => {
    const field = within(canvasElement).getByRole("textbox", { name: "パッチ名" });
    await userEvent.type(field, "やめる{Escape}");
    await expect(args.onRename).not.toHaveBeenCalled();
    await expect(field).toHaveValue("歪み（直列）");
  },
};
