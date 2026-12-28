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
    onOpenSettings: noop,
    onLock: noop,
    onOpenLibrary: fn(),
    onSave: fn(),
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

const pipeline = {
  cpu: "3",
  main_load: 0.45,
  helper_load: 0.51,
  wait_misses: 0,
  error: null,
  stalled: false,
};

/** 直近の増分がゼロでも、録音・再生と補助待ちの累計を残す。 */
export const StreamXruns: Story = {
  name: "計測バーあり（途切れと補助待ちの累計）",
  args: {
    debug: true,
    state: makeServerState({ interface: "usb-audio", devices: MOCK_DEVICES }),
    status: {
      ...STATUS_NORMAL,
      output_xruns_total: 5,
      input_xruns_total: 3,
      pipeline: { ...pipeline, wait_misses: 2 },
    },
  },
  play: async ({ canvasElement }) => {
    const bar = within(canvasElement);
    await expect(bar.getByText("再生の途切れ 累計 5 回")).toBeVisible();
    await expect(bar.getByText("録音の途切れ 累計 3 回")).toBeVisible();
    await expect(bar.getByText("補助待ちで超過 累計 2 回")).toBeVisible();
    await expect(bar.getByText("入力の不足 直近 0 サンプル")).toBeVisible();
  },
};

export const DualCore: Story = {
  name: "計測バーあり（2 コア）",
  args: { debug: true, status: { ...STATUS_NORMAL, dsp_load: 0.53, pipeline } },
};

export const HelperLate: Story = {
  name: "計測バーあり（補助待ちで超過）",
  args: {
    debug: true,
    status: { ...STATUS_WARN, dsp_load: 1.05, pipeline: { ...pipeline, helper_load: 1.03, wait_misses: 2 } },
  },
};

export const HelperFailed: Story = {
  name: "計測バーあり（補助の起動失敗）",
  args: {
    debug: true,
    status: {
      ...STATUS_NORMAL,
      pipeline: { ...pipeline, helper_load: 0, error: "補助コア 3 に固定できません。" },
    },
  },
};

export const HelperStopped: Story = {
  name: "計測バーあり（補助の応答停止）",
  args: { debug: true, status: { ...STATUS_WARN, pipeline: { ...pipeline, stalled: true } } },
};

export const PlayingHelperStopped: Story = {
  name: "演奏中（補助の応答停止）",
  args: { ...HelperStopped.args, debug: false, locked: true },
};

