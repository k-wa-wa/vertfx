import { Chip, IconButton } from "@nuage/ui";
import { Settings } from "lucide-react";
import type { Graph, ServerState, Status } from "./api";
import { useT } from "./i18n/t";

interface Props {
  state: ServerState;
  graph: Graph;
  status: Status | null;
  connected: boolean;
  /** 計測表示。真のときだけ計測値を出す */
  debug: boolean;
  /** 更新後に自動ロールバックした通知があるか */
  hasRollback?: boolean;
  onOpenSettings: () => void;
}

export function TopBar({
  state,
  graph,
  status,
  connected,
  debug,
  hasRollback = false,
  onOpenSettings,
}: Props) {
  const t = useT();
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
  const rt = status?.audio_rt;
  const rtTone: "neutral" | "warn" = rt?.state === "failed" ? "warn" : "neutral";
  const rtLabel = !rt
    ? t("topBar.metrics.rtUnknownText")
    : rt.state === "active"
      ? t("topBar.metrics.rtActiveText", { priority: String(rt.priority ?? 70) })
      : rt.state === "failed"
        ? t("topBar.metrics.rtFailedText")
        : rt.state === "unsupported"
          ? t("topBar.metrics.rtUnsupportedText")
          : t("topBar.metrics.rtPendingText");
  const rtReason = rt
    ? [rt.policy_error, rt.affinity_error].filter((s): s is string => Boolean(s)).join(" / ")
    : "";
  const rtTitle =
    rt?.state === "failed" && rtReason
      ? t("topBar.metrics.rtFailedTitle", { reason: rtReason })
      : undefined;

  // 計測値はヘッダーの下の別の行に出す（値の長さでヘッダーが 2 行に折り返さないように）
  return (
    <>
      <header className="topbar">
        <div className="topbar-left">
          <span
            className={`dot ${connected ? "on" : ""}`}
            title={
              connected
                ? t("topBar.connection.connectedAriaLabel")
                : t("topBar.connection.connectingAriaLabel")
            }
          />
          <strong className="topbar-brand">vertfx</strong>
        </div>

        <div className="topbar-right">
          <div className="topbar-settings-wrap">
            <IconButton
              label={t("settings.title")}
              icon={<Settings size={20} aria-hidden="true" />}
              onClick={onOpenSettings}
            />
            {hasRollback && (
              <span
                className="topbar-settings-dot"
                aria-label={t("topBar.settings.rollbackDotAriaLabel")}
              />
            )}
          </div>
        </div>
      </header>
      {debug && (
        <div className="debug-bar" aria-label={t("topBar.metrics.ariaLabel")}>
          <Chip tone={limiting ? "blocked" : "neutral"} className="debug-chip">
            {t("common.limiterValue", { value: limiting ? `${limiterMin!.toFixed(1)}` : "0" })}
          </Chip>
          <Chip tone={dspPct >= 80 ? "warn" : "neutral"} className="debug-chip">
            {t("topBar.metrics.dspText", { pct: String(dspPct) })}
          </Chip>
          <span title={rtTitle}>
            <Chip tone={rtTone} className="debug-chip">
              {rtLabel}
            </Chip>
          </span>
          {showAmpFailures && (
            <Chip tone={ampFailures > 0 ? "warn" : "neutral"} className="debug-chip">
              {t("topBar.metrics.ampFailuresText", { count: String(ampFailures) })}
            </Chip>
          )}
          {showUnderruns && (
            <Chip tone={underruns > 0 ? "warn" : "neutral"} className="debug-chip">
              {t("topBar.metrics.underrunsText", { count: String(underruns) })}
            </Chip>
          )}
        </div>
      )}
    </>
  );
}
