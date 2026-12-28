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
  /** switch の 0 と 1 の名前。無ければ label の ON / OFF として見せる */
  ends?: [string, string];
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
  /** NAM パック内の表示用 `.nam` ファイル名一覧（`params.variant` のインデックス順） */
  variants?: string[];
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
  dsp_error?: string;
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

export type SceneColor = "blue" | "green" | "orange" | "red" | "gray";

export interface Scene {
  id: string;
  name: string;
  color: SceneColor;
}

/** スイッチの番号（チャンネルは見分けない） */
export interface Trigger {
  kind: "cc" | "pc" | "note";
  number: number;
}

/** スイッチに割り当てる機能。scene と node は、パッチごとの割り当てでだけ選べる */
export type SwitchAction =
  | { do: "none" }
  | { do: "prev_scene" }
  | { do: "next_scene" }
  | { do: "prev_patch" }
  | { do: "next_patch" }
  | { do: "scene"; scene: string }
  /** param はスイッチャーのループ（loop1..loop4）。無ければ機材そのものの ON / OFF */
  | { do: "node"; node: string; param?: string }
  | { do: "boost" }
  | { do: "tap" }
  | { do: "tuner" }
  | { do: "looper" }
  | { do: "looper_rec" }
  | { do: "looper_overdub" }
  | { do: "looper_track_rec"; track: number }
  | { do: "looper_play_stop" }
  | { do: "looper_mute" }
  | { do: "looper_track_mute"; track: number }
  | { do: "looper_next_track" }
  | { do: "looper_prev_track" }
  | { do: "looper_undo" }
  | { do: "looper_clear_track" }
  | { do: "looper_clear_all" }
  | { do: "looper_exit" };

export type Press = "short" | "double" | "long";

export type LooperAssign = Partial<Record<Press, SwitchAction>>;

export interface SwitchAssignOverride extends Partial<Record<Press, SwitchAction>> {
  looper?: LooperAssign;
}

export interface PatchInfo {
  id: string;
  name: string;
  scenes: Scene[];
  /** ON / OFF を割り当てられる機材 */
  nodes: { id: string; kind: string }[];
  /** 全パッチ共通の割り当ての上書き（スイッチの id → 押し方ごとの機能） */
  assigns: Record<string, SwitchAssignOverride>;
}

/** ライブ 1 本ぶんの、パッチの演奏順。同じパッチを複数のセットリストで使える */
export interface Setlist {
  id: string;
  name: string;
  /** パッチの id の並び（同じパッチが 2 回出てもよい） */
  patches: string[];
  /** 開発者設定から足した見本（「見本を消す」で消す） */
  sample?: boolean;
}

export interface FootSwitch {
  id: string;
  trigger: Trigger;
  short: SwitchAction;
  double: SwitchAction;
  long: SwitchAction;
  /** ルーパー中の 3 つの踏み方 */
  looper: Record<Press, SwitchAction>;
  /** 離した信号を送ってくるか。送らなければ長押しは効かない */
  releases: boolean;
}

export interface MidiDevice {
  name: string;
  connected: boolean;
  error?: string;
}

/** パッチ・シーン・セットリストと、全端末で共通の位置 */
export interface Live {
  patches: PatchInfo[];
  setlists: Setlist[];
  switches: FootSwitch[];
  position: {
    patch: string;
    scene: string;
    /** 開いているセットリスト。無ければパッチを直に開いている */
    setlist: string | null;
    /** セットリストの何番目か（0 始まり） */
    at: number;
  };
  /** 今のパッチに保存していない変更（下書き）がある。別のパッチへ移ると捨てる */
  draft: boolean;
  boost: boolean;
  /** ルーパーモードに入っているか */
  looper_mode: boolean;
  /** チューナーを全画面で表示して出力をミュートしている */
  tuner: boolean;
  /** 足すスイッチが踏まれるのを待っている */
  learning: boolean;
  midi: { unavailable_reason: string | null; devices: MidiDevice[] };
  /** 開発者設定から足した見本のパッチかセットリストが入っている */
  samples: boolean;
}

