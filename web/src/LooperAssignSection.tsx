import { Alert, Button, Segmented, SelectField } from "@nuage/ui";
import { useEffect, useState } from "react";
import type { Catalog, Live, LiveOp, Press, SwitchAction } from "./api";
import { useT, type NoArgMessageId } from "./i18n/t";
import {
  actionLabel,
  COMMON_ACTIONS,
  gearName,
  hasLooperExit,
  LOOPER_ACTION_GROUPS,
  PRESSES,
  triggerLabel,
} from "./live";
import { LOOPS } from "./SwitcherNode";
import "./looper.css";

const PRESS_LABEL_IDS = {
  short: "midi.press.shortLabel",
  double: "midi.press.doubleLabel",
  long: "midi.press.longLabel",
} as const satisfies Record<Press, NoArgMessageId>;

function ActionOptions({ actions }: { actions: { action: SwitchAction; label: string }[] }) {
  return actions.map(({ action, label }) => (
    <option key={label + JSON.stringify(action)} value={JSON.stringify(action)}>
      {label}
    </option>
  ));
}

/** 編集中にすぐ 1 へ戻さないよう、確定時（blur / Enter）だけ保存を送るトラック番号欄 */
export function TrackNumberInput({
  value,
  label,
  ariaLabel,
  onCommit,
}: {
  value: number;
  label: string;
  ariaLabel: string;
  onCommit: (next: number) => void;
}) {
  const [draft, setDraft] = useState(String(value));

  useEffect(() => {
    setDraft(String(value));
  }, [value]);

  const commit = () => {
    const parsed = Number.parseInt(draft, 10);
    if (!Number.isFinite(parsed) || parsed < 1) {
      setDraft(String(value));
      return;
    }
    setDraft(String(parsed));
    if (parsed !== value) onCommit(parsed);
  };

  return (
    <label className="looper-track-number-row">
      <span>{label}</span>
      <input
        type="number"
        min={1}
        step={1}
        className="looper-track-number-input"
        aria-label={ariaLabel}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.currentTarget.blur();
          } else if (e.key === "Escape") {
            setDraft(String(value));
            e.currentTarget.blur();
          }
        }}
      />
    </label>
  );
}

