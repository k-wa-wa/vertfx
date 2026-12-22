import type { Meta, StoryObj } from "@storybook/react-vite";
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
    demoOpen: false,
    onOpenSettings: noop,
    onLock: noop,
    onOpenLibrary: noop,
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
export const InSetlist: Story = {
  name: "セットリストの中（名前と何曲目か）",
  args: {
    live: liveInSetlist("l1", 0),
  },
};

export const Locked: Story = {
  name: "画面を固定中（次のパッチを大きく出し、長押しで解除）",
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
    demoOpen: true,
    live: { ...MOCK_LIVE, demo: true },
  },
};
