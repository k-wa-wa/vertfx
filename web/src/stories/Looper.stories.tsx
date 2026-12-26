import type { Meta, StoryObj } from "@storybook/react-vite";
import { expect, fn, userEvent, within } from "storybook/test";
import { useState } from "react";
import type { Live, LiveOp, LooperMeter, SwitchAction } from "../api";
import { InspectorPanel } from "../InspectorPanel";
import { LooperBar } from "../LooperBar";
import { LooperPreview } from "../LooperNode";
import { findProduct } from "../mocks/catalog";
import { makeNode, makeServerState, MOCK_LIVE, STATUS_NORMAL } from "../mocks/fixtures";

const LOOPER_PRODUCT = {
  id: "looper",
  genre: "routing",
  name: "ルーパー",
  subtitle: "トラック数無制限 · 共通長（最長 5 分）· 重ね録りと取り消し",
  params: [
    {
      id: "level",
      label: "レベル",
      unit: "dB",
      min: -40,
      max: 6,
      default: 0,
      scale: "linear" as const,
      display: "db" as const,
      advanced: false,
    },
  ],
  presets: [],
  preview_size: [340, 152] as [number, number],
};

const METER_PLAYING: LooperMeter = {
  phase: "playing",
  loop_len: 12.4,
  position: 4.8,
  selected: 2,
  can_undo: true,
  can_redo: false,
  memory_full: false,
  used_bytes: 4 * 1024 * 1024,
  max_bytes: 256 * 1024 * 1024,
  tracks: [
    { id: 1, number: 1, muted: false, selected: false, state: "playing" },
    { id: 2, number: 2, muted: false, selected: true, state: "playing" },
    { id: 3, number: 3, muted: true, selected: false, state: "muted" },
  ],
};

const METER_MEMORY_FULL: LooperMeter = {
  ...METER_PLAYING,
  memory_full: true,
  used_bytes: 256 * 1024 * 1024,
};

function LooperInspectorHarness({
  initialLive = MOCK_LIVE,
  onOpSpy = () => {},
}: {
  initialLive?: Live;
  onOpSpy?: (op: LiveOp) => void;
}) {
  const [live, setLive] = useState<Live>(initialLive);
  const state = makeServerState({ live });
  const node = makeNode("lp1", "looper", 0, 0, { params: { level: 0 } });
  const product = findProduct("looper", state.catalog) ?? LOOPER_PRODUCT;

  const handleOp = (op: LiveOp) => {
    onOpSpy(op);
    if (op.op === "switch_assign" && op.looper && !op.patch && op.action) {
      const action: SwitchAction = op.action;
      setLive((prev) => ({
        ...prev,
        switches: prev.switches.map((sw) =>
          sw.id === op.id ? { ...sw, looper: { ...sw.looper, [op.press]: action } } : sw,
        ),
      }));
    } else if (op.op === "looper_mode") {
      setLive((prev) => ({ ...prev, looper_mode: op.on }));
    }
  };

  return (
    <div className="story-inspector-frame">
      <InspectorPanel
        node={node}
        product={product}
        state={state}
        status={{
          ...STATUS_NORMAL,
          node_meters: { ...STATUS_NORMAL.node_meters, lp1: { looper: METER_PLAYING } },
        }}
        paramValues={node.params}
        listeningOutId={null}
        bufferMs={150}
        stats={null}
        debug={false}
        onClose={() => {}}
        onChangeParam={() => {}}
        onDraggingParam={() => {}}
        onApplyPreset={() => {}}
        onToggleBypass={() => {}}
        onRemoveNode={() => {}}
        onSelectPort={() => {}}
        onSelectSample={() => {}}
        onSeek={() => {}}
        onListenOutput={() => {}}
        onChangeBufferMs={() => {}}
        onOpenMod={() => {}}
        onSpreadScene={() => {}}
        live={live}
        onLiveOp={handleOp}
      />
    </div>
  );
}

const meta = {
  title: "周辺画面/ルーパー (Looper)",
  component: LooperInspectorHarness,
} satisfies Meta<typeof LooperInspectorHarness>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Preview: Story = {
  name: "筐体プレビュー",
  render: () => (
    <div style={{ padding: 24 }}>
      <LooperPreview product={LOOPER_PRODUCT} />
    </div>
  ),
};

export const Panel: Story = {
  name: "面板（音量と足元の操作）",
  args: {
    onOpSpy: fn(),
  },
  play: async ({ canvasElement, args }) => {
    const panel = within(canvasElement);
    await expect(panel.getByText("足元の操作")).toBeVisible();
    await expect(panel.getByRole("button", { name: "初期値に戻す" })).toBeVisible();
    // バイパス電源ボタンは無い
    await expect(panel.queryByRole("button", { name: /の電源/ })).toBeNull();
    // スイッチ 1 の短押しを変える
    const selects = panel.getAllByRole("combobox");
    await userEvent.selectOptions(selects[0], JSON.stringify({ do: "looper_mute" }));
    await expect(args.onOpSpy).toHaveBeenCalledWith({
      op: "switch_assign",
      id: "w1",
      press: "short",
      patch: undefined,
      looper: true,
      action: { do: "looper_mute" },
    });
  },
};

export const PanelNoExitWarning: Story = {
  name: "面板（抜ける操作が未割り当ての注意）",
  args: {
    initialLive: {
      ...MOCK_LIVE,
      switches: MOCK_LIVE.switches.map((sw) => ({
        ...sw,
        looper: {
          short: { do: "looper_rec" },
          double: { do: "none" },
          long: { do: "none" },
        },
      })),
    },
  },
  play: async ({ canvasElement }) => {
    const panel = within(canvasElement);
    await expect(panel.getByText(/ルーパーを抜ける.*割り当てられていません/)).toBeVisible();
  },
};

export const ModeBarPlaying: Story = {
  name: "ルーパーモードのバー（再生中）",
  render: () => (
    <div style={{ width: "100%", maxWidth: 960 }}>
      <LooperBar meter={METER_PLAYING} onOp={fn()} />
    </div>
  ),
  play: async ({ canvasElement }) => {
    const bar = within(canvasElement);
    await expect(bar.getByRole("button", { name: "抜ける" })).toBeVisible();
    await expect(bar.getByRole("button", { name: "T1" })).toBeVisible();
    await expect(bar.getByRole("button", { name: "T2" })).toBeVisible();
    await expect(bar.getByRole("button", { name: "T3" })).toBeVisible();
  },
};

export const ModeBarMemoryFull: Story = {
  name: "ルーパーモードのバー（メモリ満杯）",
  render: () => (
    <div style={{ width: "100%", maxWidth: 960 }}>
      <LooperBar meter={METER_MEMORY_FULL} onOp={fn()} />
    </div>
  ),
};
