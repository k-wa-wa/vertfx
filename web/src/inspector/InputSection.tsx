import { SelectField } from "@nuage/ui";
import type { ReactNode } from "react";
import type { GraphNode, ParamSpec, ServerState, Status } from "../api";
import { useT } from "../i18n/t";
import { SeekBar } from "../SeekBar";
import { PortSelect } from "./PortSelect";

interface InputSectionProps {
  node: GraphNode;
  state: ServerState;
  status: Status | null;
  normalParams: ParamSpec[];
  debug: boolean;
  devUnavailable: boolean;
  renderKnob: (p: ParamSpec) => ReactNode;
  onSelectPort: (nodeId: string, port: string) => void;
  onSelectSample: (nodeId: string, sampleId: number) => void;
  onSeek: (nodeId: string, pos: number) => void;
}

/** 入力ノード固有の操作（ポート・WAV サンプル・シーク・つまみ） */
export function InputSection({
  node,
  state,
  status,
  normalParams,
  debug,
  devUnavailable,
  renderKnob,
  onSelectPort,
  onSelectSample,
  onSeek,
}: InputSectionProps) {
  const t = useT();
  const isWav = node.port === "wav";
  const noInterface = state.interface === "none";
  const underruns = status?.input_underruns ?? 0;
  const meter = status?.node_meters?.[node.id];
  const sample = state.samples.find((s) => s.name === node.sample);
  const position = meter?.position ?? 0;

  return (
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
  );
}
