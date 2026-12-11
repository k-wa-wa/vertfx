import type { Graph, ServerState, Status } from "./api";

interface Props {
  state: ServerState;
  graph: Graph;
  status: Status | null;
  connected: boolean;
  onSelectInterface: (id: string) => void;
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
  onSelectInterface,
}: Props) {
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

  // 計測値で出し入れせず、要る場面（インターフェース・回路モデルのアンプがある）ではいつも置いておく。
  // タップの直後に要素が現れると、iOS の Safari がタップを押したことにしないため
  const showUnderruns = state.interface !== "none";
  const showAmpFailures = graph.nodes.some((n) => n.kind === "deluxe");
  const underruns = status?.input_underruns ?? 0;
  const ampFailures = status?.amp_failures ?? 0;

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
          {showAmpFailures && (
            <span className={`meter-chip ${ampFailures > 0 ? "warn" : ""}`}>
              未収束 <b>{ampFailures}</b>
            </span>
          )}
          {showUnderruns && (
            <span className={`meter-chip ${underruns > 0 ? "warn" : ""}`}>
              入力途切 <b>{underruns}</b>
            </span>
          )}
        </div>
      </div>
    </header>
  );
}
