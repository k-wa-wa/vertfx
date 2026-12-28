import { SelectField } from "@nuage/ui";
import type { ReactNode } from "react";
import type { GraphNode, ParamSpec, ServerState, Status } from "../api";
import type { PlayerStats } from "../audio";
import { useT } from "../i18n/t";
import { PortSelect } from "./PortSelect";

const BUFFERS = [80, 150, 300, 600];

interface OutputSectionProps {
  node: GraphNode;
  state: ServerState;
  status: Status | null;
  normalParams: ParamSpec[];
  listeningThis: boolean;
  bufferMs: number;
  stats: PlayerStats | null;
  debug: boolean;
  devUnavailable: boolean;
  renderKnob: (p: ParamSpec) => ReactNode;
  onSelectPort: (nodeId: string, port: string) => void;
  onChangeBufferMs: (ms: number) => void;
}

/** 出力ノード固有の操作（ポート・ブラウザ出力のバッファ・つまみ・警告） */
export function OutputSection({
  node,
  state,
  status,
  normalParams,
  listeningThis,
  bufferMs,
  stats,
  debug,
  devUnavailable,
  renderKnob,
  onSelectPort,
  onChangeBufferMs,
}: OutputSectionProps) {
  const t = useT();
  const isBrowserOut = node.port === "browser";
  const meter = status?.node_meters?.[node.id];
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

  return (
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
  );
}
