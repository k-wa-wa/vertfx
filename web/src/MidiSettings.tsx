import { Alert, Button, Chip, IconButton, ListItem, ListSection, SelectField } from "@nuage/ui";
import { Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Catalog, FootSwitch, Live, LiveOp, Press, SwitchAction, Trigger } from "./api";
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
const PRESSES: { id: Press; label: string }[] = [
  { id: "short", label: "短押し" },
  { id: "long", label: "長押し" },
];

/** 機器の一覧に添える短い状態 */
export function summarizeMidi(live: Live): string {
  if (live.midi.unavailable_reason) return "利用不可";
  const on = live.midi.devices.filter((d) => d.connected);
  return on.length > 0 ? on.map((d) => d.name).join("、") : "未接続";
}

/** MIDI の機器と、足元スイッチの割り当て */
export function MidiSettings({ live, catalog, signal, onOp }: Props) {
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
        label={PRESSES.find((p) => p.id === press)?.label}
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
        {patch && <option value="">共通のまま（{actionLabel(sw[press], patch, catalog)}）</option>}
        <ActionOptions actions={COMMON_ACTIONS} />
        {patch && (
          <>
            <optgroup label="シーンへ">
              <ActionOptions
                actions={patch.scenes.map((s) => ({
                  action: { do: "scene", scene: s.id },
                  label: s.name,
                }))}
              />
            </optgroup>
            <optgroup label="機材の ON/OFF">
              <ActionOptions
                actions={patch.nodes.flatMap((n) =>
                  n.kind === "switcher"
                    ? Array.from({ length: LOOPS }, (_, i) => ({
                        action: { do: "node" as const, node: n.id, param: `loop${i + 1}` },
                        label: `スイッチャーのループ ${i + 1}`,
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
        title="機器"
        footer="USB か MIDI 端子につなぐと自動で見つかる。抜けても、挿し直せば戻る。"
      >
        {live.midi.devices.map((d) => (
          <ListItem
            key={d.name}
            title={d.name}
            subtitle={d.error}
            end={
              <Chip tone={d.connected ? "success" : "warn"}>{d.connected ? "接続中" : "未接続"}</Chip>
            }
          />
        ))}
        {live.midi.devices.length === 0 && <ListItem title="機器が見つからない" />}
        <ListItem
          title="最後に届いた信号"
          end={signal ? `${triggerLabel(signal.trigger)} · ${signal.value}` : "—"}
        />
      </ListSection>

      <SelectField
        label="割り当ての範囲"
        value={patch ? patch.id : COMMON}
        onChange={(e) => setScope(e.target.value)}
      >
        <option value={COMMON}>全パッチ共通</option>
        {live.patches.map((p) => (
          <option key={p.id} value={p.id}>
            「{p.name}」だけ
          </option>
        ))}
      </SelectField>
      <p className="settings-muted-text">
        {patch
          ? "このパッチを開いている間だけ、共通の割り当てを置き換える。"
          : "シーンと機材は、パッチごとの割り当てで選べる。"}
      </p>

      {live.switches.map((sw, i) => (
        <section key={sw.id} className="midi-switch" aria-label={`スイッチ ${i + 1}`}>
          <div className="midi-switch-head">
            <span className="midi-switch-title">スイッチ {i + 1}</span>
            <span className="settings-muted-text">{triggerLabel(sw.trigger)}</span>
            <IconButton
              label={`スイッチ ${i + 1} を削除`}
              icon={<Trash2 size={18} aria-hidden="true" />}
              onClick={() => onOp({ op: "switch_remove", id: sw.id })}
            />
          </div>
          {PRESSES.map((p) => select(sw, p.id))}
          {!sw.releases && (
            <p className="settings-muted-text">
              離した信号が届いていないので、長押しは効かない。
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
        {live.learning ? "足したいスイッチを踏む…（押すと取消）" : "スイッチを追加"}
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
