import { usePrefersReducedMotion } from "@nuage/ui";
import { ChevronLeft, Plus, Zap } from "lucide-react";
import { useEffect, useRef, type Ref } from "react";
import type { LiveState, PatchSummary, SceneSummary, Song } from "./api";
import { useT } from "./i18n/t";
import { getSceneColor } from "./liveColors";
import { useLongPress } from "./useLongPress";

interface Props {
  live: LiveState;
  liveMode: boolean;
  onSelectScene: (sceneId: string) => void;
  onSelectFlowIndex: (index: number) => void;
  onStepScene: (delta: number) => void;
  onStepSong: (delta: number) => void;
  onAddScene: () => void;
  onEditScene: (sceneId: string) => void;
  onToggleBoost: () => void;
}

interface SceneChipProps {
  label: string;
  colorId: string;
  isCurrent: boolean;
  isNext: boolean;
  subIndex?: number;
  chipRef?: Ref<HTMLButtonElement>;
  onSelect: () => void;
  onLongPress: () => void;
}

function SceneBandChip({
  label,
  colorId,
  isCurrent,
  isNext,
  subIndex,
  chipRef,
  onSelect,
  onLongPress,
}: SceneChipProps) {
  const lp = useLongPress<HTMLButtonElement>(onLongPress);
  const c = getSceneColor(colorId);
  return (
    <button
      ref={chipRef}
      type="button"
      {...lp}
      className={[
        "scene-chip",
        "nui-pressable",
        isCurrent ? "is-current" : "",
        isNext ? "is-next" : "",
      ]
        .filter(Boolean)
        .join(" ")}
      style={
        isCurrent
          ? { borderColor: c.border, backgroundColor: c.bg }
          : isNext
            ? { borderColor: `${c.hex}55` }
            : undefined
      }
      aria-current={isCurrent ? "step" : undefined}
      onClick={onSelect}
    >
      <span className="scene-chip-dot" style={{ backgroundColor: c.hex }} aria-hidden="true" />
      {subIndex !== undefined && <span className="scene-chip-idx">{subIndex + 1}</span>}
      <span className="scene-chip-name">{label}</span>
    </button>
  );
}

