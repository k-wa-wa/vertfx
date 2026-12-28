import type { Meta, StoryObj } from "@storybook/react-vite";
import { ReactFlowProvider } from "@xyflow/react";
import { http, HttpResponse } from "msw";
import { useCallback, useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { expect, fn, userEvent, waitFor, within } from "storybook/test";
import {
  fetchSystemState,
  normalizeSystemState,
  type Connection,
  type Graph,
  type Live,
  type ServerState,
  type Status,
  type SystemState,
} from "../api";
import { FlowWorkspace, type WorkspaceProps } from "../App";
import { resolveSystemOverlayMode, SystemOverlay } from "../SystemOverlay";
import {
  GRAPH_PARALLEL_SWITCHER,
  GRAPH_SERIAL,
  GRAPH_WITH_MISSING,
  liveInSetlist,
  makeNode,
  makeServerState,
  MOCK_DEVICES,
  MOCK_LIVE,
  STATUS_NORMAL,
  STATUS_WARN,
  SYSTEM_LATEST,
  SYSTEM_REBOOTING,
  SYSTEM_ROLLBACK_FAILED,
  SYSTEM_RUNNING,
  SYSTEM_SHUTTING_DOWN,
  SYSTEM_UPDATE_AVAILABLE,
  WIFI_AP,
} from "../mocks/fixtures";
import { createApiHandlers } from "../mocks/handlers";
import { applyLiveOp } from "../mocks/live";

const noop = () => {};

/** 見本のパッチの配線（パッチを替えたときに描き替える） */
const PATCH_GRAPHS: Record<string, Graph> = { p1: GRAPH_SERIAL, p2: GRAPH_PARALLEL_SWITCHER };

function WorkspaceHarness({
  initialState,
  initialGraph,
  status,
  initialSystem,
  connected = true,
  listeningOutId = null,
  pollSystem = false,
  onSend = noop,
  onListenOutput = noop,
  onDraggingParam = noop,
  initialLive = MOCK_LIVE,
}: {
  initialState: ServerState;
  initialGraph: Graph;
  status: Status | null;
  initialSystem: SystemState;
  connected?: boolean;
  listeningOutId?: string | null;
  pollSystem?: boolean;
  onSend?: WorkspaceProps["onSend"];
  onListenOutput?: WorkspaceProps["onListenOutput"];
  onDraggingParam?: WorkspaceProps["onDraggingParam"];
  initialLive?: Live;
}) {
  const [graph, setGraph] = useState(initialGraph);
  const [live, setLive] = useState(initialLive);
  const [listening, setListening] = useState(listeningOutId);
  const draggingNodeIdsRef = useRef<Set<string>>(new Set());
  const [system, setSystem] = useState<SystemState | null>(() =>
    normalizeSystemState(initialSystem),
  );
  const [shuttingDown, setShuttingDown] = useState(
    () => normalizeSystemState(initialSystem).poweroff.state === "shutting_down",
  );

  const applySystem = useCallback((next: SystemState) => {
    const normalized = normalizeSystemState(next);
    setSystem(normalized);
    setShuttingDown(normalized.poweroff.state === "shutting_down");
  }, []);

  const updatePhase = system?.update.status.state ?? "idle";
  const isUpdating = updatePhase === "running" || updatePhase === "rebooting";

  useEffect(() => {
    if (!pollSystem || (!isUpdating && !shuttingDown) || !connected) return;
    let cancelled = false;
    let timerId: number | null = null;
    const poll = async () => {
      try {
        const next = await fetchSystemState();
        if (!cancelled) applySystem(next);
      } catch {
        // ストーリー内の擬似通信エラーは無視する
      } finally {
        if (!cancelled) {
          timerId = window.setTimeout(() => {
            void poll();
          }, 300);
        }
      }
    };
    timerId = window.setTimeout(() => {
      void poll();
    }, 300);
    return () => {
      cancelled = true;
      if (timerId !== null) window.clearTimeout(timerId);
    };
  }, [pollSystem, isUpdating, shuttingDown, connected, applySystem]);

  const handleSend: WorkspaceProps["onSend"] = (cmd: Parameters<Connection["send"]>[0]) => {
    onSend(cmd);
    if (cmd.t === "live") {
      const next = applyLiveOp(live, cmd.op);
      setLive(next);
      const g = PATCH_GRAPHS[next.position.patch];
      if (next.position.patch !== live.position.patch && g) setGraph(g);
    } else if (cmd.t === "midi_sim") {
      const [status, num, val] = cmd.bytes;
      if (status === 0xb0 && val >= 64 && (num === 20 || num === 21)) {
        setLive((prev) => {
          const scenes = prev.patches.find((p) => p.id === prev.position.patch)?.scenes ?? [];
          const at = scenes.findIndex((s) => s.id === prev.position.scene);
          const target = num === 20 ? scenes[at - 1] : scenes[at + 1];
          return target ? applyLiveOp(prev, { op: "goto_scene", scene: target.id }) : prev;
        });
      }
    } else if (cmd.t === "node_bypass") {
      setGraph((prev) => ({
        ...prev,
        nodes: prev.nodes.map((node) => (node.id === cmd.id ? { ...node, bypass: cmd.on } : node)),
      }));
    } else if (cmd.t === "remove_node") {
      setGraph((prev) => ({
        nodes: prev.nodes.filter((node) => node.id !== cmd.id),
        cables: prev.cables.filter((cable) => cable.from !== cmd.id && cable.to !== cmd.id),
      }));
    } else if (cmd.t === "add_node") {
      setGraph((prev) => ({
        ...prev,
        nodes: [
          ...prev.nodes,
          makeNode(`added-${prev.nodes.length + 1}`, cmd.kind, cmd.x, cmd.y),
        ],
      }));
    }
  };

  const systemLocked = resolveSystemOverlayMode(system, shuttingDown) !== null;

  return (
    <div className="story-workspace-frame">
      <div className="app-shell" inert={systemLocked || undefined}>
        <ReactFlowProvider>
          <FlowWorkspace
            state={initialState}
            graph={graph}
            live={live}
            midiSignal={null}
            status={status}
            system={system}
            connected={connected}
            listeningOutId={listening}
            bufferMs={150}
            stats={null}
            draggingNodeIdsRef={draggingNodeIdsRef}
            onSend={handleSend}
            onSystemChange={applySystem}
            onChangeParam={(id, param, value) => setGraph((prev) => ({
              ...prev,
              nodes: prev.nodes.map((node) => node.id === id
                ? { ...node, params: { ...node.params, [param]: value } }
                : node),
            }))}
            onDraggingParam={onDraggingParam}
            onApplyPreset={(id, values) => setGraph((prev) => ({
              ...prev,
              nodes: prev.nodes.map((node) => node.id === id
                ? { ...node, params: { ...node.params, ...values } }
                : node),
            }))}
            onListenOutput={(id) => {
              onListenOutput(id);
              setListening((prev) => (prev === id ? null : id));
            }}
            onChangeBufferMs={noop}
          />
        </ReactFlowProvider>
      </div>
      <SystemOverlay system={system} shuttingDown={shuttingDown} />
    </div>
  );
}

/** 長押しになる長さだけ押して離す */
async function holdStill(target: HTMLElement) {
  const user = userEvent.setup({ delay: null });
  await user.pointer({ keys: "[MouseLeft>]", target });
  await new Promise((resolve) => setTimeout(resolve, 600));
  await user.pointer({ keys: "[/MouseLeft]", target });
}

/** 機材の見出しを長押しして、開いた面板を返す */
async function openPanel(canvasElement: HTMLElement, selector: string): Promise<HTMLElement> {
  const user = userEvent.setup();
  const head = await waitFor(() => {
    const el = canvasElement.querySelector<HTMLElement>(`${selector} .pedal-node-head`);
    if (!el) throw new Error(`機材が見つからない: ${selector}`);
    return el;
  });
  await user.pointer({ keys: "[MouseLeft>]", target: head });
  const panel = await within(canvasElement).findByRole("complementary", { name: /の操作パネル$/ });
  await user.pointer({ keys: "[/MouseLeft]", target: head });
  return panel;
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
    onSend: fn(),
    onDraggingParam: fn(),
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
      interface_error: "デバイスが見つかりません",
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
    await canvas.findByText("見つかりません");
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    const edge = canvasElement.querySelector(".react-flow__edge-interaction");
    if (edge instanceof SVGElement || edge instanceof HTMLElement) {
      await userEvent.click(edge);
    }
  },
};

