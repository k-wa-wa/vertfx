import type { Meta, StoryObj } from "@storybook/react-vite";
import { expect, fn, userEvent, within } from "storybook/test";
import type { GraphNode, ServerState, Status } from "../api";
import type { PlayerStats } from "../audio";
import { InspectorPanel } from "../InspectorPanel";
import { findProduct } from "../mocks/catalog";
import {
  HX_STOMP_DEVICES,
  makeNode,
  makeServerState,
  MOCK_DEVICES,
  MOCK_PLAYER_STATS,
  STATUS_NORMAL,
} from "../mocks/fixtures";

const noop = () => {};

function InspectorHarness({
  node,
  state,
  status,
  listeningOutId = null,
  bufferMs = 150,
  stats = null,
  debug = false,
  sceneName,
  onChangeParam = noop,
}: {
  node: GraphNode;
  state: ServerState;
  status: Status | null;
  listeningOutId?: string | null;
  bufferMs?: number;
  stats?: PlayerStats | null;
  debug?: boolean;
  sceneName?: string;
  onChangeParam?: (nodeId: string, paramId: string, v: number) => void;
}) {
  const product = findProduct(node.kind, state.catalog);

  return (
    <div className="story-inspector-frame">
      <InspectorPanel
        node={node}
        product={product}
        state={state}
        status={status}
        paramValues={node.params}
        listeningOutId={listeningOutId}
        bufferMs={bufferMs}
        stats={stats}
        debug={debug}
        onClose={noop}
        onChangeParam={onChangeParam}
        onDraggingParam={noop}
        onApplyPreset={noop}
        onToggleBypass={noop}
        onRemoveNode={noop}
        onSelectPort={noop}
        onSelectSample={noop}
        onSeek={noop}
        onListenOutput={noop}
        onChangeBufferMs={noop}
        onOpenMod={noop}
        sceneName={sceneName}
        onSpreadScene={noop}
      />
    </div>
  );
}

const meta = {
  title: "周辺画面/インスペクタ (InspectorPanel)",
  component: InspectorHarness,
  args: {
    state: makeServerState(),
    status: STATUS_NORMAL,
  },
} satisfies Meta<typeof InspectorHarness>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Bd2Modified: Story = {
  name: "歪みペダル（BD-2・改造バッジ・プリセット・ON）",
  args: {
    node: makeNode("bd1", "bd2", 0, 0, {
      bypass: false,
      params: { gain: 0.65, tone: 0.52, level: 0.58, tone_cap_nf: 86 },
    }),
  },
};

export const Bd2InScene: Story = {
  name: "シーンが複数あるパッチ（設定を全シーンに反映できる）",
  args: {
    ...Bd2Modified.args,
    sceneName: "サビ",
  },
  play: async ({ canvasElement }) => {
    const panel = within(canvasElement);
    await expect(panel.getByRole("button", { name: "設定を全シーンに反映" })).toBeVisible();
  },
};

export const Bd2Bypassed: Story = {
  name: "歪みペダル（BD-2・バイパス OFF）",
  args: {
    node: makeNode("bd2", "bd2", 0, 0, {
      bypass: true,
      params: { gain: 0.5, tone: 0.5, level: 0.5 },
    }),
  },
};

export const NamAmp: Story = {
  name: "アンプ（NAM・Fender 風外観）",
  args: {
    node: makeNode("amp1", "nam:Demo Fender", 0, 0, {
      params: { input_db: 2, output_db: -1.5 },
    }),
  },
};

export const NamPackAmp: Story = {
  name: "アンプ（NAM パック・ファイル名一覧から選択）",
  args: {
    node: makeNode("pack1", "nampack:demo-twin-pack", 0, 0, {
      params: { input_db: 0, output_db: 0, variant: 1 },
    }),
    onChangeParam: fn(),
  },
  play: async ({ canvasElement, args }) => {
    const panel = within(canvasElement);
    await expect(panel.getByText("モデル（5 件）")).toBeVisible();
    const target = panel.getByRole("option", { name: "Twin_Vol6_B4_M6_T7_Bright.nam" });
    await userEvent.click(target);
    await expect(args.onChangeParam).toHaveBeenCalledWith("pack1", "variant", 2);
  },
};

