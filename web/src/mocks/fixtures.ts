import type {
  DeviceInfo,
  Graph,
  GraphNode,
  LiveState,
  MidiStatus,
  SampleInfo,
  ServerState,
  Status,
  SystemState,
  WifiState,
} from "../api";
import type { PlayerStats } from "../audio";
import { BUNDLED_CATALOG, defaultParamsFor } from "./catalog";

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
    makeNode("amp1", "deluxe", 460, 118, { params: { volume: 0.45, treble: 0.62, bass: 0.42 } }),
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
    makeNode("cab1", "cab_eq", 710, 200),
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

export function makeServerState(overrides: Partial<ServerState> = {}): ServerState {
  return {
    t: "state",
    catalog: BUNDLED_CATALOG,
    graph: GRAPH_SERIAL,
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
  clients: 1,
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
  clients: 1,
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

export const LIVE_DEMO_STATE: LiveState = {
  patches: [
    {
      id: "p1",
      name: "メイン・ドライブ",
      scenes: [
        { id: "s1", name: "Clean", color: "slate" },
        { id: "s2", name: "Crunch", color: "amber" },
        { id: "s3", name: "Lead", color: "rose" },
        { id: "s4", name: "Ambient", color: "blue" },
      ],
      nodes: [
        { id: "in1", kind: "input" },
        { id: "ts1", kind: "ts808" },
        { id: "amp1", kind: "deluxe" },
        { id: "cab1", kind: "ir:01-greenback-sm57-a" },
        { id: "rev1", kind: "reverb" },
        { id: "out1", kind: "output" },
      ],
      midi_overrides: {
        sw3: { short: { t: "select_scene", scene_id: "s3" }, long: null },
      },
    },
    {
      id: "p2",
      name: "パラレル・ボード",
      scenes: [
        { id: "s1", name: "Backing", color: "emerald" },
        { id: "s2", name: "Drive + Echo", color: "violet" },
        { id: "s3", name: "Space Clean", color: "cyan" },
      ],
      nodes: [
        { id: "in1", kind: "input" },
        { id: "sw1", kind: "switcher" },
        { id: "bd1", kind: "bd2" },
        { id: "dm1", kind: "dm2" },
        { id: "out1", kind: "output" },
      ],
      midi_overrides: {},
    },
  ],
  songs: [
    { id: "song1", name: "Opening Riff", patch_id: "p1", flow: ["s1", "s2", "s3", "s2", "s4"] },
    { id: "song2", name: "Parallel Groove", patch_id: "p2", flow: ["s1", "s2", "s1", "s3"] },
    { id: "song3", name: "Encore Drive", patch_id: "p1", flow: ["s2", "s3", "s2", "s3"] },
  ],
  setlists: [
    { id: "sl1", name: "見本セットリスト", song_ids: ["song1", "song2", "song3"] },
  ],
  position: {
    setlist_id: "sl1",
    song_id: "song1",
    flow_index: 1,
    patch_id: "p1",
    scene_id: "s2",
  },
  midi_switches: [
    {
      id: "sw1",
      label: "スイッチ 1",
      trigger: { t: "cc", number: 20 },
      short: { t: "prev_scene" },
      long: { t: "prev_song" },
      momentary: true,
    },
    {
      id: "sw2",
      label: "スイッチ 2",
      trigger: { t: "cc", number: 21 },
      short: { t: "next_scene" },
      long: { t: "next_song" },
      momentary: true,
    },
    {
      id: "sw3",
      label: "スイッチ 3",
      trigger: { t: "cc", number: 22 },
      short: { t: "boost_toggle" },
      long: { t: "none" },
      momentary: true,
    },
    {
      id: "sw4",
      label: "スイッチ 4",
      trigger: { t: "cc", number: 23 },
      short: { t: "tap_tempo" },
      long: { t: "none" },
      momentary: true,
    },
  ],
  boost: false,
  demo_mode: true,
};

export const MIDI_CONNECTED: MidiStatus = {
  available: true,
  unavailable_reason: null,
  devices: [{ id: "20:0", name: "M-VAVE Chocolate · MIDI 1", connected: true }],
  learning: false,
  learning_target: null,
  last_event: {
    trigger: { t: "cc", number: 21 },
    summary: "CH1 CC 21 (127)",
    at_ms: FIXED_NOW_SEC * 1000,
  },
};

export const MIDI_LEARNING: MidiStatus = {
  ...MIDI_CONNECTED,
  learning: true,
  learning_target: null,
};

export const MIDI_UNAVAILABLE: MidiStatus = {
  available: false,
  unavailable_reason: "ALSA MIDI を開けない: /dev/snd/seq が無い",
  devices: [],
  learning: false,
  learning_target: null,
  last_event: null,
};
