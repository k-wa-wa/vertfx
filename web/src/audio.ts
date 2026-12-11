// ブラウザ側の再生: AudioContext を作り、届いた PCM をジッタバッファにためて鳴らす。
// AudioWorklet は安全な接続（HTTPS か localhost）でしか使えない。
// http:// で開いたとき（Tailscale 越しの LAN アドレスなど）は、ScriptProcessorNode で同じことをする。

export interface PlayerStats {
  bufferMs: number;
  underruns: number;
  droppedMs: number;
  buffering: boolean;
}

export type PlayerMode = "worklet" | "script";

// Safari 16.4 以降の Audio Session API（型定義が無いので最小限を書く）
interface AudioSessionNavigator {
  audioSession?: { type: string };
}

// ScriptProcessorNode 用のジッタバッファ。public/pcm-worklet.js と同じ動きにする
class JitterBuffer {
  private size: number;
  private buf: Float32Array;
  private write = 0;
  private read = 0;
  private buffering = true;
  private underruns = 0;
  private dropped = 0;

  constructor(
    private srcRate: number,
    private ctxRate: number,
    public targetMs: number,
  ) {
    this.size = srcRate * 4;
    this.buf = new Float32Array(this.size);
  }

  private target(): number {
    return Math.round((this.targetMs / 1000) * this.srcRate);
  }

  push(samples: Float32Array) {
    for (let i = 0; i < samples.length; i++) this.buf[(this.write + i) % this.size] = samples[i];
    this.write += samples.length;
    if (this.write - this.read > this.size - 4096) this.read = this.write - this.target();
  }

  reset() {
    this.read = this.write;
    this.buffering = true;
  }

  fill(out: Float32Array) {
    const ratio = this.srcRate / this.ctxRate;
    let avail = this.write - this.read;
    if (this.buffering && avail >= this.target()) this.buffering = false;
    const tooMuch = this.target() * 2 + this.srcRate * 0.2;
    if (!this.buffering && avail > tooMuch) {
      const skip = avail - this.target();
      this.read += skip;
      this.dropped += skip;
      avail = this.write - this.read;
    }
    if (this.buffering) {
      out.fill(0);
      return;
    }
    for (let i = 0; i < out.length; i++) {
      if (this.write - this.read < 2) {
        this.underruns++;
        this.buffering = true;
        out.fill(0, i);
        return;
      }
      const pos = Math.floor(this.read);
      const frac = this.read - pos;
      const a = this.buf[pos % this.size];
      const b = this.buf[(pos + 1) % this.size];
      out[i] = a + (b - a) * frac;
      this.read += ratio;
    }
  }

  stats(): PlayerStats {
    return {
      bufferMs: ((this.write - this.read) / this.srcRate) * 1000,
      underruns: this.underruns,
      droppedMs: (this.dropped / this.srcRate) * 1000,
      buffering: this.buffering,
    };
  }
}

export class PcmPlayer {
  private ctx: AudioContext | null = null;
  private node: AudioWorkletNode | null = null;
  private script: ScriptProcessorNode | null = null;
  private jitter: JitterBuffer | null = null;
  private statsTimer: number | null = null;
  mode: PlayerMode | null = null;
  onStats: (s: PlayerStats) => void = () => {};

  get running(): boolean {
    return this.ctx !== null && this.ctx.state === "running";
  }

  get contextRate(): number | null {
    return this.ctx ? this.ctx.sampleRate : null;
  }

  // ユーザーのタップの中から呼ぶ（iOS は操作なしに音を出せない）
  async start(targetMs: number): Promise<void> {
    const nav = navigator as Navigator & AudioSessionNavigator;
    if (nav.audioSession) {
      // 消音スイッチが入っていても鳴らす
      nav.audioSession.type = "playback";
    }
    if (!this.ctx) {
      const ctx = new AudioContext({ sampleRate: 48000, latencyHint: "playback" });
      this.ctx = ctx;
      if (ctx.audioWorklet) {
        await ctx.audioWorklet.addModule("/pcm-worklet.js");
        this.node = new AudioWorkletNode(ctx, "pcm-player", {
          numberOfInputs: 0,
          outputChannelCount: [2],
          processorOptions: { srcRate: 48000, targetMs },
        });
        this.node.port.onmessage = (e) => this.onStats(e.data as PlayerStats);
        this.node.connect(ctx.destination);
        this.mode = "worklet";
      } else {
        const jitter = new JitterBuffer(48000, ctx.sampleRate, targetMs);
        // 2048 サンプル（約 43ms）ごとにメインスレッドで埋める
        const script = ctx.createScriptProcessor(2048, 0, 2);
        script.onaudioprocess = (e) => {
          const l = e.outputBuffer.getChannelData(0);
          jitter.fill(l);
          for (let c = 1; c < e.outputBuffer.numberOfChannels; c++) e.outputBuffer.getChannelData(c).set(l);
        };
        script.connect(ctx.destination);
        this.jitter = jitter;
        this.script = script;
        this.statsTimer = window.setInterval(() => this.onStats(jitter.stats()), 250);
        this.mode = "script";
      }
    }
    await this.ctx.resume();
  }

  async suspend(): Promise<void> {
    await this.ctx?.suspend();
  }

  setTarget(targetMs: number): void {
    this.node?.port.postMessage({ type: "config", targetMs });
    if (this.jitter) this.jitter.targetMs = targetMs;
  }

  reset(): void {
    this.node?.port.postMessage({ type: "reset" });
    this.jitter?.reset();
  }

  // サーバーのフレーム: 先頭 4 バイトが通し番号、その後に int16 LE のサンプル
  push(frame: ArrayBuffer, headerBytes: number): void {
    if (!this.node && !this.jitter) return;
    const pcm = new Int16Array(frame, headerBytes);
    const f = new Float32Array(pcm.length);
    for (let i = 0; i < pcm.length; i++) f[i] = pcm[i] / 32768;
    if (this.node) this.node.port.postMessage(f, [f.buffer]);
    else this.jitter?.push(f);
  }

  close(): void {
    if (this.statsTimer !== null) clearInterval(this.statsTimer);
    this.script?.disconnect();
    this.node?.disconnect();
    void this.ctx?.close();
  }
}
