// サーバーとの WebSocket 通信。状態（JSON）と音（バイナリ）を受け、操作（JSON）を送る。
import { t } from "./i18n/t";

export type Scale = "linear" | "log";
export type DisplayMode = "dial" | "db" | "value" | "switch";
export type KnobLayout = "tri";
export type KnobTicks = "none" | "dots" | "numbers";

export interface ParamSpec {
  id: string;
  label: string;
  unit: string;
  min: number;
  max: number;
  default: number;
  scale: Scale;
  display: DisplayMode;
  advanced: boolean;
}

export interface Preset {
  label: string;
  values: Record<string, number>;
}

export interface Genre {
  id: string;
  name: string;
}

export interface Product {
  id: string;
  genre: string;
  name: string;
  subtitle: string;
  params: ParamSpec[];
  presets?: Preset[];
  face_title?: string;
  knob_order?: string[];
  knob_layout?: KnobLayout;
  knob_ticks?: KnobTicks;
  preview_size?: [number, number];
  dk_solver?: boolean;
}

export interface Catalog {
  genres: Genre[];
  products: Product[];
}

export interface GraphNode {
  id: string;
  kind: string;
  x: number;
  y: number;
  bypass: boolean;
  params: Record<string, number>;
  port: string;
  sample: string;
  missing?: boolean;
}

export interface Cable {
  id: string;
  from: string;
  to: string;
  /** from の出力端子。無い（空）なら普通の出力。スイッチャーのループの SEND は send1..send4 */
  from_port?: string;
  /** to の入力端子。無い（空）なら普通の入力。スイッチャーのループの RETURN は ret1..ret4 */
  to_port?: string;
}

export interface Graph {
  nodes: GraphNode[];
  cables: Cable[];
}

/** サーバーにつないだオーディオインターフェース */
export interface DeviceInfo {
  id: string;
  label: string;
  /** 入力・出力のチャンネル数 */
  inputs: number;
  outputs: number;
}

export interface SampleInfo {
  id: number;
  name: string;
  duration: number;
  source_rate: number;
  source_channels: number;
}

export interface SceneSummary {
  id: string;
  name: string;
  color: string;
}

export interface PatchNodeSummary {
  id: string;
  kind: string;
}

export type MidiTrigger =
  | { t: "cc"; channel?: number; number: number }
  | { t: "pc"; channel?: number; program: number }
  | { t: "note"; channel?: number; note: number };

export type MidiAction =
  | { t: "none" }
  | { t: "prev_scene" }
  | { t: "next_scene" }
  | { t: "prev_song" }
  | { t: "next_song" }
  | { t: "select_scene"; scene_id: string }
  | { t: "toggle_bypass"; node_id: string }
  | { t: "boost_toggle" }
  | { t: "tap_tempo" };

export interface MidiOverride {
  short?: MidiAction | null;
  long?: MidiAction | null;
}

export interface MidiSwitch {
  id: string;
  label: string;
  trigger: MidiTrigger;
  short: MidiAction;
  long: MidiAction;
  momentary?: boolean;
}

export interface PatchSummary {
  id: string;
  name: string;
  scenes: SceneSummary[];
  nodes: PatchNodeSummary[];
  midi_overrides: Record<string, MidiOverride>;
}

export interface Song {
  id: string;
  name: string;
  patch_id: string;
  flow: string[];
}

export interface Setlist {
  id: string;
  name: string;
  song_ids: string[];
}

export interface LivePosition {
  setlist_id: string;
  song_id?: string | null;
  flow_index: number;
  patch_id: string;
  scene_id: string;
}

export interface LiveState {
  patches: PatchSummary[];
  songs: Song[];
  setlists: Setlist[];
  position: LivePosition;
  midi_switches: MidiSwitch[];
  boost: boolean;
  demo_mode: boolean;
}

export type MidiMessage =
  | { t: "cc"; channel: number; number: number; value: number }
  | { t: "pc"; channel: number; program: number }
  | { t: "note_on"; channel: number; note: number; velocity: number }
  | { t: "note_off"; channel: number; note: number };

export interface MidiDeviceInfo {
  id: string;
  name: string;
  connected: boolean;
}

export interface MidiLastEvent {
  trigger: MidiTrigger;
  summary: string;
  at_ms: number;
}

export interface MidiStatus {
  available: boolean;
  unavailable_reason?: string | null;
  devices: MidiDeviceInfo[];
  learning: boolean;
  learning_target?: string | null;
  last_event?: MidiLastEvent | null;
}

