import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Connection, type ParamSpec, type ServerState, type Status } from "./api";
import { PcmPlayer, type PlayerStats } from "./audio";
import { Knob } from "./Knob";

// ---------------------------------------------------------------- 値の変換
function toNorm(p: ParamSpec, v: number): number {
  if (p.scale === "log") return Math.log(v / p.min) / Math.log(p.max / p.min);
  return (v - p.min) / (p.max - p.min);
}
function fromNorm(p: ParamSpec, n: number): number {
  if (p.scale === "log") return p.min * Math.pow(p.max / p.min, n);
  return p.min + n * (p.max - p.min);
}
function fmt(p: ParamSpec, v: number): string {
  if (p.id === "diode_is") return v.toExponential(2) + " A";
  if (p.unit === "dB") return (v > 0 ? "+" : "") + v.toFixed(1) + " dB";
  if (p.group === "bd2" || p.group === "amp") return (v * 10).toFixed(1); // つまみの目盛り 0〜10
  if (p.unit === "") return v.toFixed(3);
  const digits = Math.abs(v) >= 100 ? 0 : Math.abs(v) >= 10 ? 1 : 2;
  return v.toFixed(digits) + " " + p.unit;
}
function fmtTime(s: number): string {
  const m = Math.floor(s / 60);
  return `${m}:${(s - m * 60).toFixed(1).padStart(4, "0")}`;
}

// ---------------------------------------------------------------- 改造の候補値
const TONE_CAPS = [
  { label: "18 純正", v: 18 },
  { label: "33", v: 33 },
  { label: "68", v: 68 },
  { label: "86 Phat", v: 86 },
  { label: "100", v: 100 },
];
// Vf(1mA) がそれらしくなるように選んだ値（docs/bd2-model.md）
const DIODES = [
  { label: "1SS133（純正）", is: 2.52e-9, n: 1.752 },
  { label: "ゲルマ 1N34A", is: 1.4e-7, n: 1.3 },
  { label: "ショットキー", is: 4e-10, n: 1.05 },
  { label: "赤色 LED", is: 5e-18, n: 2.0 },
];
const JFETS = [
  { label: "J201", idss: 0.6, vp: 0.8 },
  { label: "2SK184-GR", idss: 4.0, vp: 0.7 },
  { label: "2N5457", idss: 3.0, vp: 1.8 },
];
const BUFFERS = [80, 150, 300, 600];

