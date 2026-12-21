import type { DeviceInfo, ParamSpec, Preset } from "./api";
import { t } from "./i18n/t";

function clamp(v: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, v));
}

/** パラメータの実数値を 0..1 の正規化値に変換する。 */
export function toNorm(p: ParamSpec, v: number): number {
  if (p.max <= p.min) return 0;
  if (p.scale === "log" && p.min > 0 && p.max > 0) {
    const safe = clamp(v, p.min, p.max);
    return clamp(Math.log(safe / p.min) / Math.log(p.max / p.min), 0, 1);
  }
  return clamp((v - p.min) / (p.max - p.min), 0, 1);
}

/** 0..1 の正規化値をパラメータの実数値に変換する。 */
export function fromNorm(p: ParamSpec, n: number): number {
  const c = clamp(n, 0, 1);
  if (p.max <= p.min) return p.min;
  if (p.scale === "log" && p.min > 0 && p.max > 0) {
    return p.min * Math.pow(p.max / p.min, c);
  }
  return p.min + c * (p.max - p.min);
}

/** display 指定（dial / db / value）に合わせて値を整形する。 */
export function fmtParamValue(p: ParamSpec, v: number): string {
  if (p.display === "dial") {
    return (toNorm(p, v) * 10).toFixed(1);
  }
  if (p.display === "db") {
    return `${v > 0 ? "+" : ""}${v.toFixed(1)} dB`;
  }
  if (v !== 0 && Math.abs(v) < 1e-3) {
    return p.unit ? `${v.toExponential(2)} ${p.unit}` : v.toExponential(2);
  }
  if (p.unit === "") {
    return v.toFixed(3);
  }
  const digits = Math.abs(v) >= 100 ? 0 : Math.abs(v) >= 10 ? 1 : 2;
  return `${v.toFixed(digits)} ${p.unit}`;
}

/** 値の現在値と目標値が許容誤差内で一致しているかを判定する。 */
function approxMatches(current: number, target: number, relTol: number): boolean {
  if (target === 0) return Math.abs(current) < 1e-6;
  return Math.abs(current - target) / Math.max(Math.abs(target), 1e-30) < relTol;
}

/** パラメータが純正値（default）と一致しているかを判定する。 */
export function isParamDefault(p: ParamSpec, value: number | undefined): boolean {
  const current = value ?? p.default;
  return approxMatches(current, p.default, 1e-4);
}

/** 現在のノード値がプリセットとほぼ一致しているかを判定する。 */
export function presetMatches(
  preset: Preset,
  values: Record<string, number>,
  specMap: Record<string, ParamSpec>,
): boolean {
  const entries = Object.entries(preset.values);
  if (entries.length === 0) return false;
  return entries.every(([id, target]) => {
    const current = values[id] ?? specMap[id]?.default;
    if (current === undefined) return false;
    return approxMatches(current, target, 0.02);
  });
}

/**
 * プリセットを「通常（パネルに出す）」と「改造用（advanced パラメータのみに触れる）」に分ける。
 */
export function partitionPresets(
  presets: Preset[] | undefined,
  specMap: Record<string, ParamSpec>,
): { normalPresets: Preset[]; modPresets: Preset[] } {
  const normalPresets: Preset[] = [];
  const modPresets: Preset[] = [];
  for (const preset of presets ?? []) {
    const keys = Object.keys(preset.values);
    if (keys.length > 0 && keys.every((k) => specMap[k]?.advanced === true)) {
      modPresets.push(preset);
    } else {
      normalPresets.push(preset);
    }
  }
  return { normalPresets, modPresets };
}

/** ジャンル ID に対応するスタイル識別子を返す。 */
export function genreToneClass(genre?: string): string {
  switch (genre) {
    case "drive":
      return "tone-drive";
    case "amp":
      return "tone-amp";
    case "cab":
      return "tone-cab";
    case "io":
      return "tone-io";
    case "space":
      return "tone-other";
    default:
      return "tone-other";
  }
}

/** 入力ノードの port 表示文字列を返す。 */
/** ch:<番号>@<デバイスの id> を分ける。それ以外は null */
export function parsePort(port: string): { ch: number; dev: string } | null {
  const m = /^ch:(\d+)@(.+)$/.exec(port);
  return m ? { ch: Number(m[1]), dev: m[2] } : null;
}

function deviceLabel(dev: string, devices: DeviceInfo[]): string {
  return devices.find((d) => d.id === dev)?.label ?? t("pedalNode.port.missingInterfaceText");
}

/** 入力ノードの port 表示文字列を返す。 */
export function formatInputPort(port: string, sample: string | undefined, devices: DeviceInfo[]): string {
  if (port === "wav") {
    return sample ? t("pedalNode.port.wavSampleText", { sample }) : t("common.wav");
  }
  const p = parsePort(port);
  return p
    ? t("pedalNode.port.interfaceInText", { device: deviceLabel(p.dev, devices), channel: String(p.ch) })
    : port || t("pedalNode.port.inputUnsetText");
}

/** 出力ノードの port 表示文字列を返す。 */
export function formatOutputPort(port: string, devices: DeviceInfo[]): string {
  if (port === "browser") {
    return t("common.browser");
  }
  const p = parsePort(port);
  return p
    ? t("pedalNode.port.interfaceOutText", { device: deviceLabel(p.dev, devices), channel: String(p.ch) })
    : port || t("pedalNode.port.outputUnsetText");
}