export const Placement: Story = {
  name: "配置モード",
  args: {
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    const hand = await canvas.findByRole("button", { name: "配置モード" });
    await userEvent.click(hand);
    await expect(hand).toHaveAttribute("aria-pressed", "true");
    // 手のアイコンの表示より、機材側の描画が遅れることがある
    await waitFor(() => {
      expect(canvas.queryByRole("slider", { name: "OVERDRIVE" })).toBeNull();
      expect(canvas.queryByRole("button", { name: "TS808 ON/OFF" })).toBeNull();
    });

    const pedalNode = canvasElement.querySelector(".is-pedal.product-ts808");
    const bodyHead = canvasElement.querySelector(".is-pedal.product-ts808 .pedal-node-head");
    const footswitch = canvasElement.querySelector(".is-pedal.product-ts808 .pedal-footswitch");
    await expect(pedalNode).not.toBeNull();
    await expect(bodyHead).not.toBeNull();
    await expect(footswitch).not.toBeNull();
    if (footswitch instanceof HTMLElement) {
      await expect(getComputedStyle(footswitch).pointerEvents).toBe("none");
      const rect = footswitch.getBoundingClientRect();
      if (pedalNode instanceof HTMLElement) {
        await userEvent.pointer({
          keys: "[MouseLeft]",
          target: pedalNode,
          coords: { clientX: rect.left + rect.width / 2, clientY: rect.top + rect.height / 2 },
        });
      }
    }
    // 配置中は、掴んだまま止まっても面板を開かない
    if (bodyHead instanceof HTMLElement) await holdStill(bodyHead);
    await expect(canvas.queryByRole("complementary")).toBeNull();
    await expect(args.onSend).not.toHaveBeenCalled();
  },
};

export const PlacementBlocksSwitcher: Story = {
  name: "配置モード中はスイッチャーも誤操作しない",
  args: {
    initialState: makeServerState({ graph: GRAPH_PARALLEL_SWITCHER }),
    initialGraph: GRAPH_PARALLEL_SWITCHER,
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    await expect(await canvas.findByRole("button", { name: "ループ 1 を切る" })).toBeInTheDocument();

    const hand = await canvas.findByRole("button", { name: "配置モード" });
    await userEvent.click(hand);
    await expect(hand).toHaveAttribute("aria-pressed", "true");
    // 手のアイコンの表示より、機材側の描画が遅れることがある
    await waitFor(() => {
      expect(canvas.queryByRole("button", { name: "ループ 1 を切る" })).toBeNull();
    });

    const activeLoopsBefore = canvasElement.querySelectorAll(".switcher-loop.on").length;
    const loopFoot = canvasElement.querySelector(".switcher-foot");
    await expect(loopFoot).not.toBeNull();
    if (loopFoot instanceof HTMLElement) {
      await userEvent.click(loopFoot);
      await holdStill(loopFoot);
    }

    await expect(canvasElement.querySelectorAll(".switcher-loop.on").length).toBe(activeLoopsBefore);
    await expect(canvas.queryByRole("complementary")).toBeNull();
    await expect(args.onSend).not.toHaveBeenCalled();
  },
};

export const FootswitchAndInspector: Story = {
  name: "フットスイッチのタップで ON/OFF",
  args: {
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    const footswitch = await canvas.findByRole("button", { name: "TS808 ON/OFF" });
    await expect(footswitch).toHaveAttribute("aria-pressed", "true");

    await userEvent.click(footswitch);
    await expect(args.onSend).toHaveBeenCalledWith({ t: "node_bypass", id: "ts1", on: true });
    await expect(footswitch).toHaveAttribute("aria-pressed", "false");

    footswitch.focus();
    await userEvent.keyboard("{Enter}");
    await expect(args.onSend).toHaveBeenCalledWith({ t: "node_bypass", id: "ts1", on: false });
    await expect(footswitch).toHaveAttribute("aria-pressed", "true");
  },
};

export const AmpPowerLamp: Story = {
  name: "NAM は電源ランプで ON/OFF し、本体に触れただけでは切れない",
  args: {
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    const lamp = await canvas.findByRole("button", { name: /^Fender Twin Reverb.* ON\/OFF$/ });
    await userEvent.click(canvasElement.querySelector(".is-nam .pedal-node-title")!);
    await expect(lamp).toHaveAttribute("aria-pressed", "true");
    await userEvent.click(lamp);
    await expect(args.onSend).toHaveBeenCalledWith({ t: "node_bypass", id: "amp1", on: true });
    await expect(lamp).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(lamp);
    await expect(lamp).toHaveAttribute("aria-pressed", "true");
  },
};

export const InputPower: Story = {
  name: "入力はランプと面板の電源で ON/OFF し、出力の ON/OFF は変えない",
  args: {
    listeningOutId: null,
    onSend: fn(),
    onListenOutput: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    const lamp = await canvas.findByRole("button", { name: "INPUT ON/OFF" });
    await expect(lamp).toHaveAttribute("aria-pressed", "true");
    const box = within(canvasElement.querySelector<HTMLElement>('.react-flow__node[data-id="in1"]')!);
    // React Flow は、大きさを測り終えるまで箱を隠している
    await waitFor(() => expect(box.getByLabelText("再生中")).toBeVisible());
    await userEvent.click(lamp);
    await expect(args.onSend).toHaveBeenCalledWith({ t: "node_bypass", id: "in1", on: true });
    await expect(lamp).toHaveAttribute("aria-pressed", "false");
    await expect(box.queryByLabelText("再生中")).toBeNull();

    const panel = await openPanel(canvasElement, '.react-flow__node[data-id="in1"]');
    const power = within(panel).getByRole("button", { name: "INPUT の電源" });
    await expect(power).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(power);
    await expect(args.onSend).toHaveBeenCalledWith({ t: "node_bypass", id: "in1", on: false });
    await expect(lamp).toHaveAttribute("aria-pressed", "true");
    await expect(box.getByLabelText("再生中")).toBeVisible();
    // WAV を ON にしても、この端末で聴き始めない
    await expect(args.onListenOutput).not.toHaveBeenCalled();
    await expect(canvas.getByRole("button", { name: "OUTPUT ON/OFF" })).toHaveAttribute("aria-pressed", "false");
  },
};

