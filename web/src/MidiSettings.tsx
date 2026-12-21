import {
  Alert,
  Button,
  Chip,
  IconButton,
  ListItem,
  ListSection,
  Segmented,
  SelectField,
  Stack,
  Toggle,
} from "@nuage/ui";
import { Plus, Radio, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type {
  Catalog,
  Connection,
  LiveState,
  MidiAction,
  MidiStatus,
  PatchSummary,
} from "./api";
import { getGearDisplayName } from "./gearLooks";
import { useT } from "./i18n/t";
import { formatMidiAction, formatMidiTrigger } from "./liveColors";

interface Props {
  live: LiveState | null;
  midi: MidiStatus | null;
  catalog: Catalog;
  initialPatchId?: string;
  onSend: (cmd: Parameters<Connection["send"]>[0]) => void;
}

function encodeAction(a: MidiAction | null | undefined): string {
  if (!a) return "inherit";
  switch (a.t) {
    case "select_scene":
      return `select_scene:${a.scene_id}`;
    case "toggle_bypass":
      return `toggle_bypass:${a.node_id}`;
    default:
      return a.t;
  }
}

function decodeAction(val: string): MidiAction | null {
  if (val === "inherit") return null;
  if (val.startsWith("select_scene:")) {
    return { t: "select_scene", scene_id: val.slice("select_scene:".length) };
  }
  if (val.startsWith("toggle_bypass:")) {
    return { t: "toggle_bypass", node_id: val.slice("toggle_bypass:".length) };
  }
  switch (val) {
    case "prev_scene":
    case "next_scene":
    case "prev_song":
    case "next_song":
    case "boost_toggle":
    case "tap_tempo":
      return { t: val };
    default:
      return { t: "none" };
  }
}

export function MidiSettings({ live, midi, catalog, initialPatchId, onSend }: Props) {
  const t = useT();
  const [scope, setScope] = useState<"global" | "patch">(initialPatchId ? "patch" : "global");
  const [patchId, setPatchId] = useState<string>(
    initialPatchId ?? live?.position.patch_id ?? live?.patches[0]?.id ?? "",
  );

  const learningRef = useRef(false);
  learningRef.current = Boolean(midi?.learning);

  useEffect(() => {
    if (initialPatchId) {
      setScope("patch");
      setPatchId(initialPatchId);
    }
  }, [initialPatchId]);

  useEffect(() => {
    return () => {
      if (learningRef.current) {
        onSend({ t: "midi_learn", on: false });
      }
    };
  }, [onSend]);

  const targetPatch: PatchSummary | undefined =
    live?.patches.find((p) => p.id === patchId) ?? live?.patches[0];

  const productName = (kind: string) => {
    const p = catalog.products.find((x) => x.id === kind);
    return p ? getGearDisplayName(p) : kind;
  };

  const renderActionOptions = (isPatchScope: boolean, globalAction?: MidiAction) => (
    <>
      {isPatchScope && (
        <option value="inherit">
          {t("midiSettings.action.inheritOptionLabel", {
            action: formatMidiAction(globalAction, t, targetPatch),
          })}
        </option>
      )}
      <option value="none">{t("midi.action.noneLabel")}</option>
      <option value="prev_scene">{t("midi.action.prevSceneLabel")}</option>
      <option value="next_scene">{t("midi.action.nextSceneLabel")}</option>
      <option value="prev_song">{t("midi.action.prevSongLabel")}</option>
      <option value="next_song">{t("midi.action.nextSongLabel")}</option>
      <option value="boost_toggle">{t("midiSettings.action.boostOptionLabel")}</option>
      <option value="tap_tempo">{t("midi.action.tapTempoLabel")}</option>
      {isPatchScope && targetPatch && (
        <>
          <optgroup label={t("midiSettings.action.sceneGroupLabel")}>
            {targetPatch.scenes.map((sc) => (
              <option key={sc.id} value={`select_scene:${sc.id}`}>
                {t("midi.action.selectSceneLabel", { name: sc.name })}
              </option>
            ))}
          </optgroup>
          <optgroup label={t("midiSettings.action.bypassGroupLabel")}>
            {targetPatch.nodes
              .filter((n) => n.kind !== "switcher" && n.kind !== "output")
              .map((n) => (
                <option key={n.id} value={`toggle_bypass:${n.id}`}>
                  {t("midiSettings.action.toggleBypassOptionLabel", {
                    name: productName(n.kind),
                    id: n.id,
                  })}
                </option>
              ))}
          </optgroup>
        </>
      )}
    </>
  );

  return (
    <div className="settings-stack">
      {midi && !midi.available && midi.unavailable_reason && (
        <Alert tone="warn">{midi.unavailable_reason}</Alert>
      )}

      <ListSection
        title={t("midiSettings.devices.title")}
        footer={
          midi?.last_event
            ? t("midiSettings.devices.lastEventNote", { summary: midi.last_event.summary })
            : t("midiSettings.devices.note")
        }
      >
        {!midi || midi.devices.length === 0 ? (
          <ListItem
            title={t("midiSettings.devices.emptyTitle")}
            subtitle={live?.demo_mode ? t("midiSettings.devices.demoSubtitle") : undefined}
          />
        ) : (
          midi.devices.map((d) => (
            <ListItem
              key={d.id}
              title={d.name}
              end={
                <Chip tone={d.connected ? "success" : "neutral"}>
                  {d.connected
                    ? t("midiSettings.devices.connectedChipLabel")
                    : t("midiSettings.devices.standbyChipLabel")}
                </Chip>
              }
            />
          ))
        )}
      </ListSection>

      {live && (
        <Stack gap="md">
          <div className="midi-scope-bar">
            <Segmented
              label={t("midiSettings.scope.label")}
              value={scope}
              onChange={(v) => setScope(v)}
              options={[
                { value: "global", label: t("midiSettings.scope.globalLabel") },
                { value: "patch", label: t("midiSettings.scope.patchLabel") },
              ]}
            />
            {scope === "patch" && live.patches.length > 0 && (
              <SelectField
                inline
                label={t("midiSettings.scope.targetPatchLabel")}
                value={targetPatch?.id ?? ""}
                onChange={(e) => setPatchId(e.target.value)}
              >
                {live.patches.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </SelectField>
            )}
          </div>

          {midi?.learning && (
            <Alert tone="accent">
              <div className="midi-learn-banner">
                <span>
                  {midi.learning_target
                    ? t("midiSettings.learn.relearnHintText")
                    : t("midiSettings.learn.addHintText")}
                </span>
                <Button
                  variant="secondary"
                  onClick={() => onSend({ t: "midi_learn", on: false })}
                >
                  {t("common.action.cancel")}
                </Button>
              </div>
            </Alert>
          )}

          {live.midi_switches.map((sw) => {
            const ov = targetPatch?.midi_overrides[sw.id];
            const isPatchScope = scope === "patch" && Boolean(targetPatch);
            const shortVal = isPatchScope ? encodeAction(ov?.short) : encodeAction(sw.short);
            const longVal = isPatchScope ? encodeAction(ov?.long) : encodeAction(sw.long);
            const isLearningThis = midi?.learning && midi.learning_target === sw.id;

            return (
              <ListSection
                key={sw.id}
                title={
                  <div className="midi-switch-head">
                    <span>{sw.label}</span>
                    <Chip tone="neutral">{formatMidiTrigger(sw.trigger, t)}</Chip>
                    <div className="midi-switch-head-actions">
                      <Button
                        variant="secondary"
                        onClick={() =>
                          onSend({
                            t: "midi_learn",
                            on: !isLearningThis,
                            target_switch_id: sw.id,
                          })
                        }
                      >
                        <Radio size={13} aria-hidden="true" />
                        <span>
                          {isLearningThis
                            ? t("midiSettings.switch.learningLabel")
                            : t("midiSettings.switch.learnLabel")}
                        </span>
                      </Button>
                      <IconButton
                        label={t("midiSettings.switch.deleteAriaLabel", { label: sw.label })}
                        icon={<Trash2 size={15} aria-hidden="true" />}
                        onClick={() => onSend({ t: "remove_midi_switch", id: sw.id })}
                      />
                    </div>
                  </div>
                }
              >
                <div className="midi-switch-fields">
                  <SelectField
                    inline
                    label={t("midiSettings.switch.shortLabel")}
                    value={shortVal}
                    onChange={(e) => {
                      const act = decodeAction(e.target.value);
                      if (isPatchScope && targetPatch) {
                        onSend({
                          t: "set_patch_midi_override",
                          patch_id: targetPatch.id,
                          switch_id: sw.id,
                          short: act,
                          long: ov?.long ?? null,
                        });
                      } else if (act) {
                        onSend({ t: "update_midi_switch", id: sw.id, short: act });
                      }
                    }}
                  >
                    {renderActionOptions(isPatchScope, sw.short)}
                  </SelectField>
                  {sw.momentary === false ? (
                    <div className="midi-momentary-note">
                      {t("midiSettings.switch.momentaryDisabledNote")}
                    </div>
                  ) : (
                    <SelectField
                      inline
                      label={t("midiSettings.switch.longLabel")}
                      value={longVal}
                      onChange={(e) => {
                        const act = decodeAction(e.target.value);
                        if (isPatchScope && targetPatch) {
                          onSend({
                            t: "set_patch_midi_override",
                            patch_id: targetPatch.id,
                            switch_id: sw.id,
                            short: ov?.short ?? null,
                            long: act,
                          });
                        } else if (act) {
                          onSend({ t: "update_midi_switch", id: sw.id, long: act });
                        }
                      }}
                    >
                      {renderActionOptions(isPatchScope, sw.long)}
                    </SelectField>
                  )}
                  {!isPatchScope && (
                    <div className="midi-momentary-row">
                      <Toggle
                        label={t("midiSettings.switch.momentaryToggleLabel")}
                        checked={sw.momentary !== false}
                        onChange={(checked) =>
                          onSend({ t: "update_midi_switch", id: sw.id, momentary: checked })
                        }
                      />
                    </div>
                  )}
                </div>
              </ListSection>
            );
          })}

          <div className="midi-add-row">
            <Button
              variant="secondary"
              onClick={() => onSend({ t: "midi_learn", on: true, target_switch_id: null })}
            >
              <Plus size={16} aria-hidden="true" />
              <span>{t("midiSettings.addSwitchLabel")}</span>
            </Button>
          </div>
        </Stack>
      )}
    </div>
  );
}
