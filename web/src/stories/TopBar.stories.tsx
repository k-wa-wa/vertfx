import type { Meta, StoryObj } from "@storybook/react-vite";
import { TopBar } from "../TopBar";
import {
  GRAPH_SERIAL,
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
