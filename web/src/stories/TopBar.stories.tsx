import type { Meta, StoryObj } from "@storybook/react-vite";
import { TopBar } from "../TopBar";
import {
  GRAPH_SERIAL,
  LIVE_DEMO_STATE,
  makeServerState,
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
    onOpenSettings: noop,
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

export const WithLiveSong: Story = {
  name: "曲・パッチ選択ピルとライブボタン",
  args: {
    live: LIVE_DEMO_STATE,
    liveMode: false,
    onToggleLiveMode: noop,
    onOpenLiveSheet: noop,
  },
};

export const LiveModeActive: Story = {
  name: "ライブモード ON",
  args: {
    live: { ...LIVE_DEMO_STATE, boost: true },
    liveMode: true,
    onToggleLiveMode: noop,
    onOpenLiveSheet: noop,
  },
};