export const OutputPower: Story = {
  name: "ブラウザ出力はランプと面板の電源で、この端末で聴くかを切り替え、OFF なら箱を暗くする",
  args: {
    onSend: fn(),
    onListenOutput: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    const lamp = await canvas.findByRole("button", { name: "OUTPUT ON/OFF" });
    await expect(lamp).toHaveAttribute("aria-pressed", "true");
    const box = canvasElement.querySelector('.react-flow__node[data-id="out1"] .pedal-node');
    await expect(box).not.toHaveClass("is-bypass");
    await userEvent.click(lamp);
    await expect(args.onListenOutput).toHaveBeenCalledWith("out1");
    await expect(lamp).toHaveAttribute("aria-pressed", "false");
    await expect(box).toHaveClass("is-bypass");
    // ブラウザ出力の ON / OFF は端末ごとなので、サーバーの bypass は変えない
    await expect(args.onSend).not.toHaveBeenCalled();

    const panel = await openPanel(canvasElement, '.react-flow__node[data-id="out1"]');
    await expect(within(panel).queryByRole("button", { name: /この端末で聴く/ })).toBeNull();
    const power = within(panel).getByRole("button", { name: "OUTPUT の電源" });
    await expect(power).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(power);
    await expect(args.onListenOutput).toHaveBeenCalledTimes(2);
    await expect(power).toHaveAttribute("aria-pressed", "true");
    await expect(lamp).toHaveAttribute("aria-pressed", "true");
    await expect(box).not.toHaveClass("is-bypass");
  },
};

export const InterfaceOutputPower: Story = {
  name: "インターフェース出力はランプと面板の電源で、サーバーの出力を ON/OFF する",
  args: {
    initialState: makeServerState({ interface: "usb-audio" }),
    initialGraph: {
      ...GRAPH_SERIAL,
      nodes: GRAPH_SERIAL.nodes.map((n) =>
        n.id === "out1" ? { ...n, port: "ch:1@usb-audio" } : n,
      ),
    },
    listeningOutId: null,
    onSend: fn(),
    onListenOutput: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    const lamp = await canvas.findByRole("button", { name: "OUTPUT ON/OFF" });
    await expect(lamp).toHaveAttribute("aria-pressed", "true");
    const box = canvasElement.querySelector('.react-flow__node[data-id="out1"] .pedal-node');
    await expect(box).not.toHaveClass("is-bypass");
    await userEvent.click(lamp);
    await expect(args.onSend).toHaveBeenCalledWith({ t: "node_bypass", id: "out1", on: true });
    await expect(lamp).toHaveAttribute("aria-pressed", "false");
    await expect(box).toHaveClass("is-bypass");

    const panel = await openPanel(canvasElement, '.react-flow__node[data-id="out1"]');
    const power = within(panel).getByRole("button", { name: "OUTPUT の電源" });
    await expect(power).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(power);
    await expect(args.onSend).toHaveBeenCalledWith({ t: "node_bypass", id: "out1", on: false });
    await expect(lamp).toHaveAttribute("aria-pressed", "true");
    await expect(box).not.toHaveClass("is-bypass");
    // インターフェース出力では、この端末で聴く操作にはならない
    await expect(args.onListenOutput).not.toHaveBeenCalled();
  },
};

export const FootswitchLongPress: Story = {
  name: "フットスイッチの長押しで面板（ON/OFF は変えない）",
  args: {
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const user = userEvent.setup();
    const canvas = within(canvasElement);
    const footswitch = await canvas.findByRole("button", { name: "TS808 ON/OFF" });

    await user.pointer({ keys: "[MouseLeft>]", target: footswitch });
    await expect(
      await canvas.findByRole("complementary", { name: "TS808 の操作パネル" }),
    ).toBeInTheDocument();
    await user.pointer({ keys: "[/MouseLeft]", target: footswitch });
    await expect(footswitch).toHaveAttribute("aria-pressed", "true");
    await expect(args.onSend).not.toHaveBeenCalled();

    // 面板の電源アイコンで切り替える
    const power = await canvas.findByRole("button", { name: "TS808 の電源" });
    await expect(power).toHaveAttribute("aria-pressed", "true");
    await user.click(power);
    await expect(args.onSend).toHaveBeenCalledWith({ t: "node_bypass", id: "ts1", on: true });
    await expect(power).toHaveAttribute("aria-pressed", "false");
  },
};

export const SwitcherFootLongPress: Story = {
  name: "スイッチャーのフットスイッチの長押しで面板（ループは変えない）",
  args: {
    initialGraph: GRAPH_PARALLEL_SWITCHER,
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const user = userEvent.setup();
    const canvas = within(canvasElement);
    const foot = await canvas.findByRole("button", { name: /^ループ 1 を/ });
    const before = foot.getAttribute("aria-pressed");

    await user.pointer({ keys: "[MouseLeft>]", target: foot });
    await expect(
      await canvas.findByRole("complementary", { name: /の操作パネル$/ }),
    ).toBeInTheDocument();
    await user.pointer({ keys: "[/MouseLeft]", target: foot });
    await expect(foot).toHaveAttribute("aria-pressed", before);
    await expect(args.onSend).not.toHaveBeenCalled();
  },
};

export const SwapPartFromSchematic: Story = {
  name: "回路図で部品を替え、その部品だけ純正に戻す",
  args: {
    // C15 だけ改造済みの BD-2 から始める
    initialGraph: {
      nodes: [makeNode("bd1", "bd2", 240, 120, { params: { tone_cap_nf: 86 } })],
      cables: [],
    },
  },
  play: async ({ canvasElement }) => {
    const user = userEvent.setup();
    const canvas = within(canvasElement);
    const body = within(document.body);
    await openPanel(canvasElement, ".product-bd2");
    await user.click(await canvas.findByRole("button", { name: /^回路図\s*MOD 1$/ }));

    await user.click(await body.findByRole("button", { name: /^D1〜D4 / }));
    await user.click(await body.findByRole("button", { name: "ゲルマ 1N34A" }));
    await body.findByRole("button", { name: /^回路図\s*MOD 2$/, hidden: true });

    // 戻すのは選んだ部品だけで、先に替えてあった C15 は残る
    await user.click(await body.findByRole("button", { name: "このパーツを純正に戻す" }));
    await body.findByRole("button", { name: /^回路図\s*MOD 1$/, hidden: true });
    await user.click(await body.findByRole("button", { name: /^C15 トーン回路コンデンサ/ }));
    await user.click(await body.findByRole("button", { name: "このパーツを純正に戻す" }));
    await body.findByRole("button", { name: "回路図", hidden: true });
  },
};

export const SchematicWithoutMods: Story = {
  name: "改造できない機材でも回路図を開き、部品の解説を読める",
  args: {
    initialGraph: { nodes: [makeNode("st1", "stella", 240, 120)], cables: [] },
  },
  play: async ({ canvasElement }) => {
    const user = userEvent.setup();
    const canvas = within(canvasElement);
    const body = within(document.body);
    await openPanel(canvasElement, ".product-stella");
    await user.click(await canvas.findByRole("button", { name: "回路図" }));
    await user.click(await body.findByRole("button", { name: /LED_1・LED_2/ }));
    await body.findByText("赤色 LED クリップ枝");
  },
};

export const AddGearKeepsMode: Story = {
  name: "機材追加前のモードを維持",
  args: {
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    const hand = await canvas.findByRole("button", { name: "配置モード" });
    const addGear = async () => {
      await userEvent.click(await canvas.findByRole("button", { name: "機材を追加" }));
      await userEvent.click(await within(document.body).findByRole("button", { name: /BD-2/ }));
    };

    await addGear();
    await expect(hand).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(hand);
    await addGear();
    await expect(hand).toHaveAttribute("aria-pressed", "true");
    await expect(args.onSend).toHaveBeenCalledTimes(2);
    await expect(args.onSend).toHaveBeenCalledWith(
      expect.objectContaining({ t: "add_node", kind: "bd2" }),
    );
  },
};

