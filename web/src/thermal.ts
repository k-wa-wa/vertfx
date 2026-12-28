import type { ThermalStatus } from "./api";

export interface ThermalDisplay {
  tempText: string;
  tone: "neutral" | "warn";
  throttled: boolean;
  occurred: boolean;
}

/**
 * サーバーから届いた CPU 温度・温度制限状態を表示用の値に整える。
 * 読めない環境（null / undefined）や 0℃ 以下の偽の値・非有限値では null を返す。
 */
export function describeThermal(thermal: ThermalStatus | null | undefined): ThermalDisplay | null {
  if (!thermal || !Number.isFinite(thermal.temp_c) || thermal.temp_c <= 0 || thermal.temp_c > 150) {
    return null;
  }
  const throttled = thermal.throttled === true;
  const occurred = thermal.throttled_occurred === true;
  return {
    tempText: thermal.temp_c.toFixed(1),
    tone: throttled ? "warn" : "neutral",
    throttled,
    occurred,
  };
}
