import type { Meta, StoryObj } from "@storybook/react-vite";
import { ReactFlowProvider } from "@xyflow/react";
import { useRef, useState } from "react";
import { expect, fn, userEvent, waitFor, within } from "storybook/test";
import type { Live, LiveOp, LooperMeter, SwitchAction } from "../api";
import { FlowWorkspace } from "../App";
import { InspectorPanel } from "../InspectorPanel";
import { LooperBar } from "../LooperBar";
import { LooperNode, LooperPreview } from "../LooperNode";
import { NodeLiveContext } from "../PedalNode";
import type { LooperWaveMap } from "../looperWaves";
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

function makeWave(seed: number, activeBins = 96): number[] {
  return Array.from({ length: 96 }, (_, i) => {
    if (i >= activeBins) return 0;
    const v = Math.abs(Math.sin((i + seed * 7) * 0.27) * Math.cos((i + seed * 3) * 0.13));
    return Math.round(28 + v * 215);
  });
}

const SAMPLE_WAVES: LooperWaveMap = {
  "1": { rev: 1, peaks: makeWave(1) },
  "2": { rev: 1, peaks: makeWave(2) },
  "3": { rev: 1, peaks: makeWave(3) },
  "4": { rev: 1, peaks: makeWave(4, 52) },
  "5": { rev: 1, peaks: makeWave(5) },
  "6": { rev: 1, peaks: makeWave(6) },
};

const METER_PLAYING: LooperMeter = {
  phase: "playing",
  loop_len: 12.4,
  position: 4.8,
  rec_first_elapsed: 0,
  rec_first_window: 0,
  rec_pending: false,
  rec_pending_number: null,
  selected: 2,
  can_undo: true,
  can_redo: false,
  memory_full: false,
  used_bytes: 4 * 1024 * 1024,
  max_bytes: 256 * 1024 * 1024,
  tracks: [
    { id: 1, number: 1, muted: false, pending_mute: false, selected: false, state: "playing", wave_rev: 1 },
    { id: 2, number: 2, muted: false, pending_mute: false, selected: true, state: "playing", wave_rev: 1 },
    { id: 3, number: 3, muted: true, pending_mute: false, selected: false, state: "muted", wave_rev: 1 },
  ],
};

const METER_ALL_STATES: LooperMeter = {
  ...METER_PLAYING,
  phase: "rec_track",
  selected: 4,
  rec_pending: true,
  rec_pending_number: 7,
  tracks: [
    { id: 1, number: 1, muted: false, pending_mute: false, selected: false, state: "playing", wave_rev: 1 },
    { id: 2, number: 2, muted: true, pending_mute: false, selected: false, state: "muted", wave_rev: 1 },
    { id: 3, number: 3, muted: false, pending_mute: true, selected: false, state: "playing", wave_rev: 1 },
    { id: 4, number: 4, muted: false, pending_mute: false, selected: true, state: "recording", wave_rev: 1 },
    { id: 5, number: 5, muted: true, pending_mute: true, selected: false, state: "muted", wave_rev: 1 },
    { id: 6, number: 6, muted: false, pending_mute: false, selected: false, state: "overdubbing", wave_rev: 1 },
  ],
};

const METER_REC_FIRST: LooperMeter = {
  phase: "rec_first",
  loop_len: 0,
  position: 0,
  rec_first_elapsed: 5.0,
  rec_first_window: 8.0,
  rec_pending: false,
  rec_pending_number: null,
  selected: 1,
  can_undo: false,
  can_redo: false,
  memory_full: false,
  used_bytes: 256 * 1024,
  max_bytes: 256 * 1024 * 1024,
  tracks: [
    { id: 1, number: 1, muted: false, pending_mute: false, selected: true, state: "recording", wave_rev: 0 },
  ],
};

const METER_STOPPED: LooperMeter = {
  ...METER_PLAYING,
  phase: "stopped",
  position: 0,
  tracks: METER_PLAYING.tracks.map((tr) => ({
    ...tr,
    state: tr.muted ? ("muted" as const) : ("stopped" as const),
  })),
};