export interface ServerState {
  t: "state";
  catalog: Catalog;
  graph: Graph;
  live?: LiveState;
  midi?: MidiStatus;
  samples: SampleInfo[];
  devices: DeviceInfo[];
  /** 今開いているインターフェース（入出力の箱が選んだチャンネルから決まる。使っていなければ none） */
  interface: string;
  /** インターフェースを開けない・切断された理由（正常時は null / 省略） */
  interface_error?: string | null;
  /** オーディオインターフェースのバッファサイズ（サンプル数。0 はデバイスの既定値） */
  buffer_size: number;
  audio: {
    sample_rate: number;
    channels: number;
    frame_samples: number;
    format: string;
    header_bytes: number;
  };
}

export interface NodeMeter {
  peak_db: number;
  limiter_db?: number;
  position?: number;
}

export interface Status {
  t: "status";
  dsp_load: number;
  /** 前回の配信からの、アンプの回路の解が収束しなかった回数 */
  amp_failures: number;
  /** インターフェースの入力が足りなかったサンプル数（直近 100ms） */
  input_underruns?: number;
  clients: number;
  /** 各ノードの処理時間の、実時間に対する比（直近 100ms の最大） */
  node_loads?: Record<string, number>;
  /** 各入出力ノードの計測値 */
  node_meters?: Record<string, NodeMeter>;
}

export interface CableSpec {
  from: string;
  to: string;
  from_port?: string;
  to_port?: string;
}

export interface NodeLink {
  from?: string;
  from_port?: string;
  to?: string;
  to_port?: string;
}

export type Command =
  | { t: "add_node"; kind: string; x: number; y: number; link?: NodeLink }
  | { t: "remove_node"; id: string }
  | { t: "move_node"; id: string; x: number; y: number }
  | { t: "connect"; from: string; to: string; from_port?: string; to_port?: string }
  | { t: "disconnect"; id: string }
  | { t: "rewire"; remove: string[]; add: CableSpec[] }
  | { t: "node_param"; id: string; param: string; v: number }
  | { t: "node_bypass"; id: string; on: boolean }
  | { t: "node_port"; id: string; port: string }
  | { t: "node_sample"; id: string; sample: number }
  | { t: "seek"; id: string; pos: number }
  | { t: "listen"; on: boolean; out?: string }
  | { t: "set_buffer_size"; size: number }
  /** タップの記録（?debug のときだけ送る） */
  | { t: "debug"; msg: string }
  | { t: "select_patch"; patch_id: string }
  | { t: "select_scene"; scene_id: string }
  | { t: "select_song"; song_id: string; flow_index?: number }
  | { t: "select_flow_index"; flow_index: number }
  | { t: "step_scene"; delta: number }
  | { t: "step_song"; delta: number }
  | { t: "create_patch"; name: string }
  | { t: "duplicate_patch"; patch_id: string; name?: string }
  | { t: "rename_patch"; patch_id: string; name: string }
  | { t: "delete_patch"; patch_id: string; force?: boolean }
  | { t: "add_scene"; name?: string; color?: string }
  | { t: "rename_scene"; scene_id: string; name: string }
  | { t: "set_scene_color"; scene_id: string; color: string }
  | { t: "reorder_scenes"; scene_ids: string[] }
  | { t: "delete_scene"; scene_id: string }
  | { t: "apply_scene_to_all" }
  | { t: "create_song"; name: string; patch_id: string }
  | { t: "update_song"; song_id: string; name?: string; patch_id?: string }
  | { t: "reorder_songs"; song_ids: string[] }
  | { t: "delete_song"; song_id: string }
  | { t: "set_song_flow"; song_id: string; flow: string[] }
  | { t: "midi_learn"; on: boolean; target_switch_id?: string | null }
  | {
      t: "add_midi_switch";
      label?: string;
      trigger: MidiTrigger;
      short: MidiAction;
      long: MidiAction;
      momentary?: boolean;
    }
  | {
      t: "update_midi_switch";
      id: string;
      label?: string;
      trigger?: MidiTrigger;
      short?: MidiAction;
      long?: MidiAction;
      momentary?: boolean;
    }
  | { t: "remove_midi_switch"; id: string }
  | {
      t: "set_patch_midi_override";
      patch_id: string;
      switch_id: string;
      short?: MidiAction | null;
      long?: MidiAction | null;
    }
  | { t: "midi_sim"; message: MidiMessage }
  | { t: "toggle_boost" };

export interface Handlers {
  onState: (s: ServerState) => void;
  onGraph: (g: Graph) => void;
  onLive?: (live: LiveState) => void;
  onMidi?: (midi: MidiStatus) => void;
  onNodeParam: (id: string, param: string, v: number) => void;
  onStatus: (s: Status) => void;
  onSystem?: (s: SystemState) => void;
  onAudio: (buf: ArrayBuffer) => void;
  onError: (message: string) => void;
  onConnection: (connected: boolean) => void;
}

export interface DeveloperSettings {
  metrics: boolean;
  ssh_enabled: boolean;
  channel: string;
}

