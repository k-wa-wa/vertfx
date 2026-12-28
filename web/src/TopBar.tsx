import { Chip, IconButton } from "@nuage/ui";
import { Save, Settings } from "lucide-react";
import type { AudioRtStatus, Graph, Live, ServerState, Status } from "./api";
import { useT } from "./i18n/t";
import { patchOf, patchPositionOf } from "./live";
import { LockButton } from "./LockButton";
import { describeThermal } from "./thermal";
import "./live.css";

interface Props {
  state: ServerState;
  graph: Graph;
  live: Live;
  /** 画面を固定している間は、錠のほかは押せない */
  locked: boolean;
  status: Status | null;
  connected: boolean;
  /** 計測表示。真のときだけ計測値を出す */
  debug: boolean;
  /** 更新後に自動ロールバックした通知があるか */
  hasRollback?: boolean;
  onOpenSettings: () => void;
  onOpenLibrary: () => void;
  /** 今のパッチの下書きを保存する */
  onSave: () => void;
  onLock: (locked: boolean) => void;
}

export function TopBar({
  state,
  graph,
  live,
  locked,
  status,
  connected,
  debug,
  hasRollback = false,
  onOpenSettings,
  onOpenLibrary,
  onSave,
  onLock,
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
  const outputXruns = status?.output_xruns_total ?? 0;
  const inputXruns = status?.input_xruns_total ?? 0;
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
  const pipeline = status?.pipeline;
  const helperWarning = pipeline?.stalled
    ? t("topBar.metrics.helperStalledText")
    : pipeline?.error
      ? t("topBar.metrics.helperFailedText", { reason: pipeline.error })
      : null;
  const limiting = limiterMin !== undefined && limiterMin < -0.1;
  const outRt = describeRt(status?.audio_rt);
  const inRt = describeRt(status?.audio_input_rt);
  const thermal = describeThermal(status?.thermal);

  const { number: patchNumber, setlist } = patchPositionOf(live);
  const patch = patchOf(live);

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
          {locked ? (
            <strong className="stage-mode">{t("topBar.playingLabel")}</strong>
          ) : (
            <button
              type="button"
              className="topbar-patch nui-pressable"
              aria-haspopup="dialog"
              data-draft={live.draft ? "true" : undefined}
              title={
                live.draft
                  ? `${t("topBar.patch.ariaLabel")}（${t("topBar.patch.draftLabel")}）`
                  : t("topBar.patch.ariaLabel")
              }
              onClick={onOpenLibrary}
            >
              {setlist && <span className="topbar-patch-where">{setlist.name}</span>}
              <span className="topbar-patch-name">
                <span className="patch-number">{patchNumber}</span>
                {patch && <span className="topbar-patch-title">{patch.name}</span>}
              </span>
            </button>
          )}
          {/* 保存はパッチに対する操作なので、パッチ名の隣に置く。押せばすぐ保存する。
              出し入れせずいつも置き、保存していない変更が無いあいだは押せなくする。
              変更を捨てたいときは、保存せずに別のパッチへ移る */}
          {!locked && (
            <IconButton
              className="topbar-save"
              label={t("topBar.saveLabel")}
              icon={<Save size={18} aria-hidden="true" />}
              variant={live.draft ? "filled" : "ghost"}
              disabled={!live.draft}
              onClick={onSave}
            />
          )}
        </div>

        <div className="topbar-right">
          {/* 出し入れせず、いつも置いておく（iOS でタップが効かなくなるのを防ぐ） */}
          <span className={`topbar-boost ${live.boost ? "on" : ""}`} aria-hidden={!live.boost}>
            BOOST
          </span>
          <LockButton locked={locked} onLock={onLock} />
          {!locked && (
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
          )}
        </div>
      </header>
      {!debug && helperWarning && (
        <div className="audio-warning" role="alert">
          {helperWarning}
        </div>
      )}
      {debug && (
        <div className="debug-bar" aria-label={t("topBar.metrics.ariaLabel")}>
          <Chip tone={limiting ? "blocked" : "neutral"} className="debug-chip">
            {t("common.limiterValue", { value: limiting ? `${limiterMin!.toFixed(1)}` : "0" })}
          </Chip>
          <Chip tone={dspPct >= 80 ? "warn" : "neutral"} className="debug-chip">
            {t("topBar.metrics.dspText", { pct: String(dspPct) })}
          </Chip>
          {showUnderruns && (
            <>
              <Chip tone={outputXruns > 0 ? "warn" : "neutral"} className="debug-chip">
                {t("topBar.metrics.outputXrunsText", { count: String(outputXruns) })}
              </Chip>
              <Chip tone={inputXruns > 0 ? "warn" : "neutral"} className="debug-chip">
                {t("topBar.metrics.inputXrunsText", { count: String(inputXruns) })}
              </Chip>
            </>
          )}
          {pipeline && (
            <>
              <Chip tone={pipeline.main_load >= 0.8 ? "warn" : "neutral"} className="debug-chip">
                {t("topBar.metrics.mainLoadText", {
                  cpu: status?.audio_rt?.cpus ?? "–",
                  pct: String(Math.round(pipeline.main_load * 100)),
                })}
              </Chip>
              <Chip
                tone={helperWarning || pipeline.helper_load >= 0.8 ? "warn" : "neutral"}
                className="debug-chip"
              >
                {helperWarning ?? t("topBar.metrics.helperLoadText", {
                  cpu: pipeline.cpu,
                  pct: String(Math.round(pipeline.helper_load * 100)),
                })}
              </Chip>
              <Chip tone={pipeline.wait_misses > 0 ? "warn" : "neutral"} className="debug-chip">
                {t("topBar.metrics.waitMissesText", { count: String(pipeline.wait_misses) })}
              </Chip>
            </>
          )}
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
          {thermal && (
            <span
              title={thermal.occurred ? t("topBar.metrics.cpuTempOccurredTitle") : undefined}
            >
              <Chip tone={thermal.tone} className="debug-chip">
                {thermal.throttled
                  ? t("topBar.metrics.cpuTempThrottledText", { temp: thermal.tempText })
                  : t("topBar.metrics.cpuTempText", { temp: thermal.tempText })}
              </Chip>
            </span>
          )}
        </div>
      )}
    </>
  );
}
