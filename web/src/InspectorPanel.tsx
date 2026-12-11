import { useMemo } from "react";
import type { GraphNode, ParamSpec, Product, ServerState, Status } from "./api";
import type { PcmPlayer, PlayerStats } from "./audio";
import { Knob } from "./Knob";
import { fmtParamValue, fmtTime, fromNorm, genreToneClass, presetMatches, toNorm } from "./params";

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
}

function parseChannelNumber(port: string): number | null {
  if (!port.startsWith("ch:")) return null;
  const n = Number(port.slice(3));
  return Number.isFinite(n) && n > 0 ? n : null;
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

  const normalParams = (product?.params ?? []).filter((p) => !p.advanced);
  const advancedParams = (product?.params ?? []).filter((p) => p.advanced);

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

  const renderSlider = (p: ParamSpec) => {
    const cur = valOf(p);
    return (
      <label className="slider" key={p.id}>
        <span className="slider-label">{p.label}</span>
        <input
          type="range"
          min={0}
          max={1000}
          value={Math.round(toNorm(p, cur) * 1000)}
          onPointerDown={() => onDraggingParam(node.id, p.id, true)}
          onPointerUp={() => onDraggingParam(node.id, p.id, false)}
          onPointerCancel={() => onDraggingParam(node.id, p.id, false)}
          onChange={(e) => onChangeParam(node.id, p.id, fromNorm(p, Number(e.target.value) / 1000))}
          onDoubleClick={() => onChangeParam(node.id, p.id, p.default)}
        />
        <span className="slider-value">{fmtParamValue(p, cur)}</span>
      </label>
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

  const chNum = parseChannelNumber(node.port);
  const inChCount = noInterface ? 0 : state.channels.in;
  const outChCount = noInterface ? 0 : state.channels.out;

  const genreClass = genreToneClass(isInput || isOutput ? "io" : product?.genre);
  const title = product?.name ?? (isInput ? "入力" : isOutput ? "出力" : node.kind);
  const subtitle = node.missing
    ? "見つからない製品"
    : product?.subtitle ?? (isInput ? "音の入り口" : isOutput ? "音の出口" : "");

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
        <button type="button" className="icon-close" onClick={onClose} aria-label="パネルを閉じる">
          ✕
        </button>
      </div>

      <div className="inspector-body">
        {node.missing && (
          <div className="inspector-warning">
            このエフェクトのモデルやファイルが見つからないため、無音を出力している。不要なら削除できる。
          </div>
        )}

        {/* 入力ノード固有の操作 */}
        {isInput && (
          <>
            <section className="inspector-section">
              <label className="field-label">
                <span>入力ポート</span>
                <select value={node.port} onChange={(e) => onSelectPort(node.id, e.target.value)}>
                  <option value="wav">WAV（サーバーの音源）</option>
                  {inChCount <= 0 ? (
                    <>
                      {chNum !== null && (
                        <option value={node.port} disabled>
                          IN {chNum}（インターフェース未選択）
                        </option>
                      )}
                      {chNum === null && (
                        <option value="ch:disabled" disabled>
                          IN（インターフェース未選択）
                        </option>
                      )}
                    </>
                  ) : (
                    <>
                      {Array.from({ length: inChCount }, (_, i) => i + 1).map((ch) => (
                        <option key={ch} value={`ch:${ch}`}>
                          IN {ch}
                        </option>
                      ))}
                      {chNum !== null && chNum > inChCount && (
                        <option value={node.port} disabled>
                          IN {chNum}（チャンネル外）
                        </option>
                      )}
                    </>
                  )}
                </select>
              </label>

              {normalParams.length > 0 && (
                <div className="knobs-grid">{normalParams.map(renderKnob)}</div>
              )}

              {isWav ? (
                <div className="wav-controls">
                  <div className="row">
                    <select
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
                    </select>
                    <button
                      type="button"
                      className={`play ${nodePlaying ? "on" : ""}`}
                      onClick={() => onTogglePlay(node.id, !nodePlaying)}
                    >
                      {nodePlaying ? "■ 停止" : "▶ 再生"}
                    </button>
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
                          style={{ left: `${(Math.min(position, sample.duration) / sample.duration) * 100}%` }}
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
                        <button
                          type="button"
                          className="small"
                          onClick={() => onLoop(node.id, 0, 0)}
                        >
                          全体
                        </button>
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
                  {noInterface
                    ? "オーディオインターフェースが未選択のため、無音になる。"
                    : chNum !== null && chNum > inChCount
                      ? `選んだインターフェースに入力 ${chNum} ch が無いため、無音になる。`
                      : `オーディオインターフェースの入力 ${chNum ?? ""} ch を処理している。`}
                  {!noInterface && status && (status.input_underruns ?? 0) > 0
                    ? `（入力の途切れ: ${status.input_underruns} サンプル）`
                    : ""}
                </p>
              )}

              {meter && (
                <div className="meters">
                  入力ピーク {fmtPeak(meter.peak_db)}
                  {isWav && sample ? ` · 位置 ${fmtTime(position)} / ${fmtTime(sample.duration)}` : ""}
                </div>
              )}
            </section>

            <section className="inspector-footer">
              <button
                type="button"
                className="danger-btn"
                onClick={() => onRemoveNode(node.id)}
              >
                入力を削除
              </button>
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

              <label className="field-label">
                <span>出力ポート</span>
                <select value={node.port} onChange={(e) => onSelectPort(node.id, e.target.value)}>
                  <option value="browser">ブラウザ</option>
                  {outChCount <= 0 ? (
                    <>
                      {chNum !== null && (
                        <option value={node.port} disabled>
                          OUT {chNum}（インターフェース未選択）
                        </option>
                      )}
                      {chNum === null && (
                        <option value="ch:disabled" disabled>
                          OUT（インターフェース未選択）
                        </option>
                      )}
                    </>
                  ) : (
                    <>
                      {Array.from({ length: outChCount }, (_, i) => i + 1).map((ch) => (
                        <option key={ch} value={`ch:${ch}`}>
                          OUT {ch}
                        </option>
                      ))}
                      {chNum !== null && chNum > outChCount && (
                        <option value={node.port} disabled>
                          OUT {chNum}（チャンネル外）
                        </option>
                      )}
                    </>
                  )}
                </select>
              </label>

              {isBrowserOut ? (
                <div className="browser-audio-box">
                  <div className="row">
                    <button
                      type="button"
                      className={`listen ${listeningThis ? "on" : ""}`}
                      onClick={() => onListenOutput(node.id)}
                    >
                      {listeningThis ? "🎧 聴いている（止める）" : "🔈 この端末で聴く"}
                    </button>
                    <select
                      className="buffer-select"
                      value={bufferMs}
                      onChange={(e) => onChangeBufferMs(Number(e.target.value))}
                    >
                      {BUFFERS.map((b) => (
                        <option key={b} value={b}>
                          バッファ {b}ms
                        </option>
                      ))}
                    </select>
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
                  {noInterface
                    ? "オーディオインターフェースが未選択のため、音は出ない。"
                    : chNum !== null && chNum > outChCount
                      ? `選んだインターフェースに出力 ${chNum} ch が無いため、音は出ない。`
                      : `音はオーディオインターフェースの出力 ${chNum ?? ""} ch から出る。`}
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
              <button
                type="button"
                className="danger-btn"
                onClick={() => onRemoveNode(node.id)}
              >
                出力を削除
              </button>
            </section>
          </>
        )}

        {/* エフェクトノードのつまみ・プリセット・改造・フットスイッチ */}
        {isEffect && (
          <>
            {!node.missing && (
              <>
                {normalParams.length > 0 && (
                  <section className="inspector-section">
                    <div className="knobs-grid">{normalParams.map(renderKnob)}</div>
                  </section>
                )}

                {product?.presets && product.presets.length > 0 && (
                  <section className="inspector-section">
                    <div className="section-caption">プリセット</div>
                    <div className="chips">
                      {product.presets.map((preset) => (
                        <button
                          key={preset.label}
                          type="button"
                          className={`chip ${
                            presetMatches(preset, { ...node.params, ...paramValues }, specMap)
                              ? "sel"
                              : ""
                          }`}
                          onClick={() => onApplyPreset(node.id, preset.values)}
                        >
                          {preset.label}
                        </button>
                      ))}
                    </div>
                  </section>
                )}

                {advancedParams.length > 0 && (
                  <details className="mod-details">
                    <summary>改造</summary>
                    <div className="mod-sliders">{advancedParams.map(renderSlider)}</div>
                  </details>
                )}

                <section className="inspector-section">
                  <button
                    type="button"
                    className={`footswitch ${node.bypass ? "off" : "on"}`}
                    onClick={() => onToggleBypass(node.id, !node.bypass)}
                  >
                    <span className={`led ${node.bypass ? "" : "lit"}`} />
                    {node.bypass ? "OFF（バイパス）" : "ON"}
                  </button>
                </section>
              </>
            )}

            <section className="inspector-footer">
              <button
                type="button"
                className="danger-btn"
                onClick={() => onRemoveNode(node.id)}
              >
                エフェクトを削除
              </button>
            </section>
          </>
        )}
      </div>
    </aside>
  );
}
