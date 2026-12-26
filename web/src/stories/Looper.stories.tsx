import type { Meta, StoryObj } from "@storybook/react-vite";
import { ReactFlowProvider } from "@xyflow/react";
import { useRef, useState } from "react";
import { expect, fn, userEvent, waitFor, within } from "storybook/test";
import type { Live, LiveOp, LooperMeter, SwitchAction } from "../api";
import { FlowWorkspace } from "../App";
import { InspectorPanel } from "../InspectorPanel";
import { LooperBar } from "../LooperBar";
import { LooperPreview } from "../LooperNode";
import { findProduct } from "../mocks/catalog";
import {
  GRAPH_SERIAL,
  liveInSetlist,
  makeNode,
  makeServerState,
  MOCK_LIVE,
  STATUS_NORMAL,
  SYSTEM_LATEST,
} from "../mocks/fixtures";
import { applyLiveOp } from "../mocks/live";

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
    } else if (op.op === "switch_assign" && op.looper && op.patch) {
      setLive((prev) => ({
        ...prev,
        patches: prev.patches.map((p) => {
          if (p.id !== op.patch) return p;
          const prevAssign = p.assigns[op.id] ?? {};
          const prevLooper = { ...(prevAssign.looper ?? {}) };
          if (op.action) prevLooper[op.press] = op.action;
          else delete prevLooper[op.press];
          return {
            ...p,
            assigns: { ...p.assigns, [op.id]: { ...prevAssign, looper: prevLooper } },
          };
        }),
      }));
    } else if (op.op === "looper_reset") {
      if (op.patch) {
        setLive((prev) => ({
          ...prev,
          patches: prev.patches.map((p) =>
            p.id !== op.patch
              ? p
              : {
                  ...p,
                  assigns: Object.fromEntries(
                    Object.entries(p.assigns).map(([k, v]) => [k, { ...v, looper: undefined }]),
                  ),
                },
          ),
        }));
      } else {
        setLive((prev) => ({ ...prev, switches: MOCK_LIVE.switches }));
      }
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
    // 初期値に戻すボタンが looper_reset を送る
    await userEvent.click(panel.getByRole("button", { name: "初期値に戻す" }));
    await expect(args.onOpSpy).toHaveBeenCalledWith({
      op: "looper_reset",
      patch: undefined,
    });
    // パッチごとの上書きに切り替えて編集できる
    await userEvent.click(panel.getByRole("tab", { name: "歪み（直列）" }));
    const patchSelects = panel.getAllByRole("combobox");
    await userEvent.selectOptions(patchSelects[0], JSON.stringify({ do: "looper_clear_all" }));
    await expect(args.onOpSpy).toHaveBeenCalledWith({
      op: "switch_assign",
      id: "w1",
      press: "short",
      patch: "p1",
      looper: true,
      action: { do: "looper_clear_all" },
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

export const PanelNoExitNonReleasing: Story = {
  name: "面板（離さない機器の長押しにしか抜けるが無い）",
  args: {
    initialLive: {
      ...MOCK_LIVE,
      switches: MOCK_LIVE.switches.map((sw, i) => ({
        ...sw,
        releases: i === 0 ? false : sw.releases,
        looper: {
          short: { do: "looper_rec" },
          double: { do: "none" },
          long: i === 0 ? { do: "looper_exit" } : { do: "none" },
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
  args: {
    onOpSpy: fn(),
  },
  render: ({ onOpSpy }) => (
    <div style={{ width: "100%", maxWidth: 960 }}>
      <LooperBar meter={METER_PLAYING} onOp={onOpSpy ?? (() => {})} />
    </div>
  ),
  play: async ({ canvasElement, args }) => {
    const bar = within(canvasElement);
    await expect(bar.getByRole("button", { name: "抜ける" })).toBeVisible();
    await expect(bar.getByRole("button", { name: /トラック 1/ })).toBeVisible();
    await expect(bar.getByRole("button", { name: /トラック 2.*選択中/ })).toBeVisible();
    await expect(bar.getByRole("button", { name: /トラック 3.*ミュート中/ })).toBeVisible();
    await userEvent.click(bar.getByRole("button", { name: "録音" }));
    await expect(args.onOpSpy).toHaveBeenCalledWith({
      op: "looper_action",
      action: { do: "looper_rec" },
    });
    await userEvent.click(bar.getByRole("button", { name: "抜ける" }));
    await expect(args.onOpSpy).toHaveBeenCalledWith({ op: "looper_mode", on: false });
  },
};

export const ModeBarEmptyUndoDisabled: Story = {
  name: "ルーパーモードのバー（取り消し不可時は無効）",
  render: () => (
    <div style={{ width: "100%", maxWidth: 960 }}>
      <LooperBar
        meter={{ ...METER_PLAYING, can_undo: false, can_redo: false }}
        onOp={fn()}
      />
    </div>
  ),
  play: async ({ canvasElement }) => {
    const bar = within(canvasElement);
    await expect(bar.getByRole("button", { name: "取り消し" })).toBeDisabled();
  },
};

export const ModeBarLocked: Story = {
  name: "ルーパーモードのバー（画面固定中）",
  args: {
    onOpSpy: fn(),
  },
  render: ({ onOpSpy }) => (
    <div style={{ width: "100%", maxWidth: 960 }}>
      <LooperBar meter={METER_PLAYING} locked onOp={onOpSpy ?? (() => {})} />
    </div>
  ),
  play: async ({ canvasElement, args }) => {
    const bar = within(canvasElement);
    await expect(bar.getByRole("button", { name: "録音" })).toBeDisabled();
    await expect(bar.getByRole("button", { name: "全消去" })).toBeDisabled();
    const exitBtn = bar.getByRole("button", { name: "抜ける" });
    await expect(exitBtn).not.toBeDisabled();
    await userEvent.click(exitBtn);
    await expect(args.onOpSpy).toHaveBeenCalledWith({ op: "looper_mode", on: false });
  },
};

export const ModeBarMemoryFull: Story = {
  name: "ルーパーモードのバー（メモリ満杯）",
  render: () => (
    <div style={{ width: "100%", maxWidth: 960 }}>
      <LooperBar meter={METER_MEMORY_FULL} onOp={fn()} />
    </div>
  ),
  play: async ({ canvasElement }) => {
    const bar = within(canvasElement);
    await expect(bar.getByText(/メモリ枠を使い切りました/)).toBeVisible();
  },
};

const LOOPER_GRAPH = {
  ...GRAPH_SERIAL,
  nodes: [...GRAPH_SERIAL.nodes, makeNode("lp1", "looper", 720, 310, { params: { level: 0 } })],
};

function LooperWorkspaceHarness({
  initialLive,
  footDemo = true,
  onOpSpy = () => {},
}: {
  initialLive: Live;
  footDemo?: boolean;
  onOpSpy?: (op: LiveOp) => void;
}) {
  const [live, setLive] = useState<Live>(initialLive);
  const draggingNodeIdsRef = useRef<Set<string>>(new Set());
  const state = makeServerState({ graph: LOOPER_GRAPH, live });
  const system = {
    ...SYSTEM_LATEST,
    developer: { ...SYSTEM_LATEST.developer, foot_demo: footDemo },
  };
  const status = {
    ...STATUS_NORMAL,
    node_meters: { ...STATUS_NORMAL.node_meters, lp1: { looper: METER_PLAYING } },
  };

  return (
    <div className="story-workspace-frame">
      <div className="app-shell">
        <ReactFlowProvider>
          <FlowWorkspace
            state={state}
            graph={LOOPER_GRAPH}
            live={live}
            midiSignal={null}
            status={status}
            system={system}
            connected
            listeningOutId="out1"
            bufferMs={150}
            stats={null}
            draggingNodeIdsRef={draggingNodeIdsRef}
            onSend={(cmd) => {
              if (cmd.t === "live") {
                onOpSpy(cmd.op);
                setLive((prev) => applyLiveOp(prev, cmd.op));
              }
            }}
            onSystemChange={() => {}}
            onChangeParam={() => {}}
            onDraggingParam={() => {}}
            onApplyPreset={() => {}}
            onListenOutput={() => {}}
            onChangeBufferMs={() => {}}
          />
        </ReactFlowProvider>
      </div>
    </div>
  );
}

export const WorkspaceEditing: Story = {
  name: "全体画面（編集中・ルーパーモードと足元スイッチ）",
  render: () => (
    <LooperWorkspaceHarness initialLive={{ ...liveInSetlist("l1", 0), looper_mode: true }} />
  ),
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    // 編集中はシーンバーではなく LooperBar を出し、トラック・位置・抜けるボタンが見える
    await expect(canvasElement.querySelector(".scene-bar")).toBeNull();
    const bar = within(canvas.getByRole("region", { name: "ルーパーの操作バー" }));
    await expect(bar.getByRole("button", { name: "抜ける" })).toBeVisible();
    await expect(bar.getByText("0:04 / 0:12")).toBeVisible();
    await expect(bar.getByRole("button", { name: /トラック 2.*選択中/ })).toBeVisible();
    // 足元スイッチ帯にルーパー中の割り当てと 2 回踏みが出ている
    const demo = within(canvas.getByRole("group", { name: "足元スイッチ（試用）" }));
    await expect(demo.getByText("新しいトラックに録音")).toBeVisible();
    await expect(demo.getByText(/2 回.*選択中に重ね録り/)).toBeVisible();
    await expect(demo.getByText(/長押し.*ルーパーを抜ける/)).toBeVisible();
    // ルーパーモードのバーの「抜ける」が枠内からはみ出さない
    const barRect = canvas.getByRole("region", { name: "ルーパーの操作バー" }).getBoundingClientRect();
    const exitRect = bar.getByRole("button", { name: "抜ける" }).getBoundingClientRect();
    await expect(exitRect.right).toBeLessThanOrEqual(barRect.right + 1);
  },
};

export const WorkspaceExitEditing: Story = {
  name: "全体画面（編集中・抜けるとシーンバーへ戻る）",
  args: {
    onOpSpy: fn(),
  },
  render: ({ onOpSpy }) => (
    <LooperWorkspaceHarness
      initialLive={{ ...liveInSetlist("l1", 0), looper_mode: true }}
      onOpSpy={onOpSpy}
    />
  ),
  play: async ({ canvasElement, args }) => {
    const canvas = within(canvasElement);
    const bar = within(canvas.getByRole("region", { name: "ルーパーの操作バー" }));
    await userEvent.click(bar.getByRole("button", { name: "抜ける" }));
    await expect(args.onOpSpy).toHaveBeenCalledWith({ op: "looper_mode", on: false });
    await waitFor(() => {
      expect(canvasElement.querySelector(".looper-bar")).toBeNull();
      expect(canvasElement.querySelector(".scene-bar")).toBeVisible();
    });
  },
};

export const WorkspaceLocked: Story = {
  name: "全体画面（固定中・Stage とルーパーバーと足元スイッチ）",
  render: () => (
    <LooperWorkspaceHarness initialLive={{ ...liveInSetlist("l1", 0), looper_mode: true }} />
  ),
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    await userEvent.click(await canvas.findByRole("button", { name: "画面を固定" }));
    // 固定中は Stage を残したまま下に LooperBar を出す
    await expect(canvasElement.querySelector(".stage-grid")).toBeVisible();
    await expect(canvasElement.querySelector(".scene-bar")).toBeNull();
    const barEl = canvas.getByRole("region", { name: "ルーパーの操作バー" });
    const bar = within(barEl);
    await expect(bar.getByRole("button", { name: "録音" })).toBeDisabled();
    await expect(bar.getByRole("button", { name: "全消去" })).toBeDisabled();
    const exitBtn = bar.getByRole("button", { name: "抜ける" });
    await expect(exitBtn).toBeVisible();
    await expect(exitBtn).not.toBeDisabled();
    await expect(bar.getByText("0:04 / 0:12")).toBeVisible();
    await expect(bar.getByRole("button", { name: /トラック 1/ })).toBeVisible();
    // 足元スイッチ帯も下に出て、重ならず枠内に収まっている
    const demoEl = canvas.getByRole("group", { name: "足元スイッチ（試用）" });
    const stageRect = (canvasElement.querySelector(".stage") as HTMLElement).getBoundingClientRect();
    const barRect = barEl.getBoundingClientRect();
    const demoRect = demoEl.getBoundingClientRect();
    await expect(barRect.top).toBeGreaterThanOrEqual(stageRect.bottom - 1);
    await expect(demoRect.top).toBeGreaterThanOrEqual(barRect.bottom - 1);
    const exitRect = exitBtn.getBoundingClientRect();
    await expect(exitRect.right).toBeLessThanOrEqual(barRect.right + 1);
  },
};

export const WorkspaceExitLocked: Story = {
  name: "全体画面（固定中・抜けても固定は解かれない）",
  args: {
    onOpSpy: fn(),
  },
  render: ({ onOpSpy }) => (
    <LooperWorkspaceHarness
      initialLive={{ ...liveInSetlist("l1", 0), looper_mode: true }}
      onOpSpy={onOpSpy}
    />
  ),
  play: async ({ canvasElement, args }) => {
    const canvas = within(canvasElement);
    await userEvent.click(await canvas.findByRole("button", { name: "画面を固定" }));
    const bar = within(canvas.getByRole("region", { name: "ルーパーの操作バー" }));
    await expect(bar.getByRole("button", { name: "録音" })).toBeDisabled();
    const exitBtn = bar.getByRole("button", { name: "抜ける" });
    await expect(exitBtn).not.toBeDisabled();
    await userEvent.click(exitBtn);
    await expect(args.onOpSpy).toHaveBeenCalledWith({ op: "looper_mode", on: false });
    await waitFor(() => {
      expect(canvasElement.querySelector(".looper-bar")).toBeNull();
      expect(canvasElement.querySelector(".stage-grid")).toBeVisible();
      expect(canvasElement.querySelector(".scene-bar")).toBeNull();
    });
  },
};

const MANY_TRACKS_METER: LooperMeter = {
  ...METER_PLAYING,
  selected: 20,
  tracks: Array.from({ length: 20 }, (_, i) => ({
    id: i + 1,
    number: i + 1,
    muted: i % 5 === 2,
    selected: i === 19,
    state: i === 19 ? ("recording" as const) : i % 5 === 2 ? ("muted" as const) : ("playing" as const),
  })),
};

export const ModeBarManyTracks: Story = {
  name: "ルーパーモードのバー（多数トラック・選択中へ自動寄せ）",
  render: () => (
    <div style={{ width: "100%", maxWidth: 960 }}>
      <LooperBar meter={MANY_TRACKS_METER} locked onOp={fn()} />
    </div>
  ),
  play: async ({ canvasElement }) => {
    const row = canvasElement.querySelector(".looper-track-row") as HTMLElement;
    const selected = canvasElement.querySelector('[data-selected="true"]') as HTMLElement;
    await waitFor(() => {
      const rowRect = row.getBoundingClientRect();
      const selRect = selected.getBoundingClientRect();
      expect(selRect.left).toBeGreaterThanOrEqual(rowRect.left - 1);
      expect(selRect.right).toBeLessThanOrEqual(rowRect.right + 1);
    });
  },
};
