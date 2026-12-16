import {
  Alert,
  Button,
  Chip,
  EmptyState,
  IconButton,
  ListItem,
  ListSection,
  LoadingState,
  TextField,
  Toggle,
  useToast,
  type Tone,
} from "@nuage/ui";
import { Eye, EyeOff } from "lucide-react";
import { useState, type Dispatch, type SetStateAction } from "react";
import {
  connectWifi,
  deleteSavedWifi,
  dismissWifiError,
  scanWifi,
  useSavedWifi,
  type WifiMode,
  type WifiState,
} from "./api";

interface Props {
  wifi: WifiState | null;
  loading: boolean;
  wifiError: string | null;
  isCaptiveLaunch: boolean;
  onWifiChange: Dispatch<SetStateAction<WifiState | null>>;
  onReload: () => Promise<void>;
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

function modeTone(mode: WifiMode): Tone {
  switch (mode) {
    case "ap":
      return "accent";
    case "client":
      return "success";
    case "disconnected":
      return "neutral";
    case "unavailable":
      return "warn";
  }
}

export function WifiSettings({
  wifi,
  loading,
  wifiError,
  isCaptiveLaunch,
  onWifiChange,
  onReload,
}: Props) {
  const toast = useToast();
  const [scanning, setScanning] = useState(false);
  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [dismissedLoadError, setDismissedLoadError] = useState<string | null>(null);

  const [ssid, setSsid] = useState("");
  const [password, setPassword] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [hidden, setHidden] = useState(false);
  const [switchingTo, setSwitchingTo] = useState<string | null>(null);

  const handleReload = () => {
    setDismissedLoadError(null);
    return onReload();
  };

  const handleScan = async () => {
    setScanning(true);
    setActionError(null);
    try {
      const data = await scanWifi();
      onWifiChange(data);
    } catch (e) {
      setActionError(e instanceof Error ? e.message : String(e));
    } finally {
      setScanning(false);
    }
  };

  const handleConnect = async (e: React.FormEvent) => {
    e.preventDefault();
    const target = ssid.trim();
    if (!target) {
      setActionError("SSID を入力する");
      return;
    }
    setBusy(true);
    setActionError(null);
    try {
      const res = await connectWifi(target, password, hidden);
      setSwitchingTo(res.ssid);
      setPassword("");
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleUseSaved = async (uuid: string) => {
    setBusy(true);
    setActionError(null);
    try {
      const res = await useSavedWifi(uuid);
      setSwitchingTo(res.ssid);
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async (uuid: string) => {
    setBusy(true);
    setActionError(null);
    try {
      await deleteSavedWifi(uuid);
      await handleReload();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDismissLastError = async () => {
    setBusy(true);
    setActionError(null);
    try {
      await dismissWifiError();
      onWifiChange((prev) => (prev ? { ...prev, last_error: null } : prev));
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const copyText = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      toast("URL をコピーした", "success");
    } catch {
      toast("コピーできない場合は URL を長押しして開く", "warn");
    }
  };

  if (loading && !wifi) {
    return <LoadingState fill message="Wi-Fi の状態を読み込んでいる…" />;
  }

  if (wifiError && !wifi) {
    return (
      <div className="settings-stack">
        <Alert tone="warn" title="Wi-Fi 状態を取得できない">
          <div className="settings-alert-stack">
            <p>{wifiError}</p>
            <div>
              <Button size="sm" variant="secondary" onClick={() => void handleReload()}>
                再試行
              </Button>
            </div>
          </div>
        </Alert>
      </div>
    );
  }

  if (wifi && !wifi.available) {
    return (
      <div className="settings-stack">
        <EmptyState>
          {wifi.unavailable_reason ??
            "この環境では Wi-Fi の設定はできない（NetworkManager が利用できない環境である）。"}
        </EmptyState>
      </div>
    );
  }

  const visibleLoadError =
    wifiError && wifiError !== dismissedLoadError ? wifiError : null;
  const visibleError = actionError ?? visibleLoadError;

  const scanFooterParts: string[] = [];
  if (wifi?.scanned_at) {
    scanFooterParts.push(
      `取得時刻: ${formatScanTime(wifi.scanned_at)}${wifi.scan_from_cache ? "（AP 開始前の一覧）" : ""}`,
    );
  } else {
    scanFooterParts.push("一覧がまだ無い");
  }
  if (wifi?.scan_note) {
    scanFooterParts.push(wifi.scan_note);
  }

  return (
    <div className="settings-stack">
      {visibleError && (
        <Alert tone="warn">
          <div className="settings-alert-row">
            <span>{visibleError}</span>
            <div className="settings-inline-actions">
              {visibleLoadError && !actionError && (
                <Button size="sm" variant="secondary" onClick={() => void handleReload()}>
                  再試行
                </Button>
              )}
              <Button
                size="sm"
                variant="ghost"
                onClick={() => {
                  if (actionError) {
                    setActionError(null);
                  } else if (wifiError) {
                    setDismissedLoadError(wifiError);
                  }
                }}
              >
                閉じる
              </Button>
            </div>
          </div>
        </Alert>
      )}

      {wifi?.last_error && (
        <Alert tone="warn" title={`前回の接続に失敗（${wifi.last_error.ssid}）`}>
          <div className="settings-alert-stack">
            <p>{wifi.last_error.reason}</p>
            <div>
              <Button
                size="sm"
                variant="secondary"
                disabled={busy}
                onClick={() => void handleDismissLastError()}
              >
                確認
              </Button>
            </div>
          </div>
        </Alert>
      )}

      {switchingTo && (
        <Alert tone="accent" title={`「${switchingTo}」へ接続を開始した`}>
          <div className="settings-alert-stack">
            <p>
              このあと Pi のアクセスポイントは終了するため、iPad やスマホも
              <strong>「{switchingTo}」</strong>に戻り、下の URL を開くこと。
            </p>
            <div className="wifi-url-row">
              <a href="http://vertfx.local:8787" className="wifi-url-link">
                http://vertfx.local:8787
              </a>
              <Button
                size="sm"
                variant="secondary"
                onClick={() => void copyText("http://vertfx.local:8787")}
              >
                URL をコピー
              </Button>
            </div>
          </div>
        </Alert>
      )}

      {(isCaptiveLaunch || wifi?.mode === "ap") && (
        <Alert tone="accent">
          <div className="settings-alert-stack">
            <p>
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
              <Button
                size="sm"
                variant="secondary"
                onClick={() => void copyText("http://192.168.4.1:8787")}
              >
                コピー
              </Button>
            </div>
          </div>
        </Alert>
      )}

      {wifi && (
        <ListSection title="現在の状態">
          <ListItem
            title="状態"
            end={<Chip tone={modeTone(wifi.mode)}>{modeLabel(wifi)}</Chip>}
          />
          <ListItem title="アドレス" end={wifi.ip ?? "未取得"} />
          <ListItem
            title="接続先 URL"
            end={
              <span className="settings-url-value">
                {wifi.mode === "ap" ? "http://192.168.4.1:8787" : "http://vertfx.local:8787"}
              </span>
            }
          />
          <div className="settings-list-action">
            <Button
              size="sm"
              variant="secondary"
              loading={loading}
              disabled={busy}
              onClick={() => void handleReload()}
            >
              状態を更新
            </Button>
          </div>
        </ListSection>
      )}

      <ListSection title="周辺の Wi-Fi" footer={scanFooterParts.join(" · ")}>
        {wifi && wifi.networks.length > 0 ? (
          wifi.networks.map((n) => (
            <ListItem
              key={n.ssid}
              title={n.ssid}
              subtitle={`${n.security ? n.security : "公開"} · ${n.signal}%`}
              selected={ssid === n.ssid}
              end={n.in_use ? <Chip tone="success">接続中</Chip> : undefined}
              onClick={() => {
                setSsid(n.ssid);
                setHidden(false);
              }}
            />
          ))
        ) : (
          <div className="settings-list-note">
            周辺のネットワークが見つからない。下の欄に SSID を手入力できる。
          </div>
        )}
        <div className="settings-list-action">
          <Button
            size="sm"
            variant="secondary"
            loading={scanning}
            disabled={busy}
            onClick={() => void handleScan()}
          >
            再スキャン
          </Button>
        </div>
      </ListSection>

      <ListSection title="ネットワークに接続">
        <form className="settings-form" onSubmit={(e) => void handleConnect(e)}>
          <div className="settings-form-fields">
            <TextField
              label="SSID（ネットワーク名）"
              value={ssid}
              onChange={(e) => setSsid(e.target.value)}
              placeholder="自宅の Wi-Fi や iPhone のテザリング名"
              autoCapitalize="none"
              autoCorrect="off"
            />
            <div className="wifi-pw-field">
              <TextField
                label="パスワード（公開 Wi-Fi は空欄）"
                type={showPassword ? "text" : "password"}
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder="8〜63 文字"
                autoCapitalize="none"
                autoCorrect="off"
                className="wifi-pw-input"
              />
              <IconButton
                label={showPassword ? "パスワードを隠す" : "パスワードを表示"}
                icon={
                  showPassword ? (
                    <EyeOff size={18} aria-hidden="true" />
                  ) : (
                    <Eye size={18} aria-hidden="true" />
                  )
                }
                variant="ghost"
                onClick={() => setShowPassword((v) => !v)}
              />
            </div>
          </div>
          <ListItem
            title="隠れたネットワーク（ステルス SSID）"
            subtitle="一覧に出ないネットワークへ接続する"
            end={
              <Toggle
                label="隠れたネットワーク（ステルス SSID）"
                checked={hidden}
                onChange={setHidden}
              />
            }
          />
          <div className="settings-form-submit">
            <Button type="submit" variant="primary" block loading={busy}>
              保存してこの Wi-Fi につなぐ
            </Button>
          </div>
        </form>
      </ListSection>

      <ListSection title="保存済みの Wi-Fi">
        {wifi && wifi.saved.length > 0 ? (
          wifi.saved.map((s) => (
            <ListItem
              key={s.uuid}
              title={s.ssid}
              end={
                <div className="settings-inline-actions">
                  {s.active && <Chip tone="success">接続中</Chip>}
                  {!s.active && (
                    <Button
                      size="sm"
                      variant="secondary"
                      disabled={busy}
                      onClick={() => void handleUseSaved(s.uuid)}
                    >
                      つなぐ
                    </Button>
                  )}
                  <Button
                    size="sm"
                    variant="danger"
                    disabled={busy}
                    onClick={() => void handleDelete(s.uuid)}
                  >
                    削除
                  </Button>
                </div>
              }
            />
          ))
        ) : (
          <div className="settings-list-note">保存済みの Wi-Fi はまだ無い。</div>
        )}
      </ListSection>
    </div>
  );
}
