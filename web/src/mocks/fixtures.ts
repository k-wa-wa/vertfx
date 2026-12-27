import type {
  DeviceInfo,
  Graph,
  GraphNode,
  Live,
  SampleInfo,
  ServerState,
  Status,
  SystemState,
  WifiState,
} from "../api";
import type { PlayerStats } from "../audio";
import { STORYBOOK_CATALOG, defaultParamsFor } from "./catalog";

export const FIXED_NOW_SEC = 1734326400;

export const MOCK_SAMPLES: SampleInfo[] = [
  { id: 1, name: "riff1.wav", duration: 11.55, source_rate: 48000, source_channels: 1 },
  { id: 2, name: "riff2.wav", duration: 8.48, source_rate: 48000, source_channels: 1 },
  { id: 3, name: "riff3.wav", duration: 10.92, source_rate: 48000, source_channels: 1 },
  { id: 4, name: "riff4.wav", duration: 7.14, source_rate: 48000, source_channels: 1 },
];

export const MOCK_DEVICES: DeviceInfo[] = [
  { id: "usb-audio", label: "USB Audio Interface", inputs: 2, outputs: 2 },
];

/** HX Stomp をつないだときの一覧（src/audio_io/fake.rs と揃える） */
export const HX_STOMP_DEVICES: DeviceInfo[] = [
  { id: "device:alsa:hw:CARD=Stomp,DEV=0", label: "HX Stomp", inputs: 8, outputs: 8 },
  { id: "device:alsa:hdmi:CARD=vc4hdmi0,DEV=0", label: "vc4-hdmi-0", inputs: 0, outputs: 2 },
];

export function makeNode(
  id: string,
  kind: string,
  x: number,
  y: number,
  overrides: Partial<GraphNode> = {},
): GraphNode {
  return {
    id,
    kind,
    x,
    y,
    bypass: false,
    params: {
      ...defaultParamsFor(kind),
      ...overrides.params,
    },
    port: kind === "input" ? "wav" : kind === "output" ? "browser" : "",
    sample: kind === "input" ? "riff1.wav" : "",
    ...overrides,
    // params は上で結合済みのため明示保持する
    ...(overrides.params
      ? { params: { ...defaultParamsFor(kind), ...overrides.params } }
      : {}),
  };
}

export const GRAPH_SERIAL: Graph = {
  nodes: [
    makeNode("in1", "input", 40, 140),
    makeNode("ts1", "ts808", 270, 100, { params: { drive: 0.55, tone: 0.5, level: 0.7 } }),
    makeNode("amp1", "nam:Demo Fender", 460, 118, { params: { input_db: 0, output_db: 0 } }),
    makeNode("cab1", "ir:01-greenback-sm57-a", 720, 122),
    makeNode("rev1", "reverb", 930, 100, { params: { decay: 0.42, tone: 0.58, mix: 0.28 } }),
    makeNode("out1", "output", 1120, 140),
  ],
  cables: [
    { id: "c1", from: "in1", to: "ts1" },
    { id: "c2", from: "ts1", to: "amp1" },
    { id: "c3", from: "amp1", to: "cab1" },
    { id: "c4", from: "cab1", to: "rev1" },
    { id: "c5", from: "rev1", to: "out1" },
  ],
};

