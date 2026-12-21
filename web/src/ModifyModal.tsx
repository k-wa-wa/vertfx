import { Alert, Button, Card, Chip, Modal, usePrefersReducedMotion, type Tone } from "@nuage/ui";
import { useEffect, useMemo, useRef, useState } from "react";
import type { GraphNode, ParamSpec, Product } from "./api";
import { useT } from "./i18n/t";
import { ParamSlider } from "./ParamSlider";
import { partitionPresets, presetMatches } from "./params";
import {
  countModifiedParts,
  getModifiedPartMap,
  type PartProvenance,
  type ProductSchematic,
} from "./schematics";

interface Props {
  node: GraphNode;
  product: Product;
  schematic: ProductSchematic;
  paramValues: Record<string, number>;
  onClose: () => void;
  onChangeParam: (nodeId: string, paramId: string, v: number) => void;
  onDraggingParam: (nodeId: string, paramId: string, dragging: boolean) => void;
  onApplyPreset: (nodeId: string, values: Record<string, number>) => void;
}

function provenanceTone(p: PartProvenance | undefined): Tone {
  switch (p) {
    case "rat":
      return "accent";
    case "inferred":
      return "blocked";
    case "photo":
      return "success";
    default:
      return "neutral";
  }
}

/** 回路図を見ながら、替えられるパーツだけを交換・調整するモーダル */
export function ModifyModal({
  node,
  product,
  schematic,
  paramValues,
  onClose,
  onChangeParam,
  onDraggingParam,
  onApplyPreset,
}: Props) {
  const t = useT();
  const reducedMotion = usePrefersReducedMotion();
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

  const canModify = advancedParams.length > 0;
  const modifiedParts = useMemo(
    () => getModifiedPartMap(schematic, currentValues, specMap),
    [schematic, currentValues, specMap],
  );
  const modCount = useMemo(
    () => countModifiedParts(product, currentValues),
    [product, currentValues],
  );

  const selectedPart = useMemo(
    () => schematic.parts.find((p) => p.id === selectedPartId) ?? null,
    [schematic, selectedPartId],
  );

  // 回路図の 2 つ以上のパーツにまたがるプリセット（年代違いの定数など）は、パーツごとの候補に混ぜず
  // 回路図の上に「回路ごと替える」として出す
  const groupPresets = useMemo(() => {
    return modPresets.filter((preset) => {
      const keys = Object.keys(preset.values);
      const touched = schematic.parts.filter((part) =>
        part.paramIds.some((id) => keys.includes(id)),
      );
      return touched.length > 1;
    });
  }, [schematic, modPresets]);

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

  const handleSelectPart = (partId: string) => {
    setSelectedPartId((prev) => (prev === partId ? null : partId));
  };

  useEffect(() => {
    if (selectedPartId && cardRef.current) {
      cardRef.current.scrollIntoView({ behavior: reducedMotion ? "instant" : "smooth", block: "nearest" });
    }
  }, [selectedPartId, reducedMotion]);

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

  const Diagram = schematic.Diagram;
  const selectedProvenanceLabel =
    selectedPart?.provenance && schematic.legend
      ? schematic.legend.find((l) => l.provenance === selectedPart.provenance)?.label
      : undefined;

  const modalTitle = (
    <span className="mod-modal-title">
      <span>{t("modifyModal.title", { name: product.name })}</span>
      {modCount > 0 && (
        <Chip tone="blocked">{t("common.modBadge", { count: String(modCount) })}</Chip>
      )}
    </span>
  );

  const modalFooter = canModify ? (
    <Button variant="secondary" disabled={modCount === 0} onClick={resetAll}>
      {t("modifyModal.resetAllLabel")}
    </Button>
  ) : undefined;

  return (
    <Modal
      open
      size="lg"
      onClose={onClose}
      title={modalTitle}
      closeLabel={t("modifyModal.closeAriaLabel")}
      footer={modalFooter}
    >
      <div className="mod-schematic-layout">
        <div className="mod-schematic-pane">
          {schematic.legend && schematic.legend.length > 0 && (
            <div className="mod-legend">
              {schematic.legend.map((item) => (
                <span key={item.provenance} className="mod-legend-item">
                  <span className={`mod-legend-dot prov-${item.provenance}`} />
                  {item.label}
                </span>
              ))}
            </div>
          )}
          {canModify && (
            <div className="mod-legend">
              <span className="mod-legend-item">
                <span className="mod-legend-dot stock" />
                {t("modifyModal.legend.stockLabel")}
              </span>
              <span className="mod-legend-item">
                <span className="mod-legend-dot changed" />
                {t("modifyModal.legend.changedLabel")}
              </span>
            </div>
          )}
          {groupPresets.length > 0 && (
            <div className="mod-part-section mod-group-presets">
              <div className="section-caption">{t("modifyModal.groupPresetsTitle")}</div>
              <div className="mod-chips">
                {groupPresets.map((preset) => (
                  <Button
                    key={preset.label}
                    size="sm"
                    variant={
                      presetMatches(preset, currentValues, specMap) ? "primary" : "secondary"
                    }
                    onClick={() => onApplyPreset(node.id, preset.values)}
                  >
                    {preset.label}
                  </Button>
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

        {selectedPart && (
          <div className="mod-detail-pane" ref={cardRef}>
            <Card>
              <div className="mod-part-body">
                <div className="mod-part-head">
                  <Chip
                    tone={
                      selectedPart.provenance
                        ? provenanceTone(selectedPart.provenance)
                        : modifiedParts[selectedPart.id]
                          ? "blocked"
                          : "accent"
                    }
                  >
                    {selectedPart.ref}
                  </Chip>
                  {selectedProvenanceLabel && (
                    <Chip tone={provenanceTone(selectedPart.provenance)}>
                      {selectedProvenanceLabel}
                    </Chip>
                  )}
                  <div className="mod-part-title">{selectedPart.title}</div>
                </div>
                <p className="mod-part-desc">{selectedPart.description}</p>

                {selectedPart.basis && (
                  <Alert tone="neutral" title={t("modifyModal.part.basisTitle")}>
                    {selectedPart.basis}
                  </Alert>
                )}

                {selectedPartPresets.length > 0 && (
                  <div className="mod-part-section">
                    <div className="section-caption">{t("modifyModal.part.presetsTitle")}</div>
                    <div className="mod-chips">
                      {selectedPartPresets.map((preset) => (
                        <Button
                          key={preset.label}
                          size="sm"
                          variant={
                            presetMatches(preset, currentValues, specMap)
                              ? "primary"
                              : "secondary"
                          }
                          onClick={() => onApplyPreset(node.id, preset.values)}
                        >
                          {preset.label}
                        </Button>
                      ))}
                    </div>
                  </div>
                )}

                {selectedPartSpecs.length > 0 && (
                  <div className="mod-part-section">
                    <div className="section-caption">{t("modifyModal.part.slidersTitle")}</div>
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

                {selectedPartSpecs.length > 0 && (
                  <div className="mod-part-footer">
                    <Button
                      block
                      variant="secondary"
                      disabled={!modifiedParts[selectedPart.id]}
                      onClick={resetSelectedPart}
                    >
                      {t("modifyModal.part.resetLabel")}
                    </Button>
                  </div>
                )}
              </div>
            </Card>
          </div>
        )}
      </div>
    </Modal>
  );
}
