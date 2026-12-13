import { useEffect, useMemo, useRef, useState } from "react";
import type { GraphNode, ParamSpec, Product } from "./api";
import { ParamSlider } from "./ParamSlider";
import { partitionPresets, presetMatches } from "./params";
import { countModifiedParts, getModifiedPartMap, getSchematic } from "./schematics";

interface Props {
  node: GraphNode;
  product: Product;
  paramValues: Record<string, number>;
  readOnly?: boolean;
  onClose: () => void;
  onChangeParam: (nodeId: string, paramId: string, v: number) => void;
  onDraggingParam: (nodeId: string, paramId: string, dragging: boolean) => void;
  onApplyPreset: (nodeId: string, values: Record<string, number>) => void;
}

/** 改造パーツを回路図（またはスライダー一覧）から交換・調整、あるいは表示専用で回路図を閲覧するモーダル */
export function ModifyModal({
  node,
  product,
  paramValues,
  readOnly = false,
  onClose,
  onChangeParam,
  onDraggingParam,
  onApplyPreset,
}: Props) {
  const [selectedPartId, setSelectedPartId] = useState<string | null>(null);
  const cardRef = useRef<HTMLDivElement | null>(null);

  const specMap = useMemo(() => {
    const m: Record<string, ParamSpec> = {};
    for (const p of product.params) m[p.id] = p;
    return m;
  }, [product]);

  const currentValues = useMemo(
    () => ({ ...node.params, ...paramValues }),
    [node.params, paramValues],
  );

  const valOf = (p: ParamSpec) => currentValues[p.id] ?? p.default;

  const advancedParams = useMemo(
    () => product.params.filter((p) => p.advanced),
    [product],
  );

  const { modPresets } = useMemo(
    () => partitionPresets(product.presets, specMap),
    [product.presets, specMap],
  );

  const schematic = getSchematic(product.id);
  const isReadOnly = Boolean(readOnly || schematic?.readOnly);
  const modifiedParts = useMemo(
    () => (schematic && !isReadOnly ? getModifiedPartMap(schematic, currentValues, specMap) : {}),
    [schematic, isReadOnly, currentValues, specMap],
  );
  const modCount = useMemo(
    () => (isReadOnly ? 0 : countModifiedParts(product, currentValues)),
    [isReadOnly, product, currentValues],
  );

  const selectedPart = useMemo(
    () => schematic?.parts.find((p) => p.id === selectedPartId) ?? null,
    [schematic, selectedPartId],
  );

  // 回路図の 2 つ以上のパーツにまたがるプリセット（年代違いの定数など）は、パーツごとの候補に混ぜず
  // 回路図の上に「回路ごと替える」として出す
  const groupPresets = useMemo(() => {
    if (!schematic || isReadOnly) return [];
    return modPresets.filter((preset) => {
      const keys = Object.keys(preset.values);
      const touched = schematic.parts.filter((part) =>
        part.paramIds.some((id) => keys.includes(id)),
      );
      return touched.length > 1;
    });
  }, [schematic, isReadOnly, modPresets]);

  const selectedPartPresets = useMemo(() => {
    if (!selectedPart) return [];
    return modPresets.filter(
      (preset) =>
        !groupPresets.includes(preset) &&
        Object.keys(preset.values).some((k) => selectedPart.paramIds.includes(k)),
    );
  }, [modPresets, groupPresets, selectedPart]);

  const selectedPartSpecs = useMemo(() => {
    if (!selectedPart) return [];
    return selectedPart.paramIds
      .map((id) => specMap[id])
      .filter((p): p is ParamSpec => p !== undefined);
  }, [selectedPart, specMap]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const handleSelectPart = (partId: string) => {
    setSelectedPartId((prev) => (prev === partId ? null : partId));
  };

  useEffect(() => {
    if (selectedPartId && cardRef.current) {
      cardRef.current.scrollIntoView({ behavior: "smooth", block: "nearest" });
    }
  }, [selectedPartId]);

  const resetAll = () => {
    const defaults: Record<string, number> = {};
    for (const p of advancedParams) defaults[p.id] = p.default;
    onApplyPreset(node.id, defaults);
  };

  const resetSelectedPart = () => {
    if (!selectedPart) return;
    const defaults: Record<string, number> = {};
    for (const id of selectedPart.paramIds) {
      const spec = specMap[id];
      if (spec) defaults[id] = spec.default;
    }
    onApplyPreset(node.id, defaults);
  };

  const Diagram = schematic?.Diagram;
  const selectedProvenanceLabel =
    selectedPart?.provenance && schematic?.legend
      ? schematic.legend.find((l) => l.provenance === selectedPart.provenance)?.label
      : undefined;

  return (
    <div className="mod-backdrop" onClick={onClose}>
      <div
        className={`mod-modal ${schematic ? "has-schematic" : ""}`}
        role="dialog"
        aria-modal="true"
        aria-label={`${product.name} ${isReadOnly ? "回路図" : "モディファイ"}`}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="mod-head">
          <div className="mod-head-main">
            <h2>
              {product.name} {isReadOnly ? "回路図" : "モディファイ"}
              {!isReadOnly && modCount > 0 && <span className="mod-badge">MOD {modCount}</span>}
            </h2>
            <div className="mod-head-actions">
              {!isReadOnly && (
                <button
                  type="button"
                  className="mod-reset-all"
                  disabled={modCount === 0}
                  onClick={resetAll}
                >
                  すべて純正に戻す
                </button>
              )}
              <button
                type="button"
                className="icon-close"
                onClick={onClose}
                aria-label={isReadOnly ? "回路図を閉じる" : "モディファイを閉じる"}
              >
                ✕
              </button>
            </div>
          </div>
        </div>

        <div className="mod-body">
          {Diagram && schematic ? (
            <div className="mod-schematic-layout">
              <div className="mod-schematic-pane">
                {isReadOnly ? (
                  schematic.legend &&
                  schematic.legend.length > 0 && (
                    <div className="mod-legend">
                      {schematic.legend.map((item) => (
                        <span key={item.provenance} className="mod-legend-item">
                          <span className={`mod-legend-dot prov-${item.provenance}`} />
                          {item.label}
                        </span>
                      ))}
                    </div>
                  )
                ) : (
                  <div className="mod-legend">
                    <span className="mod-legend-item">
                      <span className="mod-legend-dot stock" />
                      交換可（純正）
                    </span>
                    <span className="mod-legend-item">
                      <span className="mod-legend-dot changed" />
                      改造済み
                    </span>
                  </div>
                )}
                {groupPresets.length > 0 && (
                  <div className="mod-part-section mod-group-presets">
                    <div className="section-caption">回路ごと替える</div>
                    <div className="chips">
                      {groupPresets.map((preset) => (
                        <button
                          key={preset.label}
                          type="button"
                          className={`chip ${
                            presetMatches(preset, currentValues, specMap) ? "sel" : ""
                          }`}
                          onClick={() => onApplyPreset(node.id, preset.values)}
                        >
                          {preset.label}
                        </button>
                      ))}
                    </div>
                  </div>
                )}
                <Diagram
                  selectedPartId={selectedPartId}
                  onSelectPart={handleSelectPart}
                  modifiedParts={modifiedParts}
                  values={currentValues}
                  specMap={specMap}
                  presets={modPresets}
                />
              </div>

              <div className="mod-detail-pane" ref={cardRef}>
                {selectedPart ? (
                  <div className="mod-part-card">
                    <div className="mod-part-head">
                      <span
                        className={`mod-part-ref ${
                          selectedPart.provenance
                            ? `prov-${selectedPart.provenance}`
                            : modifiedParts[selectedPart.id]
                              ? "changed"
                              : ""
                        }`}
                      >
                        {selectedPart.ref}
                      </span>
                      {selectedProvenanceLabel && (
                        <span className={`mod-prov-tag prov-${selectedPart.provenance}`}>
                          {selectedProvenanceLabel}
                        </span>
                      )}
                      <div className="mod-part-title">{selectedPart.title}</div>
                    </div>
                    <p className="mod-part-desc">{selectedPart.description}</p>

                    {selectedPart.basis && (
                      <div className="mod-part-basis">
                        <span className="mod-part-basis-label">根拠</span>
                        <p className="mod-part-basis-text">{selectedPart.basis}</p>
                      </div>
                    )}

                    {!isReadOnly && selectedPartPresets.length > 0 && (
                      <div className="mod-part-section">
                        <div className="section-caption">パーツの候補</div>
                        <div className="chips">
                          {selectedPartPresets.map((preset) => (
                            <button
                              key={preset.label}
                              type="button"
                              className={`chip ${
                                presetMatches(preset, currentValues, specMap) ? "sel" : ""
                              }`}
                              onClick={() => onApplyPreset(node.id, preset.values)}
                            >
                              {preset.label}
                            </button>
                          ))}
                        </div>
                      </div>
                    )}

                    {!isReadOnly && selectedPartSpecs.length > 0 && (
                      <div className="mod-part-section">
                        <div className="section-caption">細かい調整</div>
                        <div className="mod-sliders">
                          {selectedPartSpecs.map((p) => (
                            <ParamSlider
                              key={p.id}
                              nodeId={node.id}
                              spec={p}
                              value={valOf(p)}
                              onChangeParam={onChangeParam}
                              onDraggingParam={onDraggingParam}
                            />
                          ))}
                        </div>
                      </div>
                    )}

                    {!isReadOnly && (
                      <div className="mod-part-footer">
                        <button
                          type="button"
                          className="mod-reset-part"
                          disabled={!modifiedParts[selectedPart.id]}
                          onClick={resetSelectedPart}
                        >
                          このパーツを純正に戻す
                        </button>
                      </div>
                    )}
                  </div>
                ) : (
                  <div className="mod-hint-card">
                    {isReadOnly
                      ? (schematic.hint ??
                        `光っている部品（${schematic.parts.map((p) => p.ref).join(" / ")}）をタップすると、働きと詳細を確認できる。`)
                      : (schematic.hint ??
                        `光っている部品（${schematic.parts.map((p) => p.ref).join(" / ")}）をタップすると、パーツの候補や細かい定数を調整できる。`)}
                  </div>
                )}
              </div>
            </div>
          ) : (
            <div className="mod-fallback">
              {modPresets.length > 0 && (
                <div className="mod-part-section">
                  <div className="section-caption">パーツの候補</div>
                  <div className="chips">
                    {modPresets.map((preset) => (
                      <button
                        key={preset.label}
                        type="button"
                        className={`chip ${
                          presetMatches(preset, currentValues, specMap) ? "sel" : ""
                        }`}
                        onClick={() => onApplyPreset(node.id, preset.values)}
                      >
                        {preset.label}
                      </button>
                    ))}
                  </div>
                </div>
              )}

              <div className="mod-part-section">
                <div className="section-caption">改造パラメータ</div>
                <div className="mod-sliders">
                  {advancedParams.map((p) => (
                    <ParamSlider
                      key={p.id}
                      nodeId={node.id}
                      spec={p}
                      value={valOf(p)}
                      onChangeParam={onChangeParam}
                      onDraggingParam={onDraggingParam}
                    />
                  ))}
                </div>
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
