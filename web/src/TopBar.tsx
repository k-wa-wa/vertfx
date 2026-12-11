import type { Graph, ServerState, Status } from "./api";
import type { PlayerStats } from "./audio";

interface Props {
  state: ServerState;
  graph: Graph;
  status: Status | null;
  connected: boolean;
  listeningOutId: string | null;
  stats: PlayerStats | null;
  onTogglePlayAll: () => void;
  onSelectInterface: (id: string) => void;
  onToggleListen: () => void;
}

function fmtDb(db: number | undefined): string {
  if (db === undefined || !Number.isFinite(db) || db <= -90) return "-∞";
  return `${db.toFixed(0)}`;
}

export function TopBar({
  state,
  graph,
  status,
  connected,
  listeningOutId,
  stats,
  onTogglePlayAll,
  onSelectInterface,
  onToggleListen,
}: Props) {
  const wavInputs = graph.nodes.filter((n) => n.kind === "input" && n.port === "wav");
  const hasWav = wavInputs.length > 0;
  const anyWavPlaying = wavInputs.some((n) => Boolean(status?.node_meters?.[n.id]?.playing));

  let inPeakMax: number | undefined;
  let outPeakMax: number | undefined;
  let limiterMin: number | undefined;

  if (status?.node_meters) {
    for (const n of graph.nodes) {
      const m = status.node_meters[n.id];
      if (!m) continue;
      if (n.kind === "input" && Number.isFinite(m.peak_db)) {
        inPeakMax = inPeakMax === undefined ? m.peak_db : Math.max(inPeakMax, m.peak_db);
      } else if (n.kind === "output") {
        if (Number.isFinite(m.peak_db)) {
          outPeakMax = outPeakMax === undefined ? m.peak_db : Math.max(outPeakMax, m.peak_db);
        }
        if (m.limiter_db !== undefined && Number.isFinite(m.limiter_db)) {
          limiterMin =
            limiterMin === undefined ? m.limiter_db : Math.min(limiterMin, m.limiter_db);
        }
      }
    }
  }

  const browserOutputs = graph.nodes.filter(
    (n) => n.kind === "output" && n.port === "browser",
  );
  const listeningNode = listeningOutId
    ? browserOutputs.find((n) => n.id === listeningOutId)
    : undefined;

  const dspPct = status ? Math.round(status.dsp_load * 100) : 0;
  const limiting = limiterMin !== undefined && limiterMin < -0.1;

  return (
    <header className="topbar">
      <div className="topbar-left">
        <span
          className={`dot ${connected ? "on" : ""}`}
          title={connected ? "サーバーに接続中" : "接続待ち"}
        />
        <strong className="topbar-brand">vertfx</strong>

        {hasWav && (
          <button
            type="button"
            className={`topbar-play ${anyWavPlaying ? "on" : ""}`}
            onClick={onTogglePlayAll}
            aria-label={anyWavPlaying ? "すべての WAV を停止" : "すべての WAV を再生"}
            title={anyWavPlaying ? "すべての WAV を停止" : "すべての WAV を再生"}
          >
            {anyWavPlaying ? "■" : "▶"}
          </button>
        )}

        <select
          className="topbar-if-select"
          value={state.interface}
          onChange={(e) => onSelectInterface(e.target.value)}
          aria-label="オーディオインターフェース"
          title="オーディオインターフェース"
        >
          {state.interfaces.map((iface) => (
            <option key={iface.id} value={iface.id}>
              {iface.label}
            </option>
          ))}
        </select>
      </div>

      <div className="topbar-right">
        <div className="topbar-meters" title="入力 / 出力ピーク (dBFS)">
          <span className="meter-chip">
            IN <b>{fmtDb(inPeakMax)}</b>
          </span>
          <span className="meter-chip">
            OUT <b>{fmtDb(outPeakMax)}</b>
          </span>
          <span className={`meter-chip ${limiting ? "lim-active" : ""}`}>
            LIM <b>{limiting ? `${limiterMin!.toFixed(1)}` : "0"}</b>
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

        {browserOutputs.length > 0 ? (
          <div className="topbar-listen-group">
            {listeningNode && (
              <span
                className="topbar-listen-name"
                title={`聴いている出力: ブラウザ (${listeningNode.id})`}
              >
                🎧 ブラウザ ({listeningNode.id})
              </span>
            )}
            <button
              type="button"
              className={`topbar-listen ${listeningNode ? "on" : ""}`}
              onClick={onToggleListen}
              title={
                listeningNode
                  ? "ブラウザの聴取を止める"
                  : `ブラウザ (${browserOutputs[0].id}) を聴く`
              }
            >
              {listeningNode
                ? `止める${stats ? ` ${Math.round(stats.bufferMs)}ms` : ""}`
                : "🔈 聴く"}
            </button>
          </div>
        ) : (
          <span className="topbar-out-badge">ブラウザ出力なし</span>
        )}
      </div>
    </header>
  );
}