export const KnobAdjustment: Story = {
  name: "ペダルのつまみを直接操作",
  args: {
    onDraggingParam: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const user = userEvent.setup();
    const canvas = within(canvasElement);
    const knob = await canvas.findByRole("slider", { name: "OVERDRIVE" });
    knob.focus();
    await user.keyboard("{ArrowUp}");
    await expect(knob).toHaveAttribute("aria-valuenow", "0.56");

    const rect = knob.getBoundingClientRect();
    const cx = rect.left + rect.width / 2;
    const cy = rect.top + rect.height / 2;
    await user.pointer([
      { keys: "[MouseLeft>]", target: knob, coords: { clientX: cx, clientY: cy } },
      { target: knob, coords: { clientX: cx, clientY: cy - 40 } },
    ]);
    await waitFor(() => {
      expect(document.body.querySelector(".knob-zoom")).not.toBeNull();
    });
    // 拡大表示より、値の反映が遅れることがある
    await waitFor(() => {
      expect(Number(knob.getAttribute("aria-valuenow"))).toBeGreaterThan(0.56);
    });
    await expect(args.onDraggingParam).toHaveBeenCalledWith("ts1", "drive", true);

    await user.pointer([
      { keys: "[/MouseLeft]", target: knob, coords: { clientX: cx, clientY: cy - 40 } },
    ]);
    await waitFor(() => {
      expect(document.body.querySelector(".knob-zoom")).toBeNull();
    });
    await expect(args.onDraggingParam).toHaveBeenCalledWith("ts1", "drive", false);
  },
};

export const KnobDragEndsOnPlacement: Story = {
  name: "つまみドラッグ中の配置モード切替で拡大表示とドラッグを終了",
  args: {
    onDraggingParam: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const user = userEvent.setup();
    const canvas = within(canvasElement);
    const knob = await canvas.findByRole("slider", { name: "OVERDRIVE" });
    const rect = knob.getBoundingClientRect();
    const cx = rect.left + rect.width / 2;
    const cy = rect.top + rect.height / 2;

    await user.pointer([
      { keys: "[MouseLeft>]", target: knob, coords: { clientX: cx, clientY: cy } },
      { target: knob, coords: { clientX: cx, clientY: cy - 30 } },
    ]);
    await waitFor(() => {
      expect(document.body.querySelector(".knob-zoom")).not.toBeNull();
    });
    await expect(args.onDraggingParam).toHaveBeenCalledWith("ts1", "drive", true);

    const hand = await canvas.findByRole("button", { name: "配置モード" });
    await user.click(hand);
    await waitFor(() => {
      expect(document.body.querySelector(".knob-zoom")).toBeNull();
    });
    // 拡大表示は切替の描画で消えるが、終了の通知はその後の effect で届く
    await waitFor(() => {
      expect(args.onDraggingParam).toHaveBeenCalledWith("ts1", "drive", false);
    });
  },
};

export const ReopenInspector: Story = {
  name: "面板を閉じて別の機材の面板を開き、削除する",
  args: {
    initialGraph: {
      nodes: [makeNode("ts1", "ts808", 40, 100), makeNode("bd1", "bd2", 220, 100)],
      cables: [],
    },
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    const first = await openPanel(canvasElement, ".product-ts808");
    await expect(first).toHaveAccessibleName("TS808 の操作パネル");
    const firstBody = first.querySelector(".inspector-body");
    await expect(firstBody).toBeInTheDocument();
    const close = within(first).getByRole("button", { name: "パネルを閉じる" });
    flushSync(() => close.click());
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) {
      await expect(first).not.toBeInTheDocument();
    } else {
      await expect(first.parentElement).toHaveAttribute("data-state", "exiting");
      await expect(getComputedStyle(first).pointerEvents).toBe("none");
    }
    const second = await openPanel(canvasElement, ".product-bd2");
    await expect(second).toHaveAccessibleName("BD-2 の操作パネル");
    await expect(firstBody).not.toBeInTheDocument();
    await expect(canvas.queryByRole("complementary", { name: "TS808 の操作パネル" })).toBeNull();
    await userEvent.click(within(second).getByRole("button", { name: "エフェクトを削除" }));
    await expect(args.onSend).toHaveBeenCalledWith({ t: "remove_node", id: "bd1" });
    await waitFor(() => expect(second).not.toBeInTheDocument());
    await expect(canvas.queryByRole("button", { name: "BD-2 ON/OFF" })).toBeNull();
  },
};

export const SettingsNavigation: Story = {
  name: "設定の進む・戻ると Wi-Fi 確認からの連続 Esc",
  play: async ({ canvasElement }) => {
    const body = within(document.body);
    await userEvent.click(await within(canvasElement).findByRole("button", { name: "設定" }));
    const settings = await body.findByRole("dialog", { name: "設定" });
    const panel = within(settings);
    if (settings.classList.contains("settings-overlay")) {
      await userEvent.click(panel.getByRole("button", { name: /I\/F バッファサイズ/ }));
      const audio = await panel.findByRole("radiogroup", { name: "I/F バッファサイズ" });
      await userEvent.click(panel.getByRole("button", { name: "戻る" }));
      await waitFor(() => expect(audio).not.toBeInTheDocument());
    }

    await userEvent.click(panel.getByRole("button", { name: /^Wi-Fi/ }));
    await userEvent.selectOptions(await panel.findByLabelText("Wi-Fi モード"), "client");
    await userEvent.click(await panel.findByText("Atelier-Guest"));
    const wifi = await body.findByRole("dialog", { name: "Atelier-Guest" });

    // 描画の間に待ち時間を挟まず、各階層が Esc を 1 回だけ受け取ることを確かめる。
    const escape = () => {
      const event = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
      flushSync(() => window.dispatchEvent(event));
      return event.defaultPrevented;
    };
    const closedWifi = escape();
    const settingsStillOpen = settings.getAttribute("role");
    const wifiExiting = wifi.parentElement?.dataset.state;
    const closedSettings = escape();
    const handledAgain = escape();
    if (!matchMedia("(prefers-reduced-motion: reduce)").matches) {
      await expect(wifiExiting).toBe("exiting");
      await expect(settings).not.toHaveAttribute("role");
      await expect(settings).not.toHaveAttribute("aria-modal");
    }
    await expect(closedWifi).toBe(true);
    await expect(settingsStillOpen).toBe("dialog");
    await expect(closedSettings).toBe(true);
    await expect(handledAgain).toBe(false);
    await expect(body.queryByRole("dialog")).toBeNull();
    await waitFor(() => {
      expect(wifi).not.toBeInTheDocument();
      expect(settings).not.toBeInTheDocument();
    });
  },
};

export const UpdateRunningLock: Story = {
  name: "アップデート / 更新中（全画面ロック）",
  args: {
    initialSystem: SYSTEM_RUNNING,
  },
  play: async ({ canvasElement }) => {
    const body = within(document.body);
    const lock = await body.findByRole("dialog", { name: "インストール中…" });
    await waitFor(() => {
      expect(lock).toBeVisible();
      expect(
        within(lock).getByText("新しいバージョンを適用しています…"),
      ).toBeVisible();
    });
    await expect(canvasElement.querySelector(".app-shell")).toHaveAttribute("inert");

    const esc = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
    window.dispatchEvent(esc);
    await expect(esc.defaultPrevented).toBe(true);
    await expect(lock).toBeInTheDocument();
  },
};

