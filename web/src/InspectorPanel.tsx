import { Alert, Button, Chip, IconButton, SelectField } from "@nuage/ui";
import { Power, Trash2, X } from "lucide-react";
import { useMemo } from "react";
import type { DeviceInfo, GraphNode, ParamSpec, Product, ServerState, Status } from "./api";
import type { PlayerStats } from "./audio";
import { getGearDisplayName } from "./gearLooks";
import { Knob } from "./Knob";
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
  /** 計測表示。真のときだけ再生バッファと入力の途切れを出す */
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
      label={isIn ? "入力ポート" : "出力ポート"}
      value={port}
      onChange={(e) => onChange(e.target.value)}
    >
      <option value={isIn ? "wav" : "browser"}>
        {isIn ? "WAV（サーバーの音源）" : "ブラウザ"}
      </option>
      {usable.map((d) => (
        <optgroup key={d.id} label={d.label}>
          {Array.from({ length: isIn ? d.inputs : d.outputs }, (_, i) => i + 1).map((ch) => (
            <option key={ch} value={`ch:${ch}@${d.id}`}>
              {d.label} {isIn ? "IN" : "OUT"} {ch}
            </option>
          ))}
        </optgroup>
      ))}
      {!known && (
        <option value={port} disabled>
          {isIn ? formatInputPort(port, undefined, devices) : formatOutputPort(port, devices)}
          （使えない）
        </option>
      )}
      {usable.length === 0 && (
        <option value="" disabled>
          （サーバーにオーディオインターフェースが無い）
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
}: Props) {
  const isInput = node.kind === "input";
  const isOutput = node.kind === "output";
  const isEffect = !isInput && !isOutput;

  const specMap = useMemo(() => {
    const m: Record<string, ParamSpec> = {};
    for (const p of product?.params ?? []) m[p.id] = p;
    return m;
  }, [product]);

  const valOf = (p: ParamSpec) => paramValues[p.id] ?? node.params[p.id] ?? p.default;

  const normalParams = (product?.params ?? []).filter(
    (p) => !p.advanced && p.display !== "switch",
  );
  // ON / OFF の切り替え（スイッチャーのループ）は、つまみでなくボタンで出す
  const switchParams = (product?.params ?? []).filter((p) => p.display === "switch");
  // スイッチャーは箱ごとの ON / OFF を持たない。入出力の OFF は無音（WAV はその位置で止まる）。
  // ブラウザ出力の ON / OFF は、この端末で聴くかどうかである
  const hasPower = node.kind !== "switcher" && !node.missing;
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
    outputWarnings.push(`リミッター ${meter.limiter_db.toFixed(1)} dB`);
  }
  if (ampFailures > 0) outputWarnings.push(`アンプ未収束 ${ampFailures}`);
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
      ? "INPUT"
      : isOutput
        ? "OUTPUT"
        : node.kind;
  // 説明文はどの機材にも必ず出す（カタログの subtitle は空にできない）
  const subtitle =
    node.missing || !product
      ? "見つからない製品"
      : title !== product.name
        ? `${product.subtitle} · ${product.name}`
        : product.subtitle;

  return (
    <aside
      className="inspector"
      aria-label={`${title} の操作パネル`}
      onClick={(e) => e.stopPropagation()}
    >
      <div className="inspector-head">
        {hasPower && (
          <button
            type="button"
            className={`inspector-power nui-pressable ${powerOn ? "on" : ""}`}
            aria-label={`${title} の電源`}
            aria-pressed={powerOn}
            title={
              listenToggles
                ? powerOn
                  ? "ON（この端末で聴いている）"
                  : "OFF"
                : node.bypass
                  ? isEffect
                    ? "OFF（バイパス）"
                    : "OFF"
                  : "ON"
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
          label="パネルを閉じる"
          icon={<X size={18} aria-hidden="true" />}
          onClick={onClose}
        />
      </div>

      <div key={node.id} className="inspector-body nui-scroll">
        {node.missing && (
          <Alert tone="warn">
            このエフェクトのモデルやファイルが見つからないため、無音を出力している。不要なら削除できる。
          </Alert>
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
                  このインターフェースを開けていないため、無音になる（接続すると自動で開き直す）。
                  {state.interface_error ? ` 理由: ${state.interface_error}` : ""}
                </p>
              )}
              {!isWav && debug && !noInterface && underruns > 0 && (
                <div className="meters">入力の途切れ {underruns} サンプル</div>
              )}
            </section>

            <section className="inspector-section">
              {isWav && (
                <div className="wav-controls">
                  <SelectField
                    inline
                    label="音源"
                    value={sample ? String(sample.id) : ""}
                    onChange={(e) => onSelectSample(node.id, Number(e.target.value))}
                  >
                    {!sample && (
                      <option value="" disabled>
                        音源を選択…
                      </option>
                    )}
                    {state.samples.map((s) => (
                      <option key={s.id} value={String(s.id)}>
                        {s.name}（{s.duration.toFixed(1)} 秒）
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
                  <summary>元の WAV をそのまま聴く（比較用）</summary>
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
                  このインターフェースを開けていないため、音は出ない（接続すると自動で開き直す）。
                  {state.interface_error ? ` 理由: ${state.interface_error}` : ""}
                </p>
              )}
            </section>

            <section className="inspector-section">
              {isBrowserOut && (
                <div className="browser-audio-box">
                  <SelectField
                    inline
                    label="バッファ"
                    value={String(bufferMs)}
                    onChange={(e) => onChangeBufferMs(Number(e.target.value))}
                  >
                    {BUFFERS.map((b) => (
                      <option key={b} value={b}>
                        {b}ms
                      </option>
                    ))}
                  </SelectField>
                  {debug && listeningThis && stats && (
                    <div className="meters">
                      バッファ {stats.bufferMs.toFixed(0)}ms · 途切れ {stats.underruns}
                      {stats.buffering ? " · ため中" : ""}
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
                {normalParams.length > 0 && (
                  <section className="inspector-section">
                    <div className="knobs-grid">{normalParams.map(renderKnob)}</div>
                  </section>
                )}

                {normalPresets.length > 0 && (
                  <section className="inspector-section">
                    <div className="section-caption">プリセット</div>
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

        {sceneName !== undefined && !node.missing && Boolean(product?.params.length) && (
          <section className="inspector-section inspector-scene">
            <p className="note">変更は「{sceneName}」だけに保存される。</p>
            <Button size="sm" variant="secondary" onClick={() => onSpreadScene(node.id)}>
              全シーンに反映
            </Button>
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
                <span>回路図</span>
                {modCount > 0 && <Chip tone="blocked">MOD {modCount}</Chip>}
              </span>
            </Button>
          )}
          <IconButton
            label={isInput ? "入力を削除" : isOutput ? "出力を削除" : "エフェクトを削除"}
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
