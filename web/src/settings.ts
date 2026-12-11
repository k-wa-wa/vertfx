import { useCallback, useState } from "react";

/** 端末ごとの表示の設定（localStorage に残す。サーバーには送らない） */
export interface Settings {
  /** 上のバーに計測値（入出力の音量・リミッター・DSP 負荷・未収束・入力途切）を出す */
  debug: boolean;
}

const KEY = "vertfx.settings";
const DEFAULTS: Settings = { debug: false };

function load(): Settings {
  try {
    const raw = localStorage.getItem(KEY);
    if (!raw) return DEFAULTS;
    return { ...DEFAULTS, ...(JSON.parse(raw) as Partial<Settings>) };
  } catch {
    // 壊れた値やプライベートブラウズで読めないときは既定で始める
    return DEFAULTS;
  }
}

export function useSettings(): [Settings, (patch: Partial<Settings>) => void] {
  const [settings, setSettings] = useState<Settings>(load);
  const update = useCallback((patch: Partial<Settings>) => {
    setSettings((prev) => {
      const next = { ...prev, ...patch };
      try {
        localStorage.setItem(KEY, JSON.stringify(next));
      } catch {
        // 保存できなくても、この画面の中では効かせる
      }
      return next;
    });
  }, []);
  return [settings, update];
}
