import { Alert, Button, Chip, IconButton, ListItem, ListSection, SelectField } from "@nuage/ui";
import { Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Catalog, FootSwitch, Live, LiveOp, Press, SwitchAction, Trigger } from "./api";
import { t as staticT, useT, type NoArgMessageId, type TFunction } from "./i18n/t";
import { actionLabel, COMMON_ACTIONS, gearName, triggerLabel } from "./live";
import { LOOPS } from "./SwitcherNode";
import "./live.css";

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

const COMMON = "common";
const PRESS_LABEL_IDS = {
  short: "midi.press.shortLabel",
  long: "midi.press.longLabel",
} as const satisfies Record<Press, NoArgMessageId>;
const PRESSES: Press[] = ["short", "long"];

/** 機器の一覧に添える短い状態 */
export function summarizeMidi(live: Live, t: TFunction = staticT): string {
  if (live.midi.unavailable_reason) return t("midi.summary.unavailableText");
  const on = live.midi.devices.filter((d) => d.connected);
  return on.length > 0 ? on.map((d) => d.name).join("、") : t("midi.summary.disconnectedText");
}

/** MIDI の機器と、足元スイッチの割り当て */
export function MidiSettings({ live, catalog, signal, onOp }: Props) {
  const t = useT();
  // 上書きを選ぶパッチ。全パッチ共通なら COMMON
  const [scope, setScope] = useState<string>(COMMON);
  const patch = live.patches.find((p) => p.id === scope);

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

  const select = (sw: FootSwitch, press: Press) => {
    const value = patch ? patch.assigns[sw.id]?.[press] : sw[press];
    return (
      <SelectField
        key={press}
        inline
        label={t(PRESS_LABEL_IDS[press])}
        value={value ? JSON.stringify(value) : ""}
        onChange={(e) =>
          onOp({
            op: "switch_assign",
            id: sw.id,
            press,
            patch: patch?.id,
            action: e.target.value === "" ? undefined : JSON.parse(e.target.value),
          })
        }
      >
        {patch && (
          <option value="">
            {t("midi.assign.keepCommonLabel", { action: actionLabel(sw[press], patch, catalog) })}
          </option>
        )}
        <ActionOptions actions={COMMON_ACTIONS} />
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
                    : [{ action: { do: "node" as const, node: n.id }, label: gearName(catalog, n.kind) }],
                )}
              />
            </optgroup>
          </>
        )}
      </SelectField>
    );
  };

  return (
    <div className="settings-stack">
      {live.midi.unavailable_reason && <Alert tone="warn">{live.midi.unavailable_reason}</Alert>}
      <ListSection
        title={t("midi.devices.title")}
        footer={t("midi.devices.footerNote")}
      >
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

      <SelectField
        label={t("midi.scope.label")}
        value={patch ? patch.id : COMMON}
        onChange={(e) => setScope(e.target.value)}
      >
        <option value={COMMON}>{t("midi.scope.commonLabel")}</option>
        {live.patches.map((p) => (
          <option key={p.id} value={p.id}>
            {t("midi.scope.patchLabel", { name: p.name })}
          </option>
        ))}
      </SelectField>
      <p className="settings-muted-text">
        {patch
          ? t("midi.scope.patchNote")
          : t("midi.scope.commonNote")}
      </p>

      {live.switches.map((sw, i) => (
        <section key={sw.id} className="midi-switch" aria-label={t("midi.switch.ariaLabel", { number: String(i + 1) })}
        >
          <div className="midi-switch-head">
            <span className="midi-switch-title">
              {t("midi.switch.title", { number: String(i + 1) })}
            </span>
            <span className="settings-muted-text">{triggerLabel(sw.trigger)}</span>
            <IconButton
              label={t("midi.switch.removeAriaLabel", { number: String(i + 1) })}
              icon={<Trash2 size={18} aria-hidden="true" />}
              onClick={() => onOp({ op: "switch_remove", id: sw.id })}
            />
          </div>
          {PRESSES.map((p) => select(sw, p))}
          {!sw.releases && (
            <p className="settings-muted-text">
              {t("midi.switch.noReleaseNote")}
            </p>
          )}
        </section>
      ))}

      <Button
        variant={live.learning ? "primary" : "secondary"}
        block
        aria-pressed={live.learning}
        onClick={() => onOp({ op: "learn", on: !live.learning })}
      >
        {live.learning ? t("midi.learn.waitingLabel") : t("midi.learn.addLabel")}
      </Button>
    </div>
  );
}

function ActionOptions({ actions }: { actions: { action: SwitchAction; label: string }[] }) {
  return actions.map(({ action, label }) => (
    <option key={label + JSON.stringify(action)} value={JSON.stringify(action)}>
      {label}
    </option>
  ));
}