export const UpdateRebootingLock: Story = {
  name: "アップデート / 再起動中（全画面ロック）",
  args: {
    initialSystem: SYSTEM_REBOOTING,
  },
  play: async () => {
    const body = within(document.body);
    const lock = await body.findByRole("dialog", { name: "再起動中…" });
    await waitFor(() => {
      expect(lock).toBeVisible();
      expect(
        within(lock).getByText("更新を反映するため再起動しています…"),
      ).toBeVisible();
    });
  },
};

export const ShuttingDownOverlay: Story = {
  name: "電源オフ / 終了中オーバーレイ",
  args: {
    // 更新中と重なっても終了中が優先されることも合わせて確認する
    initialSystem: {
      ...SYSTEM_RUNNING,
      poweroff: SYSTEM_SHUTTING_DOWN.poweroff,
    },
  },
  play: async ({ canvasElement }) => {
    const body = within(document.body);
    const overlay = await body.findByRole("dialog", { name: "終了中…" });
    await waitFor(() => {
      expect(overlay).toBeVisible();
      expect(within(overlay).getByText("電源を入れ直すと再び起動します")).toBeVisible();
    });
    await expect(body.queryByText("インストール中…")).toBeNull();
    await expect(canvasElement.querySelector(".app-shell")).toHaveAttribute("inert");

    const esc = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
    window.dispatchEvent(esc);
    await expect(esc.defaultPrevented).toBe(true);
    await expect(overlay).toBeInTheDocument();
  },
};

export const PoweroffUserFlow: Story = {
  name: "電源オフ / 確認・キャンセル・実行・自動復帰の一連操作",
  args: {
    initialSystem: SYSTEM_LATEST,
    pollSystem: true,
  },
  parameters: {
    msw: {
      handlers: (() => {
        let current = SYSTEM_LATEST;
        let poweroffCalls = 0;
        return [
          http.get("/api/system", () => HttpResponse.json(current)),
          http.post("/api/system/poweroff", () => {
            poweroffCalls += 1;
            current = {
              ...SYSTEM_LATEST,
              poweroff: { ...SYSTEM_LATEST.poweroff, state: "shutting_down" },
            };
            window.setTimeout(() => {
              current = SYSTEM_LATEST;
            }, 400);
            return HttpResponse.json({ ok: true, system: current, calls: poweroffCalls });
          }),
          ...createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_AP }),
        ];
      })(),
    },
  },
  play: async ({ canvasElement }) => {
    const body = within(document.body);
    await userEvent.click(await within(canvasElement).findByRole("button", { name: "設定" }));
    const settings = await body.findByRole("dialog", { name: "設定" });

    // 1. キャンセルでは終了要求を送らず、ロックも出ない
    await userEvent.click(await within(settings).findByRole("button", { name: "電源を切る" }));
    const confirmCancel = within(await body.findByRole("dialog", { name: "電源を切りますか？" }));
    await userEvent.click(confirmCancel.getByRole("button", { name: "キャンセル" }));
    await waitFor(() => expect(body.queryByRole("dialog", { name: "電源を切りますか？" })).toBeNull());
    await expect(body.queryByRole("dialog", { name: "終了中…" })).toBeNull();

    // 2. もう一度開いて「電源を切る」を実行すると終了中オーバーレイへ移り、フォーカスと Escape を捕捉する
    await userEvent.click(await within(settings).findByRole("button", { name: "電源を切る" }));
    const confirmRun = within(await body.findByRole("dialog", { name: "電源を切りますか？" }));
    await userEvent.click(confirmRun.getByRole("button", { name: "電源を切る" }));

    const overlay = await body.findByRole("dialog", { name: "終了中…" });
    await waitFor(() => {
      expect(overlay).toBeVisible();
      expect(document.activeElement).toBe(overlay);
    });
    await expect(canvasElement.querySelector(".app-shell")).toHaveAttribute("inert");

    const esc = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
    window.dispatchEvent(esc);
    await expect(esc.defaultPrevented).toBe(true);
    await expect(overlay).toBeInTheDocument();

    // 3. サーバーが idle へ戻ると自動でロックが解除され、設定画面が操作可能に戻る
    await waitFor(() => expect(body.queryByRole("dialog", { name: "終了中…" })).toBeNull(), {
      timeout: 4000,
    });
    await expect(canvasElement.querySelector(".app-shell")).not.toHaveAttribute("inert");
  },
};

export const UpdateLockWhileSettingsOpen: Story = {
  name: "アップデート / 設定画面を開いたまま更新開始と失敗復帰",
  args: {
    initialSystem: SYSTEM_UPDATE_AVAILABLE,
    pollSystem: true,
  },
  parameters: {
    msw: {
      handlers: (() => {
        let current = SYSTEM_UPDATE_AVAILABLE;
        return [
          http.get("/api/system", () => HttpResponse.json(current)),
          http.post("/api/system/update/check", () => {
            current = SYSTEM_UPDATE_AVAILABLE;
            return HttpResponse.json(current);
          }),
          http.post("/api/system/update/apply", () => {
            current = SYSTEM_RUNNING;
            window.setTimeout(() => {
              current = {
                ...SYSTEM_UPDATE_AVAILABLE,
                update: {
                  ...SYSTEM_UPDATE_AVAILABLE.update,
                  status: SYSTEM_ROLLBACK_FAILED.update.status,
                },
              };
            }, 400);
            return HttpResponse.json({ ok: true, system: current });
          }),
          ...createApiHandlers({ system: SYSTEM_UPDATE_AVAILABLE, wifi: WIFI_AP }),
        ];
      })(),
    },
  },
  play: async ({ canvasElement }) => {
    const body = within(document.body);
    await userEvent.click(await within(canvasElement).findByRole("button", { name: "設定" }));
    const settings = await body.findByRole("dialog", { name: "設定" });

    await userEvent.click(
      await within(settings).findByRole("button", { name: /ソフトウェア更新/ }),
    );
    const version = await within(settings).findByRole("button", { name: /master/ });
    await waitFor(() => expect(version).toBeEnabled());
    await userEvent.click(version);

    const detail = within(await body.findByRole("dialog", { name: "バージョンの詳細" }));
    await userEvent.click(detail.getByRole("button", { name: "インストールして再起動" }));

    // 設定画面を開いたまま全画面ロックが出現し、フォーカス移動と Escape 遮断が行われる
    const lock = await body.findByRole("dialog", { name: "インストール中…" });
    await waitFor(() => {
      expect(lock).toBeVisible();
      expect(document.activeElement).toBe(lock);
    });
    const esc = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
    window.dispatchEvent(esc);
    await expect(esc.defaultPrevented).toBe(true);
    await expect(settings).toBeInTheDocument();

    // failed に戻るとロックが解除され、設定画面上に失敗詳細が表示される
    await waitFor(() => expect(body.queryByRole("dialog", { name: "インストール中…" })).toBeNull(), {
      timeout: 4000,
    });
    await expect(
      await within(settings).findByText("更新に失敗しました（現在の状態のまま動作します）"),
    ).toBeVisible();
  },
};

export const LegacySystemResponseUnlocks: Story = {
  name: "アップデート / poweroff 未対応版へ戻ってもロック解除",
  args: {
    initialSystem: SYSTEM_REBOOTING,
    pollSystem: true,
  },
  parameters: {
    msw: {
      handlers: (() => {
        const { poweroff: _omitted, ...legacySystem } = SYSTEM_LATEST;
        return [
          http.get("/api/system", () => HttpResponse.json(legacySystem)),
          ...createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_AP }),
        ];
      })(),
    },
  },
  play: async ({ canvasElement }) => {
    const body = within(document.body);
    await waitFor(() => expect(body.queryByRole("dialog", { name: "再起動中…" })).toBeNull(), {
      timeout: 4000,
    });
    await expect(canvasElement.querySelector(".app-shell")).not.toHaveAttribute("inert");

    // そのまま設定画面を開いても例外にならず、非対応の理由が表示される
    await userEvent.click(await within(canvasElement).findByRole("button", { name: "設定" }));
    const settings = await body.findByRole("dialog", { name: "設定" });
    await waitFor(() => {
      expect(
        within(settings).getByText(/このバージョンでは電源を切る機能に対応していません/),
      ).toBeVisible();
    });
  },
};