/** ルーパー面板の「足元の操作」セクション。全ボタンの短押し・2 回踏み・長押しをその場で編集する */
export function LooperAssignSection({
  live,
  catalog,
  onOp,
}: {
  live: Live;
  catalog: Catalog;
  onOp: (op: LiveOp) => void;
}) {
  const t = useT();
  const [scope, setScope] = useState<"common" | "patch">("common");
  const here = live.patches.find((p) => p.id === live.position.patch);
  const patch = scope === "patch" ? here : undefined;
  const noExit = !hasLooperExit(live, patch);

  const normalActions = COMMON_ACTIONS.filter(
    (a) => a.action.do !== "none" && a.action.do !== "looper",
  );

  return (
    <section className="inspector-section">
      <div className="looper-assign-head">
        <div className="section-caption">{t("looper.assign.title")}</div>
        <Button
          size="sm"
          variant="secondary"
          onClick={() => onOp({ op: "looper_reset", patch: patch?.id })}
        >
          {t("looper.assign.resetLabel")}
        </Button>
      </div>

      {here && (
        <Segmented
          className="midi-scope"
          label={t("midi.scope.label")}
          options={[
            { value: "common", label: t("midi.scope.commonLabel") },
            { value: "patch", label: here.name },
          ]}
          value={scope}
          onChange={setScope}
        />
      )}

      {noExit && <Alert tone="warn">{t("looper.assign.noExitNote")}</Alert>}

      <div className="looper-assign-list">
        {live.switches.map((sw, idx) => (
          <div key={sw.id} className="looper-assign-card">
            <div className="looper-assign-card-head">
              <span>{t("midi.switch.title", { number: String(idx + 1) })}</span>
              <span className="looper-assign-trigger">{triggerLabel(sw.trigger)}</span>
            </div>

            <div className="looper-assign-grid">
              {PRESSES.map((press) => {
                const own = patch?.assigns[sw.id]?.looper?.[press];
                const common = sw.looper?.[press] ?? { do: "none" as const };
                const value = patch ? own : common;
                const isTrackAction =
                  value?.do === "looper_track_rec" || value?.do === "looper_track_mute";
                const selectVal = !value
                  ? ""
                  : isTrackAction
                    ? JSON.stringify({ do: value.do, track: 1 })
                    : JSON.stringify(value);
                return (
                  <div key={press} className="looper-assign-row">
                    <SelectField
                      inline
                      label={t(PRESS_LABEL_IDS[press])}
                      className={patch && !own ? "midi-inherited" : undefined}
                      value={selectVal}
                      onChange={(e) => {
                        if (e.target.value === "") {
                          onOp({
                            op: "switch_assign",
                            id: sw.id,
                            press,
                            patch: patch?.id,
                            looper: true,
                            action: undefined,
                          });
                          return;
                        }
                        const parsed: SwitchAction = JSON.parse(e.target.value);
                        onOp({
                          op: "switch_assign",
                          id: sw.id,
                          press,
                          patch: patch?.id,
                          looper: true,
                          action:
                            parsed.do === "looper_track_rec" || parsed.do === "looper_track_mute"
                              ? {
                                  do: parsed.do,
                                  track: isTrackAction ? value.track : parsed.track,
                                }
                              : parsed,
                        });
                      }}
                    >
                      {patch && (
                        <optgroup label={t("midi.assign.commonGroupLabel")}>
                          <option value="">{actionLabel(common, patch, catalog)}</option>
                        </optgroup>
                      )}
                      <option value={JSON.stringify({ do: "none" })}>
                        {t("live.action.noneLabel")}
                      </option>
                      {LOOPER_ACTION_GROUPS.map((g) => (
                        <optgroup key={g.label} label={g.label}>
                          <ActionOptions
                            actions={g.actions
                              .filter(
                                (a) =>
                                  (a.action.do !== "looper_track_rec" &&
                                    a.action.do !== "looper_track_mute") ||
                                  a.action.track === 1,
                              )
                              .map((a) =>
                                a.action.do === "looper_track_rec"
                                  ? { ...a, label: t("live.action.looperTrackRecAnyLabel") }
                                  : a.action.do === "looper_track_mute"
                                    ? { ...a, label: t("live.action.looperTrackMuteAnyLabel") }
                                    : a,
                              )}
                          />
                        </optgroup>
                      ))}
                      <optgroup label={t("looper.group.normalLabel")}>
                        <ActionOptions actions={normalActions} />
                      </optgroup>
                      {patch && (
                        <>
                          <optgroup label={t("midi.assign.scenesGroupLabel")}>
                            <ActionOptions
                              actions={patch.scenes.map((s) => ({
                                action: { do: "scene", scene: s.id },
                                label: s.name,
                              }))}
                            />
                          </optgroup>
                          <optgroup label={t("midi.assign.gearGroupLabel")}>
                            <ActionOptions
                              actions={patch.nodes.flatMap((n) =>
                                n.kind === "switcher"
                                  ? Array.from({ length: LOOPS }, (_, i) => ({
                                      action: {
                                        do: "node" as const,
                                        node: n.id,
                                        param: `loop${i + 1}`,
                                      },
                                      label: t("midi.assign.switcherLoopLabel", {
                                        number: String(i + 1),
                                      }),
                                    }))
                                  : [
                                      {
                                        action: { do: "node" as const, node: n.id },
                                        label: gearName(catalog, n.kind),
                                      },
                                    ],
                              )}
                            />
                          </optgroup>
                        </>
                      )}
                    </SelectField>
                    {isTrackAction && (
                      <TrackNumberInput
                        value={value.track}
                        label={t("looper.assign.trackNumberLabel")}
                        ariaLabel={t("looper.assign.trackNumberAriaLabel")}
                        onCommit={(n) =>
                          onOp({
                            op: "switch_assign",
                            id: sw.id,
                            press,
                            patch: patch?.id,
                            looper: true,
                            action: { do: value.do, track: n },
                          })
                        }
                      />
                    )}
                  </div>
                );
              })}
            </div>

            {!sw.releases && <Alert tone="warn">{t("midi.switch.noReleaseNote")}</Alert>}
          </div>
        ))}
      </div>
    </section>
  );
}
