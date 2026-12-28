import type { Graph, LooperMeter, Status } from "./api";

/**
 * 10Hz で届く計測値（status）を React のルート state から切り離して配信するストア。
 * 必要な要素だけが useStatusSelector で自分の描画に効く値が変わったときだけ再描画する。
 */
export interface StatusStore {
  get: () => Status | null;
  set: (next: Status | null) => void;
  subscribe: (listener: () => void) => () => void;
}

export function createStatusStore(initial: Status | null = null): StatusStore {
  let current = initial;
  const listeners = new Set<() => void>();
  return {
    get: () => current,
    set: (next) => {
      current = next;
      for (const listener of listeners) listener();
    },
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}

/** 値として等しいかを調べる（未知のトップレベル項目の変化を逃さないための浅い再帰比較） */
function deepEqual(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (typeof a !== "object" || a === null || typeof b !== "object" || b === null) {
    return false;
  }
  if (Array.isArray(a) || Array.isArray(b)) {
    if (!Array.isArray(a) || !Array.isArray(b) || a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) {
      if (!deepEqual(a[i], b[i])) return false;
    }
    return true;
  }
  const ao = a as Record<string, unknown>;
  const bo = b as Record<string, unknown>;
  const aKeys = Object.keys(ao);
  const bKeys = Object.keys(bo);
  if (aKeys.length !== bKeys.length) return false;
  for (const k of aKeys) {
    if (!Object.prototype.hasOwnProperty.call(bo, k)) return false;
    if (!deepEqual(ao[k], bo[k])) return false;
  }
  return true;
}

/** TopBar が表示に使うことが無いと分かっている既知キー */
const IGNORED_TOPBAR_KEYS = new Set([
  "node_loads",
  "clients",
  "input_xruns",
  "output_xruns",
]);

/** debug=true のときだけ TopBar が使う既知キー */
const DEBUG_ONLY_TOPBAR_KEYS = new Set([
  "dsp_load",
  "node_meters",
  "output_xruns_total",
  "input_xruns_total",
  "amp_failures",
  "input_underruns",
  "audio_rt",
  "audio_input_rt",
]);

const HANDLED_TOPBAR_KEYS = new Set([
  ...IGNORED_TOPBAR_KEYS,
  ...DEBUG_ONLY_TOPBAR_KEYS,
  "pipeline",
]);

export function sameRtStatus(
  a: Status["audio_rt"],
  b: Status["audio_rt"],
): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  return (
    a.state === b.state &&
    a.priority === b.priority &&
    a.policy_ok === b.policy_ok &&
    a.affinity_configured === b.affinity_configured &&
    a.affinity_ok === b.affinity_ok &&
    a.policy_error === b.policy_error &&
    a.affinity_error === b.affinity_error &&
    a.cpus === b.cpus
  );
}

export function topBarLimiterKey(status: Status | null, graph: Graph): string {
  if (!status?.node_meters) return "0";
  let limiterMin: number | undefined;
  for (const n of graph.nodes) {
    if (n.kind !== "output") continue;
    const m = status.node_meters[n.id];
    if (m?.limiter_db !== undefined && Number.isFinite(m.limiter_db)) {
      limiterMin = limiterMin === undefined ? m.limiter_db : Math.min(limiterMin, m.limiter_db);
    }
  }
  return limiterMin !== undefined && limiterMin < -0.1 ? limiterMin.toFixed(1) : "0";
}

function samePipelineStatus(
  a: Status["pipeline"],
  b: Status["pipeline"],
  debug: boolean,
): boolean {
  if (a === b) return true;
  if (!debug) {
    return (
      Boolean(a?.stalled) === Boolean(b?.stalled) &&
      (a?.error ?? null) === (b?.error ?? null)
    );
  }
  if (!a || !b) return false;
  return (
    a.cpu === b.cpu &&
    Math.round(a.main_load * 100) === Math.round(b.main_load * 100) &&
    (a.main_load >= 0.8) === (b.main_load >= 0.8) &&
    Math.round(a.helper_load * 100) === Math.round(b.helper_load * 100) &&
    (a.helper_load >= 0.8) === (b.helper_load >= 0.8) &&
    a.wait_misses === b.wait_misses &&
    (a.error ?? null) === (b.error ?? null) &&
    Boolean(a.stalled) === Boolean(b.stalled)
  );
}

function sameUnknownTopBarKeys(a: Status | null, b: Status | null): boolean {
  const ao = a as unknown as Record<string, unknown> | null;
  const bo = b as unknown as Record<string, unknown> | null;
  const seen = new Set<string>();
  if (ao) {
    for (const k of Object.keys(ao)) {
      if (HANDLED_TOPBAR_KEYS.has(k)) continue;
      seen.add(k);
      if (!bo || !Object.prototype.hasOwnProperty.call(bo, k) || !deepEqual(ao[k], bo[k])) {
        return false;
      }
    }
  }
  if (bo) {
    for (const k of Object.keys(bo)) {
      if (HANDLED_TOPBAR_KEYS.has(k) || seen.has(k)) continue;
      if (!ao || !Object.prototype.hasOwnProperty.call(ao, k) || !deepEqual(ao[k], bo[k])) {
        return false;
      }
    }
  }
  return true;
}

