// サーバーとの WebSocket。状態（JSON）と音（バイナリ）を受け、操作（JSON）を送る。

export type Scale = "linear" | "log" | "toggle" | "select";

export interface ParamSpec {
  id: string;
  label: string;
  group: string;
  unit: string;
  min: number;
  max: number;
  default: number;
  scale: Scale;
  value: number;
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

export interface ServerState {
  t: "state";
  params: ParamSpec[];
  samples: SampleInfo[];
  /** cab_type の番号に対応する名前（0 は簡易 EQ） */
  cab_types: string[];
  /** amp_type の番号に対応する名前と種類（0 は OFF、最後は回路モデル） */
  amp_types: { name: string; kind: "off" | "nam" | "circuit" }[];
  transport: { sample: number; playing: boolean; loop_start: number; loop_end: number };
  outputs: OutputInfo[];
  output: string;
  audio: { sample_rate: number; channels: number; frame_samples: number; format: string; header_bytes: number };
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
}

export type Command =
  | { t: "param"; id: string; v: number }
  | { t: "play"; playing: boolean }
  | { t: "sample"; id: number }
  | { t: "loop"; start: number; end: number }
  | { t: "seek"; pos: number }
  | { t: "output"; id: string }
  | { t: "listen"; on: boolean };

export interface Handlers {
  onState: (s: ServerState) => void;
  onParam: (id: string, v: number) => void;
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
        case "param":
          this.h.onParam(msg.id, msg.v);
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