export const NamPackAmpDspError: Story = {
  name: "アンプ（NAM パック・読み込み失敗警告）",
  args: {
    node: makeNode("pack1", "nampack:demo-twin-pack", 0, 0, {
      params: { input_db: 0, output_db: 0, variant: 1 },
      dsp_error: "NAM パック「demo-twin-pack」のモデル（2 番目）を読み込めませんでした",
    }),
    onChangeParam: fn(),
  },
  play: async ({ canvasElement, args }) => {
    const panel = within(canvasElement);
    await expect(
      panel.getByText("NAM パック「demo-twin-pack」のモデル（2 番目）を読み込めませんでした"),
    ).toBeVisible();
    const target = panel.getByRole("option", { name: "Twin_Vol6_B4_M6_T7_Bright.nam" });
    await userEvent.click(target);
    await expect(args.onChangeParam).toHaveBeenCalledWith("pack1", "variant", 2);
  },
};

export const Switcher: Story = {
  name: "スイッチャー（ループ 1〜4）",
  args: {
    node: makeNode("sw1", "switcher", 0, 0, {
      params: { loop1: 1, loop2: 0, loop3: 1, loop4: 0 },
    }),
  },
};

export const InputWavStopped: Story = {
  name: "入力（WAV・OFF）",
  args: {
    node: makeNode("in1", "input", 0, 0, { port: "wav", sample: "riff1.wav", bypass: true }),
    status: STATUS_NORMAL,
  },
};

export const InputWavPlaying: Story = {
  name: "入力（WAV・ON で再生中）",
  args: {
    node: makeNode("in1", "input", 0, 0, { port: "wav", sample: "riff1.wav" }),
    status: STATUS_NORMAL,
  },
};

const HX_STOMP = "device:alsa:hw:CARD=Stomp,DEV=0";

export const InputHxStomp: Story = {
  name: "入力（HX Stomp 接続中）",
  args: {
    node: makeNode("in1", "input", 0, 0, { port: `ch:1@${HX_STOMP}` }),
    state: makeServerState({ interface: HX_STOMP, devices: HX_STOMP_DEVICES }),
  },
};

export const InputHxStompUnplugged: Story = {
  name: "入力（HX Stomp を開けない・長い理由）",
  args: {
    node: makeNode("in1", "input", 0, 0, { port: `ch:1@${HX_STOMP}` }),
    state: makeServerState({
      devices: HX_STOMP_DEVICES,
      interface_error: `インターフェース ${HX_STOMP} を開けません: 入力デバイスが見つかりません: alsa:hw:CARD=Stomp,DEV=0`,
    }),
  },
};

export const InputInterfaceUnavailable: Story = {
  name: "入力（オーディオ I/F 未接続警告）",
  args: {
    node: makeNode("in1", "input", 0, 0, { port: "ch:1@usb-audio", sample: "riff1.wav" }),
    state: makeServerState({
      interface: "none",
      interface_error: "インターフェース usb-audio を開けません: 入力デバイスが見つかりません: usb-audio",
      devices: MOCK_DEVICES,
    }),
    status: STATUS_NORMAL,
  },
};

export const InputUnderruns: Story = {
  name: "入力（不足あり・計測表示なし）",
  args: {
    node: makeNode("in1", "input", 0, 0, { port: "ch:1@usb-audio" }),
    state: makeServerState({ interface: "usb-audio", devices: MOCK_DEVICES }),
    status: { ...STATUS_NORMAL, input_underruns: 12 },
  },
  play: async ({ canvasElement }) => {
    await expect(within(canvasElement).queryByText(/入力の不足|途切れ/)).toBeNull();
  },
};

export const InputUnderrunsMetrics: Story = {
  name: "入力（不足あり・計測表示あり）",
  args: { ...InputUnderruns.args, debug: true },
  play: async ({ canvasElement }) => {
    await expect(within(canvasElement).getByText("入力の不足 直近 12 サンプル")).toBeVisible();
  },
};

export const OutputBrowserListening: Story = {
  name: "出力（ブラウザ試聴中・計測表示なし）",
  args: {
    node: makeNode("out1", "output", 0, 0, { port: "browser", params: { master_db: -3 } }),
    listeningOutId: "out1",
    bufferMs: 150,
    stats: MOCK_PLAYER_STATS,
    status: STATUS_NORMAL,
  },
  play: async ({ canvasElement }) => {
    await expect(within(canvasElement).queryByText(/途切れ/)).toBeNull();
  },
};

export const OutputBrowserMetrics: Story = {
  name: "出力（ブラウザ試聴中・計測表示あり）",
  args: { ...OutputBrowserListening.args, debug: true },
  play: async ({ canvasElement }) => {
    await expect(within(canvasElement).getByText(/バッファ 148ms · 途切れ 0/)).toBeVisible();
  },
};

export const MissingGear: Story = {
  name: "見つからない機材（missing 警告）",
  args: {
    node: makeNode("miss1", "nam:DeletedCustomAmp", 0, 0, { missing: true }),
  },
};