export interface DeveloperSettingsPatch {
  metrics?: boolean;
  ssh_enabled?: boolean;
  channel?: string;
}

export interface SshState {
  available: boolean;
  unavailable_reason?: string | null;
  active: boolean;
}

export interface ChannelInfo {
  id: string;
  label: string;
  pr_number?: number | null;
  pr_title?: string | null;
  commit: string;
  toplevel: string;
  created_at: string;
}

export type UpdatePhaseState = "idle" | "running" | "rebooting" | "failed";

export interface UpdateStatus {
  state: UpdatePhaseState;
  stage?: string | null;
  message?: string | null;
  error?: string | null;
  target_commit?: string | null;
  target_channel?: string | null;
}

export interface RollbackInfo {
  from_commit: string;
  from_channel: string;
  to_commit: string;
  reason: string;
  at: number;
}

export interface UpdateState {
  available: boolean;
  unavailable_reason?: string | null;
  checking: boolean;
  last_checked_at?: number | null;
  check_error?: string | null;
  channels: ChannelInfo[];
  status: UpdateStatus;
  rollback?: RollbackInfo | null;
}

export type PoweroffPhaseState = "idle" | "shutting_down";

export interface PoweroffState {
  available: boolean;
  unavailable_reason?: string | null;
  state: PoweroffPhaseState;
}

export interface SystemState {
  current_commit: string;
  current_toplevel?: string | null;
  developer: DeveloperSettings;
  ssh: SshState;
  update: UpdateState;
  poweroff: PoweroffState;
}

export type WifiMode = "ap" | "client" | "disconnected" | "unavailable";

export interface WifiNetwork {
  ssid: string;
  signal: number;
  security: string;
  in_use: boolean;
}

export interface SavedWifi {
  uuid: string;
  name: string;
  ssid: string;
  active: boolean;
}

export type WifiErrorKind = "client" | "ap";

export interface WifiErrorInfo {
  ssid: string;
  reason: string;
  at: number;
  kind?: WifiErrorKind;
}

export interface WifiState {
  available: boolean;
  unavailable_reason?: string | null;
  mode: WifiMode;
  manual_ap: boolean;
  active_ssid?: string | null;
  ap_ssid?: string | null;
  ap_passphrase?: string | null;
  switching_to?: string | null;
  ip?: string | null;
  networks: WifiNetwork[];
  scanned_at?: number | null;
  scan_from_cache: boolean;
  scan_note?: string | null;
  saved: SavedWifi[];
  last_error?: WifiErrorInfo | null;
}

export interface WifiConnectResult {
  ok: boolean;
  ssid: string;
  switching: boolean;
}

/** 通信失敗や例外を画面表示向けの日本語メッセージに整える（原文の詳細は後ろに残す）。 */
export function formatApiError(e: unknown): string {
  if (e instanceof TypeError) {
    return t("common.networkErrorText", { detail: e.message });
  }
  return e instanceof Error ? e.message : String(e);
}

async function readJsonOrThrow<T>(res: Response): Promise<T> {
  const body = await res.json().catch(() => ({}));
  if (!res.ok) {
    const msg =
      typeof body?.error === "string"
        ? body.error
        : t("common.httpErrorText", { status: String(res.status) });
    throw new Error(msg);
  }
  return body as T;
}

export async function fetchWifiState(): Promise<WifiState> {
  return readJsonOrThrow<WifiState>(await fetch("/api/wifi", { cache: "no-store" }));
}

// AP・新規接続・保存済み接続の要求が重なると、後の要求は 409 と理由を返す。
export async function startWifiAp(): Promise<void> {
  await readJsonOrThrow(await fetch("/api/wifi/ap", { method: "POST" }));
}

export async function cancelWifiAp(): Promise<void> {
  await readJsonOrThrow(await fetch("/api/wifi/ap", { method: "DELETE" }));
}

export async function scanWifi(): Promise<WifiState> {
  return readJsonOrThrow<WifiState>(await fetch("/api/wifi/scan", { method: "POST" }));
}

export async function connectWifi(
  ssid: string,
  password: string,
  hidden?: boolean,
): Promise<WifiConnectResult> {
  return readJsonOrThrow<WifiConnectResult>(
    await fetch("/api/wifi/connect", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ ssid, password, hidden }),
    }),
  );
}

export async function useSavedWifi(uuid: string): Promise<WifiConnectResult> {
  return readJsonOrThrow<WifiConnectResult>(
    await fetch("/api/wifi/use", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ uuid }),
    }),
  );
}

export async function deleteSavedWifi(uuid: string): Promise<void> {
  await readJsonOrThrow<{ ok: boolean }>(
    await fetch(`/api/wifi/connections/${encodeURIComponent(uuid)}`, { method: "DELETE" }),
  );
}

