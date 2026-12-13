import type { Settings } from "./settings";

const BUFFER_SIZES: { value: number; label: string }[] = [
  { value: 32, label: "32（約 0.7ms）" },
  { value: 64, label: "64（約 1.3ms）" },
  { value: 128, label: "128（約 2.7ms・既定）" },
  { value: 256, label: "256（約 5.3ms）" },
  { value: 512, label: "512（約 10.7ms）" },
  { value: 0, label: "デバイスの既定" },
];

interface Props {
  settings: Settings;
  bufferSize: number;
  onChange: (patch: Partial<Settings>) => void;
  onChangeBufferSize: (size: number) => void;
  onClose: () => void;
}

/** 設定（デバッグモードはこの端末だけ、バッファサイズはサーバー全体） */
export function SettingsModal({
  settings,
  bufferSize,
  onChange,
  onChangeBufferSize,
  onClose,
}: Props) {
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
        <div className="settings-body">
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
          <p className="settings-note">デバッグモードはこの端末だけに効く。</p>
        </div>
      </div>
    </div>
  );
}
