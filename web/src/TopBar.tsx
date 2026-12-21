import { Chip, IconButton } from "@nuage/ui";
import { ChevronDown, Radio, Settings } from "lucide-react";
import type { Graph, LiveState, ServerState, Status } from "./api";
import { getSceneColor } from "./liveColors";

interface Props {
  state: ServerState;
  graph: Graph;
  status: Status | null;
  connected: boolean;
  /** 計測表示。真のときだけ計測値を出す */
  debug: boolean;
  /** 更新後に自動ロールバックした通知があるか */
  hasRollback?: boolean;
  live?: LiveState | null;
  liveMode?: boolean;
  onToggleLiveMode?: () => void;
  onOpenLiveSheet?: () => void;
  onOpenSettings: () => void;
}

export function TopBar({
  state,
  graph,
  status,
  connected,
  debug,
  hasRollback = false,
  live = null,
  liveMode = false,
  onToggleLiveMode,
  onOpenLiveSheet,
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

  const activePatch = live?.patches.find((p) => p.id === live.position.patch_id);
  const activeSong = live?.position.song_id
    ? live.songs.find((s) => s.id === live.position.song_id)
    : undefined;
  const activeScene = activePatch?.scenes.find((s) => s.id === live?.position.scene_id);
  const sceneColor = getSceneColor(activeScene?.color);
  const titleText = activeSong ? activeSong.name : activePatch?.name ?? "ボード";
  const subText = activeSong && activePatch ? activePatch.name : undefined;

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
          {live && onOpenLiveSheet && (
            <button
              type="button"
              className="topbar-live-pill nui-pressable"
              onClick={onOpenLiveSheet}
              aria-label="パッチとセットリストを開く"
            >
              <span
                className="topbar-live-dot"
                style={{ backgroundColor: sceneColor.hex }}
                aria-hidden="true"
              />
              <span className="topbar-live-label">{titleText}</span>
              {subText && <span className="topbar-live-sub">{subText}</span>}
              <ChevronDown size={14} className="topbar-live-chevron" aria-hidden="true" />
            </button>
          )}
        </div>

        <div className="topbar-right">
          {live && onToggleLiveMode && (
            <button
              type="button"
              className={`topbar-live-toggle nui-pressable ${liveMode ? "is-active" : ""}`}
              aria-pressed={liveMode}
              onClick={onToggleLiveMode}
            >
              <Radio size={14} aria-hidden="true" />
              <span>ライブ</span>
            </button>
          )}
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
