import { t } from "./i18n/t";
import { Button, ListItem, ListSection, SelectField } from "@nuage/ui";
import { useEffect, useRef, useState } from "react";
import type { Binding, Catalog, Command, Edit, Graph, Live, MidiAction } from "./api";
import { getGearDisplayName } from "./gearLooks";

export interface LiveProps {
  live: Live;
  graph: Graph;
  catalog: Catalog;
  send: (cmd: Command) => void;
  edit: (e: Edit) => void;
}

const actions = {
  none: t("live.noneLabel"),
  prev_scene: t("live.prevSceneLabel"),
  next_scene: t("live.nextSceneLabel"),
  prev_song: t("live.prevSongLabel"),
  next_song: t("live.nextSongLabel"),
  boost: t("live.boostLabel"),
  tap: t("live.tapLabel"),
};

function override(live: Live, b: Binding) {
  return live.overrides.find((o) => o.key.kind === b.key.kind && o.key.number === b.key.number);
}

function label(a: MidiAction, { live, graph, catalog }: LiveProps) {
  if (typeof a === "string") return actions[a];
  if ("scene" in a)
    return t("live.jumpLabel", {
      name:
        live.patches.find((p) => p.id === live.position.patch)?.scenes.find((s) => s.id === a.scene)
          ?.name ?? t("live.unknownText"),
    });
  const node = graph.nodes.find((n) => n.id === a.toggle);
  const product = catalog.products.find((p) => p.id === node?.kind);
  return t("live.toggleLabel", {
    name: product ? getGearDisplayName(product) : (node?.kind ?? t("live.unknownText")),
    id: a.toggle,
  });
}

export function Footswitches({ props, initial = false }: { props: LiveProps; initial?: boolean }) {
  const [open, setOpen] = useState(initial);
  const { live, send } = props;
  if (!live.demo) return null;
  return (
    <div className="demo-switches" data-open={open}>
      {open &&
        [20, 21, 22, 23].map((number, i) => {
          const b = live.bindings.find((b) => b.key.kind === "cc" && b.key.number === number);
          const actual = b && (override(live, b) ?? b);
          const signal = (down: boolean) => send({ t: "foot", number, down });
          return (
            <button
              className="demo-foot nui-pressable"
              key={number}
              aria-label={t("live.switchAriaLabel", { number: String(i + 1) })}
              onContextMenu={(e) => e.preventDefault()}
              onPointerDown={(e) => {
                if (e.button !== 0) return;
                e.currentTarget.setPointerCapture(e.pointerId);
                signal(true);
              }}
              onLostPointerCapture={() => signal(false)}
              onKeyDown={(e) => {
                if (!e.repeat && (e.key === " " || e.key === "Enter")) signal(true);
              }}
              onKeyUp={(e) => {
                if (e.key === " " || e.key === "Enter") signal(false);
              }}
            >
              <b>{i + 1}</b>
              <span>{actual ? label(actual.short, props) : t("live.unknownText")}</span>
              <small>
                {actual && !actual.short_only && actual.long !== "none"
                  ? t("live.holdLabel", { action: label(actual.long, props) })
                  : t("live.ccLabel", { number: String(number) })}
              </small>
            </button>
          );
        })}
      <Button size="sm" variant="secondary" onClick={() => setOpen(!open)} aria-expanded={open}>
        {open ? t("live.hideLabel") : t("live.feetLabel")}
      </Button>
    </div>
  );
}

export function MidiSettings(props: LiveProps) {
  const { live, graph, edit } = props;
  const patch = live.patches.find((p) => p.id === live.position.patch)!;
  const cancelLearn = useRef<(() => void) | null>(null);
  useEffect(() => () => cancelLearn.current?.(), []);
  const learn = () => {
    cancelLearn.current = live.learning ? null : () => edit({ op: "learn", on: false });
    edit({ op: "learn", on: !live.learning });
  };
  const [local, setLocal] = useState(false);
  const choices: MidiAction[] = Object.keys(actions) as MidiAction[];
  if (local) {
    choices.push(
      ...patch.scenes.map((s) => ({ scene: s.id })),
      ...graph.nodes
        .filter((n) => !["input", "output", "switcher"].includes(n.kind) && !n.missing)
        .map((n) => ({ toggle: n.id })),
    );
  }
  return (
    <div className="settings-stack midi-settings">
      <ListSection title={t("live.inputTitle")} footer={t("live.inputHintNote")}>
        {live.devices.length ? (
          live.devices.map((d, i) => <ListItem key={i} title={d} />)
        ) : (
          <ListItem title={t("live.waitingText")} />
        )}
      </ListSection>
      <SelectField
        label={t("live.assignLabel")}
        value={local ? "patch" : "global"}
        onChange={(e) => setLocal(e.target.value === "patch")}
      >
        <option value="global">{t("live.globalLabel")}</option>
        <option value="patch">{t("live.localLabel", { name: patch.name })}</option>
      </SelectField>
      <Button variant="secondary" onClick={learn}>
        {live.learning ? t("live.learningLabel") : t("live.learnLabel")}
      </Button>
      {live.demo && <Footswitches props={props} />}
      {live.bindings.map((base, i) => {
        const { key } = base;
        const custom = override(live, base);
        const current = local && custom ? custom : base;
        const change = (changes: Partial<Binding>) =>
          edit({ op: "bind", local, binding: { ...current, ...changes } });
        const field = (side: "short" | "long") => (
          <SelectField
            label={side === "short" ? t("live.shortLabel") : t("live.longLabel")}
            value={JSON.stringify(current[side])}
            onChange={(e) => change({ [side]: JSON.parse(e.target.value) })}
          >
            {choices.map((a) => (
              <option key={JSON.stringify(a)} value={JSON.stringify(a)}>
                {label(a, props)}
              </option>
            ))}
          </SelectField>
        );
        return (
          <ListSection
            key={key.kind + key.number}
            title={
              i +
              1 +
              "　" +
              key.kind.toUpperCase() +
              " " +
              key.number +
              (custom ? "　" + t("live.overrideText", { name: patch.name }) : "")
            }
          >
            <div className="live-fields">
              {field("short")}
              {!current.short_only && field("long")}
              {key.kind !== "pc" && (
                <label>
                  <input
                    type="checkbox"
                    checked={current.short_only}
                    onChange={(e) => change({ short_only: e.target.checked })}
                  />{" "}
                  {t("live.shortOnlyLabel")}
                </label>
              )}
              {(!local || custom) && (
                <Button variant="ghost" size="sm" onClick={() => edit({ op: "unbind", local, key })}>
                  {local ? t("live.restoreLabel") : t("live.deleteSwitchLabel")}
                </Button>
              )}
            </div>
          </ListSection>
        );
      })}
    </div>
  );
}