export default function App() {
  const [state, setState] = useState<ServerState | null>(null);
  const [values, setValues] = useState<Record<string, number>>({});
  const [status, setStatus] = useState<Status | null>(null);
  const [connected, setConnected] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [stats, setStats] = useState<PlayerStats | null>(null);
  const [listening, setListening] = useState(false);
  const [bufferMs, setBufferMs] = useState(150);

  const conn = useRef<Connection | null>(null);
  const player = useRef<PcmPlayer>(new PcmPlayer());
  const dragging = useRef<Set<string>>(new Set());
  const pending = useRef<Map<string, number>>(new Map());
  const raf = useRef<number | null>(null);

  useEffect(() => {
    player.current.onStats = setStats;
    const c = new Connection({
      onState: (s) => {
        setState(s);
        setValues((prev) => {
          const next = { ...prev };
          for (const p of s.params) if (!dragging.current.has(p.id)) next[p.id] = p.value;
          return next;
        });
      },
      onParam: (id, v) => {
        if (dragging.current.has(id)) return;
        setValues((prev) => ({ ...prev, [id]: v }));
      },
      onStatus: setStatus,
      onAudio: (buf) => player.current.push(buf, 4),
      onError: (m) => {
        setError(m);
        setTimeout(() => setError(null), 5000);
      },
      onConnection: setConnected,
    });
    conn.current = c;
    return () => c.close();
  }, []);

  const params = useMemo(() => {
    const m: Record<string, ParamSpec> = {};
    for (const p of state?.params ?? []) m[p.id] = p;
    return m;
  }, [state]);

  // 操作は画面の更新ごとにまとめて送る
  const setParam = useCallback((id: string, v: number) => {
    setValues((prev) => ({ ...prev, [id]: v }));
    pending.current.set(id, v);
    if (raf.current === null) {
      raf.current = requestAnimationFrame(() => {
        raf.current = null;
        for (const [pid, pv] of pending.current) conn.current?.send({ t: "param", id: pid, v: pv });
        pending.current.clear();
      });
    }
  }, []);

  const setDragging = (id: string, on: boolean) => {
    if (on) dragging.current.add(id);
    else setTimeout(() => dragging.current.delete(id), 300);
  };

  const startListening = async () => {
    try {
      await player.current.start(bufferMs);
      player.current.reset();
      conn.current?.listen(true);
      setListening(true);
    } catch (e) {
      setError(`音を出せない: ${e}`);
    }
  };
  const stopListening = async () => {
    conn.current?.listen(false);
    await player.current.suspend();
    setListening(false);
  };

  if (!state) {
    return <div className="loading">{connected ? "読み込み中…" : "サーバーに接続しています…"}</div>;
  }

  const t = state.transport;
  const sample = state.samples[t.sample];
  const v = (id: string) => values[id] ?? params[id]?.value ?? 0;
  const bypass = v("bypass") >= 0.5;
  const ampIdx = Math.min(Math.round(v("amp_type")), state.amp_types.length - 1);
  const amp = state.amp_types[ampIdx];
  const browserOut = state.output === "browser";
  const position = status?.position ?? 0;

  const knob = (id: string) => {
    const p = params[id];
    return (
      <Knob
        key={id}
        label={p.label}
        value={toNorm(p, v(id))}
        defaultValue={toNorm(p, p.default)}
        display={fmt(p, v(id))}
        onChange={(n) => setParam(id, fromNorm(p, n))}
        onDragging={(d) => setDragging(id, d)}
      />
    );
  };

  const slider = (id: string) => {
    const p = params[id];
    return (
      <label className="slider" key={id}>
        <span className="slider-label">{p.label}</span>
        <input
          type="range"
          min={0}
          max={1000}
          value={Math.round(toNorm(p, v(id)) * 1000)}
          onPointerDown={() => setDragging(id, true)}
          onPointerUp={() => setDragging(id, false)}
          onChange={(e) => setParam(id, fromNorm(p, Number(e.target.value) / 1000))}
          onDoubleClick={() => setParam(id, p.default)}
        />
        <span className="slider-value">{fmt(p, v(id))}</span>
      </label>
    );
  };

  const near = (a: number, b: number) => Math.abs(a - b) / Math.max(Math.abs(b), 1e-30) < 0.02;

  return (
    <div className="app">
      <header className="bar">
        <span className={`dot ${connected ? "on" : ""}`} />
        <strong>vertfx</strong>
        <span className="bar-stats">
          {browserOut && listening && stats && (
            <>
              バッファ {stats.bufferMs.toFixed(0)}ms · 途切れ {stats.underruns}
              {stats.buffering ? " · ため中" : ""} ·{" "}
            </>
          )}
          DSP {status ? Math.round(status.dsp_load * 100) : 0}%
        </span>
      </header>

      {error && <div className="error">{error}</div>}

      <section className="card">
        <div className="row">
          <select
            value={t.sample}
            onChange={(e) => conn.current?.send({ t: "sample", id: Number(e.target.value) })}
          >
            {state.samples.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name}（{s.duration.toFixed(1)} 秒）
              </option>
            ))}
          </select>
          <button
            className={`play ${t.playing ? "on" : ""}`}
            onClick={() => conn.current?.send({ t: "play", playing: !t.playing })}
          >
            {t.playing ? "■ 停止" : "▶ 再生"}
          </button>
        </div>
        {sample && (
          <>
            <details className="original">
              <summary>元の WAV をそのまま聴く（サーバーを通さない比較用）</summary>
              <audio controls preload="none" src={`/api/samples/${sample.id}/original`} />
            </details>
            <div
              className="progress"
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect();
                conn.current?.send({ t: "seek", pos: ((e.clientX - r.left) / r.width) * sample.duration });
              }}
            >
              <div
                className="progress-loop"
                style={{
                  left: `${(t.loop_start / sample.duration) * 100}%`,
                  width: `${((t.loop_end - t.loop_start) / sample.duration) * 100}%`,
                }}
              />
              <div className="progress-head" style={{ left: `${(position / sample.duration) * 100}%` }} />
            </div>
            <div className="loop">
              <label>
                ループ開始 {fmtTime(t.loop_start)}
                <input
                  type="range"
                  min={0}
                  max={1000}
                  value={Math.round((t.loop_start / sample.duration) * 1000)}
                  onChange={(e) => {
                    const s = (Number(e.target.value) / 1000) * sample.duration;
                    if (s < t.loop_end - 0.2) conn.current?.send({ t: "loop", start: s, end: t.loop_end });
                  }}
                />
              </label>
              <label>
                ループ終わり {fmtTime(t.loop_end)}
                <input
                  type="range"
                  min={0}
                  max={1000}
                  value={Math.round((t.loop_end / sample.duration) * 1000)}
                  onChange={(e) => {
                    const en = (Number(e.target.value) / 1000) * sample.duration;
                    if (en > t.loop_start + 0.2) conn.current?.send({ t: "loop", start: t.loop_start, end: en });
                  }}
                />
              </label>
              <button className="small" onClick={() => conn.current?.send({ t: "loop", start: 0, end: 0 })}>
                全体
              </button>
            </div>
          </>
        )}
      </section>

      <section className={`pedal ${bypass ? "off" : "on"}`}>
        <div className="pedal-knobs">
          {knob("level")}
          {knob("tone")}
          {knob("gain")}
        </div>
        <div className="pedal-name">
          <span className="pedal-title">BD-2 model</span>
          <span className="pedal-model">WDF 回路モデル</span>
        </div>
        <button className="footswitch" onClick={() => setParam("bypass", bypass ? 0 : 1)}>
          <span className={`led ${bypass ? "" : "lit"}`} />
          {bypass ? "OFF（原音）" : "ON"}
        </button>
      </section>

      <section className={`amp ${amp.kind === "off" ? "off" : "on"}`}>
        <div className="amp-name">
          <span className="amp-title">{amp.kind === "off" ? "アンプ OFF" : amp.name}</span>
          <span className="amp-model">
            {amp.kind === "nam"
              ? "NAM（学習したモデル）"
              : amp.kind === "circuit"
                ? "AB763 Normal ch · 真空管回路モデル"
                : "スルー"}
          </span>
        </div>
        <div className="chips">
          {state.amp_types.map((a, i) => (
            <button key={i} className={`chip ${i === ampIdx ? "sel" : ""}`} onClick={() => setParam("amp_type", i)}>
              {a.name}
            </button>
          ))}
        </div>
        {amp.kind === "nam" && (
          <div className="pedal-knobs">
            {knob("nam_input_db")}
            {knob("nam_output_db")}
          </div>
        )}
        {amp.kind === "circuit" && (
          <div className="pedal-knobs">
            {knob("amp_volume")}
            {knob("amp_treble")}
            {knob("amp_bass")}
          </div>
        )}
        {state.amp_types.length <= 2 && (
          <p className="note">nams/ に .nam を置いて起動し直すと、NAM のアンプを選べる。</p>
        )}
      </section>

      <section className="card">
        <h2>改造</h2>
        <div className="chips">
          {TONE_CAPS.map((c) => (
            <button
              key={c.v}
              className={`chip ${near(v("tone_cap_nf"), c.v) ? "sel" : ""}`}
              onClick={() => setParam("tone_cap_nf", c.v)}
            >
              {c.label}
            </button>
          ))}
        </div>
        {slider("tone_cap_nf")}
        <div className="chips">
          {DIODES.map((d) => (
            <button
              key={d.label}
              className={`chip ${near(v("diode_is"), d.is) && near(v("diode_n"), d.n) ? "sel" : ""}`}
              onClick={() => {
                setParam("diode_is", d.is);
                setParam("diode_n", d.n);
              }}
            >
              {d.label}
            </button>
          ))}
        </div>
        {slider("diode_is")}
        {slider("diode_n")}
        <div className="chips">
          {JFETS.map((j) => (
            <button
              key={j.label}
              className={`chip ${near(v("jfet_idss"), j.idss) && near(v("jfet_vp"), j.vp) ? "sel" : ""}`}
              onClick={() => {
                setParam("jfet_idss", j.idss);
                setParam("jfet_vp", j.vp);
              }}
            >
              {j.label}
            </button>
          ))}
        </div>
        {slider("jfet_idss")}
        {slider("jfet_vp")}
      </section>

      <section className="card">
        <h2>出力</h2>
        <select value={state.output} onChange={(e) => conn.current?.send({ t: "output", id: e.target.value })}>
          {state.outputs.map((o) => (
            <option key={o.id} value={o.id}>
              {o.label}
            </option>
          ))}
        </select>
        {browserOut ? (
          <>
            <div className="row">
              {listening ? (
                <button className="listen on" onClick={stopListening}>
                  🔊 聴いている（止める）
                </button>
              ) : (
                <button className="listen" onClick={startListening}>
                  🔈 この端末で聴く
                </button>
              )}
              <select
                value={bufferMs}
                onChange={(e) => {
                  const ms = Number(e.target.value);
                  setBufferMs(ms);
                  player.current.setTarget(ms);
                }}
              >
                {BUFFERS.map((b) => (
                  <option key={b} value={b}>
                    バッファ {b}ms
                  </option>
                ))}
              </select>
            </div>
            <p className="note">
              スピーカー・イヤホン・AirPlay の切り替えは端末側（iPhone はコントロールセンター）で行う。
              {player.current.contextRate && player.current.contextRate !== 48000
                ? ` この端末は ${player.current.contextRate}Hz で再生している（補間して合わせている）。`
                : ""}
              {player.current.mode === "script"
                ? " http:// で開いているため AudioWorklet が使えず、互換の方式（ScriptProcessor）で再生している。"
                : ""}
            </p>
          </>
        ) : (
          <p className="note">音はサーバーにつないだデバイスから出る。</p>
        )}
        {slider("master_db")}
        {slider("input_db")}
        <div className="row">
          <label className="toggle">
            <input type="checkbox" checked={v("cab") >= 0.5} onChange={(e) => setParam("cab", e.target.checked ? 1 : 0)} />
            キャビネット
          </label>
          <select
            value={Math.round(v("cab_type"))}
            disabled={v("cab") < 0.5}
            onChange={(e) => setParam("cab_type", Number(e.target.value))}
          >
            {state.cab_types.map((name, i) => (
              <option key={i} value={i}>
                {i === 0 ? name : `IR: ${name}`}
              </option>
            ))}
          </select>
        </div>
        {status && (
          <div className="meters">
            入力 {status.in_peak_db.toFixed(1)} dBFS · 出力 {status.out_peak_db.toFixed(1)} dBFS
            {status.limiter_db < -0.1 ? ` · リミッター ${status.limiter_db.toFixed(1)} dB` : ""}
            {status.amp_failures > 0 ? ` · アンプ未収束 ${status.amp_failures}` : ""}
          </div>
        )}
      </section>
    </div>
  );
}
