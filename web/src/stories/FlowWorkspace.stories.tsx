import type { Meta, StoryObj } from "@storybook/react-vite";
import { ReactFlowProvider } from "@xyflow/react";
import { useMemo, useRef, useState } from "react";
import { expect, userEvent, within } from "storybook/test";
import type { Graph, ServerState, Status, SystemState } from "../api";
import { FlowWorkspace } from "../App";
import { PcmPlayer } from "../audio";
import {
  GRAPH_PARALLEL_SWITCHER,
  GRAPH_SERIAL,
  GRAPH_WITH_MISSING,
  makeServerState,
  MOCK_DEVICES,
  STATUS_NORMAL,
  STATUS_WARN,
  SYSTEM_LATEST,
} from "../mocks/fixtures";

const noop = () => {};

function WorkspaceHarness({
  initialState,
  initialGraph,
  status,
  initialSystem,
  connected = true,
  listeningOutId = null,
}: {
  initialState: ServerState;
  initialGraph: Graph;
  status: Status | null;
  initialSystem: SystemState;
  connected?: boolean;
  listeningOutId?: string | null;
}) {
  const [graph, setGraph] = useState(initialGraph);
  const player = useMemo(() => new PcmPlayer(), []);
  const draggingNodeIdsRef = useRef<Set<string>>(new Set());
  const [system, setSystem] = useState<SystemState | null>(initialSystem);

  return (
    <div className="story-workspace-frame">
      <ReactFlowProvider>
        <FlowWorkspace
          state={initialState}
          graph={graph}
          status={status}
          system={system}
          connected={connected}
          listeningOutId={listeningOutId}
          bufferMs={150}
          stats={null}
          player={player}
          draggingNodeIdsRef={draggingNodeIdsRef}
          onSend={noop}
          onSystemChange={setSystem}
          onChangeParam={(id, param, value) => setGraph((prev) => ({
            ...prev,
            nodes: prev.nodes.map((node) => node.id === id
              ? { ...node, params: { ...node.params, [param]: value } }
              : node),
          }))}
          onDraggingParam={noop}
          onApplyPreset={noop}
          onPlayInput={noop}
          onListenOutput={noop}
          onChangeBufferMs={noop}
        />
      </ReactFlowProvider>
    </div>
  );
}

const meta = {
  title: "配線キャンバス/見本配線 (FlowWorkspace)",
  component: WorkspaceHarness,
  args: {
    initialState: makeServerState(),
    initialGraph: GRAPH_SERIAL,
    status: STATUS_NORMAL,
    initialSystem: SYSTEM_LATEST,
    connected: true,
    listeningOutId: "out1",
  },
} satisfies Meta<typeof WorkspaceHarness>;

export default meta;
type Story = StoryObj<typeof meta>;

export const SerialBasic: Story = {
  name: "直列の基本形（計測バーなし）",
  args: {
    initialState: makeServerState({ graph: GRAPH_SERIAL }),
    initialGraph: GRAPH_SERIAL,
    status: STATUS_NORMAL,
    initialSystem: SYSTEM_LATEST,
  },
};

export const ParallelSwitcherDebug: Story = {
  name: "スイッチャー並列＋計測表示あり",
  args: {
    initialState: makeServerState({
      graph: GRAPH_PARALLEL_SWITCHER,
      interface: "usb-audio",
      devices: MOCK_DEVICES,
    }),
    initialGraph: GRAPH_PARALLEL_SWITCHER,
    status: STATUS_NORMAL,
    initialSystem: {
      ...SYSTEM_LATEST,
      developer: { ...SYSTEM_LATEST.developer, metrics: true },
    },
  },
};

export const MissingAndSelectedCable: Story = {
  name: "見つからない機材・エラー状態・ケーブル選択",
  args: {
    initialState: makeServerState({
      graph: GRAPH_WITH_MISSING,
      interface: "none",
      interface_error: "デバイスが見つからない",
      devices: MOCK_DEVICES,
    }),
    initialGraph: GRAPH_WITH_MISSING,
    status: STATUS_WARN,
    initialSystem: {
      ...SYSTEM_LATEST,
      developer: { ...SYSTEM_LATEST.developer, metrics: true },
    },
  },
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    await canvas.findByText("見つからない");
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    const edge = canvasElement.querySelector(".react-flow__edge-interaction");
    if (edge instanceof SVGElement || edge instanceof HTMLElement) {
      await userEvent.click(edge);
    }
  },
};

export const Placement: Story = {
  name: "配置モード",
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    const hand = await canvas.findByRole("button", { name: "配置モード" });
    await userEvent.click(hand);
    await expect(hand).toHaveAttribute("aria-pressed", "true");
    await expect(canvas.queryByRole("slider", { name: "OVERDRIVE" })).toBeNull();
  },
};

export const KnobAdjustment: Story = {
  name: "ペダルのつまみを直接操作",
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    const knob = await canvas.findByRole("slider", { name: "OVERDRIVE" });
    knob.focus();
    await userEvent.keyboard("{ArrowUp}");
    await expect(knob).toHaveAttribute("aria-valuenow", "0.56");
  },
};
