// サーバーから届く PCM（48kHz・モノラル・float）をためて再生する AudioWorklet。
// - 目標量（targetMs）までためてから鳴らし始める（ジッタバッファ）
// - 足りなくなったら無音を出してアンダーランを数え、またためる
// - ため過ぎたら（サーバーとの時計のずれ・通信の詰まり）目標量まで読み飛ばす
// - AudioContext のレートが 48kHz でなければ線形補間で合わせる

class PcmPlayer extends AudioWorkletProcessor {
  constructor(options) {
    super();
    const opts = (options && options.processorOptions) || {};
    this.srcRate = opts.srcRate || 48000;
    this.targetMs = opts.targetMs || 150;
    this.size = this.srcRate * 4; // 4 秒分
    this.buf = new Float32Array(this.size);
    this.write = 0; // 書き込んだ総サンプル数
    this.read = 0; // 読み出し位置（小数あり）
    this.buffering = true;
    this.underruns = 0;
    this.dropped = 0;
    this.ratio = this.srcRate / sampleRate;
    this.lastReport = 0;
    this.port.onmessage = (e) => {
      const d = e.data;
      if (d && d.type === "config") {
        if (d.targetMs) this.targetMs = d.targetMs;
        return;
      }
      if (d && d.type === "reset") {
        this.read = this.write;
        this.buffering = true;
        return;
      }
      const samples = d;
      for (let i = 0; i < samples.length; i++) {
        this.buf[(this.write + i) % this.size] = samples[i];
      }
      this.write += samples.length;
      // あふれそうなら古いものを捨てる
      if (this.write - this.read > this.size - 4096) {
        this.read = this.write - this.target();
      }
    };
  }

  target() {
    return Math.round((this.targetMs / 1000) * this.srcRate);
  }

  process(_inputs, outputs) {
    const out = outputs[0];
    const n = out[0].length;
    let avail = this.write - this.read;
    if (this.buffering && avail >= this.target()) {
      this.buffering = false;
    }
    // ため過ぎたら読み飛ばす（目標の 2 倍＋200ms を超えたら）
    const tooMuch = this.target() * 2 + this.srcRate * 0.2;
    if (!this.buffering && avail > tooMuch) {
      const skip = avail - this.target();
      this.read += skip;
      this.dropped += skip;
      avail = this.write - this.read;
    }
    const ch0 = out[0];
    if (this.buffering) {
      ch0.fill(0);
    } else {
      for (let i = 0; i < n; i++) {
        if (this.write - this.read < 2) {
          // 途切れた
          this.underruns++;
          this.buffering = true;
          ch0.fill(0, i);
          break;
        }
        const pos = Math.floor(this.read);
        const frac = this.read - pos;
        const a = this.buf[pos % this.size];
        const b = this.buf[(pos + 1) % this.size];
        ch0[i] = a + (b - a) * frac;
        this.read += this.ratio;
      }
    }
    for (let c = 1; c < out.length; c++) out[c].set(ch0);

    if (currentTime - this.lastReport > 0.25) {
      this.lastReport = currentTime;
      this.port.postMessage({
        bufferMs: ((this.write - this.read) / this.srcRate) * 1000,
        underruns: this.underruns,
        droppedMs: (this.dropped / this.srcRate) * 1000,
        buffering: this.buffering,
      });
    }
    return true;
  }
}

registerProcessor("pcm-player", PcmPlayer);