export const SceneBar: Story = {
  name: "シーン / 下のバーで押すとそのシーンへ移る",
  args: {
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    const scenes = await canvas.findByRole("group", { name: "シーン" });
    await expect(within(scenes).getByRole("button", { name: /クリーン/ })).toHaveAttribute("aria-current", "step");
    await userEvent.click(within(scenes).getByRole("button", { name: /サビ/ }));
    await expect(args.onSend).toHaveBeenCalledWith({ t: "live", op: { op: "goto_scene", scene: "s3" } });
    await waitFor(() =>
      expect(within(scenes).getByRole("button", { name: /サビ/ })).toHaveAttribute("aria-current", "step"),
    );
  },
};

export const SceneListFromBar: Story = {
  name: "シーン / 一覧で編集してから別のシーンに移る",
  args: {
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    const body = within(document.body);
    await userEvent.click(await canvas.findByRole("button", { name: "シーンの一覧" }));
    const dialog = await body.findByRole("dialog", { name: "歪み（直列） のシーン" });
    await userEvent.click(within(dialog).getByRole("button", { name: "ソロ を編集" }));
    await userEvent.click(await body.findByRole("button", { name: "削除" }));
    await expect(await body.findByText("「ソロ」を削除しますか？")).toBeInTheDocument();
    await userEvent.click(await body.findByRole("button", { name: "削除" }));
    await expect(args.onSend).toHaveBeenCalledWith({ t: "live", op: { op: "scene_remove", id: "s4" } });
    await waitFor(() => expect(within(dialog).queryByText("ソロ")).toBeNull());
    await userEvent.click(within(dialog).getByText("サビ"));
    await expect(args.onSend).toHaveBeenCalledWith({ t: "live", op: { op: "goto_scene", scene: "s3" } });
    await waitFor(() => expect(body.queryByRole("dialog", { name: "歪み（直列） のシーン" })).toBeNull());
  },
};

/** シーンの一覧から「ソロ」を消して下書きにする（そのあと「サビ」へ移って一覧を閉じる） */
async function removeSoloScene(canvasElement: HTMLElement) {
  const canvas = within(canvasElement);
  const body = within(document.body);
  await userEvent.click(await canvas.findByRole("button", { name: "シーンの一覧" }));
  const dialog = await body.findByRole("dialog", { name: "歪み（直列） のシーン" });
  await userEvent.click(within(dialog).getByRole("button", { name: "ソロ を編集" }));
  await userEvent.click(await body.findByRole("button", { name: "削除" }));
  await body.findByText("「ソロ」を削除しますか？");
  await userEvent.click(await body.findByRole("button", { name: "削除" }));
  await waitFor(() => expect(within(dialog).queryByText("ソロ")).toBeNull());
  await userEvent.click(within(dialog).getByText("サビ"));
  await waitFor(() => expect(body.queryByRole("dialog", { name: "歪み（直列） のシーン" })).toBeNull());
  await waitFor(() => expect(canvas.getByRole("button", { name: "保存" })).toBeEnabled());
}

/** 下のバーにシーン「ソロ」があるか */
function hasSolo(canvasElement: HTMLElement) {
  const scenes = within(canvasElement).getByRole("group", { name: "シーン" });
  return within(scenes).queryByRole("button", { name: /ソロ/ }) !== null;
}

/** 保存していない変更は、パッチ名の隣の保存ボタンを押すとすぐ保存される。保存すると押せなくなる */
export const SaveDraft: Story = {
  name: "保存 / パッチ名の隣のボタンから、保存していない変更を保存する",
  args: {
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    await expect(await canvas.findByRole("button", { name: "保存" })).toBeDisabled();
    await removeSoloScene(canvasElement);
    // 押せばその場で保存する（選ばせる画面もトーストも出さず、ボタンが押せなくなることで分かる）
    await userEvent.click(canvas.getByRole("button", { name: "保存" }));
    await expect(args.onSend).toHaveBeenCalledWith({ t: "live", op: { op: "patch_save", patch: "p1" } });
    await waitFor(() => expect(canvas.getByRole("button", { name: "保存" })).toBeDisabled());
    await expect(hasSolo(canvasElement)).toBe(false);
  },
};

/** 保存せずに別のパッチへ移ると変更は捨てられる。戻ると保存した姿になっている */
export const DraftDroppedOnLeave: Story = {
  name: "保存 / 保存せずに別のパッチへ移ると、変更を捨てる",
  args: {
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    const body = within(document.body);
    await removeSoloScene(canvasElement);
    // 未保存時はヘッダーのパッチ名が斜体になる
    const headerPatch = canvasElement.querySelector(".topbar-patch") as HTMLElement;
    await expect(headerPatch).toHaveAttribute("data-draft", "true");
    await userEvent.click(headerPatch);
    const library = await body.findByRole("dialog", { name: "パッチとセットリスト" });
    await userEvent.click(await within(library).findByText("広がり（並列）"));
    await expect(args.onSend).toHaveBeenCalledWith({ t: "live", op: { op: "goto_patch", patch: "p2" } });
    // 行を押すと切り替わって一覧を閉じる
    await waitFor(() => expect(body.queryByRole("dialog", { name: "パッチとセットリスト" })).toBeNull());
    await waitFor(() => expect(canvas.getByRole("button", { name: "保存" })).toBeDisabled());
    await userEvent.click(canvasElement.querySelector(".topbar-patch") as HTMLElement);
    await userEvent.click(await body.findByText("歪み（直列）"));
    await waitFor(() => expect(body.queryByRole("dialog", { name: "パッチとセットリスト" })).toBeNull());
    await waitFor(() => expect(hasSolo(canvasElement)).toBe(true));
  },
};

export const SpreadToAllScenes: Story = {
  name: "シーン / 面板から、設定を全シーンに反映する",
  args: {
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const panel = await openPanel(canvasElement, ".product-ts808");
    await userEvent.click(within(panel).getByRole("button", { name: "設定を全シーンに反映" }));
    await expect(args.onSend).not.toHaveBeenCalledWith({ t: "live", op: { op: "scene_spread", node: "ts1" } });
    const confirm = await within(document.body).findByRole("dialog", { name: "全シーンに反映しますか？" });
    await expect(within(confirm).getByText("「クリーン」の設定でほかのシーンを上書きします。")).toBeInTheDocument();
    await userEvent.click(within(confirm).getByRole("button", { name: "反映" }));
    await expect(args.onSend).toHaveBeenCalledWith({ t: "live", op: { op: "scene_spread", node: "ts1" } });
  },
};