/**
 * TopBar が描画に使う項目だけで同値判定する。
 * 既知の非表示項目以外の未知キー（将来追加される thermal 等）が増減・変化した場合は
 * debug の ON/OFF を問わず再描画する側に倒す。
 */
export function sameTopBarStatus(
  a: Status | null,
  b: Status | null,
  graph: Graph,
  debug: boolean,
): boolean {
  if (a === b) return true;
  if (!sameUnknownTopBarKeys(a, b)) return false;
  if (!samePipelineStatus(a?.pipeline, b?.pipeline, debug)) return false;
  if (!debug) return true;
  if (!a || !b) return false;
  return (
    Math.round(a.dsp_load * 100) === Math.round(b.dsp_load * 100) &&
    topBarLimiterKey(a, graph) === topBarLimiterKey(b, graph) &&
    (a.output_xruns_total ?? 0) === (b.output_xruns_total ?? 0) &&
    (a.input_xruns_total ?? 0) === (b.input_xruns_total ?? 0) &&
    (a.amp_failures ?? 0) === (b.amp_failures ?? 0) &&
    (a.input_underruns ?? 0) === (b.input_underruns ?? 0) &&
    sameRtStatus(a.audio_rt, b.audio_rt) &&
    sameRtStatus(a.audio_input_rt, b.audio_input_rt)
  );
}

export function dbToPercent(db: number): number {
  if (!Number.isFinite(db)) return 0;
  return Math.min(100, Math.max(0, ((db + 60) / 60) * 100));
}

export function formatLoad(load: number): string {
  const pct = load * 100;
  if (pct < 10) return `${pct.toFixed(1)}%`;
  return `${Math.round(pct)}%`;
}

export interface NodeStatusSlice {
  load?: number;
  loadText: string;
  loadWarn: boolean;
  peakDb?: number;
  peakText: string;
  barPct: number;
  limiterDb?: number;
  limiterText: string;
  limiting: boolean;
}

export const EMPTY_NODE_STATUS_SLICE: NodeStatusSlice = {
  load: undefined,
  loadText: "—",
  loadWarn: false,
  peakDb: undefined,
  peakText: "-inf",
  barPct: 0,
  limiterDb: undefined,
  limiterText: "0",
  limiting: false,
};

export function sameNodeStatusSlice(a: NodeStatusSlice, b: NodeStatusSlice): boolean {
  return (
    a.loadText === b.loadText &&
    a.loadWarn === b.loadWarn &&
    a.peakText === b.peakText &&
    a.barPct === b.barPct &&
    a.limiterText === b.limiterText &&
    a.limiting === b.limiting
  );
}

export function selectNodeStatus(
  status: Status | null,
  nodeId: string,
  isEffect: boolean,
  debug: boolean,
): NodeStatusSlice {
  if (!status) return EMPTY_NODE_STATUS_SLICE;
  const load = debug && isEffect ? status.node_loads?.[nodeId] : undefined;
  const loadText = load !== undefined ? formatLoad(load) : "—";
  const loadWarn = load !== undefined && load >= 0.3;
  if (isEffect) {
    if (!debug) return EMPTY_NODE_STATUS_SLICE;
    return {
      load,
      loadText,
      loadWarn,
      peakDb: undefined,
      peakText: "-inf",
      barPct: 0,
      limiterDb: undefined,
      limiterText: "0",
      limiting: false,
    };
  }
  const meter = status.node_meters?.[nodeId];
  const peakDb = meter?.peak_db;
  const peakVal = peakDb ?? -120;
  const peakText = peakVal > -90 ? peakVal.toFixed(1) : "-inf";
  const barPct = dbToPercent(peakVal);
  const limiterDb = meter?.limiter_db;
  const limVal = limiterDb ?? 0;
  const limiting = limVal < -0.1;
  const limiterText = limiting ? limVal.toFixed(1) : "0";
  return {
    load,
    loadText,
    loadWarn,
    peakDb,
    peakText,
    barPct,
    limiterDb,
    limiterText,
    limiting,
  };
}

export function sameLooperMeter(a: LooperMeter | undefined, b: LooperMeter | undefined): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  if (
    a.phase !== b.phase ||
    a.loop_len !== b.loop_len ||
    a.position !== b.position ||
    a.rec_first_elapsed !== b.rec_first_elapsed ||
    a.rec_first_window !== b.rec_first_window ||
    a.selected !== b.selected ||
    a.rec_pending !== b.rec_pending ||
    a.rec_pending_number !== b.rec_pending_number ||
    a.memory_full !== b.memory_full ||
    a.tracks.length !== b.tracks.length
  ) {
    return false;
  }
  for (let i = 0; i < a.tracks.length; i++) {
    const ta = a.tracks[i];
    const tb = b.tracks[i];
    if (
      ta.id !== tb.id ||
      ta.number !== tb.number ||
      ta.muted !== tb.muted ||
      ta.pending_mute !== tb.pending_mute ||
      ta.selected !== tb.selected ||
      ta.state !== tb.state
    ) {
      return false;
    }
  }
  return true;
}
