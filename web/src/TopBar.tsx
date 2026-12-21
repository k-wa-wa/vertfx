import { Chip, IconButton, Segmented } from "@nuage/ui";
import { ChevronDown, Footprints, Settings } from "lucide-react";
import type { Graph, Live, ServerState, Status } from "./api";
import { currentScene, patchOf, sceneColorClass } from "./live";
import "./live.css";

/** 配線（キャンバス）か、一列に並べた表示か */
export type BoardView = "wire" | "row";

interface Props {
  state: ServerState;
  graph: Graph;
  live: Live;
  view: BoardView;
  /** 画面を固定している間は、足元スイッチの開閉のほかは押せない */
  locked: boolean;
  demoOpen: boolean;
  status: Status | null;
  connected: boolean;
  /** 計測表示。真のときだけ計測値を出す */
  debug: boolean;
  /** 更新後に自動ロールバックした通知があるか */
  hasRollback?: boolean;
  onOpenSettings: () => void;
  onChangeView: (view: BoardView) => void;
  onOpenLibrary: () => void;
  onToggleDemo: () => void;
}

export function TopBar({
  state,
  graph,
  live,
  view,
  locked,
  demoOpen,
  status,
  connected,
  debug,
  hasRollback = false,
  onOpenSettings,
  onChangeView,
  onOpenLibrary,
  onToggleDemo,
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

  const scene = currentScene(live);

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
          <button
            type="button"
            className="topbar-patch nui-pressable"
            aria-label="パッチと曲"
            inert={locked}
            onClick={onOpenLibrary}
          >
            <span className="topbar-patch-text">
              <span className="topbar-patch-name">{patchOf(live)?.name}</span>
              <span className={`topbar-patch-scene ${sceneColorClass(scene?.color)}`}>
                <span className="scene-dot" aria-hidden="true" />
                <span className="topbar-patch-scene-name">{scene?.name}</span>
              </span>
            </span>
            <ChevronDown size={16} aria-hidden="true" />
          </button>
        </div>

        <div className="topbar-center" inert={locked}>
          <Segmented
            label="表示の切り替え"
            value={view}
            options={[
              { value: "wire", label: "配線" },
              { value: "row", label: "一列" },
            ]}
            onChange={onChangeView}
          />
        </div>

        <div className="topbar-right">
          {live.demo && (
            <IconButton
              label="足元スイッチ（試用）"
              icon={<Footprints size={20} aria-hidden="true" />}
              aria-pressed={demoOpen}
              onClick={onToggleDemo}
            />
          )}
          <div className="topbar-settings-wrap" inert={locked}>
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
