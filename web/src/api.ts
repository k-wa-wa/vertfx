// サーバーとの WebSocket 通信。状態（JSON）と音（バイナリ）を受け、操作（JSON）を送る。

export type Scale = "linear" | "log";
export type DisplayMode = "dial" | "db" | "value";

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
  missing?: boolean;
}

export interface Cable {
  id: string;
  from: string;
  to: string;
}

export interface Graph {
  nodes: GraphNode[];
  cables: Cable[];
}

export interface InputInfo {
  id: string;
  label: string;
}

export interface SampleInfo {
  id: number;
  name: string;
  duration: number;
  source_rate: number;
  source_channels: number;
}

export interface OutputInfo {
  id: string;
  label: string;
}

export interface Transport {
  sample: number;
  playing: boolean;
  loop_start: number;
  loop_end: number;
}

export interface ServerState {
  t: "state";
  catalog: Catalog;
  graph: Graph;
  inputs: InputInfo[];
  input: string;
  samples: SampleInfo[];
  transport: Transport;
  outputs: OutputInfo[];
  output: string;
  audio: {
    sample_rate: number;
    channels: number;
    frame_samples: number;
    format: string;
    header_bytes: number;
  };
}

export interface Status {
  t: "status";
  position: number;
  playing: boolean;
  in_peak_db: number;
  out_peak_db: number;
  limiter_db: number;
  dsp_load: number;
  /** 前回の配信からの、アンプの回路の解が収束しなかった回数 */
  amp_failures: number;
  clients: number;
  /** 各ノードの処理時間の、実時間に対する比（直近 100ms の最大） */
  node_loads?: Record<string, number>;
  /** USB 入力が足りなかった回数（直近 100ms） */
  input_underruns?: number;
}

export type Command =
  | { t: "add_node"; kind: string; x: number; y: number }
  | { t: "remove_node"; id: string }
  | { t: "move_node"; id: string; x: number; y: number }
  | { t: "connect"; from: string; to: string }
  | { t: "disconnect"; id: string }
  | { t: "node_param"; id: string; param: string; v: number }
  | { t: "node_bypass"; id: string; on: boolean }
  | { t: "input"; id: string }
  | { t: "play"; playing: boolean }
  | { t: "sample"; id: number }
  | { t: "loop"; start: number; end: number }
  | { t: "seek"; pos: number }
  | { t: "output"; id: string }
  | { t: "listen"; on: boolean };

export interface Handlers {
  onState: (s: ServerState) => void;
  onGraph: (g: Graph) => void;
  onNodeParam: (id: string, param: string, v: number) => void;
  onStatus: (s: Status) => void;
  onAudio: (buf: ArrayBuffer) => void;
  onError: (message: string) => void;
  onConnection: (connected: boolean) => void;
}

export class Connection {
  private ws: WebSocket | null = null;
  private retry = 0;
  private closed = false;
  private listening = false;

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
      if (this.listening) this.send({ t: "listen", on: true });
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
        case "node_param":
          this.h.onNodeParam(msg.id, msg.param, msg.v);
          break;
        case "status":
          this.h.onStatus(msg as Status);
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

  listen(on: boolean) {
    this.listening = on;
    this.send({ t: "listen", on });
  }

  close() {
    this.closed = true;
    this.ws?.close();
  }
}
