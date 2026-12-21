import type { Meta, StoryObj } from "@storybook/react-vite";
import { TopBar } from "../TopBar";
import {
  GRAPH_SERIAL,
  liveInSong,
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
    view: "wire",
    locked: false,
    demoOpen: false,
    onOpenSettings: noop,
    onChangeView: noop,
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

export const RowViewInSong: Story = {
  name: "一列を表示中（曲の途中のシーン名）",
  args: {
    view: "row",
    live: liveInSong("g1", 2),
  },
};

export const Locked: Story = {
  name: "画面を固定中（パッチ名・切り替え・設定を押せない）",
  args: {
    view: "row",
    locked: true,
    live: liveInSong("g1", 5),
  },
};

export const LiveDemo: Story = {
  name: "試用モード（足元スイッチの開閉ボタン）",
  args: {
    view: "row",
    demoOpen: true,
    live: { ...MOCK_LIVE, demo: true },
  },
};
