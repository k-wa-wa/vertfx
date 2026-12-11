import type { ServerState, Status } from "./api";
import type { PlayerStats } from "./audio";
import { fmtTime } from "./params";

interface Props {
  state: ServerState;
  status: Status | null;
  connected: boolean;
  listening: boolean;
  stats: PlayerStats | null;
  onTogglePlay: () => void;
  onToggleListen: () => void;
}

function fmtDb(db: number | undefined): string {
  if (db === undefined || !Number.isFinite(db) || db <= -90) return "-∞";
  return `${db.toFixed(0)}`;
}

export function TopBar({
  state,
  status,
  connected,
  listening,
  stats,
  onTogglePlay,
  onToggleListen,
}: Props) {
  const isWav = state.input === "wav";
  const sample = state.samples.find((s) => s.id === state.transport.sample);
  const inputInfo = state.inputs.find((i) => i.id === state.input);
  const outputInfo = state.outputs.find((o) => o.id === state.output);
  const isBrowserOut = state.output === "browser";

  const playing = status?.playing ?? state.transport.playing;
  const position = status?.position ?? 0;
  const dspPct = status ? Math.round(status.dsp_load * 100) : 0;
  const limiting = status !== null && status.limiter_db < -0.1;

  return (
    <header className="topbar">
      <div className="topbar-left">
        <span
          className={`dot ${connected ? "on" : ""}`}
          title={connected ? "サーバーに接続中" : "接続待ち"}
        />
        <strong className="topbar-brand">vertfx</strong>

        {isWav && (
          <button
            type="button"
            className={`topbar-play ${playing ? "on" : ""}`}
            onClick={onTogglePlay}
            aria-label={playing ? "停止" : "再生"}
          >
            {playing ? "■" : "▶"}
          </button>
        )}

        <div className="topbar-source">
          <span className="topbar-source-name">
            {isWav ? (sample?.name ?? "WAV") : (inputInfo?.label ?? state.input)}
          </span>
          {isWav && sample && (
            <span className="topbar-source-time">
              {fmtTime(position)} / {fmtTime(sample.duration)}
            </span>
          )}
        </div>
      </div>

      <div className="topbar-right">
        <div className="topbar-meters" title="入力 / 出力ピーク (dBFS)">
          <span className="meter-chip">
            IN <b>{fmtDb(status?.in_peak_db)}</b>
          </span>
          <span className="meter-chip">
            OUT <b>{fmtDb(status?.out_peak_db)}</b>
          </span>
          <span className={`meter-chip ${limiting ? "lim-active" : ""}`}>
            LIM <b>{limiting ? `${status!.limiter_db.toFixed(1)}` : "0"}</b>
          </span>
          <span className={`meter-chip ${dspPct >= 80 ? "warn" : ""}`}>
            DSP <b>{dspPct}%</b>
          </span>
          {status && status.amp_failures > 0 && (
            <span className="meter-chip warn">未収束 {status.amp_failures}</span>
          )}
          {status && (status.input_underruns ?? 0) > 0 && (
            <span className="meter-chip warn">入力途切 {status.input_underruns}</span>
          )}
        </div>

        {isBrowserOut ? (
          <button
            type="button"
            className={`topbar-listen ${listening ? "on" : ""}`}
            onClick={onToggleListen}
          >
            {listening
              ? `🔊 聴取中${stats ? ` ${Math.round(stats.bufferMs)}ms` : ""}`
              : "🔈 聴く"}
          </button>
        ) : (
          <span className="topbar-out-badge" title={outputInfo?.label}>
            出力: {outputInfo?.label ?? state.output}
          </span>
        )}
      </div>
    </header>
  );
}