export function SceneBar({
  live,
  liveMode,
  onSelectScene,
  onSelectFlowIndex,
  onStepScene,
  onStepSong,
  onAddScene,
  onEditScene,
  onToggleBoost,
}: Props) {
  const t = useT();
  const reducedMotion = usePrefersReducedMotion();
  const activeChipRef = useRef<HTMLButtonElement | null>(null);
  const patch: PatchSummary | undefined = live.patches.find(
    (p) => p.id === live.position.patch_id,
  );
  const song: Song | undefined = live.position.song_id
    ? live.songs.find((s) => s.id === live.position.song_id)
    : undefined;

  useEffect(() => {
    activeChipRef.current?.scrollIntoView({
      block: "nearest",
      inline: "center",
      behavior: reducedMotion ? "auto" : "smooth",
    });
  }, [
    liveMode,
    live.position.patch_id,
    live.position.song_id,
    live.position.scene_id,
    live.position.flow_index,
    reducedMotion,
  ]);

  if (!patch) return null;
  const sceneMap = new Map(patch.scenes.map((s) => [s.id, s]));

  // 曲を開いているときは流れを、開いていないときはパッチのシーンを並べる
  const entries: Array<{ key: string; scene: SceneSummary; flowIndex?: number }> = song
    ? song.flow
        .map((sid, idx) => {
          const sc = sceneMap.get(sid);
          return sc ? { key: `${sid}-${idx}`, scene: sc, flowIndex: idx } : null;
        })
        .filter((x): x is { key: string; scene: SceneSummary; flowIndex: number } => x !== null)
    : patch.scenes.map((sc) => ({ key: sc.id, scene: sc }));

  const currentIdx = song
    ? Math.min(live.position.flow_index, Math.max(0, entries.length - 1))
    : Math.max(
        0,
        entries.findIndex((e) => e.scene.id === live.position.scene_id),
      );
  const currentEntry = entries[currentIdx];
  const nextEntry = currentIdx + 1 < entries.length ? entries[currentIdx + 1] : undefined;

  const activeSetlist = live.setlists.find((sl) => sl.id === live.position.setlist_id);
  const songIdx = song && activeSetlist ? activeSetlist.song_ids.indexOf(song.id) : -1;
  const nextSongId =
    songIdx >= 0 && activeSetlist && songIdx + 1 < activeSetlist.song_ids.length
      ? activeSetlist.song_ids[songIdx + 1]
      : undefined;
  const nextSong = nextSongId ? live.songs.find((s) => s.id === nextSongId) : undefined;

  if (liveMode) {
    const curColor = getSceneColor(currentEntry?.scene.color);
    const nextColor = getSceneColor(nextEntry?.scene.color);
    const canPrev = currentIdx > 0;
    const canNext = Boolean(nextEntry);

    return (
      <div className="scene-bar is-live" role="region" aria-label={t("sceneBar.liveRegionAriaLabel")}>
        <div className="live-band-main">
          <button
            type="button"
            className="live-band-nav nui-pressable"
            disabled={!canPrev}
            onClick={() => onStepScene(-1)}
            aria-label={t("sceneBar.prevSceneAriaLabel")}
          >
            <ChevronLeft size={20} aria-hidden="true" />
          </button>

          <div
            className="live-band-current"
            style={{ borderColor: curColor.border, backgroundColor: curColor.bg }}
          >
            <div className="live-band-meta">
              <span className="live-band-kicker">
                {song
                  ? t("sceneBar.songPositionText", {
                      song: song.name,
                      current: String(currentIdx + 1),
                      total: String(entries.length),
                    })
                  : t("sceneBar.scenePositionText", {
                      current: String(currentIdx + 1),
                      total: String(entries.length),
                    })}
              </span>
              {live.boost && (
                <button
                  type="button"
                  className="live-band-boost is-on"
                  onClick={onToggleBoost}
                  title={t("sceneBar.boostResetTitle")}
                >
                  <Zap size={11} aria-hidden="true" />
                  <span>{t("sceneBar.boostBadgeLabel")}</span>
                </button>
              )}
            </div>
            <div className="live-band-title-row">
              <span
                className="scene-chip-dot is-lg"
                style={{ backgroundColor: curColor.hex }}
                aria-hidden="true"
              />
              <span className="live-band-title">
                {currentEntry?.scene.name ?? t("sceneBar.emptySceneText")}
              </span>
            </div>
          </div>

          <button
            type="button"
            className={`live-band-next nui-pressable ${canNext ? "" : "is-end"}`}
            disabled={!canNext}
            style={nextEntry ? { borderColor: `${nextColor.hex}66` } : undefined}
            onClick={() => onStepScene(1)}
          >
            <span className="live-band-next-kicker">{t("sceneBar.nextSceneLabel")}</span>
            <span className="live-band-next-name">
              {nextEntry ? (
                <>
                  <span
                    className="scene-chip-dot"
                    style={{ backgroundColor: nextColor.hex }}
                    aria-hidden="true"
                  />
                  <span>{nextEntry.scene.name}</span>
                </>
              ) : (
                t("sceneBar.endOfFlowText")
              )}
            </span>
          </button>

          {song && (
            <button
              type="button"
              className={`live-band-next-song nui-pressable ${nextSong ? "" : "is-end"}`}
              disabled={!nextSong}
              onClick={() => onStepSong(1)}
            >
              <span className="live-band-next-kicker">{t("sceneBar.nextSongLabel")}</span>
              <span className="live-band-next-name">
                {nextSong ? nextSong.name : t("sceneBar.lastSongText")}
              </span>
            </button>
          )}
        </div>

        <div className="live-band-dots" aria-label={t("sceneBar.flowRegionAriaLabel")}>
          {entries.map((e, i) => {
            const c = getSceneColor(e.scene.color);
            const isCur = i === currentIdx;
            const isNxt = i === currentIdx + 1;
            return (
              <button
                key={e.key}
                ref={isCur ? activeChipRef : undefined}
                type="button"
                className={`live-band-step ${isCur ? "is-current" : ""} ${isNxt ? "is-next" : ""}`}
                style={isCur ? { borderColor: c.border, backgroundColor: c.bg } : undefined}
                onClick={() =>
                  e.flowIndex !== undefined
                    ? onSelectFlowIndex(e.flowIndex)
                    : onSelectScene(e.scene.id)
                }
              >
                <span className="scene-chip-dot" style={{ backgroundColor: c.hex }} />
                <span>{e.scene.name}</span>
              </button>
            );
          })}
        </div>
      </div>
    );
  }

  return (
    <div className="scene-bar" role="region" aria-label={t("sceneBar.bandRegionAriaLabel")}>
      {live.boost && (
        <button
          type="button"
          className="scene-boost-pill nui-pressable"
          onClick={onToggleBoost}
          title={t("sceneBar.boostActiveTitle")}
        >
          <Zap size={12} aria-hidden="true" />
          <span>{t("sceneBar.boostBadgeLabel")}</span>
        </button>
      )}
      <div className="scene-bar-scroll nui-scroll">
        {entries.map((e, i) => (
          <SceneBandChip
            key={e.key}
            chipRef={i === currentIdx ? activeChipRef : undefined}
            label={e.scene.name}
            colorId={e.scene.color}
            isCurrent={i === currentIdx}
            isNext={i === currentIdx + 1}
            subIndex={song ? i : undefined}
            onSelect={() =>
              e.flowIndex !== undefined
                ? onSelectFlowIndex(e.flowIndex)
                : onSelectScene(e.scene.id)
            }
            onLongPress={() => onEditScene(e.scene.id)}
          />
        ))}
      </div>
      <button
        type="button"
        className="scene-bar-add nui-pressable"
        onClick={onAddScene}
        aria-label={t("sceneBar.addSceneAriaLabel")}
        title={t("sceneBar.addSceneTitle")}
      >
        <Plus size={16} aria-hidden="true" />
      </button>
    </div>
  );
}