export const PlayingSingleCore: Story = {
  name: "演奏中（1 コアで再開）",
  args: {
    locked: true,
    status: {
      ...STATUS_NORMAL,
      pipeline: { ...pipeline, helper_load: 0, error: "補助スレッドの応答が途絶えたため、再起動まで補助を停止します。" },
    },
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

export const ThermalNormal: Story = {
  name: "計測バーあり（CPU 温度・通常）",
  args: {
    debug: true,
    state: makeServerState({ interface: "usb-audio", devices: MOCK_DEVICES }),
    status: {
      ...STATUS_NORMAL,
      thermal: { temp_c: 52.3, throttled: false, throttled_occurred: false },
    },
  },
  play: async ({ canvasElement }) => {
    const bar = within(canvasElement);
    const chip = bar.getByText("CPU 52.3℃");
    await expect(chip).toBeVisible();
    await expect(chip).toHaveAttribute("data-tone", "neutral");
  },
};

export const ThermalThrottled: Story = {
  name: "計測バーあり（CPU 温度・温度制限中）",
  args: {
    debug: true,
    state: makeServerState({ interface: "usb-audio", devices: MOCK_DEVICES }),
    status: {
      ...STATUS_NORMAL,
      thermal: { temp_c: 81.2, throttled: true, throttled_occurred: true },
    },
  },
  play: async ({ canvasElement }) => {
    const bar = within(canvasElement);
    const chip = bar.getByText("CPU 81.2℃（温度制限中）");
    await expect(chip).toBeVisible();
    await expect(chip).toHaveAttribute("data-tone", "warn");
    await expect(chip.closest("[title]")).toHaveAttribute(
      "title",
      "起動後に温度制限が発生したことがあります",
    );
  },
};

export const ThermalUnavailable: Story = {
  name: "計測バーあり（CPU 温度・値なし）",
  args: {
    debug: true,
    state: makeServerState({ interface: "usb-audio", devices: MOCK_DEVICES }),
    status: {
      ...STATUS_NORMAL,
      thermal: null,
    },
  },
  play: async ({ canvasElement }) => {
    const bar = within(canvasElement);
    await expect(bar.queryByText(/CPU .*℃/)).toBeNull();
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

/** セットリストの中では、セットリスト名と番号、パッチ名を表示する。押すと一覧が開く */
export const InSetlist: Story = {
  name: "セットリストの中（名前と番号）",
  args: {
    live: liveInSetlist("l1", 1),
  },
  play: async ({ canvasElement, args }) => {
    const patch = canvasElement.querySelector(".topbar-patch") as HTMLButtonElement;
    await expect(within(patch).getByText("1/12 下北沢")).toBeVisible();
    await expect(patch.querySelector(".patch-number")).toHaveTextContent(/^2$/);
    await expect(patch.querySelector(".topbar-patch-title")).toHaveTextContent("広がり（並列）");
    await expect(patch).not.toHaveTextContent("2/2");
    await expect(within(canvasElement).queryByRole("button", { name: "足元スイッチ（試用）" })).toBeNull();
    await userEvent.click(patch);
    await expect(args.onOpenLibrary).toHaveBeenCalledTimes(1);
  },
};

/** セットリストの外でも、パッチ一覧の順番を番号で表示する */
export const OutsideSetlist: Story = {
  name: "セットリストの外（一覧の番号）",
  args: {
    live: { ...MOCK_LIVE, position: { ...MOCK_LIVE.position, patch: "p2" } },
  },
  play: async ({ canvasElement }) => {
    const patch = canvasElement.querySelector(".topbar-patch") as HTMLButtonElement;
    await expect(patch.querySelector(".patch-number")).toHaveTextContent(/^2$/);
    await expect(patch.querySelector(".topbar-patch-title")).toHaveTextContent("広がり（並列）");
    await expect(patch.querySelector(".topbar-patch-where")).toBeNull();
  },
};

/** 保存ボタンはいつもパッチ名の隣にあり、保存していない変更が無いあいだは押せない */
export const NoDraft: Story = {
  name: "保存していない変更なし（保存ボタンは押せない・斜体なし）",
  play: async ({ canvasElement }) => {
    await expect(within(canvasElement).getByRole("button", { name: "保存" })).toBeDisabled();
    const title = canvasElement.querySelector(".topbar-patch-title") as HTMLElement;
    await expect(getComputedStyle(title).fontStyle).toBe("normal");
  },
};

/** 保存していない変更があると、名前が斜体になり、保存ボタンが強調されて押せるようになる */
export const Draft: Story = {
  name: "保存していない変更あり（斜体・保存ボタンを押せる）",
  args: {
    live: { ...MOCK_LIVE, draft: true },
  },
  play: async ({ canvasElement, args }) => {
    const patch = canvasElement.querySelector(".topbar-patch") as HTMLElement;
    await expect(patch).toHaveAttribute("data-draft", "true");
    const title = canvasElement.querySelector(".topbar-patch-title") as HTMLElement;
    await expect(getComputedStyle(title).fontStyle).toBe("italic");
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

export const LongName: Story = {
  name: "長いパッチ名・セットリスト名",
  args: {
    live: {
      ...liveInSetlist("l1", 0),
      setlists: MOCK_LIVE.setlists.map((l) =>
        l.id === "l1" ? { ...l, name: "2026/12/26 下北沢 SHELTER 年末ワンマンライブ 昼の部" } : l,
      ),
      patches: MOCK_LIVE.patches.map((p) =>
        p.id === "p1" ? { ...p, name: "イントロのフィードバックから激しい歪みリフへ切り替えるパッチ" } : p,
      ),
      draft: true,
    },
  },
};