export const GRAPH_PARALLEL_SWITCHER: Graph = {
  nodes: [
    makeNode("in1", "input", 30, 220),
    makeNode("sw1", "switcher", 270, 190, {
      params: { loop1: 1, loop2: 1, loop3: 1, loop4: 0 },
    }),
    makeNode("bd1", "bd2", 240, -60, {
      params: { gain: 0.65, tone: 0.55, level: 0.6, tone_cap_nf: 86 },
    }),
    makeNode("bm1", "bigmuff", 420, -60, {
      bypass: true,
      params: { sustain: 0.72, tone: 0.5, volume: 0.55 },
    }),
    makeNode("dm1", "dm2", 600, -60, {
      params: { repeat_rate: 0.42, echo: 0.48, intensity: 0.35 },
    }),
    makeNode("cab1", "ir:04-greenback-e606", 710, 200),
    makeNode("spr1", "spring", 920, 180, {
      params: { dwell: 0.45, mix: 0.32, tone: 0.55 },
    }),
    makeNode("out1", "output", 1110, 220),
  ],
  cables: [
    { id: "c1", from: "in1", to: "sw1", to_port: "in" },
    { id: "c2", from: "sw1", from_port: "send1", to: "bd1" },
    { id: "c3", from: "bd1", to: "sw1", to_port: "ret1" },
    { id: "c4", from: "sw1", from_port: "send2", to: "bm1" },
    { id: "c5", from: "bm1", to: "sw1", to_port: "ret2" },
    { id: "c6", from: "sw1", from_port: "send3", to: "dm1" },
    { id: "c7", from: "dm1", to: "sw1", to_port: "ret3" },
    { id: "c8", from: "sw1", from_port: "out", to: "cab1" },
    { id: "c9", from: "cab1", to: "spr1" },
    { id: "c10", from: "spr1", to: "out1" },
  ],
};

export const GRAPH_WITH_MISSING: Graph = {
  nodes: [
    makeNode("in1", "input", 40, 140, { port: "ch:1@usb-audio" }),
    makeNode("miss1", "nam:DeletedCustomAmp", 300, 140, { missing: true }),
    makeNode("unconn1", "janray", 300, 320, { bypass: true }),
    makeNode("out1", "output", 560, 140, { port: "browser" }),
  ],
  cables: [
    { id: "c1", from: "in1", to: "miss1" },
    { id: "c2", from: "miss1", to: "out1" },
  ],
};

/** 見本のパッチ・シーン・セットリスト。p1 は GRAPH_SERIAL、p2 は GRAPH_PARALLEL_SWITCHER の配線 */
export const MOCK_LIVE: Live = {
  patches: [
    {
      id: "p1",
      name: "歪み（直列）",
      scenes: [
        { id: "s1", name: "クリーン", color: "blue" },
        { id: "s2", name: "クランチ", color: "green" },
        { id: "s3", name: "サビ", color: "orange" },
        { id: "s4", name: "ソロ", color: "red" },
      ],
      nodes: [
        { id: "ts1", kind: "ts808" },
        { id: "amp1", kind: "deluxe" },
        { id: "cab1", kind: "ir:01-greenback-sm57-a" },
        { id: "rev1", kind: "reverb" },
      ],
      assigns: { w3: { long: { do: "scene", scene: "s4" } } },
    },
    {
      id: "p2",
      name: "広がり（並列）",
      scenes: [
        { id: "s5", name: "しずか", color: "blue" },
        { id: "s6", name: "ひろがり", color: "green" },
        { id: "s7", name: "山場", color: "orange" },
      ],
      nodes: [
        { id: "sw1", kind: "switcher" },
        { id: "bd1", kind: "bd2" },
        { id: "bm1", kind: "bigmuff" },
        { id: "dm1", kind: "dm2" },
        { id: "cab1", kind: "ir:04-greenback-e606" },
        { id: "spr1", kind: "spring" },
      ],
      assigns: { w3: { short: { do: "node", node: "dm1" } } },
    },
  ],
  setlists: [
    { id: "l1", name: "1/12 下北沢", patches: ["p1", "p2"] },
    { id: "l2", name: "2/3 渋谷", patches: ["p2", "p1"] },
  ],
  switches: [
    {
      id: "w1",
      trigger: { kind: "cc", number: 20 },
      short: { do: "prev_scene" },
      double: { do: "none" },
      long: { do: "prev_patch" },
      looper: {
        short: { do: "looper_rec" },
        double: { do: "looper_overdub" },
        long: { do: "looper_undo" },
      },
      releases: true,
    },
    {
      id: "w2",
      trigger: { kind: "cc", number: 21 },
      short: { do: "next_scene" },
      double: { do: "none" },
      long: { do: "next_patch" },
      looper: {
        short: { do: "looper_mute" },
        double: { do: "none" },
        long: { do: "looper_clear_track" },
      },
      releases: true,
    },
    {
      id: "w3",
      trigger: { kind: "cc", number: 22 },
      short: { do: "boost" },
      double: { do: "none" },
      long: { do: "looper" },
      looper: {
        short: { do: "looper_next_track" },
        double: { do: "none" },
        long: { do: "looper_exit" },
      },
      releases: true,
    },
    {
      id: "w4",
      trigger: { kind: "cc", number: 23 },
      short: { do: "tap" },
      double: { do: "none" },
      long: { do: "tuner" },
      looper: {
        short: { do: "looper_play_stop" },
        double: { do: "none" },
        long: { do: "looper_clear_all" },
      },
      releases: true,
    },
  ],
  position: { patch: "p1", scene: "s1", setlist: null, at: 0 },
  draft: false,
  boost: false,
  looper_mode: false,
  tuner: false,
  learning: false,
  midi: {
    unavailable_reason: null,
    devices: [{ name: "Pisound MIDI PS-1", connected: true }],
  },
  samples: false,
};

