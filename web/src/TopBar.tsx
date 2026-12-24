import { Chip, IconButton } from "@nuage/ui";
import { Settings } from "lucide-react";
import type { AudioRtStatus, Graph, ServerState, Status } from "./api";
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

  // 計測値で出し入れせず、要る場面（インターフェース・DK 法の回路モデルがある）ではいつも置いておく。
  // タップの直後に要素が現れると、iOS の Safari がタップを押したことにしないため
  const showUnderruns = state.interface !== "none";
  // 回路を毎サンプル解く部品（DK 法）だけが未収束を数える
  const dkKinds = new Set(state.catalog.products.filter((p) => p.dk_solver).map((p) => p.id));
  const showAmpFailures = graph.nodes.some((n) => dkKinds.has(n.kind));
  const underruns = status?.input_underruns ?? 0;
  const ampFailures = status?.amp_failures ?? 0;

  const describeRt = (rt: AudioRtStatus | undefined) => {
    const tone: "neutral" | "warn" = rt?.state === "failed" ? "warn" : "neutral";
    let label: string;
    if (!rt) {
      label = t("topBar.metrics.rtUnknownText");
    } else if (rt.state === "active") {
      label = t("topBar.metrics.rtActiveText", { priority: String(rt.priority ?? 70) });
    } else if (rt.state === "failed") {
      if (rt.policy_ok && rt.affinity_configured && !rt.affinity_ok) {
        label = t("topBar.metrics.rtAffinityFailedText", { priority: String(rt.priority ?? 70) });
      } else if (!rt.policy_ok && (!rt.affinity_configured || rt.affinity_ok)) {
        label = t("topBar.metrics.rtPolicyFailedText");
      } else {
        label = t("topBar.metrics.rtFailedText");
      }
    } else if (rt.state === "unsupported") {
      label = t("topBar.metrics.rtUnsupportedText");
    } else {
      label = t("topBar.metrics.rtPendingText");
    }
    const reason = rt
      ? [rt.policy_error, rt.affinity_error].filter((s): s is string => Boolean(s)).join(" / ")
      : "";
    const title =
      rt?.state === "failed" && reason
        ? t("topBar.metrics.rtFailedTitle", { reason })
        : undefined;
    return { tone, label, title };
  };

  const dspPct = status ? Math.round(status.dsp_load * 100) : 0;
  const limiting = limiterMin !== undefined && limiterMin < -0.1;
  const outRt = describeRt(status?.audio_rt);
  const inRt = describeRt(status?.audio_input_rt);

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
          <span title={outRt.title}>
            <Chip tone={outRt.tone} className="debug-chip">
              {outRt.label}
            </Chip>
          </span>
          {showUnderruns && (
            <span title={inRt.title}>
              <Chip tone={inRt.tone} className="debug-chip">
                {t("topBar.metrics.inputRtText", { status: inRt.label })}
              </Chip>
            </span>
          )}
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
