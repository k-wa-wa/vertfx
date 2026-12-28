import { Alert, Button, Chip, IconButton, Modal, Segmented, SelectField } from "@nuage/ui";
import { Check, Power, Trash2, X } from "lucide-react";
import { useMemo, useState } from "react";
import type { DeviceInfo, GraphNode, Live, LiveOp, ParamSpec, Product, ServerState, Status } from "./api";
import type { PlayerStats } from "./audio";
import { getGearDisplayName } from "./gearLooks";
import { useT } from "./i18n/t";
import { Knob } from "./Knob";
import { LooperAssignSection } from "./LooperAssignSection";
import {
  fmtParamValue,
  formatInputPort,
  formatOutputPort,
  fromNorm,
  parsePort,
  partitionPresets,
  presetMatches,
  toNorm,
} from "./params";
import { countModifiedParts, getSchematic } from "./schematics";
import { SeekBar } from "./SeekBar";

const BUFFERS = [80, 150, 300, 600];

interface Props {
  node: GraphNode;
  product?: Product;
  state: ServerState;
  status: Status | null;
  paramValues: Record<string, number>;
  listeningOutId: string | null;
  bufferMs: number;
  stats: PlayerStats | null;
  /** 計測表示。真のときだけ再生バッファと入力の不足を出す */
  debug: boolean;
  onClose: () => void;
  onChangeParam: (nodeId: string, paramId: string, v: number) => void;
  onDraggingParam: (nodeId: string, paramId: string, dragging: boolean) => void;
  onApplyPreset: (nodeId: string, values: Record<string, number>) => void;
  onToggleBypass: (nodeId: string, bypass: boolean) => void;
  onRemoveNode: (nodeId: string) => void;
  onSelectPort: (nodeId: string, port: string) => void;
  onSelectSample: (nodeId: string, sampleId: number) => void;
  onSeek: (nodeId: string, pos: number) => void;
  onListenOutput: (nodeId: string) => void;
  onChangeBufferMs: (ms: number) => void;
  onOpenMod: (nodeId: string) => void;
  /** つまみの変更が入るシーン。シーンが 1 つだけなら渡さない */
  sceneName?: string;
  onSpreadScene: (nodeId: string) => void;
  /** ルーパー面板で足元の操作・モード切り替えを行うときに渡す */
  live?: Live;
  onLiveOp?: (op: LiveOp) => void;
}

/** 入出力のポートの選択欄。既定（WAV・ブラウザ）と、インターフェースごとのチャンネルを並べる */
function PortSelect({
  kind,
  port,
  devices,
  onChange,
}: {
  kind: "input" | "output";
  port: string;
  devices: DeviceInfo[];
  onChange: (port: string) => void;
}) {
  const t = useT();
  const isIn = kind === "input";
  const usable = devices.filter((d) => (isIn ? d.inputs : d.outputs) > 0);
  const known =
    port === (isIn ? "wav" : "browser") ||
    usable.some((d) => {
      const p = parsePort(port);
      return p !== null && p.dev === d.id && p.ch <= (isIn ? d.inputs : d.outputs);
    });
  return (
    <SelectField
      label={t(isIn ? "inspector.port.inputLabel" : "inspector.port.outputLabel")}
      value={port}
      onChange={(e) => onChange(e.target.value)}
    >
      <option value={isIn ? "wav" : "browser"}>
        {t(isIn ? "inspector.port.wavOptionLabel" : "common.browser")}
      </option>
      {usable.map((d) => (
        <optgroup key={d.id} label={d.label}>
          {Array.from({ length: isIn ? d.inputs : d.outputs }, (_, i) => i + 1).map((ch) => (
            <option key={ch} value={`ch:${ch}@${d.id}`}>
              {t(
                isIn
                  ? "common.port.interfaceInText"
                  : "common.port.interfaceOutText",
                { device: d.label, channel: String(ch) },
              )}
            </option>
          ))}
        </optgroup>
      ))}
      {!known && (
        <option value={port} disabled>
          {t("inspector.port.unavailableOptionLabel", {
            portLabel: isIn
              ? formatInputPort(port, undefined, devices)
              : formatOutputPort(port, devices),
          })}
        </option>
      )}
      {usable.length === 0 && (
        <option value="" disabled>
          {t("inspector.port.noInterfaceOptionLabel")}
        </option>
      )}
    </SelectField>
  );
}