/** セットリストを開いて、その at 番目のパッチの最初のシーンにいる見本 */
export function liveInSetlist(setlist: string, at: number, overrides: Partial<Live> = {}): Live {
  const l = MOCK_LIVE.setlists.find((x) => x.id === setlist);
  const patch = MOCK_LIVE.patches.find((p) => p.id === l?.patches[at]);
  if (!l || !patch) throw new Error(`見本に無いセットリストの位置: ${setlist} ${at}`);
  return {
    ...MOCK_LIVE,
    position: { patch: patch.id, scene: patch.scenes[0].id, setlist, at },
    ...overrides,
  };
}

export function makeServerState(overrides: Partial<ServerState> = {}): ServerState {
  return {
    t: "state",
    catalog: STORYBOOK_CATALOG,
    graph: GRAPH_SERIAL,
    live: MOCK_LIVE,
    samples: MOCK_SAMPLES,
    devices: MOCK_DEVICES,
    interface: "none",
    interface_error: null,
    buffer_size: 128,
    audio: {
      sample_rate: 48000,
      channels: 2,
      frame_samples: 256,
      format: "i16",
      header_bytes: 4,
    },
    ...overrides,
  };
}

export const STATUS_NORMAL: Status = {
  t: "status",
  dsp_load: 0.32,
  amp_failures: 0,
  input_underruns: 0,
  input_xruns: 0,
  output_xruns: 0,
  input_xruns_total: 0,
  output_xruns_total: 0,
  clients: 1,
  audio_rt: {
    state: "active",
    thread: "device",
    policy_ok: true,
    priority: 70,
    policy_error: null,
    affinity_configured: true,
    affinity_ok: true,
    affinity_error: null,
    cpus: "2",
  },
  audio_input_rt: {
    state: "active",
    thread: "input",
    policy_ok: true,
    priority: 71,
    policy_error: null,
    affinity_configured: true,
    affinity_ok: true,
    affinity_error: null,
    cpus: "2",
  },
  node_loads: {
    ts1: 0.08,
    amp1: 0.16,
    cab1: 0.04,
    rev1: 0.04,
    sw1: 0.01,
    bd1: 0.11,
    bm1: 0.02,
    dm1: 0.06,
    spr1: 0.05,
  },
  node_meters: {
    in1: {
      peak_db: -14.2,
      position: 4.2,
    },
    out1: {
      peak_db: -8.6,
      limiter_db: 0,
    },
  },
};

export const STATUS_WARN: Status = {
  t: "status",
  dsp_load: 0.86,
  amp_failures: 12,
  input_underruns: 64,
  input_xruns: 1,
  output_xruns: 2,
  input_xruns_total: 1,
  output_xruns_total: 2,
  clients: 1,
  audio_rt: {
    state: "failed",
    thread: "device",
    policy_ok: false,
    priority: null,
    policy_error: "Operation not permitted (os error 1)",
    affinity_configured: true,
    affinity_ok: true,
    affinity_error: null,
    cpus: "2",
  },
  node_loads: {
    ts1: 0.12,
    amp1: 0.42,
    cab1: 0.06,
    rev1: 0.08,
  },
  node_meters: {
    in1: {
      peak_db: -2.1,
      position: 3.1,
    },
    out1: {
      peak_db: -0.4,
      limiter_db: -3.8,
    },
  },
};

