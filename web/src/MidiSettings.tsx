import {
  Alert,
  Button,
  Chip,
  IconButton,
  ListItem,
  ListSection,
  Modal,
  Segmented,
  SelectField,
  Stack,
} from "@nuage/ui";
import { Check, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Catalog, FootSwitch, Live, LiveOp, PatchInfo, Press, SwitchAction, Trigger } from "./api";
import { t as staticT, useT, type NoArgMessageId, type TFunction } from "./i18n/t";
import { actionLabel, COMMON_ACTIONS, gearName, LOOPER_ACTION_GROUPS, PRESSES, triggerLabel } from "./live";
import { LOOPS } from "./SwitcherNode";
import "./live.css";
import "./looper.css";

export interface MidiSignal {
  trigger: Trigger;
  value: number;
}

interface Props {
  live: Live;
  catalog: Catalog;
  /** 最後に届いた信号 */
  signal: MidiSignal | null;
  onOp: (op: LiveOp) => void;
}

const PRESS_LABEL_IDS = {
  short: "midi.press.shortLabel",
  double: "midi.press.doubleLabel",
  long: "midi.press.longLabel",
} as const satisfies Record<Press, NoArgMessageId>;

/** 機器の一覧に添える短い状態 */
export function summarizeMidi(live: Live, t: TFunction = staticT): string {
  if (live.midi.unavailable_reason) return t("midi.summary.unavailableText");
  const on = live.midi.devices.filter((d) => d.connected);
  return on.length > 0 ? on.map((d) => d.name).join("、") : t("midi.summary.disconnectedText");
}

/** MIDI の機器と、足元スイッチの割り当て。スイッチを押すと、短押し・長押しと削除の画面が開く */
export function MidiSettings({ live, catalog, signal, onOp }: Props) {
  const t = useT();
  // 共通の割り当てを見るか、今開いているパッチの割り当てを見るか
  const [scope, setScope] = useState<"common" | "patch">("common");
  const here = live.patches.find((p) => p.id === live.position.patch);
  const patch = scope === "patch" ? here : undefined;
  const [editing, setEditing] = useState<string | null>(null);

  // 待ったまま画面を離れて、演奏の踏みを登録してしまわないようにする
  const learning = useRef(live.learning);
  learning.current = live.learning;
  const opRef = useRef(onOp);
  opRef.current = onOp;
  useEffect(
    () => () => {
      if (learning.current) opRef.current({ op: "learn", on: false });
    },
    [],
  );

  const number = (sw: FootSwitch) => String(live.switches.indexOf(sw) + 1);
  /** 行に出す割り当て。2 回踏みは割り当てがあるときだけ出す。パッチの割り当てで共通のままのものは薄くする */
  const summary = (sw: FootSwitch) =>
    PRESSES.flatMap((press) => {
      const own = patch?.assigns[sw.id]?.[press];
      const action = own ?? sw[press] ?? { do: "none" as const };
      if (press === "double" && action.do === "none" && !own) {
        return [];
      }
      const label = actionLabel(action, patch ?? here, catalog);
      const text =
        press === "long"
          ? t("midi.switch.longText", { action: label })
          : press === "double"
            ? t("midi.switch.doubleText", { action: label })
            : label;
      const part = (
        <span key={press} className={patch ? (own ? "midi-own" : "midi-inherited") : undefined}>
          {text}
        </span>
      );
      return press === "short" ? [part] : [" · ", part];
    });
  const open = live.switches.find((s) => s.id === editing);

  return (
    <div className="settings-stack">
      {live.midi.unavailable_reason && <Alert tone="warn">{live.midi.unavailable_reason}</Alert>}
      <ListSection title={t("midi.devices.title")}>
        {live.midi.devices.map((d) => (
          <ListItem
            key={d.name}
            title={d.name}
            subtitle={d.error}
            end={
              <Chip tone={d.connected ? "success" : "warn"}>{d.connected ? t("midi.devices.connectedText") : t("midi.devices.disconnectedText")}</Chip>
            }
          />
        ))}
        {live.midi.devices.length === 0 && <ListItem title={t("midi.devices.emptyTitle")} />}
        <ListItem
          title={t("midi.devices.lastSignalTitle")}
          end={
            signal
              ? t("midi.devices.lastSignalText", {
                  trigger: triggerLabel(signal.trigger),
                  value: String(signal.value),
                })
              : "—"
          }
        />
      </ListSection>

      {/* スイッチの一覧の見出しを兼ねる */}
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
      <ListSection>
        {live.switches.map((sw) => (
          <ListItem
            key={sw.id}
            title={t("midi.switch.title", { number: number(sw) })}
            subtitle={<span className="midi-switch-summary">{summary(sw)}</span>}
            end={triggerLabel(sw.trigger)}
            chevron
            onClick={() => setEditing(sw.id)}
          />
        ))}
      </ListSection>

      {live.learning ? (
        <div className="midi-learn">
          <Button variant="primary" loading aria-live="polite">
            {t("midi.learn.waitingLabel")}
          </Button>
          <Button variant="secondary" onClick={() => onOp({ op: "learn", on: false })}>
            {t("common.action.cancel")}
          </Button>
        </div>
      ) : (
        <Button variant="secondary" block onClick={() => onOp({ op: "learn", on: true })}>
          {t("midi.learn.addLabel")}
        </Button>
      )}

      {open && (
        <SwitchEditor
          key={open.id}
          sw={open}
          number={number(open)}
          patch={patch}
          catalog={catalog}
          onOp={onOp}
          onClose={() => setEditing(null)}
        />
      )}
    </div>
  );
}