export type LiveOp =
  /** パッチの最初のシーンへ。パッチは複数のセットリストに入りうるので、セットリストは閉じる */
  | { op: "goto_patch"; patch: string }
  | { op: "goto_scene"; scene: string }
  | { op: "goto_setlist"; setlist: string; at: number }
  /** from で複製、無ければ空。setlist があれば、その最後に足す。演奏位置は保つ */
  | { op: "patch_add"; name: string; from?: string; setlist?: string }
  | { op: "patch_rename"; id: string; name: string }
  /** 今のパッチの下書きを保存する。patch は画面で開いていたパッチ（今のパッチと違えば断られる） */
  | { op: "patch_save"; patch: string }
  | { op: "patch_remove"; id: string; with_setlists?: boolean }
  /** 開いているパッチなら、今のシーンを複製して選ぶ */
  | { op: "scene_add"; patch: string }
  | { op: "scene_update"; id: string; name?: string; color?: SceneColor }
  | { op: "scene_move"; id: string; to: number }
  | { op: "scene_remove"; id: string }
  | { op: "scene_spread"; node: string }
  | { op: "setlist_add"; name: string }
  | { op: "setlist_rename"; id: string; name: string }
  | { op: "setlist_remove"; id: string }
  | { op: "setlist_push"; id: string; patch: string }
  | { op: "setlist_move"; id: string; from: number; to: number }
  | { op: "setlist_drop"; id: string; at: number }
  /** patch があればそのパッチだけの割り当て。その action を省くと「全パッチ共通」に戻す */
  | { op: "switch_assign"; id: string; press: Press; action?: SwitchAction; patch?: string; looper?: boolean }
  | { op: "looper_reset"; patch?: string }
  | { op: "looper_mode"; on: boolean }
  | { op: "looper_action"; action: SwitchAction }
  | { op: "switch_remove"; id: string }
  | { op: "learn"; on: boolean }
  | { op: "sample_add" }
  | { op: "sample_remove" }
  | { op: "tuner"; open: boolean };

export interface ServerState {
  t: "state";
  catalog: Catalog;
  graph: Graph;
  live: Live;
  samples: SampleInfo[];
  devices: DeviceInfo[];
  /** 今開いているインターフェース（入出力の箱が選んだチャンネルから決まる。使っていなければ none） */
  interface: string;
  /** インターフェースを開けない・切断された理由（正常時は null / 省略） */
  interface_error?: string | null;
  /** オーディオインターフェースのバッファサイズ（サンプル数。0 はデバイスの既定値） */
  buffer_size: number;
  /** 配線の保存失敗理由（回復すると null / 省略） */
  save_error?: string | null;
  audio: {
    sample_rate: number;
    channels: number;
    frame_samples: number;
    format: string;
    header_bytes: number;
  };
}

export type LooperPhase = "empty" | "playing" | "stopped" | "rec_first" | "rec_track" | "overdub";

export type LooperTrackState = "playing" | "stopped" | "muted" | "recording" | "overdubbing";

export interface LooperWaveUpdate {
  rev: number;
  peaks: number[];
}

export interface LooperTrack {
  id: number;
  number: number;
  muted: boolean;
  pending_mute: boolean;
  selected: boolean;
  state: LooperTrackState;
  wave_rev: number;
}

export interface LooperMeter {
  phase: LooperPhase;
  loop_len: number;
  position: number;
  rec_first_elapsed: number;
  /** 最初の録音中の仮の 1 周の長さ（秒。8 → 16 → 32 → ... → 300）。それ以外は 0 */
  rec_first_window: number;
  rec_pending: boolean;
  rec_pending_number: number | null;
  selected: number | null;
  can_undo: boolean;
  can_redo: boolean;
  memory_full: boolean;
  used_bytes: number;
  max_bytes: number;
  tracks: LooperTrack[];
  wave_updates?: Record<string, LooperWaveUpdate>;
}

export interface NodeMeter {
  peak_db?: number;
  limiter_db?: number;
  position?: number;
  looper?: LooperMeter;
}

export type TunerReading =
  | { detected: false }
  | {
      detected: true;
      freq: number;
      note: string;
      octave: number;
      cents: number;
    };

export type AudioRtState = "pending" | "active" | "failed" | "unsupported";
export type AudioRtThread = "none" | "clock" | "device" | "fake" | "input";