export const MOCK_PLAYER_STATS: PlayerStats = {
  bufferMs: 148,
  underruns: 0,
  droppedMs: 0,
  buffering: false,
};

export const SYSTEM_LATEST: SystemState = {
  current_commit: "a1b2c3d4e5f67890",
  current_toplevel: "/nix/store/00000000000000000000000000000000-nixos-system-vertfx",
  developer: {
    metrics: false,
    ssh_enabled: true,
    channel: "master",
    foot_demo: false,
  },
  ssh: {
    available: true,
    unavailable_reason: null,
    active: true,
  },
  update: {
    available: true,
    unavailable_reason: null,
    checking: false,
    last_checked_at: FIXED_NOW_SEC,
    check_error: null,
    channels: [
      {
        id: "master",
        label: "master",
        commit: "a1b2c3d4e5f67890",
        toplevel: "/nix/store/00000000000000000000000000000000-nixos-system-vertfx",
        created_at: "2026-12-16T00:00:00Z",
      },
      {
        id: "pr-24",
        label: "PR #24: UI 刷新",
        pr_number: 24,
        pr_title: "UI 刷新",
        commit: "f9e8d7c6b5a43210",
        toplevel: "/nix/store/11111111111111111111111111111111-nixos-system-vertfx",
        created_at: "2026-12-15T12:00:00Z",
      },
    ],
    status: {
      state: "idle",
    },
    rollback: null,
  },
  poweroff: {
    available: true,
    unavailable_reason: null,
    state: "idle",
  },
  hostname: {
    available: true,
    unavailable_reason: null,
    configured: "vertfx",
    active: "vertfx",
    error: null,
  },
};

export const SYSTEM_UPDATE_AVAILABLE: SystemState = {
  ...SYSTEM_LATEST,
  update: {
    ...SYSTEM_LATEST.update,
    channels: [
      {
        id: "master",
        label: "master",
        commit: "f9e8d7c6b5a43210",
        toplevel: "/nix/store/22222222222222222222222222222222-nixos-system-vertfx",
        created_at: "2026-12-16T06:00:00Z",
      },
      SYSTEM_LATEST.update.channels[1],
    ],
  },
};

export const SYSTEM_RUNNING: SystemState = {
  ...SYSTEM_UPDATE_AVAILABLE,
  update: {
    ...SYSTEM_UPDATE_AVAILABLE.update,
    status: {
      state: "running",
      stage: "switch",
      message: "新しいバージョンを適用しています…",
      target_commit: "f9e8d7c6b5a43210",
      target_channel: "master",
    },
  },
};

export const SYSTEM_REBOOTING: SystemState = {
  ...SYSTEM_UPDATE_AVAILABLE,
  update: {
    ...SYSTEM_UPDATE_AVAILABLE.update,
    status: {
      state: "rebooting",
      stage: "reboot",
      message: "更新を反映するため再起動しています…",
      target_commit: "f9e8d7c6b5a43210",
      target_channel: "master",
    },
  },
};

export const SYSTEM_ROLLBACK_FAILED: SystemState = {
  ...SYSTEM_UPDATE_AVAILABLE,
  update: {
    ...SYSTEM_UPDATE_AVAILABLE.update,
    check_error: "更新情報を取得できませんでした: サーバーに接続できませんでした (https://api.github.com/repos/k-wa-wa/vertfx/releases/tags/cache): curl: (6) Could not resolve host: api.github.com",
    status: {
      state: "failed",
      stage: "build",
      error: "新しいバージョンの適用に失敗しました: switch-to-configuration boot が失敗しました: exit status 1",
    },
    rollback: {
      from_commit: "9988776655443322",
      from_channel: "pr-25",
      to_commit: "a1b2c3d4e5f67890",
      reason: "更新後の起動で 30 秒以内に本体が応答しませんでした。",
      at: FIXED_NOW_SEC - 300,
    },
  },
};