export function InspectorPanel({
  node,
  product,
  state,
  status,
  paramValues,
  listeningOutId,
  bufferMs,
  stats,
  debug,
  onClose,
  onChangeParam,
  onDraggingParam,
  onApplyPreset,
  onToggleBypass,
  onRemoveNode,
  onSelectPort,
  onSelectSample,
  onSeek,
  onListenOutput,
  onChangeBufferMs,
  onOpenMod,
  sceneName,
  onSpreadScene,
  live,
  onLiveOp,
}: Props) {
  const t = useT();
  const [spread, setSpread] = useState(false);
  const isInput = node.kind === "input";
  const isOutput = node.kind === "output";
  const isEffect = !isInput && !isOutput;

  const specMap = useMemo(() => {
    const m: Record<string, ParamSpec> = {};
    for (const p of product?.params ?? []) m[p.id] = p;
    return m;
  }, [product]);

  const valOf = (p: ParamSpec) => paramValues[p.id] ?? node.params[p.id] ?? p.default;

  const variants = product?.variants ?? [];
  const selectedVariant =
    variants.length > 0
      ? Math.max(
          0,
          Math.min(
            variants.length - 1,
            Math.round(paramValues.variant ?? node.params.variant ?? 0),
          ),
        )
      : 0;

  const normalParams = (product?.params ?? []).filter(
    (p) => !p.advanced && p.display !== "switch",
  );
  // ON / OFF の切り替え（スイッチャーのループ）は、つまみでなくボタンで出す
  const switchParams = (product?.params ?? []).filter((p) => p.display === "switch");
  // スイッチャーは箱ごとの ON / OFF を持たない。入出力の OFF は無音（WAV はその位置で止まる）。
  // ブラウザ出力の ON / OFF は、この端末で聴くかどうかである
  const hasPower = node.kind !== "switcher" && node.kind !== "looper" && !node.missing;
  const hasSchematic = !node.missing && Boolean(product && getSchematic(product.id));
  const { normalPresets } = useMemo(
    () => partitionPresets(product?.presets, specMap),
    [product?.presets, specMap],
  );
  const modCount = useMemo(
    () => countModifiedParts(product, { ...node.params, ...paramValues }),
    [product, node.params, paramValues],
  );

  const renderKnob = (p: ParamSpec) => {
    const cur = valOf(p);
    return (
      <Knob
        key={p.id}
        label={p.label}
        value={toNorm(p, cur)}
        defaultValue={toNorm(p, p.default)}
        display={fmtParamValue(p, cur)}
        onChange={(n) => onChangeParam(node.id, p.id, fromNorm(p, n))}
        onDragging={(d) => onDraggingParam(node.id, p.id, d)}
      />
    );
  };

  const meter = status?.node_meters?.[node.id];
  const noInterface = state.interface === "none";
  const underruns = status?.input_underruns ?? 0;
  const ampFailures = status?.amp_failures ?? 0;
  const outputWarnings: string[] = [];
  if (meter?.limiter_db !== undefined && meter.limiter_db < -0.1) {
    outputWarnings.push(
      t("inspector.output.limiterWarningText", { db: meter.limiter_db.toFixed(1) }),
    );
  }
  if (ampFailures > 0) {
    outputWarnings.push(
      t("inspector.output.ampFailuresWarningText", { count: String(ampFailures) }),
    );
  }
  const isWav = node.port === "wav";
  const isBrowserOut = node.port === "browser";
  const listeningThis = listeningOutId === node.id;
  const listenToggles = isOutput && isBrowserOut;
  const powerOn = listenToggles ? listeningThis : !node.bypass;

  const sample = state.samples.find((s) => s.name === node.sample);
  const position = meter?.position ?? 0;

  const devPort = parsePort(node.port);
  // 選んだインターフェースを開けていない（見つからない・開けない）
  const devUnavailable = devPort !== null && devPort.dev !== state.interface;

  const title = product
    ? getGearDisplayName(product)
    : isInput
      ? t("common.node.inputTitle")
      : isOutput
        ? t("common.node.outputTitle")
        : node.kind;
  // 説明文はどの機材にも必ず出す（カタログの subtitle は空にできない）
  const subtitle =
    node.missing || !product
      ? t("inspector.missingProductSubtitle")
      : title !== product.name
        ? `${product.subtitle} · ${product.name}`
        : product.subtitle;

  return (
    <aside
      className="inspector"
      aria-label={t("inspector.panelAriaLabel", { title })}
      onClick={(e) => e.stopPropagation()}
    >
      <div className="inspector-head">
        {hasPower && (
          <button
            type="button"
            className={`inspector-power nui-pressable ${powerOn ? "on" : ""}`}
            aria-label={t("inspector.powerAriaLabel", { title })}
            aria-pressed={powerOn}
            title={
              listenToggles
                ? powerOn
                  ? t("common.powerState.listening")
                  : t("common.powerState.off")
                : node.bypass
                  ? isEffect
                    ? t("common.powerState.bypass")
                    : t("common.powerState.off")
                  : t("common.powerState.on")
            }
            onClick={() =>
              listenToggles ? onListenOutput(node.id) : onToggleBypass(node.id, !node.bypass)
            }
          >
            <span className="inspector-power-face">
              <Power size={20} strokeWidth={2.5} aria-hidden="true" />
            </span>
          </button>
        )}
        <div className="inspector-title-group">
          <div className="inspector-title">
            {title}
          </div>
          <div className="inspector-subtitle">{subtitle}</div>
        </div>
        <IconButton
          label={t("inspector.closeAriaLabel")}
          icon={<X size={18} aria-hidden="true" />}
          onClick={onClose}
        />
      </div>

      <div key={node.id} className="inspector-body nui-scroll">
        {node.missing && (
          <Alert tone="warn">{t("inspector.missingEffectNote")}</Alert>
        )}

        {/* 入力ノード固有の操作 */}
        {isInput && (
          <>
            <section className="inspector-section">
              <PortSelect
                kind="input"
                port={node.port}
                devices={state.devices}
                onChange={(port) => onSelectPort(node.id, port)}
              />

              {devUnavailable && (
                <p className="note">
                  {state.interface_error
                    ? t("inspector.port.unavailableWithReasonNote", {
                        reason: state.interface_error,
                      })
                    : t("inspector.port.unavailableNote")}
                </p>
              )}
              {!isWav && debug && !noInterface && underruns > 0 && (
                <div className="meters">
                  {t("inspector.input.underrunsText", { count: String(underruns) })}
                </div>
              )}
            </section>

            <section className="inspector-section">
              {isWav && (
                <div className="wav-controls">
                  <SelectField
                    inline
                    label={t("inspector.input.sampleLabel")}
                    value={sample ? String(sample.id) : ""}
                    onChange={(e) => onSelectSample(node.id, Number(e.target.value))}
                  >
                    {!sample && (
                      <option value="" disabled>
                        {t("inspector.input.samplePlaceholder")}
                      </option>
                    )}
                    {state.samples.map((s) => (
                      <option key={s.id} value={String(s.id)}>
                        {t("inspector.input.sampleOptionLabel", {
                          name: s.name,
                          duration: s.duration.toFixed(1),
                        })}
                      </option>
                    ))}
                  </SelectField>

                  {sample && sample.duration > 0 && (
                    <SeekBar
                      position={position}
                      duration={sample.duration}
                      onSeek={(pos) => onSeek(node.id, pos)}
                    />
                  )}
                </div>
              )}

              {normalParams.length > 0 && (
                <div className="knobs-grid">{normalParams.map(renderKnob)}</div>
              )}

              {isWav && sample && sample.duration > 0 && (
                <details className="original">
                  <summary>{t("inspector.input.originalWavLabel")}</summary>
                  <audio controls preload="none" src={`/api/samples/${sample.id}/original`} />
                </details>
              )}
            </section>
          </>
        )}

        {/* 出力ノード固有の操作 */}
        {isOutput && (
          <>
            <section className="inspector-section">
              <PortSelect
                kind="output"
                port={node.port}
                devices={state.devices}
                onChange={(port) => onSelectPort(node.id, port)}
              />

              {devUnavailable && (
                <p className="note">
                  {state.interface_error
                    ? t("inspector.port.unavailableWithReasonNote", {
                        reason: state.interface_error,
                      })
                    : t("inspector.port.unavailableNote")}
                </p>
              )}
            </section>

            <section className="inspector-section">
              {isBrowserOut && (
                <div className="browser-audio-box">
                  <SelectField
                    inline
                    label={t("inspector.output.bufferLabel")}
                    value={String(bufferMs)}
                    onChange={(e) => onChangeBufferMs(Number(e.target.value))}
                  >
                    {BUFFERS.map((b) => (
                      <option key={b} value={b}>
                        {t("common.unit.ms", { value: String(b) })}
                      </option>
                    ))}
                  </SelectField>
                  {debug && listeningThis && stats && (
                    <div className="meters">
                      {t(
                        stats.buffering
                          ? "inspector.output.bufferStatsBufferingText"
                          : "inspector.output.bufferStatsText",
                        {
                          bufferMs: stats.bufferMs.toFixed(0),
                          underruns: String(stats.underruns),
                        },
                      )}
                    </div>
                  )}
                </div>
              )}

              {normalParams.length > 0 && (
                <div className="knobs-grid">{normalParams.map(renderKnob)}</div>
              )}

              {outputWarnings.length > 0 && (
                <div className="meters">{outputWarnings.join(" · ")}</div>
              )}
            </section>
          </>
        )}

        {/* エフェクトノードのつまみ・通常プリセット・スイッチ */}
        {isEffect && (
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
          </>
        )}

        {isEffect && node.kind === "looper" && live && onLiveOp && (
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

        {sceneName !== undefined && node.kind !== "looper" && !node.missing && Boolean(product?.params.length) && (
          <section className="inspector-section inspector-scene">
            <Button size="sm" variant="secondary" onClick={() => setSpread(true)}>
              {t("inspector.scene.spreadLabel")}
            </Button>
            <Modal
              open={spread}
              size="sm"
              elevated
              title={t("inspector.scene.confirmTitle")}
              onClose={() => setSpread(false)}
              footer={
                <>
                  <Button variant="secondary" onClick={() => setSpread(false)}>
                    {t("common.action.cancel")}
                  </Button>
                  <Button variant="danger" onClick={() => {
                    setSpread(false);
                    onSpreadScene(node.id);
                  }}>
                    {t("inspector.scene.confirmLabel")}
                  </Button>
                </>
              }
            >
              {t("inspector.scene.confirmText", { scene: sceneName })}
            </Modal>
          </section>
        )}

        {/* 削除は取り消せないので、閉じるボタンから離して下端の右に置く */}
        <section className="inspector-footer">
          {hasSchematic && (
            <Button
              variant="secondary"
              className={modCount > 0 ? "mod-open-btn has-mod" : "mod-open-btn"}
              onClick={() => onOpenMod(node.id)}
            >
              <span className="mod-open-label">
                <span>{t("inspector.footer.schematicLabel")}</span>
                {modCount > 0 && (
                  <Chip tone="blocked">{t("common.modBadge", { count: String(modCount) })}</Chip>
                )}
              </span>
            </Button>
          )}
          <IconButton
            label={t(
              isInput
                ? "inspector.footer.removeInputAriaLabel"
                : isOutput
                  ? "inspector.footer.removeOutputAriaLabel"
                  : "inspector.footer.removeEffectAriaLabel",
            )}
            variant="danger"
            className="inspector-remove"
            icon={<Trash2 size={20} aria-hidden="true" />}
            onClick={() => onRemoveNode(node.id)}
          />
        </section>
      </div>
    </aside>
  );
}