/** 1 つのスイッチの短押し・長押しと削除（削除は確かめてから行う） */
function SwitchEditor({
  sw,
  number,
  patch,
  catalog,
  onOp,
  onClose,
}: {
  sw: FootSwitch;
  number: string;
  /** パッチの割り当てを編集するときのパッチ。無ければ共通 */
  patch: PatchInfo | undefined;
  catalog: Catalog;
  onOp: (op: LiveOp) => void;
  onClose: () => void;
}) {
  const t = useT();
  const [confirming, setConfirming] = useState(false);
  const name = t("midi.switch.title", { number });

  const select = (press: Press) => {
    const own = patch?.assigns[sw.id]?.[press];
    const value = patch ? own : sw[press];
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
              <option value="">{actionLabel(sw[press], patch, catalog)}</option>
            </optgroup>
          )}
          <ActionOptions actions={COMMON_ACTIONS} />
          {LOOPER_ACTION_GROUPS.map((g) => ({
            label: g.label,
            actions: g.actions
              .filter(
                (a) =>
                  a.action.do !== "looper_exit" &&
                  ((a.action.do !== "looper_track_rec" &&
                    a.action.do !== "looper_track_mute") ||
                    a.action.track === 1),
              )
              .map((a) =>
                a.action.do === "looper_track_rec"
                  ? { ...a, label: t("live.action.looperTrackRecAnyLabel") }
                  : a.action.do === "looper_track_mute"
                    ? { ...a, label: t("live.action.looperTrackMuteAnyLabel") }
                    : a,
              ),
          }))
            .filter((g) => g.actions.length > 0)
            .map((g) => (
              <optgroup key={g.label} label={g.label}>
                <ActionOptions actions={g.actions} />
              </optgroup>
            ))}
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
                          action: { do: "node" as const, node: n.id, param: `loop${i + 1}` },
                          label: t("midi.assign.switcherLoopLabel", { number: String(i + 1) }),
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
          <label className="looper-track-number-row">
            <span>{t("looper.assign.trackNumberLabel")}</span>
            <input
              type="number"
              min={1}
              step={1}
              className="looper-track-number-input"
              aria-label={t("looper.assign.trackNumberAriaLabel")}
              value={value.track}
              onChange={(e) => {
                const n = Math.max(1, Math.floor(Number(e.target.value) || 1));
                onOp({
                  op: "switch_assign",
                  id: sw.id,
                  press,
                  patch: patch?.id,
                  action: { do: value.do, track: n },
                });
              }}
            />
          </label>
        )}
      </div>
    );
  };

  return (
    <Modal
      open
      elevated
      size="sm"
      title={t("midi.switch.editorTitle", {
        name,
        scope: patch ? patch.name : t("midi.scope.commonLabel"),
      })}
      onClose={onClose}
      footer={
        confirming ? (
          <>
            <Button variant="secondary" onClick={() => setConfirming(false)}>
              {t("common.action.cancel")}
            </Button>
            <Button
              variant="danger"
              onClick={() => {
                onOp({ op: "switch_remove", id: sw.id });
                onClose();
              }}
            >
              {t("midi.switch.remove.submitLabel")}
            </Button>
          </>
        ) : (
          <div className="library-actions">
            <IconButton
              label={t("midi.switch.removeAriaLabel", { number })}
              icon={<Trash2 size={20} aria-hidden="true" />}
              variant="danger"
              onClick={() => setConfirming(true)}
            />
            <IconButton
              label={t("sceneEditor.doneLabel")}
              icon={<Check size={20} aria-hidden="true" />}
              variant="filled"
              onClick={onClose}
            />
          </div>
        )
      }
    >
      {confirming ? (
        <p className="settings-confirm-text">{t("midi.switch.remove.title", { name })}</p>
      ) : (
        <Stack gap="md">
          {PRESSES.map(select)}
          {!sw.releases && <Alert tone="warn">{t("midi.switch.noReleaseNote")}</Alert>}
        </Stack>
      )}
    </Modal>
  );
}

function ActionOptions({ actions }: { actions: { action: SwitchAction; label: string }[] }) {
  return actions.map(({ action, label }) => (
    <option key={label + JSON.stringify(action)} value={JSON.stringify(action)}>
      {label}
    </option>
  ));
}