export const SYSTEM_SSH_UNAVAILABLE: SystemState = {
  ...SYSTEM_LATEST,
  developer: {
    metrics: true,
    ssh_enabled: false,
    channel: "master",
    foot_demo: false,
  },
  ssh: {
    available: false,
    unavailable_reason: "Raspberry Pi 5 実機環境でのみ SSH 切り替えを利用できます",
    active: false,
  },
};

export const SYSTEM_POWEROFF_UNAVAILABLE: SystemState = {
  ...SYSTEM_LATEST,
  poweroff: {
    available: false,
    unavailable_reason: "Raspberry Pi 5 実機環境でのみ電源を切れます",
    state: "idle",
  },
};

export const SYSTEM_SHUTTING_DOWN: SystemState = {
  ...SYSTEM_LATEST,
  poweroff: {
    available: true,
    unavailable_reason: null,
    state: "shutting_down",
  },
};

export const SYSTEM_HOSTNAME_UNAVAILABLE: SystemState = {
  ...SYSTEM_LATEST,
  hostname: {
    available: false,
    unavailable_reason: "Raspberry Pi 5 実機環境でのみホスト名を変更できます",
    configured: "vertfx",
    active: "vertfx",
    error: null,
  },
};

export const SYSTEM_HOSTNAME_ERROR: SystemState = {
  ...SYSTEM_LATEST,
  hostname: {
    available: true,
    unavailable_reason: null,
    configured: "vertfx-3",
    active: "vertfx",
    error: "新しい名前で接続できるようにする処理に失敗しました。もう一度「変更」を押してください。直らなければ本体を再起動してください",
  },
};

export const WIFI_AP: WifiState = {
  available: true,
  mode: "ap",
  manual_ap: false,
  ap_ssid: "vertfx-ABCD",
  ap_passphrase: "vertfx-setup",
  ip: "192.168.4.1",
  networks: [
    { ssid: "HomeStudio-5G", signal: 88, security: "WPA2", in_use: false },
    { ssid: "Atelier-Guest", signal: 62, security: "WPA2", in_use: false },
    { ssid: "FreeSpot", signal: 40, security: "", in_use: false },
  ],
  scanned_at: FIXED_NOW_SEC,
  scan_from_cache: true,
  scan_note: "AP 動作中のため、AP 開始前に取得した一覧を表示しています",
  saved: [
    { uuid: "uuid-home", name: "HomeStudio-5G", ssid: "HomeStudio-5G", active: false },
  ],
  last_error: null,
};

export const WIFI_CLIENT: WifiState = {
  available: true,
  mode: "client",
  manual_ap: false,
  active_ssid: "HomeStudio-5G",
  ip: "192.168.10.42",
  networks: [
    { ssid: "HomeStudio-5G", signal: 92, security: "WPA2", in_use: true },
    { ssid: "Studio-5G", signal: 76, security: "WPA2", in_use: false },
    { ssid: "FreeSpot", signal: 40, security: "", in_use: false },
    { ssid: "Atelier-Guest", signal: 58, security: "WPA2", in_use: false },
  ],
  scanned_at: FIXED_NOW_SEC,
  scan_from_cache: false,
  saved: [
    { uuid: "uuid-home", name: "HomeStudio-5G", ssid: "HomeStudio-5G", active: true },
    { uuid: "uuid-5g", name: "Studio-5G", ssid: "Studio-5G", active: false },
    { uuid: "uuid-studio", name: "RehearsalRoom", ssid: "RehearsalRoom", active: false },
  ],
  last_error: null,
};

export const WIFI_UNAVAILABLE: WifiState = {
  available: false,
  unavailable_reason: "この環境では Wi-Fi を設定できません（NetworkManager を利用できません）",
  mode: "unavailable",
  manual_ap: false,
  networks: [],
  scan_from_cache: false,
  saved: [],
  last_error: null,
};

export const WIFI_LAST_ERROR: WifiState = {
  ...WIFI_AP,
  last_error: {
    ssid: "StudioGuest",
    reason: "パスワードが合っていない可能性があります（認証に失敗しました）",
    at: FIXED_NOW_SEC - 120,
    kind: "client",
  },
};
