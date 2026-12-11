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
  listening: boolean;
  bufferMs: number;
  stats: PlayerStats | null;
  player: PcmPlayer;
  onClose: () => void;
  onChangeParam: (nodeId: string, paramId: string, v: number) => void;
  onDraggingParam: (nodeId: string, paramId: string, dragging: boolean) => void;
  onApplyPreset: (nodeId: string, values: Record<string, number>) => void;
  onToggleBypass: (nodeId: string, bypass: boolean) => void;
  onRemoveNode: (nodeId: string) => void;
  onSelectInput: (id: string) => void;
  onTogglePlay: () => void;
  onSelectSample: (id: number) => void;
  onSeek: (pos: number) => void;
  onLoop: (start: number, end: number) => void;
  onSelectOutput: (id: string) => void;
  onToggleListen: () => void;
  onChangeBufferMs: (ms: number) => void;
}

export function InspectorPanel({
  node,
  product,
  state,
  status,
  paramValues,
  listening,
  bufferMs,
  stats,
  player,
  onClose,
  onChangeParam,
  onDraggingParam,
  onApplyPreset,
  onToggleBypass,
  onRemoveNode,
  onSelectInput,
  onTogglePlay,
  onSelectSample,
  onSeek,
  onLoop,
  onSelectOutput,
  onToggleListen,
  onChangeBufferMs,
}: Props) {
  const isInput = node.id === "in" || node.kind === "input";
  const isOutput = node.id === "out" || node.kind === "output";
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

  const t = state.transport;
  const sample = state.samples.find((s) => s.id === t.sample) ?? state.samples[t.sample];
  const position = status?.position ?? 0;
  const playing = status?.playing ?? t.playing;
  const isWav = state.input === "wav";
  const isBrowserOut = state.output === "browser";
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
          <div className="inspector-title">{title}</div>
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
          <section className="inspector-section">
            <label className="field-label">
              <span>入力ソース</span>
              <select value={state.input} onChange={(e) => onSelectInput(e.target.value)}>
                {state.inputs.map((inp) => (
                  <option key={inp.id} value={inp.id}>
                    {inp.label}
                  </option>
                ))}
              </select>
            </label>

            {normalParams.length > 0 && (
              <div className="knobs-grid">{normalParams.map(renderKnob)}</div>
            )}

            {isWav ? (
              <div className="wav-controls">
                <div className="row">
                  <select
                    value={t.sample}
                    onChange={(e) => onSelectSample(Number(e.target.value))}
                  >
                    {state.samples.map((s) => (
                      <option key={s.id} value={s.id}>
                        {s.name}（{s.duration.toFixed(1)} 秒）
                      </option>
                    ))}
                  </select>
                  <button
                    type="button"
                    className={`play ${playing ? "on" : ""}`}
                    onClick={onTogglePlay}
                  >
                    {playing ? "■ 停止" : "▶ 再生"}
                  </button>
                </div>

                {sample && (
                  <>
                    <div
                      className="progress"
                      onClick={(e) => {
                        const r = e.currentTarget.getBoundingClientRect();
                        const ratio = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
                        onSeek(ratio * sample.duration);
                      }}
                    >
                      <div
                        className="progress-loop"
                        style={{
                          left: `${(t.loop_start / sample.duration) * 100}%`,
                          width: `${((t.loop_end - t.loop_start) / sample.duration) * 100}%`,
                        }}
                      />
                      <div
                        className="progress-head"
                        style={{ left: `${(position / sample.duration) * 100}%` }}
                      />
                    </div>

                    <div className="loop">
                      <label>
                        ループ開始 {fmtTime(t.loop_start)}
                        <input
                          type="range"
                          min={0}
                          max={1000}
                          value={Math.round((t.loop_start / sample.duration) * 1000)}
                          onChange={(e) => {
                            const s = (Number(e.target.value) / 1000) * sample.duration;
                            if (s < t.loop_end - 0.2) onLoop(s, t.loop_end);
                          }}
                        />
                      </label>
                      <label>
                        ループ終わり {fmtTime(t.loop_end)}
                        <input
                          type="range"
                          min={0}
                          max={1000}
                          value={Math.round((t.loop_end / sample.duration) * 1000)}
                          onChange={(e) => {
                            const en = (Number(e.target.value) / 1000) * sample.duration;
                            if (en > t.loop_start + 0.2) onLoop(t.loop_start, en);
                          }}
                        />
                      </label>
                      <button
                        type="button"
                        className="small"
                        onClick={() => onLoop(0, 0)}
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
                サーバーにつないだオーディオ入力を処理している。
                {status && (status.input_underruns ?? 0) > 0
                  ? `（入力の途切れ: ${status.input_underruns} 回）`
                  : ""}
              </p>
            )}
          </section>
        )}

        {/* 出力ノード固有の操作 */}
        {isOutput && (
          <section className="inspector-section">
            {normalParams.length > 0 && (
              <div className="knobs-grid">{normalParams.map(renderKnob)}</div>
            )}

            <label className="field-label">
              <span>出し先</span>
              <select value={state.output} onChange={(e) => onSelectOutput(e.target.value)}>
                {state.outputs.map((o) => (
                  <option key={o.id} value={o.id}>
                    {o.label}
                  </option>
                ))}
              </select>
            </label>

            {isBrowserOut ? (
              <div className="browser-audio-box">
                <div className="row">
                  <button
                    type="button"
                    className={`listen ${listening ? "on" : ""}`}
                    onClick={onToggleListen}
                  >
                    {listening ? "🔊 聴いている（止める）" : "🔈 この端末で聴く"}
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
                {listening && stats && (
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
              <p className="note">音はサーバーにつないだデバイスから出る。</p>
            )}

            {status && (
              <div className="meters">
                入力 {status.in_peak_db.toFixed(1)} dBFS · 出力 {status.out_peak_db.toFixed(1)} dBFS
                {status.limiter_db < -0.1 ? ` · リミッター ${status.limiter_db.toFixed(1)} dB` : ""}
                {status.amp_failures > 0 ? ` · アンプ未収束 ${status.amp_failures}` : ""}
              </div>
            )}
          </section>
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
