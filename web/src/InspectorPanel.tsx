import { Alert, Button, Chip, IconButton, SelectField } from "@nuage/ui";
import { Headphones, Play, Square, Volume2, X } from "lucide-react";
import { useMemo } from "react";
import type { DeviceInfo, GraphNode, ParamSpec, Product, ServerState, Status } from "./api";
import type { PcmPlayer, PlayerStats } from "./audio";
import { getGearDisplayName } from "./gearLooks";
import { Knob } from "./Knob";
import {
  fmtParamValue,
  fmtTime,
  formatInputPort,
  formatOutputPort,
  fromNorm,
  genreToneClass,
  parsePort,
  partitionPresets,
  presetMatches,
  toNorm,
} from "./params";
import { countModifiedParts, getSchematic } from "./schematics";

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
  player: PcmPlayer;
  onClose: () => void;
  onChangeParam: (nodeId: string, paramId: string, v: number) => void;
  onDraggingParam: (nodeId: string, paramId: string, dragging: boolean) => void;
  onApplyPreset: (nodeId: string, values: Record<string, number>) => void;
  onToggleBypass: (nodeId: string, bypass: boolean) => void;
  onRemoveNode: (nodeId: string) => void;
  onSelectPort: (nodeId: string, port: string) => void;
  onTogglePlay: (nodeId: string, playing: boolean) => void;
  onSelectSample: (nodeId: string, sampleId: number) => void;
  onSeek: (nodeId: string, pos: number) => void;
  onLoop: (nodeId: string, start: number, end: number) => void;
  onListenOutput: (nodeId: string) => void;
  onChangeBufferMs: (ms: number) => void;
  onOpenMod: (nodeId: string) => void;
  onOpenSchematic: (nodeId: string) => void;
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

