import { Alert, Button, Chip, IconButton, Modal } from "@nuage/ui";
import { Power, Trash2, X } from "lucide-react";
import { useMemo, useState } from "react";
import type { GraphNode, Live, LiveOp, ParamSpec, Product, ServerState, Status } from "./api";
import type { PlayerStats } from "./audio";
import { getGearDisplayName } from "./gearLooks";
import { useT } from "./i18n/t";
import { EffectSection } from "./inspector/EffectSection";
import { InputSection } from "./inspector/InputSection";
import { OutputSection } from "./inspector/OutputSection";
import { Knob } from "./Knob";
import { fmtParamValue, fromNorm, parsePort, partitionPresets, toNorm } from "./params";
import { countModifiedParts, getSchematic } from "./schematics";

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

  const isBrowserOut = node.port === "browser";
  const listeningThis = listeningOutId === node.id;
  const listenToggles = isOutput && isBrowserOut;
  const powerOn = listenToggles ? listeningThis : !node.bypass;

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

        {isInput && (
          <InputSection
            node={node}
            state={state}
            status={status}
            normalParams={normalParams}
            debug={debug}
            devUnavailable={devUnavailable}
            renderKnob={renderKnob}
            onSelectPort={onSelectPort}
            onSelectSample={onSelectSample}
            onSeek={onSeek}
          />
        )}

        {isOutput && (
          <OutputSection
            node={node}
            state={state}
            status={status}
            normalParams={normalParams}
            listeningThis={listeningThis}
            bufferMs={bufferMs}
            stats={stats}
            debug={debug}
            devUnavailable={devUnavailable}
            renderKnob={renderKnob}
            onSelectPort={onSelectPort}
            onChangeBufferMs={onChangeBufferMs}
          />
        )}

        {isEffect && (
          <EffectSection
            node={node}
            state={state}
            paramValues={paramValues}
            specMap={specMap}
            variants={variants}
            selectedVariant={selectedVariant}
            normalParams={normalParams}
            normalPresets={normalPresets}
            switchParams={switchParams}
            valOf={valOf}
            renderKnob={renderKnob}
            onChangeParam={onChangeParam}
            onApplyPreset={onApplyPreset}
            live={live}
            onLiveOp={onLiveOp}
          />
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
