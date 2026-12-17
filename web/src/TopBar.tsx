import { Chip, IconButton } from "@nuage/ui";
import { Hand, Settings } from "lucide-react";
import type { Graph, ServerState, Status } from "./api";

interface Props {
  state: ServerState;
  graph: Graph;
  status: Status | null;
  connected: boolean;
  /** 計測表示。真のときだけ計測値を出す */
  debug: boolean;
  /** 更新後に自動ロールバックした通知があるか */
  hasRollback?: boolean;
  placing: boolean;
  onTogglePlacement: () => void;
  onOpenSettings: () => void;
}

export function TopBar({
  state,
  graph,
  status,
  connected,
  debug,
  hasRollback = false,
  placing,
  onTogglePlacement,
  onOpenSettings,
}: Props) {
  // 入出力の音量は、それぞれの箱のメーターで見る。ここではリミッターだけを集める
  let limiterMin: number | undefined;

  if (status?.node_meters) {
    for (const n of graph.nodes) {
      const m = status.node_meters[n.id];
      if (!m) continue;
      if (n.kind === "output") {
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
  const dkKinds = new Set(state.catalog.products.filter((p) => p.dk_solver).map((p) => p.id));
  const showAmpFailures = graph.nodes.some((n) => dkKinds.has(n.kind));
  const underruns = status?.input_underruns ?? 0;
  const ampFailures = status?.amp_failures ?? 0;

  const dspPct = status ? Math.round(status.dsp_load * 100) : 0;
  const limiting = limiterMin !== undefined && limiterMin < -0.1;

  // 計測値はヘッダーの下の別の行に出す（値の長さでヘッダーが 2 行に折り返さないように）
  return (
    <>
      <header className="topbar">
        <div className="topbar-left">
          <span
            className={`dot ${connected ? "on" : ""}`}
            title={connected ? "サーバーに接続中" : "接続待ち"}
          />
          <strong className="topbar-brand">vertfx</strong>
        </div>

        <div className="topbar-right">
          <IconButton
            label="配置モード"
            aria-pressed={placing}
            icon={<Hand size={20} aria-hidden="true" />}
            onClick={onTogglePlacement}
          />
          <div className="topbar-settings-wrap">
            <IconButton
              label="設定"
              icon={<Settings size={20} aria-hidden="true" />}
              onClick={onOpenSettings}
            />
            {hasRollback && <span className="topbar-settings-dot" aria-label="更新の通知あり" />}
          </div>
        </div>
      </header>
      {debug && (
        <div className="debug-bar" aria-label="計測値">
          <Chip tone={limiting ? "blocked" : "neutral"} className="debug-chip">
            LIM {limiting ? `${limiterMin!.toFixed(1)}` : "0"}
          </Chip>
          <Chip tone={dspPct >= 80 ? "warn" : "neutral"} className="debug-chip">
            DSP {dspPct}%
          </Chip>
          {showAmpFailures && (
            <Chip tone={ampFailures > 0 ? "warn" : "neutral"} className="debug-chip">
              未収束 {ampFailures}
            </Chip>
          )}
          {showUnderruns && (
            <Chip tone={underruns > 0 ? "warn" : "neutral"} className="debug-chip">
              入力途切 {underruns}
            </Chip>
          )}
        </div>
      )}
    </>
  );
}