const METER_EMPTY: LooperMeter = {
  phase: "empty",
  loop_len: 0,
  position: 0,
  rec_first_elapsed: 0,
  rec_first_window: 0,
  rec_pending: false,
  rec_pending_number: null,
  selected: null,
  can_undo: false,
  can_redo: false,
  memory_full: false,
  used_bytes: 0,
  max_bytes: 256 * 1024 * 1024,
  tracks: [],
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
    // モード外なので「ルーパーモードに入る」ボタンがあり、抜けるボタンは無い
    await expect(panel.getByRole("button", { name: "ルーパーモードに入る" })).toBeVisible();
    await expect(panel.queryByRole("button", { name: "ルーパーモードを抜ける" })).toBeNull();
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

export const PanelInLooperMode: Story = {
  name: "面板（モード中は抜けるボタンなし）",
  args: {
    initialLive: { ...MOCK_LIVE, looper_mode: true },
  },
  play: async ({ canvasElement }) => {
    const panel = within(canvasElement);
    await expect(panel.queryByRole("button", { name: /ルーパーモードに入る/ })).toBeNull();
    await expect(panel.queryByRole("button", { name: /ルーパーモードを抜ける/ })).toBeNull();
    await expect(panel.getByText("足元の操作")).toBeVisible();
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

export const ModeBarAllStates: Story = {
  // 見た目の比較見本（エンジン上では録音中・重ね録り中・録音待ちは同時に起きない）
  name: "ルーパー円盤バー（全状態の見た目比較見本）",
  args: {
    onOpSpy: fn(),
  },
  render: ({ onOpSpy }) => (
    <div style={{ width: "100%", maxWidth: 960 }}>
      <LooperBar meter={METER_ALL_STATES} waves={SAMPLE_WAVES} onOp={onOpSpy ?? (() => {})} />
    </div>
  ),
  play: async ({ canvasElement, args }) => {
    const bar = within(canvasElement);
    await expect(bar.getByRole("button", { name: "抜ける" })).toBeVisible();
    // 削除された操作ボタン群が存在しないこと
    await expect(bar.queryByRole("button", { name: "録音" })).toBeNull();
    await expect(bar.queryByRole("button", { name: "重ね録り" })).toBeNull();
    await expect(bar.queryByRole("button", { name: "全消去" })).toBeNull();
    await expect(bar.getByRole("button", { name: /トラック 3.*ミュート待ち/ })).toBeVisible();
    await expect(bar.getByRole("button", { name: /トラック 5.*再生待ち/ })).toBeVisible();
    await expect(bar.getByRole("status", { name: /トラック 7.*録音待ち/ })).toBeVisible();
    // 円盤のタップ的が 56px 以上であること
    for (const btn of canvasElement.querySelectorAll<HTMLElement>("button.looper-disc")) {
      const r = btn.getBoundingClientRect();
      await expect(r.width).toBeGreaterThanOrEqual(56);
      await expect(r.height).toBeGreaterThanOrEqual(56);
    }
    await userEvent.click(bar.getByRole("button", { name: "抜ける" }));
    await expect(args.onOpSpy).toHaveBeenCalledWith({ op: "looper_mode", on: false });
  },
};

function InteractiveDiscBarHarness({
  locked = false,
  onOpSpy = () => {},
}: {
  locked?: boolean;
  onOpSpy?: (op: LiveOp) => void;
}) {
  const [meter, setMeter] = useState<LooperMeter>(METER_PLAYING);
  const handleOp = (op: LiveOp) => {
    onOpSpy(op);
    if (op.op === "looper_action" && op.action.do === "looper_track_mute") {
      const num = op.action.track;
      setMeter((prev) => ({
        ...prev,
        tracks: prev.tracks.map((tr) =>
          tr.number === num ? { ...tr, pending_mute: !tr.pending_mute } : tr,
        ),
      }));
    }
  };
  const applyBoundary = () => {
    setMeter((prev) => ({
      ...prev,
      position: 0,
      tracks: prev.tracks.map((tr) =>
        tr.pending_mute
          ? {
              ...tr,
              pending_mute: false,
              muted: !tr.muted,
              state: !tr.muted ? "muted" : "playing",
            }
          : tr,
      ),
    }));
  };
  return (
    <div style={{ width: "100%", maxWidth: 960, display: "flex", flexDirection: "column", gap: 8 }}>
      <LooperBar meter={meter} waves={SAMPLE_WAVES} locked={locked} onOp={handleOp} />
      <button type="button" onClick={applyBoundary} style={{ alignSelf: "flex-start" }}>
        次の頭へ
      </button>
    </div>
  );
}

export const ModeBarTapMuteAndCancel: Story = {
  name: "ルーパー円盤バー（タップ→待ち→取り消し→切り替え）",
  args: {
    onOpSpy: fn(),
  },
  render: ({ onOpSpy }) => <InteractiveDiscBarHarness onOpSpy={onOpSpy} />,
  play: async ({ canvasElement, args }) => {
    const canvas = within(canvasElement);
    // 1. トラック 1 をタップ → ミュート待ち
    await userEvent.click(canvas.getByRole("button", { name: /トラック 1.*再生中/ }));
    await expect(args.onOpSpy).toHaveBeenLastCalledWith({
      op: "looper_action",
      action: { do: "looper_track_mute", track: 1 },
    });
    await expect(canvas.getByRole("button", { name: /トラック 1.*ミュート待ち/ })).toBeVisible();
    // 2. もう一度タップ → 待ちを取り消し
    await userEvent.click(canvas.getByRole("button", { name: /トラック 1.*ミュート待ち/ }));
    await expect(canvas.getByRole("button", { name: /トラック 1.*再生中/ })).toBeVisible();
    // 3. 再びタップ → 待ち → 次の頭でミュート中へ切り替え
    await userEvent.click(canvas.getByRole("button", { name: /トラック 1.*再生中/ }));
    await expect(canvas.getByRole("button", { name: /トラック 1.*ミュート待ち/ })).toBeVisible();
    await userEvent.click(canvas.getByRole("button", { name: "次の頭へ" }));
    await expect(canvas.getByRole("button", { name: /トラック 1.*ミュート中/ })).toBeVisible();
  },
};

export const ModeBarLockedTap: Story = {
  name: "ルーパー円盤バー（画面固定中もタップ可）",
  args: {
    onOpSpy: fn(),
  },
  render: ({ onOpSpy }) => <InteractiveDiscBarHarness locked onOpSpy={onOpSpy} />,
  play: async ({ canvasElement, args }) => {
    const canvas = within(canvasElement);
    const t2 = canvas.getByRole("button", { name: /トラック 2.*選択中/ });
    await expect(t2).not.toBeDisabled();
    await userEvent.click(t2);
    await expect(args.onOpSpy).toHaveBeenCalledWith({
      op: "looper_action",
      action: { do: "looper_track_mute", track: 2 },
    });
    await expect(canvas.getByRole("button", { name: /トラック 2.*ミュート待ち/ })).toBeVisible();
    const exitBtn = canvas.getByRole("button", { name: "抜ける" });
    await expect(exitBtn).not.toBeDisabled();
    await userEvent.click(exitBtn);
    await expect(args.onOpSpy).toHaveBeenCalledWith({ op: "looper_mode", on: false });
  },
};

function LiveUpdatingDiscBarHarness({ onOpSpy = () => {} }: { onOpSpy?: (op: LiveOp) => void }) {
  const [meter, setMeter] = useState<LooperMeter>(METER_PLAYING);
  // 実際の 10Hz 配信と同じ間隔で position と tracks 配列を更新し続ける
  const timerStartedRef = useRef(false);
  if (!timerStartedRef.current) {
    timerStartedRef.current = true;
    const id = window.setInterval(() => {
      setMeter((prev) => ({
        ...prev,
        position: (prev.position + 0.1) % prev.loop_len,
        tracks: prev.tracks.map((tr) => ({ ...tr })),
      }));
    }, 100);
    window.setTimeout(() => window.clearInterval(id), 8000);
  }
  const handleOp = (op: LiveOp) => {
    onOpSpy(op);
    if (op.op === "looper_action" && op.action.do === "looper_track_mute") {
      const num = op.action.track;
      setMeter((prev) => ({
        ...prev,
        tracks: prev.tracks.map((tr) =>
          tr.number === num ? { ...tr, pending_mute: !tr.pending_mute } : tr,
        ),
      }));
    }
  };
  return (
    <div style={{ width: "100%", maxWidth: 960 }}>
      <LooperBar meter={meter} waves={SAMPLE_WAVES} locked onOp={handleOp} />
    </div>
  );
}

export const ModeBarTapDuring10HzUpdates: Story = {
  name: "ルーパー円盤バー（10Hz 更新中のタップと取り消し）",
  args: {
    onOpSpy: fn(),
  },
  render: ({ onOpSpy }) => <LiveUpdatingDiscBarHarness onOpSpy={onOpSpy} />,
  play: async ({ canvasElement, args }) => {
    const canvas = within(canvasElement);
    // 数回の 10Hz 更新をまたいでからタップ
    await new Promise((r) => setTimeout(r, 260));
    await userEvent.click(canvas.getByRole("button", { name: /トラック 1.*再生中/ }));
    await expect(args.onOpSpy).toHaveBeenLastCalledWith({
      op: "looper_action",
      action: { do: "looper_track_mute", track: 1 },
    });
    await waitFor(() => {
      expect(canvas.getByRole("button", { name: /トラック 1.*ミュート待ち/ })).toBeVisible();
    });
    // さらに 10Hz 更新をまたいでからもう一度タップして取り消し
    await new Promise((r) => setTimeout(r, 260));
    await userEvent.click(canvas.getByRole("button", { name: /トラック 1.*ミュート待ち/ }));
    await waitFor(() => {
      expect(canvas.getByRole("button", { name: /トラック 1.*再生中/ })).toBeVisible();
    });
  },
};

export const ModeBarPositions: Story = {
  name: "ルーパー円盤バー（位置 0 / 25 / 50 / 75 / 87.5%）",
  render: () => {
    const positions = [
      { label: "0%（6 時・頭）", frac: 0 },
      { label: "25%（9 時）", frac: 0.25 },
      { label: "50%（12 時）", frac: 0.5 },
      { label: "75%（3 時）", frac: 0.75 },
      { label: "87.5%（頭直前・待ちバッジ非干渉）", frac: 0.875 },
    ];
    return (
      <div style={{ width: "100%", maxWidth: 960, display: "flex", flexDirection: "column", gap: 12 }}>
        {positions.map(({ label, frac }) => {
          const meter: LooperMeter = {
            ...METER_PLAYING,
            loop_len: 16,
            position: 16 * frac,
            tracks: [
              { id: 1, number: 1, muted: false, pending_mute: false, selected: true, state: "playing", wave_rev: 1 },
              { id: 2, number: 2, muted: true, pending_mute: false, selected: false, state: "muted", wave_rev: 1 },
              { id: 3, number: 3, muted: false, pending_mute: true, selected: false, state: "playing", wave_rev: 1 },
            ],
          };
          return (
            <div key={label} data-position-row={frac} style={{ display: "flex", flexDirection: "column", gap: 4 }}>
              <div style={{ fontSize: 12, color: "var(--muted)", paddingInline: 12 }}>{label}</div>
              <LooperBar meter={meter} waves={SAMPLE_WAVES} onOp={fn()} />
            </div>
          );
        })}
      </div>
    );
  },
  play: async ({ canvasElement }) => {
    const checks = [
      { frac: 0, deg: "0.00", offset: "360.00" },
      { frac: 0.25, deg: "90.00", offset: "270.00" },
      { frac: 0.5, deg: "180.00", offset: "180.00" },
      { frac: 0.75, deg: "270.00", offset: "90.00" },
      { frac: 0.875, deg: "315.00", offset: "45.00" },
    ];
    for (const c of checks) {
      const row = canvasElement.querySelector(`[data-position-row="${c.frac}"]`);
      const needle = row?.querySelector<HTMLElement>(".looper-disc-needle-layer");
      const maskCircle = row?.querySelector<SVGCircleElement>("mask circle");
      await expect(needle?.style.transform).toContain(`rotate(`);
      const degMatch = needle?.style.transform.match(/rotate\(([-\d.]+)deg\)/);
      const actualDeg = degMatch ? Number(degMatch[1]) : NaN;
      // rAF の 1 フレーム程度の進みを許容しつつ 6/9/12/3 時付近を指すことを確かめる
      await expect(Math.abs(actualDeg - Number(c.deg))).toBeLessThan(8);
      const actualOffset = Number(maskCircle?.style.strokeDashoffset || maskCircle?.getAttribute("stroke-dashoffset"));
      await expect(Math.abs(actualOffset - Number(c.offset))).toBeLessThan(8);
    }
  },
};

export const ModeBarFirstRec: Story = {
  name: "ルーパー円盤バー（最初の録音中・5 秒 / 12 秒）",
  render: () => {
    const wave5: LooperWaveMap = {
      "1": {
        rev: 1,
        peaks: Array.from({ length: 96 }, (_, i) => {
          if (i >= 60) return 0; // 5s / 8s = 62.5%
          const v = Math.abs(Math.sin(i * 0.35) * Math.cos(i * 0.14));
          return Math.round(60 + v * 190);
        }),
      },
    };
    const wave12: LooperWaveMap = {
      "1": {
        rev: 2,
        peaks: Array.from({ length: 96 }, (_, i) => {
          if (i >= 72) return 0; // 12s / 16s = 75%（前半 0〜5s が 0..30 に縮小）
          const v = Math.abs(Math.sin((i < 30 ? i * 2 : i) * 0.35) * Math.cos(i * 0.18));
          return Math.round(60 + v * 190);
        }),
      },
    };
    const meter5: LooperMeter = {
      ...METER_REC_FIRST,
      rec_first_elapsed: 5.0,
      rec_first_window: 8.0,
    };
    const meter12: LooperMeter = {
      ...METER_REC_FIRST,
      rec_first_elapsed: 12.0,
      rec_first_window: 16.0,
    };
    return (
      <div style={{ width: "100%", maxWidth: 960, display: "flex", flexDirection: "column", gap: 12 }}>
        <div data-first-rec-row="5" style={{ display: "flex", flexDirection: "column", gap: 4 }}>
          <div style={{ fontSize: 12, color: "var(--muted)", paddingInline: 12 }}>
            5 秒（仮 1 周 8 秒 → 62.5%）
          </div>
          <LooperBar meter={meter5} waves={wave5} onOp={fn()} />
        </div>
        <div data-first-rec-row="12" style={{ display: "flex", flexDirection: "column", gap: 4 }}>
          <div style={{ fontSize: 12, color: "var(--muted)", paddingInline: 12 }}>
            12 秒（仮 1 周 16 秒に拡大・縮小 → 75%）
          </div>
          <LooperBar meter={meter12} waves={wave12} onOp={fn()} />
        </div>
      </div>
    );
  },
  play: async ({ canvasElement }) => {
    const bar = within(canvasElement);
    const statuses = bar.getAllByRole("status", { name: "最初のトラックを録音中" });
    await expect(statuses.length).toBe(2);
    // 5s / 8s = 225deg 付近、12s / 16s = 270deg 付近
    const degOf = (sel: string) => {
      const el = canvasElement.querySelector<HTMLElement>(`${sel} .looper-disc-needle-layer`);
      const m = el?.style.transform.match(/rotate\(([-\d.]+)deg\)/);
      return m ? Number(m[1]) : NaN;
    };
    await expect(Math.abs(degOf('[data-first-rec-row="5"]') - 225)).toBeLessThan(12);
    await expect(Math.abs(degOf('[data-first-rec-row="12"]') - 270)).toBeLessThan(10);
    // 位置と無関係の 2 秒周期アークが消えていること
    await expect(canvasElement.querySelector(".looper-disc-rec-arc")).toBeNull();
  },
};

export const ModeBarFirstRecNumbered: Story = {
  name: "ルーパー円盤バー（空状態から番号 3 を指定して録音中）",
  render: () => {
    const meter: LooperMeter = {
      ...METER_REC_FIRST,
      rec_first_elapsed: 3.0,
      rec_first_window: 8.0,
      selected: 3,
      tracks: [
        { id: 1, number: 3, muted: false, pending_mute: false, selected: true, state: "recording", wave_rev: 1 },
      ],
    };
    const waves: LooperWaveMap = {
      "1": { rev: 1, peaks: Array.from({ length: 96 }, (_, i) => (i < 36 ? 160 : 0)) },
    };
    return (
      <div style={{ width: "100%", maxWidth: 960 }}>
        <LooperBar meter={meter} waves={waves} onOp={fn()} />
      </div>
    );
  },
  play: async ({ canvasElement }) => {
    const num = canvasElement.querySelector(".looper-disc-number");
    await expect(num?.textContent?.trim()).toBe("3");
  },
};

export const ModeBarStopped: Story = {
  name: "ルーパー円盤バー（停止中・頭で静止）",
  render: () => (
    <div style={{ width: "100%", maxWidth: 960 }}>
      <LooperBar meter={METER_STOPPED} waves={SAMPLE_WAVES} onOp={fn()} />
    </div>
  ),
};

export const ModeBarEmpty: Story = {
  name: "ルーパー円盤バー（トラックなし）",
  render: () => (
    <div style={{ width: "100%", maxWidth: 960 }}>
      <LooperBar meter={METER_EMPTY} onOp={fn()} />
    </div>
  ),
  play: async ({ canvasElement }) => {
    const bar = within(canvasElement);
    await expect(bar.getByText("トラックなし")).toBeVisible();
  },
};

export const ModeBarMemoryFull: Story = {
  name: "ルーパー円盤バー（メモリ満杯）",
  render: () => (
    <div style={{ width: "100%", maxWidth: 960 }}>
      <LooperBar meter={METER_MEMORY_FULL} waves={SAMPLE_WAVES} onOp={fn()} />
    </div>
  ),
  play: async ({ canvasElement }) => {
    const bar = within(canvasElement);
    await expect(bar.getByText(/メモリ枠を使い切りました/)).toBeVisible();
  },
};

const MANY_TRACKS_WAVES: LooperWaveMap = Object.fromEntries(
  Array.from({ length: 24 }, (_, i) => [String(i + 1), { rev: 1, peaks: makeWave(i + 1) }]),
);

const MANY_TRACKS_METER: LooperMeter = {
  ...METER_PLAYING,
  selected: 24,
  tracks: Array.from({ length: 24 }, (_, i) => ({
    id: i + 1,
    number: i + 1,
    muted: i % 5 === 2,
    pending_mute: i % 7 === 1,
    selected: i === 23,
    state:
      i === 23
        ? ("recording" as const)
        : i % 5 === 2
          ? ("muted" as const)
          : ("playing" as const),
    wave_rev: 1,
  })),
};

export const ModeBarManyTracks: Story = {
  name: "ルーパー円盤バー（24 トラック・選択中へ自動寄せ）",
  render: () => (
    <div style={{ width: "100%", maxWidth: 960 }}>
      <LooperBar meter={MANY_TRACKS_METER} waves={MANY_TRACKS_WAVES} locked onOp={fn()} />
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

export const ModeBarManyTracksAutoRevealRec: Story = {
  name: "ルーパー円盤バー（24 トラック・選択外の重ね録り中へ自動寄せ）",
  render: () => {
    const meter: LooperMeter = {
      ...METER_PLAYING,
      phase: "overdub",
      selected: 1,
      tracks: Array.from({ length: 24 }, (_, i) => ({
        id: i + 1,
        number: i + 1,
        muted: false,
        pending_mute: false,
        selected: i === 0,
        state: i === 19 ? ("overdubbing" as const) : ("playing" as const),
        wave_rev: 1,
      })),
    };
    return (
      <div style={{ width: "100%", maxWidth: 960 }}>
        <LooperBar meter={meter} waves={MANY_TRACKS_WAVES} locked onOp={fn()} />
      </div>
    );
  },
  play: async ({ canvasElement }) => {
    const row = canvasElement.querySelector(".looper-track-row") as HTMLElement;
    const rec = canvasElement.querySelector('[data-active-rec="true"]') as HTMLElement;
    await waitFor(() => {
      const rowRect = row.getBoundingClientRect();
      const recRect = rec.getBoundingClientRect();
      expect(recRect.left).toBeGreaterThanOrEqual(rowRect.left - 1);
      expect(recRect.right).toBeLessThanOrEqual(rowRect.right + 1);
    });
  },
};

export const ModeBarPendingRecOrder: Story = {
  name: "ルーパー円盤バー（録音待ちを番号順の位置に表示）",
  render: () => {
    const meter: LooperMeter = {
      ...METER_PLAYING,
      rec_pending: true,
      rec_pending_number: 2,
      selected: 1,
      tracks: [
        { id: 1, number: 1, muted: false, pending_mute: false, selected: true, state: "playing", wave_rev: 1 },
        { id: 3, number: 3, muted: false, pending_mute: false, selected: false, state: "playing", wave_rev: 1 },
      ],
    };
    return (
      <div style={{ width: "100%", maxWidth: 960 }}>
        <LooperBar meter={meter} waves={SAMPLE_WAVES} onOp={fn()} />
      </div>
    );
  },
  play: async ({ canvasElement }) => {
    const nums = Array.from(canvasElement.querySelectorAll(".looper-disc-number")).map((el) =>
      el.textContent?.trim(),
    );
    await expect(nums).toEqual(["1", "2", "3"]);
  },
};

export const ModeBarRecTrackPendingMute: Story = {
  name: "ルーパー円盤バー（2 本目録音中・ミュート待ち）",
  render: () => {
    const meter: LooperMeter = {
      ...METER_PLAYING,
      phase: "rec_track",
      position: 4.2,
      selected: 3,
      tracks: [
        { id: 1, number: 1, muted: false, pending_mute: false, selected: false, state: "playing", wave_rev: 1 },
        { id: 2, number: 2, muted: true, pending_mute: false, selected: false, state: "muted", wave_rev: 1 },
        { id: 3, number: 3, muted: false, pending_mute: true, selected: true, state: "recording", wave_rev: 1 },
      ],
    };
    const waves: LooperWaveMap = {
      ...SAMPLE_WAVES,
      "3": {
        rev: 1,
        peaks: Array.from({ length: 96 }, (_, i) => (i < 32 ? 150 : 0)),
      },
    };
    return (
      <div style={{ width: "100%", maxWidth: 960 }}>
        <LooperBar meter={meter} waves={waves} onOp={fn()} />
      </div>
    );
  },
  play: async ({ canvasElement }) => {
    const bar = within(canvasElement);
    const t3 = bar.getByRole("button", { name: /トラック 3.*録音中・ミュート待ち/ });
    await expect(t3.getAttribute("data-pending")).toBe("mute");
  },
};

export const ModeBarOverdubMutedPendingPlay: Story = {
  name: "ルーパー円盤バー（重ね録り中・ミュート済みと再生待ち）",
  render: () => {
    const meter: LooperMeter = {
      ...METER_PLAYING,
      phase: "overdub",
      position: 6.2,
      selected: 2,
      tracks: [
        { id: 1, number: 1, muted: true, pending_mute: false, selected: false, state: "muted", wave_rev: 1 },
        { id: 2, number: 2, muted: true, pending_mute: true, selected: true, state: "overdubbing", wave_rev: 1 },
      ],
    };
    return (
      <div style={{ width: "100%", maxWidth: 960 }}>
        <LooperBar meter={meter} waves={SAMPLE_WAVES} onOp={fn()} />
      </div>
    );
  },
  play: async ({ canvasElement }) => {
    const bar = within(canvasElement);
    const t1 = bar.getByRole("button", { name: /トラック 1.*ミュート中/ });
    const t2 = bar.getByRole("button", { name: /トラック 2.*重ね録り・再生待ち/ });
    await expect(getComputedStyle(t2).opacity).toBe("1");
    await expect(getComputedStyle(t2).backgroundColor).not.toBe(getComputedStyle(t1).backgroundColor);
    await expect(t2.getAttribute("data-visual-state")).toBe("overdubbing");
    await expect(t2.getAttribute("data-pending")).toBe("play");
  },
};

export const NodeBoxRecPendingMute: Story = {
  name: "筐体ノード（録音中・重ね録り中の切替待ち表示）",
  render: () => {
    const recMeter: LooperMeter = {
      ...METER_PLAYING,
      phase: "rec_track",
      tracks: [
        { id: 1, number: 1, muted: false, pending_mute: true, selected: true, state: "recording", wave_rev: 1 },
      ],
    };
    const overdubMeter: LooperMeter = {
      ...METER_PLAYING,
      phase: "overdub",
      tracks: [
        { id: 1, number: 1, muted: true, pending_mute: true, selected: true, state: "overdubbing", wave_rev: 1 },
      ],
    };
    const node = makeNode("lp1", "looper", 0, 0, { params: { level: 0 } });
    const makeCtx = (meter: LooperMeter) => ({
      status: {
        ...STATUS_NORMAL,
        node_meters: { ...STATUS_NORMAL.node_meters, lp1: { looper: meter } },
      },
      iface: "none",
      devices: [],
      listeningOutId: null,
      debug: false,
    });
    const nodeProps = {
      id: node.id,
      type: "looper",
      data: { node, product: LOOPER_PRODUCT, onLongPress: () => {} },
      selected: false,
      draggable: false,
      selectable: false,
      deletable: false,
      isConnectable: false,
      zIndex: 0,
      dragging: false,
      positionAbsoluteX: 0,
      positionAbsoluteY: 0,
    };
    return (
      <div style={{ display: "flex", gap: 16, padding: 24, flexWrap: "wrap" }}>
        <ReactFlowProvider>
          <NodeLiveContext.Provider value={makeCtx(recMeter)}>
            <div style={{ position: "relative" }}>
              <LooperNode {...(nodeProps as Parameters<typeof LooperNode>[0])} />
            </div>
          </NodeLiveContext.Provider>
          <NodeLiveContext.Provider value={makeCtx(overdubMeter)}>
            <div style={{ position: "relative" }}>
              <LooperNode {...(nodeProps as Parameters<typeof LooperNode>[0])} />
            </div>
          </NodeLiveContext.Provider>
        </ReactFlowProvider>
      </div>
    );
  },
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    await expect(canvas.getByText("録音中・切替待ち")).toBeVisible();
    await expect(canvas.getByText("重ね録り・切替待ち")).toBeVisible();
  },
};

const LOOPER_GRAPH = {
  ...GRAPH_SERIAL,
  nodes: [...GRAPH_SERIAL.nodes, makeNode("lp1", "looper", 720, 310, { params: { level: 0 } })],
};

function LooperWorkspaceHarness({
  initialLive,
  initialMeter = METER_ALL_STATES,
  footDemo = true,
  onOpSpy = () => {},
}: {
  initialLive: Live;
  initialMeter?: LooperMeter;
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
    node_meters: { ...STATUS_NORMAL.node_meters, lp1: { looper: initialMeter } },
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
            looperWaves={SAMPLE_WAVES}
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
  name: "全体画面（編集中・ルーパー円盤バーと足元スイッチ）",
  render: () => (
    <LooperWorkspaceHarness initialLive={{ ...liveInSetlist("l1", 0), looper_mode: true }} />
  ),
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    await expect(canvasElement.querySelector(".scene-bar")).toBeNull();
    const barEl = canvas.getByRole("region", { name: "ルーパーのトラックバー" });
    const bar = within(barEl);
    await expect(bar.getByRole("button", { name: "抜ける" })).toBeVisible();
    await expect(bar.getByRole("button", { name: /トラック 1/ })).toBeVisible();
    // 足元スイッチ帯にルーパー中の割り当てと待ち表示が出ている
    const demo = within(canvas.getByRole("group", { name: "足元スイッチ（試用）" }));
    await expect(demo.getByText(/新しいトラックに録音.*待ち/)).toBeVisible();
    await expect(demo.getByText(/2 回.*選択中に重ね録り/)).toBeVisible();
    await expect(demo.getByText(/長押し.*ルーパーを抜ける/)).toBeVisible();
    const barRect = barEl.getBoundingClientRect();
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
    const bar = within(canvas.getByRole("region", { name: "ルーパーのトラックバー" }));
    await userEvent.click(bar.getByRole("button", { name: "抜ける" }));
    await expect(args.onOpSpy).toHaveBeenCalledWith({ op: "looper_mode", on: false });
    await waitFor(() => {
      expect(canvasElement.querySelector(".looper-bar")).toBeNull();
      expect(canvasElement.querySelector(".scene-bar")).toBeVisible();
    });
  },
};

export const WorkspaceLocked: Story = {
  name: "全体画面（固定中・Stage と円盤バーと足元スイッチ）",
  args: {
    onOpSpy: fn(),
  },
  render: ({ onOpSpy }) => (
    <LooperWorkspaceHarness
      initialLive={{ ...liveInSetlist("l1", 0), looper_mode: true }}
      initialMeter={METER_PLAYING}
      onOpSpy={onOpSpy}
    />
  ),
  play: async ({ canvasElement, args }) => {
    const canvas = within(canvasElement);
    await userEvent.click(await canvas.findByRole("button", { name: "画面を固定" }));
    await expect(canvasElement.querySelector(".stage-grid")).toBeVisible();
    await expect(canvasElement.querySelector(".scene-bar")).toBeNull();
    const barEl = canvas.getByRole("region", { name: "ルーパーのトラックバー" });
    const bar = within(barEl);
    const t1 = bar.getByRole("button", { name: /トラック 1/ });
    await expect(t1).not.toBeDisabled();
    // 固定した全体画面の上で実際に円盤をタップできることを確かめる
    await userEvent.click(t1);
    await expect(args.onOpSpy).toHaveBeenCalledWith({
      op: "looper_action",
      action: { do: "looper_track_mute", track: 1 },
    });
    const exitBtn = bar.getByRole("button", { name: "抜ける" });
    await expect(exitBtn).toBeVisible();
    await expect(exitBtn).not.toBeDisabled();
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
    const bar = within(canvas.getByRole("region", { name: "ルーパーのトラックバー" }));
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
