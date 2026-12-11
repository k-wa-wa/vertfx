import type { Settings } from "./settings";

interface Props {
  settings: Settings;
  onChange: (patch: Partial<Settings>) => void;
  onClose: () => void;
}

/** 設定（この端末だけに効く） */
export function SettingsModal({ settings, onChange, onClose }: Props) {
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
        <div className="settings-body">
          <label className="settings-row">
            <span className="settings-text">
              <span className="settings-label">デバッグモード</span>
              <span className="settings-desc">
                上のバーに、リミッター・DSP 負荷・未収束を出し、箱に処理負荷を出す
              </span>
            </span>
            <input
              type="checkbox"
              className="settings-switch"
              role="switch"
              checked={settings.debug}
              onChange={(e) => onChange({ debug: e.target.checked })}
            />
          </label>
          <p className="settings-note">この端末だけに効く。</p>
        </div>
      </div>
    </div>
  );
}
