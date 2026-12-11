import type { Graph, ServerState, Status } from "./api";

interface Props {
  state: ServerState;
  graph: Graph;
  status: Status | null;
  connected: boolean;
  /** デバッグモード。真のときだけ計測値を出す */
  debug: boolean;
  onOpenSettings: () => void;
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
  debug,
  onOpenSettings,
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
  // 回路を毎サンプル解く部品（DK 法）だけが未収束を数える
  const showAmpFailures = graph.nodes.some(
    (n) => n.kind === "deluxe" || n.kind === "ts808" || n.kind === "janray",
  );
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

      </div>

      <div className="topbar-right">
        {debug && (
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
        )}
        <button
          type="button"
          className="topbar-settings"
          onClick={onOpenSettings}
          aria-label="設定"
          title="設定"
        >
          <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
            <path
              fill="currentColor"
              d="M19.14 12.94a7.07 7.07 0 0 0 0-1.88l2.03-1.58a.5.5 0 0 0 .12-.64l-1.92-3.32a.5.5 0 0 0-.6-.22l-2.39.96a7.03 7.03 0 0 0-1.63-.94l-.36-2.54A.5.5 0 0 0 13.9 2.4h-3.84a.5.5 0 0 0-.49.42l-.36 2.54c-.59.24-1.13.56-1.63.94l-2.39-.96a.5.5 0 0 0-.6.22L2.67 8.88a.5.5 0 0 0 .12.64l2.03 1.58a7.07 7.07 0 0 0 0 1.88l-2.03 1.58a.5.5 0 0 0-.12.64l1.92 3.32c.13.22.39.3.6.22l2.39-.96c.5.38 1.04.7 1.63.94l.36 2.54c.04.24.25.42.49.42h3.84c.24 0 .45-.18.49-.42l.36-2.54c.59-.24 1.13-.56 1.63-.94l2.39.96c.22.08.47 0 .6-.22l1.92-3.32a.5.5 0 0 0-.12-.64l-2.03-1.58ZM12 15.6A3.6 3.6 0 1 1 12 8.4a3.6 3.6 0 0 1 0 7.2Z"
            />
          </svg>
        </button>
      </div>
    </header>
  );
}