export const Locked: Story = {
  name: "演奏中 / 錠で固定すると、シーンのタイルを画面いっぱいに並べ二重表示しない",
  args: {
    initialLive: liveInSetlist("l1", 0),
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    await userEvent.click(await canvas.findByRole("button", { name: "画面を固定" }));
    // 下のシーンバーは隠れ、二重表示しない
    await expect(canvasElement.querySelector(".scene-bar")).toBeNull();
    await expect(canvasElement.querySelector(".wire-view")).toHaveAttribute("inert");
    await expect(canvasElement.querySelector(".stage-grid")).toBeVisible();
    await expect(canvasElement.querySelector(".stage-sr-only")).toHaveAttribute("aria-live", "polite");
    // セットリスト名と番号・パッチ名・次のパッチ
    const song = canvasElement.querySelector(".stage-song") as HTMLElement;
    await expect(within(song).getByText("1/12 下北沢")).toBeVisible();
    await expect(song.querySelector(".stage-patch-heading")).toHaveTextContent(/^1歪み（直列）$/);
    const next = canvasElement.querySelector(".stage-next") as HTMLElement;
    await expect(next).toHaveTextContent("2");
    await expect(next).toHaveTextContent("広がり（並列）");
    // 各シーン名は画面に 1 回だけ出る
    await expect(canvas.getAllByText("クリーン")).toHaveLength(1);
    await expect(canvas.getAllByText("クランチ")).toHaveLength(1);
    await expect(args.onSend).not.toHaveBeenCalled();
  },
};

const MANY_SCENE_BASE = [
  "イントロ（クリーン）",
  "Aメロ（アルペジオ）",
  "Bメロ（クランチ）",
  "サビ（ドライブリズム）",
  "間奏（ファズ＆ディレイ）",
  "落ちサビ（深いリバーブ）",
  "ギターソロ（ブースト）",
  "アウトロ（余韻フェード）",
];

// 3 サイズ（1280×800 の 4 列含む）すべてでグリッドがあふれる個数にする
const MANY_SCENES = Array.from({ length: 32 }, (_, i) => ({
  id: `s${i + 1}`,
  name: i < MANY_SCENE_BASE.length ? MANY_SCENE_BASE[i] : `${MANY_SCENE_BASE[i % MANY_SCENE_BASE.length]} ${i + 1}`,
  color: (["blue", "green", "orange", "red", "gray"] as const)[i % 5],
}));

export const LockedManyScenes: Story = {
  name: "演奏中 / シーンが多い（32 個・長い名前・足元で動かすと見える）",
  args: {
    initialLive: {
      ...liveInSetlist("l1", 0),
      patches: MOCK_LIVE.patches.map((p) => (p.id === "p1" ? { ...p, scenes: MANY_SCENES } : p)),
    },
    initialSystem: { ...SYSTEM_LATEST, developer: { ...SYSTEM_LATEST.developer, foot_demo: true } },
    onSend: fn(),
  },
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    await userEvent.click(await canvas.findByRole("button", { name: "画面を固定" }));
    const grid = canvasElement.querySelector(".stage-grid") as HTMLElement;
    await expect(grid).toHaveAttribute("data-layout", "many");
    // どの画面サイズでもグリッドがあふれることを確認し、スクロールの空振りを防ぐ
    await waitFor(() => expect(grid.scrollHeight).toBeGreaterThan(grid.clientHeight));
    const pedals = await canvas.findByRole("group", { name: "足元スイッチ（試用）" });
    const nextSw = within(pedals).getByRole("button", { name: "スイッチ 2" });
    // 足元で最後のシーン（32）まで進めても、選択中のタイルが枠内に見える
    const last = MANY_SCENES[MANY_SCENES.length - 1];
    for (let i = 0; i < MANY_SCENES.length - 1; i++) {
      await userEvent.click(nextSw);
    }
    await waitFor(() => {
      const cur = grid.querySelector('[data-current="true"]') as HTMLElement;
      expect(cur).toHaveTextContent(last.name);
      const curRect = cur.getBoundingClientRect();
      const boxRect = grid.getBoundingClientRect();
      expect(curRect.top).toBeGreaterThanOrEqual(boxRect.top - 2);
      expect(curRect.bottom).toBeLessThanOrEqual(boxRect.bottom + 2);
    });
    await expect(canvas.getAllByText("イントロ（クリーン）")).toHaveLength(1);
    await expect(canvas.getAllByText(last.name)).toHaveLength(1);
    await expect(canvasElement.querySelector(".stage-sr-only")).toHaveTextContent(last.name);
  },
};

/** 演奏画面のタイル内の文字が縦に途切れていないことを確かめる */
function expectStageTilesNotClipped(canvasElement: HTMLElement) {
  const tiles = [...canvasElement.querySelectorAll(".stage-tile")] as HTMLElement[];
  expect(tiles.length).toBeGreaterThan(0);
  for (const tile of tiles) {
    const label = tile.querySelector(".scene-tile-name") as HTMLElement;
    const style = getComputedStyle(label);
    const lineHeight = parseFloat(style.lineHeight);
    const fontSize = parseFloat(style.fontSize);
    const padBottom = parseFloat(style.paddingBottom) || 0;
    const clamp = Number.parseInt(style.webkitLineClamp || "0", 10);
    const tileRect = tile.getBoundingClientRect();
    const labelRect = label.getBoundingClientRect();
    expect(labelRect.top).toBeGreaterThanOrEqual(tileRect.top - 1);
    expect(labelRect.bottom).toBeLessThanOrEqual(tileRect.bottom + 1);
    // 大きな文字のディセンダー等のわずかな overflow（数 px）は許し、1 行分のはみ出しは落とす
    const slack = Math.max(4, Math.ceil(fontSize * 0.1));
    expect(label.scrollHeight).toBeLessThanOrEqual(label.clientHeight + slack);
    if (Number.isFinite(lineHeight) && clamp > 0) {
      expect(label.clientHeight).toBeLessThanOrEqual(lineHeight * clamp + padBottom + 2);
    }
  }
}

export const LockedLongNames: Story = {
  name: "演奏中 / 4 個で長い日本語・英字の名前でも切れない",
  args: {
    initialLive: {
      ...liveInSetlist("l1", 0),
      patches: MOCK_LIVE.patches.map((p) =>
        p.id === "p1"
          ? {
              ...p,
              scenes: [
                { id: "s1", name: "Verse Clean Arpeggio", color: "blue" },
                { id: "s2", name: "間奏（ファズ＆ディレイ）", color: "green" },
                { id: "s3", name: "Bridge Crunch Rhythm", color: "orange" },
                { id: "s4", name: "Solo Lead Boost", color: "red" },
              ],
            }
          : p,
      ),
    },
    onSend: fn(),
  },
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    await userEvent.click(await canvas.findByRole("button", { name: "画面を固定" }));
    await expect(canvasElement.querySelector(".stage-grid")).toHaveAttribute("data-layout", "4");
    await expect(canvas.getByText("Verse Clean Arpeggio")).toBeVisible();
    await expect(canvas.getByText("間奏（ファズ＆ディレイ）")).toBeVisible();
    expectStageTilesNotClipped(canvasElement);
  },
};

export const LockedEightScenes: Story = {
  name: "演奏中 / シーンが 8 個（長い名前）",
  args: {
    initialLive: {
      ...liveInSetlist("l1", 0),
      patches: MOCK_LIVE.patches.map((p) =>
        p.id === "p1"
          ? {
              ...p,
              scenes: MANY_SCENE_BASE.map((name, i) => ({
                id: `s${i + 1}`,
                name: i === 0 ? "Verse Clean Arpeggio" : name,
                color: (["blue", "green", "orange", "red", "gray"] as const)[i % 5],
              })),
            }
          : p,
      ),
    },
    onSend: fn(),
  },
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    await userEvent.click(await canvas.findByRole("button", { name: "画面を固定" }));
    await expect(canvasElement.querySelector(".stage-grid")).toHaveAttribute("data-layout", "many");
    await expect(canvas.getByText("Verse Clean Arpeggio")).toBeVisible();
    expectStageTilesNotClipped(canvasElement);
  },
};

