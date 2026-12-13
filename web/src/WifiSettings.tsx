import { useCallback, useEffect, useState } from "react";
import {
  connectWifi,
  deleteSavedWifi,
  dismissWifiError,
  fetchWifiState,
  scanWifi,
  useSavedWifi,
  type WifiState,
} from "./api";

interface Props {
  isCaptiveLaunch: boolean;
}

function formatScanTime(unixSecs: number): string {
  const d = new Date(unixSecs * 1000);
  return d.toLocaleTimeString("ja-JP", { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

function modeLabel(state: WifiState): string {
  switch (state.mode) {
    case "ap":
      return `AP モード（${state.ap_ssid ?? "vertfx"}）`;
    case "client":
      return `接続中（${state.active_ssid ?? ""}）`;
    case "disconnected":
      return "未接続（探索中）";
    case "unavailable":
      return "利用不可";
  }
}

export function WifiSettings({ isCaptiveLaunch }: Props) {
  const [wifi, setWifi] = useState<WifiState | null>(null);
  const [loading, setLoading] = useState(true);
  const [scanning, setScanning] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copiedMsg, setCopiedMsg] = useState<string | null>(null);

  const [ssid, setSsid] = useState("");
  const [password, setPassword] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [hidden, setHidden] = useState(false);
  const [switchingTo, setSwitchingTo] = useState<string | null>(null);

  const reload = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const data = await fetchWifiState();
      setWifi(data);
    } catch (e) {
      setError(`Wi-Fi 状態を取得できない: ${e instanceof Error ? e.message : String(e)}`);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload]);

  const handleScan = async () => {
    setScanning(true);
    setError(null);
    try {
      const data = await scanWifi();
      setWifi(data);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setScanning(false);
    }
  };

  const handleConnect = async (e: React.FormEvent) => {
    e.preventDefault();
    const target = ssid.trim();
    if (!target) {
      setError("SSID を入力する");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const res = await connectWifi(target, password, hidden);
      setSwitchingTo(res.ssid);
      setPassword("");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleUseSaved = async (uuid: string) => {
    setBusy(true);
    setError(null);
    try {
      const res = await useSavedWifi(uuid);
      setSwitchingTo(res.ssid);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async (uuid: string) => {
    setBusy(true);
    setError(null);
    try {
      await deleteSavedWifi(uuid);
      await reload();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDismissLastError = async () => {
    try {
      await dismissWifiError();
      setWifi((prev) => (prev ? { ...prev, last_error: null } : prev));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const copyText = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedMsg("URL をコピーした");
      window.setTimeout(() => setCopiedMsg(null), 2500);
    } catch {
      setCopiedMsg("コピーできない場合は URL を長押しして開く");
    }
  };

  if (loading && !wifi) {
    return <p className="settings-note">Wi-Fi の状態を読み込んでいる…</p>;
  }

  if (wifi && !wifi.available) {
    return (
      <div className="wifi-box wifi-unavailable">
        <p className="wifi-box-title">この環境では Wi-Fi の設定はできない</p>
        <p className="settings-desc">
          {wifi.unavailable_reason ?? "NetworkManager が利用できない環境である。"}
        </p>
      </div>
    );
  }

  return (
    <div className="wifi-panel">
      {error && (
        <div className="wifi-alert wifi-alert-error" role="alert">
          <span>{error}</span>
          <button type="button" className="wifi-link-btn" onClick={() => setError(null)}>
            閉じる
          </button>
        </div>
      )}

      {wifi?.last_error && (
        <div className="wifi-alert wifi-alert-warn" role="alert">
          <div>
            <strong>前回の接続に失敗した（{wifi.last_error.ssid}）</strong>
            <p>{wifi.last_error.reason}</p>
          </div>
          <button
            type="button"
            className="wifi-link-btn"
            onClick={() => void handleDismissLastError()}
          >
            確認
          </button>
        </div>
      )}

      {switchingTo && (
        <div className="wifi-alert wifi-alert-info" role="status">
          <p>
            <strong>「{switchingTo}」へ接続を開始する。</strong>
            このあと Pi のアクセスポイントは終了するため、iPad やスマホも
            <strong>「{switchingTo}」</strong>に戻り、下の URL を開くこと。
          </p>
          <div className="wifi-url-row">
            <a href="http://vertfx.local:8787" className="wifi-url-link">
              http://vertfx.local:8787
            </a>
            <button
              type="button"
              className="wifi-small-btn"
              onClick={() => void copyText("http://vertfx.local:8787")}
            >
              URL をコピー
            </button>
          </div>
          {copiedMsg && <p className="settings-note">{copiedMsg}</p>}
        </div>
      )}

      {wifi && (
        <div className="wifi-box">
          <div className="wifi-status-row">
            <span className="settings-label">現在の状態</span>
            <button
              type="button"
              className="wifi-small-btn"
              onClick={() => void reload()}
              disabled={loading || busy}
            >
              更新
            </button>
          </div>
          <dl className="wifi-status-grid">
            <dt>状態</dt>
            <dd>{modeLabel(wifi)}</dd>
            <dt>アドレス</dt>
            <dd>{wifi.ip ?? "未取得"}</dd>
            <dt>接続先 URL</dt>
            <dd>
              {wifi.mode === "ap"
                ? "http://192.168.4.1:8787"
                : "http://vertfx.local:8787"}
            </dd>
          </dl>
        </div>
      )}

      {(isCaptiveLaunch || wifi?.mode === "ap") && (
        <div className="wifi-box wifi-cna-box">
          <p className="settings-desc">
            自動表示の簡易ブラウザ（CNA）から開いたまま Wi-Fi 設定を進められる。
            Safari で開く場合は「キャンセル」→「インターネットを使わずに使用」を選び、
            下の URL を開くこと（別のネットワークを選ぶと切断される）。
          </p>
          <div className="wifi-url-row">
            <a
              href="http://192.168.4.1:8787/"
              target="_blank"
              rel="noopener noreferrer"
              className="wifi-url-link"
            >
              Safari で開く（http://192.168.4.1:8787）
            </a>
            <button
              type="button"
              className="wifi-small-btn"
              onClick={() => void copyText("http://192.168.4.1:8787")}
            >
              コピー
            </button>
          </div>
          {copiedMsg && <p className="settings-note">{copiedMsg}</p>}
        </div>
      )}

      <div className="wifi-box">
        <div className="wifi-status-row">
          <div>
            <span className="settings-label">周辺の Wi-Fi</span>
            <p className="settings-desc">
              {wifi?.scanned_at
                ? `取得時刻: ${formatScanTime(wifi.scanned_at)}${wifi.scan_from_cache ? "（AP 開始前の一覧）" : ""}`
                : "一覧がまだ無い"}
            </p>
          </div>
          <button
            type="button"
            className="wifi-small-btn"
            onClick={() => void handleScan()}
            disabled={scanning || busy}
          >
            {scanning ? "スキャン中…" : "再スキャン"}
          </button>
        </div>
        {wifi?.scan_note && <p className="settings-note">{wifi.scan_note}</p>}

        {wifi && wifi.networks.length > 0 ? (
          <ul className="wifi-list">
            {wifi.networks.map((n) => (
              <li key={n.ssid}>
                <button
                  type="button"
                  className={`wifi-net-btn ${ssid === n.ssid ? "is-selected" : ""}`}
                  onClick={() => {
                    setSsid(n.ssid);
                    setHidden(false);
                  }}
                >
                  <span className="wifi-net-name">
                    {n.ssid}
                    {n.in_use && <span className="wifi-badge">接続中</span>}
                  </span>
                  <span className="wifi-net-meta">
                    {n.security ? n.security : "公開"} · {n.signal}%
                  </span>
                </button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="settings-note">
            周辺のネットワークが見つからない。下の欄に SSID を手入力できる。
          </p>
        )}

        <form className="wifi-form" onSubmit={(e) => void handleConnect(e)}>
          <label className="wifi-field">
            <span>SSID（ネットワーク名）</span>
            <input
              type="text"
              value={ssid}
              onChange={(e) => setSsid(e.target.value)}
              placeholder="自宅の Wi-Fi や iPhone のテザリング名"
              autoCapitalize="none"
              autoCorrect="off"
            />
          </label>
          <label className="wifi-checkbox">
            <input
              type="checkbox"
              checked={hidden}
              onChange={(e) => setHidden(e.target.checked)}
            />
            <span>一覧に出ない・隠れたネットワーク（ステルス SSID）</span>
          </label>
          <label className="wifi-field">
            <span>パスワード（公開 Wi-Fi は空欄）</span>
            <div className="wifi-pw-row">
              <input
                type={showPassword ? "text" : "password"}
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder="8〜63 文字"
                autoCapitalize="none"
                autoCorrect="off"
              />
              <button
                type="button"
                className="wifi-small-btn"
                onClick={() => setShowPassword((v) => !v)}
              >
                {showPassword ? "隠す" : "表示"}
              </button>
            </div>
          </label>
          <button type="submit" className="wifi-primary-btn" disabled={busy}>
            {busy ? "設定中…" : "保存してこの Wi-Fi につなぐ"}
          </button>
        </form>
      </div>

      <div className="wifi-box">
        <span className="settings-label">保存済みの Wi-Fi</span>
        {wifi && wifi.saved.length > 0 ? (
          <ul className="wifi-list">
            {wifi.saved.map((s) => (
              <li key={s.uuid} className="wifi-saved-row">
                <div className="wifi-saved-info">
                  <strong>{s.ssid}</strong>
                  {s.active && <span className="wifi-badge">接続中</span>}
                </div>
                <div className="wifi-saved-actions">
                  {!s.active && (
                    <button
                      type="button"
                      className="wifi-small-btn"
                      disabled={busy}
                      onClick={() => void handleUseSaved(s.uuid)}
                    >
                      つなぐ
                    </button>
                  )}
                  <button
                    type="button"
                    className="wifi-small-btn wifi-danger-btn"
                    disabled={busy}
                    onClick={() => void handleDelete(s.uuid)}
                  >
                    削除
                  </button>
                </div>
              </li>
            ))}
          </ul>
        ) : (
          <p className="settings-note">保存済みの Wi-Fi はまだ無い。</p>
        )}
      </div>
    </div>
  );
}
