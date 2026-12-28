import { Alert, Button, Segmented } from "@nuage/ui";
import { Check } from "lucide-react";
import type { ReactNode } from "react";
import type { GraphNode, Live, LiveOp, ParamSpec, Preset, ServerState } from "../api";
import { useT } from "../i18n/t";
import { LooperAssignSection } from "../LooperAssignSection";
import { presetMatches } from "../params";

interface EffectSectionProps {
  node: GraphNode;
  state: ServerState;
  paramValues: Record<string, number>;
  specMap: Record<string, ParamSpec>;
  variants: string[];
  selectedVariant: number;
  normalParams: ParamSpec[];
  normalPresets: Preset[];
  switchParams: ParamSpec[];
  valOf: (p: ParamSpec) => number;
  renderKnob: (p: ParamSpec) => ReactNode;
  onChangeParam: (nodeId: string, paramId: string, v: number) => void;
  onApplyPreset: (nodeId: string, values: Record<string, number>) => void;
  live?: Live;
  onLiveOp?: (op: LiveOp) => void;
}

/** エフェクトノードのつまみ・モデル一覧・通常プリセット・スイッチ・ルーパー割り当て */
export function EffectSection({
  node,
  state,
  paramValues,
  specMap,
  variants,
  selectedVariant,
  normalParams,
  normalPresets,
  switchParams,
  valOf,
  renderKnob,
  onChangeParam,
  onApplyPreset,
  live,
  onLiveOp,
}: EffectSectionProps) {
  const t = useT();

  return (
    <>
      {!node.missing && (
        <>
          {node.dsp_error && (
            <Alert tone="warn">{node.dsp_error}</Alert>
          )}

          {variants.length > 0 && (
            <section className="inspector-section">
              <div className="section-caption">
                {t("inspector.effect.modelsTitle", { count: String(variants.length) })}
              </div>
              <div
                className="nam-variant-list nui-scroll"
                role="listbox"
                aria-label={t("inspector.effect.modelsAriaLabel")}
              >
                {variants.map((label, idx) => {
                  const selected = idx === selectedVariant;
                  return (
                    <button
                      key={`${idx}:${label}`}
                      type="button"
                      role="option"
                      aria-selected={selected}
                      className={`nam-variant-item nui-pressable ${selected ? "selected" : ""}`}
                      onClick={() => onChangeParam(node.id, "variant", idx)}
                    >
                      <span className="nam-variant-name">{label}</span>
                      {selected && (
                        <Check size={16} aria-hidden="true" className="nam-variant-check" />
                      )}
                    </button>
                  );
                })}
              </div>
            </section>
          )}

          {normalParams.length > 0 && (
            <section className="inspector-section">
              <div className="knobs-grid">{normalParams.map(renderKnob)}</div>
            </section>
          )}

          {normalPresets.length > 0 && (
            <section className="inspector-section">
              <div className="section-caption">{t("inspector.effect.presetsTitle")}</div>
              <div className="inspector-chips">
                {normalPresets.map((preset) => (
                  <Button
                    key={preset.label}
                    size="sm"
                    variant={
                      presetMatches(preset, { ...node.params, ...paramValues }, specMap)
                        ? "primary"
                        : "secondary"
                    }
                    onClick={() => onApplyPreset(node.id, preset.values)}
                  >
                    {preset.label}
                  </Button>
                ))}
              </div>
            </section>
          )}

          {switchParams.length > 0 && (
            <section className="inspector-section switch-grid">
              {switchParams.map((p) => {
                const on = valOf(p) >= 0.5;
                if (p.ends) {
                  return (
                    <Segmented
                      key={p.id}
                      className="switch-ends"
                      label={p.label}
                      options={p.ends.map((label, i) => ({ value: String(i), label }))}
                      value={on ? "1" : "0"}
                      onChange={(v) => onChangeParam(node.id, p.id, Number(v))}
                    />
                  );
                }
                return (
                  <button
                    key={p.id}
                    type="button"
                    className={`footswitch nui-pressable ${on ? "on" : "off"}`}
                    onClick={() => onChangeParam(node.id, p.id, on ? 0 : 1)}
                  >
                    <span className={`led ${on ? "lit" : ""}`} />
                    {p.label}
                  </button>
                );
              })}
            </section>
          )}
        </>
      )}

      {node.kind === "looper" && live && onLiveOp && (
        <>
          {!live.looper_mode && (
            <section className="inspector-section">
              <Button
                variant="primary"
                block
                onClick={() => onLiveOp({ op: "looper_mode", on: true })}
              >
                {t("looper.mode.enterLabel")}
              </Button>
            </section>
          )}
          <LooperAssignSection live={live} catalog={state.catalog} onOp={onLiveOp} />
        </>
      )}
    </>
  );
}