export interface AudioRtStatus {
  state: AudioRtState;
  thread: AudioRtThread;
  policy_ok: boolean;
  priority?: number | null;
  policy_error?: string | null;
  affinity_configured: boolean;
  affinity_ok: boolean;
  affinity_error?: string | null;
  cpus?: string | null;
}

export interface ThermalStatus {
  temp_c: number;
  /** 今、温度制限中か（/dev/vcio を読めない環境では null / 省略） */
  throttled?: boolean | null;
  /** 起動後に一度でも温度制限があったか（/dev/vcio を読めない環境では null / 省略） */
  throttled_occurred?: boolean | null;
}

export interface Status {
  t: "status";
  dsp_load: number;
  /** 補助コアの指定があるときの処理時間と起動結果 */
  pipeline?: {
    cpu: string;
    main_load: number;
    helper_load: number;
    /** 現在のエンジンで補助待ちにより締め切りを超えた累計 */
    wait_misses: number;
    error: string | null;
    /** 補助が停止し、1 コアで再開するまでの間は真 */
    stalled: boolean;
  } | null;
  /** 前回の配信からの、アンプの回路の解が収束しなかった回数 */
  amp_failures: number;
  /** インターフェースの入力が足りなかったサンプル数（直近 100ms） */
  input_underruns?: number;
  /** 前回の計測からの録音・再生ストリームの xrun 通知回数 */
  input_xruns: number;
  output_xruns: number;
  /** サービス起動からの xrun 通知回数 */
  input_xruns_total: number;
  output_xruns_total: number;
  clients: number;
  /** 各ノードの処理時間の、実時間に対する比（直近 100ms の最大） */
  node_loads?: Record<string, number>;
  /** 各入出力ノードの計測値 */
  node_meters?: Record<string, NodeMeter>;
  /** 音声出力スレッドのリアルタイム優先度・コア固定の状態 */
  audio_rt?: AudioRtStatus;
  /** 音声入力（録音）スレッドのリアルタイム優先度・コア固定の状態 */
  audio_input_rt?: AudioRtStatus;
  /** CPU 温度と温度制限状態（読めない環境では null / 省略） */
  thermal?: ThermalStatus | null;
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
  | { t: "live"; op: LiveOp }
  /** 擬似スイッチを踏む・離す（MIDI のメッセージそのもの） */
  | { t: "midi_sim"; bytes: number[] }
  /** タップの記録（?debug のときだけ送る） */
  | { t: "debug"; msg: string };

export interface Handlers {
  onState: (s: ServerState) => void;
  onGraph: (g: Graph) => void;
  /** パッチ・シーン・セットリスト・位置が変わった。g はその位置での配線とつまみ */
  onLive: (live: Live, g: Graph) => void;
  /** 足元のスイッチの信号が届いた */
  onMidiIn: (trigger: Trigger, value: number) => void;
  onNodeParam: (id: string, param: string, v: number) => void;
  onStatus: (s: Status) => void;
  onLooperWaves?: (node: string, waves: Record<string, LooperWaveUpdate>) => void;
  onTuner?: (r: TunerReading) => void;
  onSystem?: (s: SystemState) => void;
  onSaveError?: (error: string | null) => void;
  onAudio: (buf: ArrayBuffer) => void;
  onError: (message: string) => void;
  onConnection: (connected: boolean) => void;
}

export interface DeveloperSettings {
  metrics: boolean;
  ssh_enabled: boolean;
  channel: string;
  /** 画面に足元スイッチ（試用）を出す */
  foot_demo: boolean;
}

export interface DeveloperSettingsPatch {
  metrics?: boolean;
  ssh_enabled?: boolean;
  channel?: string;
  foot_demo?: boolean;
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

export interface HostnameState {
  available: boolean;
  unavailable_reason?: string | null;
  configured: string;
  active: string;
  error?: string | null;
}

export interface SystemState {
  current_commit: string;
  current_toplevel?: string | null;
  developer: DeveloperSettings;
  ssh: SshState;
  update: UpdateState;
  poweroff: PoweroffState;
  hostname: HostnameState;
  /** 起動時の settings.json 読み込み失敗通知 */
  settings_error?: string | null;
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

export class ApiError extends Error {
  readonly status: number;

