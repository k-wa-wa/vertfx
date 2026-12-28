import { SelectField } from "@nuage/ui";
import type { DeviceInfo } from "../api";
import { useT } from "../i18n/t";
import { formatInputPort, formatOutputPort, parsePort } from "../params";

/** 入出力のポートの選択欄。既定（WAV・ブラウザ）と、インターフェースごとのチャンネルを並べる */
export function PortSelect({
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
