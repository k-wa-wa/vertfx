import { useState } from "react";

import type { SystemState } from "./api";
import { SystemSettings } from "./SystemSettings";
import { WifiSettings } from "./WifiSettings";

const BUFFER_SIZES: { value: number; label: string }[] = [
  { value: 32, label: "32（約 0.7ms）" },
  { value: 64, label: "64（約 1.3ms）" },
  { value: 128, label: "128（約 2.7ms・既定）" },
  { value: 256, label: "256（約 5.3ms）" },
  { value: 512, label: "512（約 10.7ms）" },
  { value: 0, label: "デバイスの既定" },
];

export type SettingsTab = "general" | "wifi" | "system";

interface Props {
  bufferSize: number;
  system: SystemState | null;
  initialTab?: SettingsTab;
  isCaptiveLaunch?: boolean;
  onChangeBufferSize: (size: number) => void;
  onSystemChange: (s: SystemState) => void;
  onClose: () => void;
}

/** 設定（一般・Wi-Fi・本体更新と開発者モード。すべて本体側に保存される） */
export function SettingsModal({
  bufferSize,
  system,
  initialTab = "general",
  isCaptiveLaunch = false,
  onChangeBufferSize,
  onSystemChange,
  onClose,
}: Props) {
  const [tab, setTab] = useState<SettingsTab>(initialTab);
  const hasPreset = BUFFER_SIZES.some((o) => o.value === bufferSize);
  return (
    <div className="browser-backdrop" onClick={onClose}>
      <div
        className="settings-modal"
        role="dialog"
        aria-modal="true"
        aria-label="設定"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="browser-title-row settings-head">
          <h2>設定</h2>
          <button
            type="button"
            className="icon-close"
            onClick={onClose}
            aria-label="閉じる"
          >
            ✕
          </button>
        </div>
        <div className="settings-tabs" role="tablist" aria-label="設定の種類">
          <button
            type="button"
            role="tab"
            aria-selected={tab === "general"}
            className={`settings-tab ${tab === "general" ? "is-active" : ""}`}
            onClick={() => setTab("general")}
          >
            一般
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "wifi"}
            className={`settings-tab ${tab === "wifi" ? "is-active" : ""}`}
            onClick={() => setTab("wifi")}
          >
            Wi-Fi
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "system"}
            className={`settings-tab ${tab === "system" ? "is-active" : ""}`}
            onClick={() => setTab("system")}
          >
            システム
            {system?.update.rollback && <span className="settings-tab-dot" aria-label="通知あり" />}
          </button>
        </div>
        <div className="settings-body">
          {tab === "general" ? (
            <>
              <div className="settings-row settings-row-static">
                <label className="settings-text" htmlFor="settings-buffer-size">
                  <span className="settings-label">I/F バッファサイズ</span>
                  <span className="settings-desc">
                    小さいほど低遅延、大きいほど安定（変更時は一瞬途切れる。サーバー全体）
                  </span>
                </label>
                <select
                  id="settings-buffer-size"
                  className="settings-select"
                  value={bufferSize}
                  onChange={(e) => onChangeBufferSize(Number(e.target.value))}
                >
                  {!hasPreset && <option value={bufferSize}>{bufferSize} サンプル</option>}
                  {BUFFER_SIZES.map((o) => (
                    <option key={o.value} value={o.value}>
                      {o.label}
                    </option>
                  ))}
                </select>
              </div>
              <p className="settings-note">
                計測表示・SSH・OS の更新は「システム」タブにある。
              </p>
            </>
          ) : tab === "wifi" ? (
            <WifiSettings isCaptiveLaunch={isCaptiveLaunch} />
          ) : (
            <SystemSettings system={system} onSystemChange={onSystemChange} />
          )}
        </div>
      </div>
    </div>
  );
}