  constructor(message: string, status: number) {
    super(message);
    this.name = "ApiError";
    this.status = status;
  }
}

/** 通信失敗や例外を画面表示向けの日本語メッセージに整える（原文の詳細は後ろに残す）。 */
export function formatApiError(e: unknown): string {
  if (e instanceof TypeError) {
    return t("common.networkErrorText", { detail: e.message });
  }
  return e instanceof Error ? e.message : String(e);
}

export const MAX_NAM_PACK_ZIP_BYTES = 64 * 1024 * 1024;

export interface SkippedNam {
  label: string;
  reason: string;
}

export interface UploadNamPackResult {
  ok: boolean;
  pack: {
    id: string;
    kind: string;
    name: string;
    variant_count: number;
  };
  skipped?: SkippedNam[];
}

async function readJsonOrThrow<T>(
  res: Response,
  statusMessages?: Partial<Record<number, string>>,
): Promise<T> {
  const override = statusMessages?.[res.status];
  if (override) {
    throw new ApiError(override, res.status);
  }
  const body = await res.json().catch(() => ({}));
  if (!res.ok) {
    const msg =
      typeof body?.error === "string"
        ? body.error
        : t("common.httpErrorText", { status: String(res.status) });
    throw new ApiError(msg, res.status);
  }
  return body as T;
}

export async function uploadNamPack(file: File): Promise<UploadNamPackResult> {
  const qs = new URLSearchParams({ filename: file.name });
  return readJsonOrThrow<UploadNamPackResult>(
    await fetch(`/api/nam-packs?${qs.toString()}`, {
      method: "POST",
      headers: { "Content-Type": "application/zip" },
      body: file,
    }),
    { 413: t("gearBrowser.upload.tooLargeErrorText") },
  );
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

const LEGACY_HOSTNAME_UNAVAILABLE: HostnameState = {
  available: false,
  unavailable_reason: t("api.hostname.legacyUnavailableText"),
  configured: "vertfx",
  active: "vertfx",
  error: null,
};

/** `poweroff` / `hostname` フィールドを持たない旧版サーバーの応答を安全な既定値で補う。 */
export function normalizeSystemState(raw: SystemState): SystemState {
  if (raw.poweroff && raw.hostname) return raw;
  return {
    ...raw,
    poweroff: raw.poweroff ?? LEGACY_POWEROFF_UNAVAILABLE,
    hostname: raw.hostname ?? LEGACY_HOSTNAME_UNAVAILABLE,
  };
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

export async function dismissSettingsError(): Promise<{ ok: boolean; system: SystemState }> {
  const res = await readJsonOrThrow<{ ok: boolean; system: SystemState }>(
    await fetch("/api/system/settings-error/dismiss", {
      method: "POST",
    }),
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

export async function updateHostname(
  hostname: string,
): Promise<{ ok: boolean; system: SystemState }> {
  const res = await readJsonOrThrow<{ ok: boolean; system: SystemState }>(
    await fetch("/api/system/hostname", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ hostname }),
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
          this.h.onLive(msg.live as Live, msg.graph as Graph);
          break;
        case "midi_in":
          this.h.onMidiIn(msg.trigger as Trigger, msg.value);
          break;
        case "node_param":
          this.h.onNodeParam(msg.id, msg.param, msg.v);
          break;
        case "status":
          this.h.onStatus(msg as Status);
          break;
        case "looper_waves":
          this.h.onLooperWaves?.(
            msg.node as string,
            msg.waves as Record<string, LooperWaveUpdate>,
          );
          break;
        case "tuner":
          this.h.onTuner?.(msg as TunerReading);
          break;
        case "system":
          this.h.onSystem?.(normalizeSystemState(msg.system as SystemState));
          break;
        case "save_error":
          this.h.onSaveError?.((msg.error as string | null) ?? null);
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

  /** サーバーがパッチの切り替えに合わせて聴かせる出力を替えたので、つなぎ直すときの相手だけを替える */
  followListen(out: string) {
    this.listeningOut = out;
  }

  close() {
    this.closed = true;
    this.ws?.close();
  }
}