function fmtPeak(db: number | undefined): string {
  if (db === undefined || !Number.isFinite(db) || db <= -90) return "-∞ dBFS";
  return `${db.toFixed(1)} dBFS`;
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
  player,
  onClose,
  onChangeParam,
  onDraggingParam,
  onApplyPreset,
  onToggleBypass,
  onRemoveNode,
  onSelectPort,
  onTogglePlay,
  onSelectSample,
  onSeek,
  onLoop,
  onListenOutput,
  onChangeBufferMs,
  onOpenMod,
  onOpenSchematic,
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
  // ON / OFF の切り替え（スイッチャーのループ）は、つまみでなくフットスイッチで出す
  const switchParams = (product?.params ?? []).filter((p) => p.display === "switch");
  // スイッチャーは箱ごとの ON / OFF（バイパス）を持たない
  const hasBypass = node.kind !== "switcher";
  const advancedParams = (product?.params ?? []).filter((p) => p.advanced);
  const hasSchematic = Boolean(product && getSchematic(product.id));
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
  const isWav = node.port === "wav";
  const isBrowserOut = node.port === "browser";
  const listeningThis = listeningOutId === node.id;

  const sample = state.samples.find((s) => s.name === node.sample);
  const nodePlaying = Boolean(meter?.playing);
  const position = meter?.position ?? 0;
  const loopStart = meter?.loop_start ?? 0;
  const rawLoopEnd = meter?.loop_end ?? 0;
  const loopEnd = rawLoopEnd > 0 ? rawLoopEnd : (sample?.duration ?? 0);

  const devPort = parsePort(node.port);
  // 選んだインターフェースを開けていない（見つからない・開けない）
  const devUnavailable = devPort !== null && devPort.dev !== state.interface;

  const genreClass = genreToneClass(isInput || isOutput ? "io" : product?.genre);
  const title = product
    ? getGearDisplayName(product)
    : isInput
      ? "入力"
      : isOutput
        ? "出力"
        : node.kind;
  const baseSubtitle = product?.subtitle ?? (isInput ? "音の入り口" : isOutput ? "音の出口" : "");
  const subtitle = node.missing
    ? "見つからない製品"
    : product && title !== product.name
      ? `${baseSubtitle} · ${product.name}`
      : baseSubtitle;

  return (
    <aside
      className={`inspector ${genreClass}`}
      aria-label={`${title} の操作パネル`}
      onClick={(e) => e.stopPropagation()}
    >
      <div className="inspector-grabber" aria-hidden="true" />
      <div className="inspector-head">
        <div className="inspector-title-group">
          <div className="inspector-title">
            {title} <span className="inspector-node-id">({node.id})</span>
          </div>
          {subtitle && <div className="inspector-subtitle">{subtitle}</div>}
        </div>
        <IconButton
          label="パネルを閉じる"
          icon={<X size={18} aria-hidden="true" />}
          onClick={onClose}
        />
      </div>

      <div className="inspector-body nui-scroll">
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

              {normalParams.length > 0 && (
                <div className="knobs-grid">{normalParams.map(renderKnob)}</div>
              )}

              {isWav ? (
                <div className="wav-controls">
                  <div className="row">
                    <SelectField
                      aria-label="WAV 音源"
                      className="inspector-flex-field"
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
                    <Button
                      variant={nodePlaying ? "primary" : "secondary"}
                      icon={
                        nodePlaying ? (
                          <Square size={14} aria-hidden="true" />
                        ) : (
                          <Play size={14} aria-hidden="true" />
                        )
                      }
                      onClick={() => onTogglePlay(node.id, !nodePlaying)}
                    >
                      {nodePlaying ? "停止" : "再生"}
                    </Button>
                  </div>

                  {sample && sample.duration > 0 && (
                    <>
                      <div
                        className="progress"
                        onClick={(e) => {
                          const r = e.currentTarget.getBoundingClientRect();
                          const ratio = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
                          onSeek(node.id, ratio * sample.duration);
                        }}
                      >
                        <div
                          className="progress-loop"
                          style={{
                            left: `${(loopStart / sample.duration) * 100}%`,
                            width: `${(Math.max(0, loopEnd - loopStart) / sample.duration) * 100}%`,
                          }}
                        />
                        <div
                          className="progress-head"
                          style={{
                            left: `${(Math.min(position, sample.duration) / sample.duration) * 100}%`,
                          }}
                        />
                      </div>

                      <div className="loop">
                        <label>
                          ループ開始 {fmtTime(loopStart)}
                          <input
                            type="range"
                            min={0}
                            max={1000}
                            value={Math.round((loopStart / sample.duration) * 1000)}
                            onChange={(e) => {
                              const s = (Number(e.target.value) / 1000) * sample.duration;
                              if (s < loopEnd - 0.2) {
                                onLoop(node.id, s, rawLoopEnd === 0 ? 0 : loopEnd);
                              }
                            }}
                          />
                        </label>
                        <label>
                          ループ終わり {fmtTime(loopEnd)}
                          <input
                            type="range"
                            min={0}
                            max={1000}
                            value={Math.round((loopEnd / sample.duration) * 1000)}
                            onChange={(e) => {
                              const en = (Number(e.target.value) / 1000) * sample.duration;
                              if (en > loopStart + 0.2) {
                                onLoop(node.id, loopStart, en);
                              }
                            }}
                          />
                        </label>
                        <Button size="sm" variant="secondary" onClick={() => onLoop(node.id, 0, 0)}>
                          全体
                        </Button>
                      </div>

                      <details className="original">
                        <summary>元の WAV をそのまま聴く（サーバーを通さない比較用）</summary>
                        <audio controls preload="none" src={`/api/samples/${sample.id}/original`} />
                      </details>
                    </>
                  )}
                </div>
              ) : (
                <p className="note">
                  {devUnavailable
                    ? `このインターフェースを開けていないため、無音になる（接続すると自動で開き直す）。${state.interface_error ? ` 理由: ${state.interface_error}` : ""}`
                    : `${formatInputPort(node.port, undefined, state.devices)} を処理している。`}
                  {!noInterface && status && (status.input_underruns ?? 0) > 0
                    ? `（入力の途切れ: ${status.input_underruns} サンプル）`
                    : ""}
                </p>
              )}

              {meter && (
                <div className="meters">
                  入力ピーク {fmtPeak(meter.peak_db)}
                  {isWav && sample
                    ? ` · 位置 ${fmtTime(position)} / ${fmtTime(sample.duration)}`
                    : ""}
                </div>
              )}
            </section>

            <section className="inspector-footer">
              <Button variant="danger" block onClick={() => onRemoveNode(node.id)}>
                入力を削除
              </Button>
            </section>
          </>
        )}

        {/* 出力ノード固有の操作 */}
        {isOutput && (
          <>
            <section className="inspector-section">
              {normalParams.length > 0 && (
                <div className="knobs-grid">{normalParams.map(renderKnob)}</div>
              )}

              <PortSelect
                kind="output"
                port={node.port}
                devices={state.devices}
                onChange={(port) => onSelectPort(node.id, port)}
              />

              {isBrowserOut ? (
                <div className="browser-audio-box">
                  <div className="row">
                    <Button
                      variant={listeningThis ? "primary" : "secondary"}
                      className="inspector-listen-btn"
                      icon={
                        listeningThis ? (
                          <Headphones size={16} aria-hidden="true" />
                        ) : (
                          <Volume2 size={16} aria-hidden="true" />
                        )
                      }
                      onClick={() => onListenOutput(node.id)}
                    >
                      {listeningThis ? "聴いている（止める）" : "この端末で聴く"}
                    </Button>
                    <SelectField
                      aria-label="再生バッファ"
                      inline
                      value={String(bufferMs)}
                      onChange={(e) => onChangeBufferMs(Number(e.target.value))}
                    >
                      {BUFFERS.map((b) => (
                        <option key={b} value={b}>
                          バッファ {b}ms
                        </option>
                      ))}
                    </SelectField>
                  </div>
                  {listeningThis && stats && (
                    <div className="meters">
                      バッファ {stats.bufferMs.toFixed(0)}ms · 途切れ {stats.underruns}
                      {stats.buffering ? " · ため中" : ""}
                    </div>
                  )}
                  <p className="note">
                    スピーカー・イヤホン・AirPlay の切り替えは端末側（iPhone はコントロールセンター）で行う。
                    {player.contextRate && player.contextRate !== 48000
                      ? ` この端末は ${player.contextRate}Hz で再生している（補間して合わせている）。`
                      : ""}
                    {player.mode === "script"
                      ? " http:// で開いているため AudioWorklet が使えず、互換の方式（ScriptProcessor）で再生している。"
                      : ""}
                  </p>
                </div>
              ) : (
                <p className="note">
                  {devUnavailable
                    ? `このインターフェースを開けていないため、音は出ない（接続すると自動で開き直す）。${state.interface_error ? ` 理由: ${state.interface_error}` : ""}`
                    : `音は ${formatOutputPort(node.port, state.devices)} から出る。`}
                </p>
              )}

              {(meter || (status && status.amp_failures > 0)) && (
                <div className="meters">
                  {meter ? `出力ピーク ${fmtPeak(meter.peak_db)}` : ""}
                  {meter?.limiter_db !== undefined && meter.limiter_db < -0.1
                    ? `${meter ? " · " : ""}リミッター ${meter.limiter_db.toFixed(1)} dB`
                    : ""}
                  {status && status.amp_failures > 0
                    ? `${meter ? " · " : ""}アンプ未収束 ${status.amp_failures}`
                    : ""}
                </div>
              )}
            </section>

            <section className="inspector-footer">
              <Button variant="danger" block onClick={() => onRemoveNode(node.id)}>
                出力を削除
              </Button>
            </section>
          </>
        )}

        {/* エフェクトノードのつまみ・通常プリセット・スイッチ・ON/OFF・モディファイ */}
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

                {hasBypass && (
                  <section className="inspector-section">
                    <button
                      type="button"
                      className={`footswitch nui-pressable ${node.bypass ? "off" : "on"}`}
                      onClick={() => onToggleBypass(node.id, !node.bypass)}
                    >
                      <span className={`led ${node.bypass ? "" : "lit"}`} />
                      {node.bypass ? "OFF（バイパス）" : "ON"}
                    </button>
                  </section>
                )}

                {(advancedParams.length > 0 || hasSchematic) && (
                  <section className="inspector-section">
                    {advancedParams.length > 0 && (
                      <Button
                        variant="secondary"
                        block
                        className={modCount > 0 ? "mod-open-btn has-mod" : "mod-open-btn"}
                        onClick={() => onOpenMod(node.id)}
                      >
                        <span className="mod-open-label">
                          <span>モディファイ</span>
                          {modCount > 0 && <Chip tone="blocked">MOD {modCount}</Chip>}
                        </span>
                      </Button>
                    )}
                    {hasSchematic && (
                      <Button
                        variant="secondary"
                        block
                        className="mod-open-btn"
                        onClick={() => onOpenSchematic(node.id)}
                      >
                        回路図
                      </Button>
                    )}
                  </section>
                )}
              </>
            )}

            <section className="inspector-footer">
              <Button variant="danger" block onClick={() => onRemoveNode(node.id)}>
                エフェクトを削除
              </Button>
            </section>
          </>
        )}
      </div>
    </aside>
  );
}