export const LockedSingleScene: Story = {
  name: "演奏中 / シーンが 1 個だけ",
  args: {
    initialLive: {
      ...liveInSetlist("l1", 0),
      patches: MOCK_LIVE.patches.map((p) =>
        p.id === "p1" ? { ...p, scenes: p.scenes.slice(0, 1) } : p,
      ),
    },
    onSend: fn(),
  },
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    await userEvent.click(await canvas.findByRole("button", { name: "画面を固定" }));
    await expect(canvasElement.querySelector(".stage-grid")).toHaveAttribute("data-layout", "1");
    await expect(canvas.getAllByText("クリーン")).toHaveLength(1);
  },
};

export const ManyScenesBar: Story = {
  name: "シーン / 下のバーに 8 個並び、足元で動かすと選択タイルが見える",
  args: {
    initialLive: {
      ...MOCK_LIVE,
      position: { ...MOCK_LIVE.position, scene: "s1" },
      patches: MOCK_LIVE.patches.map((p) =>
        p.id === "p1"
          ? {
              ...p,
              scenes: [
                "イントロ",
                "Aメロ",
                "Bメロ",
                "サビ",
                "間奏",
                "落ちサビ",
                "ギターソロ",
                "アウトロ",
              ].map((name, i) => ({
                id: `s${i + 1}`,
                name,
                color: (["blue", "green", "orange", "red", "gray"] as const)[i % 5],
              })),
            }
          : p,
      ),
    },
    initialSystem: { ...SYSTEM_LATEST, developer: { ...SYSTEM_LATEST.developer, foot_demo: true } },
    onSend: fn(),
  },
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    const pedals = await canvas.findByRole("group", { name: "足元スイッチ（試用）" });
    const nextSw = within(pedals).getByRole("button", { name: "スイッチ 2" });
    for (let i = 0; i < 6; i++) {
      await userEvent.click(nextSw);
    }
    const scenes = await canvas.findByRole("group", { name: "シーン" });
    const curBtn = within(scenes).getByRole("button", { name: "ギターソロ" });
    await waitFor(() => {
      expect(curBtn).toHaveAttribute("aria-current", "step");
      const curRect = curBtn.getBoundingClientRect();
      const boxRect = scenes.getBoundingClientRect();
      expect(curRect.left).toBeGreaterThanOrEqual(boxRect.left - 2);
      expect(curRect.right).toBeLessThanOrEqual(boxRect.right + 2);
    });
  },
};

export const LongPressSceneBarToEdit: Story = {
  name: "シーン / 下のバーの長押しで編集を開き、指を離しても切り替えない",
  args: {
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    const body = within(document.body);
    const target = await canvas.findByRole("button", { name: "サビ" });
    const user = userEvent.setup({ delay: null });
    await user.pointer({ keys: "[MouseLeft>]", target });
    const editor = await body.findByRole("dialog", { name: "シーンを編集" });
    await user.pointer({ keys: "[/MouseLeft]", target });
    await waitFor(() => expect(editor).toBeVisible());
    await expect(args.onSend).not.toHaveBeenCalledWith({
      t: "live",
      op: { op: "goto_scene", scene: "s3" },
    });
  },
};

export const Unlock: Story = {
  name: "演奏中 / 固定は長押しでだけ外れる",
  args: {
    initialLive: liveInSetlist("l1", 0),
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const canvas = within(canvasElement);
    await userEvent.click(await canvas.findByRole("button", { name: "画面を固定" }));
    // 短く押しただけでは外れない
    const unlock = canvas.getByRole("button", { name: "長押しで解除" });
    await userEvent.click(unlock);
    await expect(canvasElement.querySelector(".stage-grid")).toBeVisible();
    const user = userEvent.setup({ delay: null });
    await user.pointer({ keys: "[MouseLeft>]", target: unlock });
    await new Promise((resolve) => setTimeout(resolve, 900));
    await user.pointer({ keys: "[/MouseLeft]", target: unlock });
    await waitFor(() => expect(canvasElement.querySelector(".scene-row")).toBeVisible());
    await expect(canvasElement.querySelector(".stage-grid")).toBeNull();
    await expect(args.onSend).not.toHaveBeenCalled();
  },
};

export const LiveDemoPedals: Story = {
  name: "試用 / 足元スイッチは MIDI と同じ番号を送りヘッダーにボタンを持たない",
  args: {
    initialLive: liveInSetlist("l1", 0),
    initialSystem: { ...SYSTEM_LATEST, developer: { ...SYSTEM_LATEST.developer, foot_demo: true } },
    onSend: fn(),
  },
  play: async ({ args, canvasElement }) => {
    const body = within(document.body);
    const pedals = await body.findByRole("group", { name: "足元スイッチ（試用）" });
    const sw2 = within(pedals).getByRole("button", { name: "スイッチ 2" });
    await expect(sw2).toHaveTextContent("次のシーン");
    await expect(sw2).toHaveTextContent("長押し: 次のパッチ");
    const user = userEvent.setup();
    await user.pointer({ keys: "[MouseLeft>]", target: sw2 });
    await expect(args.onSend).toHaveBeenCalledWith({ t: "midi_sim", bytes: [0xb0, 21, 127] });
    await user.pointer({ keys: "[/MouseLeft]", target: sw2 });
    await expect(args.onSend).toHaveBeenCalledWith({ t: "midi_sim", bytes: [0xb0, 21, 0] });
    // ヘッダーに開閉ボタンは出さない
    await expect(within(canvasElement).queryByRole("button", { name: "足元スイッチ（試用）" })).toBeNull();
  },
};

/** 開発者設定のトグルで足元スイッチの帯を出し入れする */
export const LiveDemoPedalsFromDeveloperSettings: Story = {
  name: "試用 / 開発者設定で足元スイッチを入り切りする",
  args: {
    initialLive: liveInSetlist("l1", 0),
    initialSystem: { ...SYSTEM_LATEST, developer: { ...SYSTEM_LATEST.developer, foot_demo: false } },
    onSend: fn(),
  },
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    const body = within(document.body);
    await expect(body.queryByRole("group", { name: "足元スイッチ（試用）" })).toBeNull();
    await expect(canvas.queryByRole("button", { name: "足元スイッチ（試用）" })).toBeNull();
    await userEvent.click(await canvas.findByRole("button", { name: "設定" }));
    await userEvent.click(await body.findByRole("button", { name: /開発者設定/ }));
    const toggle = await body.findByRole("switch", { name: "足元スイッチ（試用）" });
    await userEvent.click(toggle);
    await waitFor(() =>
      expect(body.getByRole("group", { name: "足元スイッチ（試用）" })).toBeVisible(),
    );
    await userEvent.click(toggle);
    await waitFor(() =>
      expect(body.queryByRole("group", { name: "足元スイッチ（試用）" })).toBeNull(),
    );
  },
};

/** 開発者設定でオフなら、足元スイッチを出さない */
export const NoLiveDemoPedals: Story = {
  name: "試用 / 開発者設定でオフなら足元スイッチを出さない",
  args: {
    initialLive: liveInSetlist("l1", 0),
    onSend: fn(),
  },
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    await canvas.findByRole("button", { name: "画面を固定" });
    await expect(within(document.body).queryByRole("group", { name: "足元スイッチ（試用）" })).toBeNull();
    await expect(canvas.queryByRole("button", { name: "足元スイッチ（試用）" })).toBeNull();
  },
};