export async function dismissWifiError(): Promise<void> {
  await readJsonOrThrow<{ ok: boolean }>(
    await fetch("/api/wifi/error/dismiss", { method: "POST" }),
  );
}

const LEGACY_POWEROFF_UNAVAILABLE: PoweroffState = {
  available: false,
  unavailable_reason: t("api.poweroff.legacyUnavailableText"),
  state: "idle",
};

/** `poweroff` フィールドを持たない旧版サーバーの応答を安全な既定値で補う。 */
export function normalizeSystemState(raw: SystemState): SystemState {
  if (raw.poweroff) return raw;
  return { ...raw, poweroff: LEGACY_POWEROFF_UNAVAILABLE };
}

export async function fetchSystemState(options?: {
  signal?: AbortSignal;
}): Promise<SystemState> {
  return normalizeSystemState(
    await readJsonOrThrow<SystemState>(
      await fetch("/api/system", { cache: "no-store", signal: options?.signal }),
    ),
  );
}

export async function updateDeveloperSettings(
  patch: DeveloperSettingsPatch,
): Promise<SystemState> {
  return normalizeSystemState(
    await readJsonOrThrow<SystemState>(
      await fetch("/api/system/settings", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(patch),
      }),
    ),
  );
}

export async function checkSystemUpdates(): Promise<SystemState> {
  return normalizeSystemState(
    await readJsonOrThrow<SystemState>(
      await fetch("/api/system/update/check", { method: "POST" }),
    ),
  );
}

export async function applySystemUpdate(req: {
  channel: string;
  commit: string;
  toplevel: string;
}): Promise<{ ok: boolean; system: SystemState }> {
  const res = await readJsonOrThrow<{ ok: boolean; system: SystemState }>(
    await fetch("/api/system/update/apply", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(req),
    }),
  );
  return { ...res, system: normalizeSystemState(res.system) };
}

export async function dismissSystemRollback(): Promise<{ ok: boolean; system: SystemState }> {
  const res = await readJsonOrThrow<{ ok: boolean; system: SystemState }>(
    await fetch("/api/system/rollback/dismiss", { method: "POST" }),
  );
  return { ...res, system: normalizeSystemState(res.system) };
}

export async function requestPoweroff(): Promise<{ ok: boolean; system: SystemState }> {
  const res = await readJsonOrThrow<{ ok: boolean; system: SystemState }>(
    await fetch("/api/system/poweroff", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({}),
    }),
  );
  return { ...res, system: normalizeSystemState(res.system) };
}

export class Connection {
  private ws: WebSocket | null = null;
  private retry = 0;
  private closed = false;
  private listening = false;
  private listeningOut: string | undefined = undefined;

  constructor(private h: Handlers) {
    this.open();
  }

  private open() {
    const proto = location.protocol === "https:" ? "wss" : "ws";
    const ws = new WebSocket(`${proto}://${location.host}/ws`);
    ws.binaryType = "arraybuffer";
    ws.onopen = () => {
      this.retry = 0;
      this.h.onConnection(true);
      if (this.listening) {
        this.send(
          this.listeningOut
            ? { t: "listen", on: true, out: this.listeningOut }
            : { t: "listen", on: true },
        );
      }
    };
    ws.onmessage = (e) => {
      if (typeof e.data !== "string") {
        this.h.onAudio(e.data as ArrayBuffer);
        return;
      }
      const msg = JSON.parse(e.data);
      switch (msg.t) {
        case "state":
          this.h.onState(msg as ServerState);
          break;
        case "graph":
          this.h.onGraph(msg.graph as Graph);
          break;
        case "live":
          this.h.onLive?.(msg.live as LiveState);
          break;
        case "midi":
          this.h.onMidi?.(msg.midi as MidiStatus);
          break;
        case "node_param":
          this.h.onNodeParam(msg.id, msg.param, msg.v);
          break;
        case "status":
          this.h.onStatus(msg as Status);
          break;
        case "system":
          this.h.onSystem?.(normalizeSystemState(msg.system as SystemState));
          break;
        case "error":
          this.h.onError(msg.message);
          break;
      }
    };
    ws.onclose = () => {
      this.h.onConnection(false);
      this.ws = null;
      if (this.closed) return;
      const delay = Math.min(5000, 300 * 2 ** this.retry++);
      setTimeout(() => this.open(), delay);
    };
    this.ws = ws;
  }

  send(cmd: Command) {
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(cmd));
    }
  }

  listen(on: boolean, out?: string) {
    this.listening = on;
    this.listeningOut = on ? out : undefined;
    this.send(on && out ? { t: "listen", on: true, out } : { t: "listen", on });
  }

  close() {
    this.closed = true;
    this.ws?.close();
  }
}
