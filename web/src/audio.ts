// ブラウザ側の再生: AudioContext を作り、届いた PCM を AudioWorklet に渡す。

export interface PlayerStats {
  bufferMs: number;
  underruns: number;
  droppedMs: number;
  buffering: boolean;
}

// Safari 16.4 以降の Audio Session API（型定義が無いので最小限を書く）
interface AudioSessionNavigator {
  audioSession?: { type: string };
}

export class PcmPlayer {
  private ctx: AudioContext | null = null;
  private node: AudioWorkletNode | null = null;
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
      this.ctx = new AudioContext({ sampleRate: 48000, latencyHint: "playback" });
      await this.ctx.audioWorklet.addModule("/pcm-worklet.js");
      this.node = new AudioWorkletNode(this.ctx, "pcm-player", {
        numberOfInputs: 0,
        outputChannelCount: [2],
        processorOptions: { srcRate: 48000, targetMs },
      });
      this.node.port.onmessage = (e) => this.onStats(e.data as PlayerStats);
      this.node.connect(this.ctx.destination);
    }
    await this.ctx.resume();
  }

  async suspend(): Promise<void> {
    await this.ctx?.suspend();
  }

  setTarget(targetMs: number): void {
    this.node?.port.postMessage({ type: "config", targetMs });
  }

  reset(): void {
    this.node?.port.postMessage({ type: "reset" });
  }

  // サーバーのフレーム: 先頭 4 バイトが通し番号、その後に int16 LE のサンプル
  push(frame: ArrayBuffer, headerBytes: number): void {
    if (!this.node) return;
    const pcm = new Int16Array(frame, headerBytes);
    const f = new Float32Array(pcm.length);
    for (let i = 0; i < pcm.length; i++) f[i] = pcm[i] / 32768;
    this.node.port.postMessage(f, [f.buffer]);
  }
}
