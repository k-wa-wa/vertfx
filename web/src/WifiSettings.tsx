import {
  Alert,
  Button,
  EmptyState,
  IconButton,
  ListItem,
  ListSection,
  LoadingState,
  Modal,
  SelectField,
  Spinner,
  TextField,
} from "@nuage/ui";
import { Check, Eye, EyeOff, Info, LockKeyhole, Wifi, WifiHigh, WifiLow, WifiZero } from "lucide-react";
import { QRCodeSVG } from "qrcode.react";
import { useEffect, useState, type Dispatch, type SetStateAction } from "react";
import {
  cancelWifiAp,
  connectWifi,
  deleteSavedWifi,
  dismissWifiError,
  fetchWifiState,
  scanWifi,
  startWifiAp,
  useSavedWifi,
  type SavedWifi,
  type WifiNetwork,
  type WifiState,
} from "./api";

interface Props {
  wifi: WifiState | null;
  loading: boolean;
  wifiError: string | null;
  hostname: string;
  isKiosk: boolean;
  onWifiChange: Dispatch<SetStateAction<WifiState | null>>;
  onReload: () => Promise<void>;
}

const URL_LOCAL = "http://vertfx.local:8787";
const AP_GUIDE = "切断後は、この端末の Wi-Fi 設定で本体の「vertfx-XXXX」に接続する。";

type Dialog =
  | { kind: "ap" | "edit" }
  | { kind: "info"; ssid: string }
  | { kind: "delete"; saved: SavedWifi }
  | { kind: "join"; network?: WifiNetwork; saved?: SavedWifi; retry?: boolean };

function escapeQr(value: string) {
  return value.replace(/[\\;,":]/g, "\\$&");
}

function ApCode({ wifi }: { wifi: WifiState }) {
  const { ap_ssid: ssid, ap_passphrase: pass } = wifi;
  if (!ssid || !pass) return <Alert tone="warn">AP の SSID またはパスワードを取得できない</Alert>;
  return (
    <div className="wifi-ap">
      <QRCodeSVG
        title="アクセスポイント接続用 QR コード"
        value={`WIFI:T:WPA;S:${escapeQr(ssid)};P:${escapeQr(pass)};;`}
        size={260}
        marginSize={4}
        level="M"
      />
      <div>
        <strong>{ssid}</strong>　パスワード {pass}
      </div>
    </div>
  );
}

function secured(network: WifiNetwork) {
  return Boolean(network.security && network.security !== "--");
}

function Signal({ network }: { network?: WifiNetwork }) {
  const strength = network?.signal;
  const Icon =
    strength === undefined ? WifiZero : strength >= 70 ? Wifi : strength >= 45 ? WifiHigh : WifiLow;
  return (
    <span className="settings-inline-actions">
      {network && secured(network) && <LockKeyhole size={15} aria-label="保護あり" />}
      <Icon size={20} aria-label={strength === undefined ? "電波の強さは不明" : `電波 ${strength}%`} />
    </span>
  );
}

export function WifiSettings({
  wifi,
  loading,
  wifiError,
  hostname,
  isKiosk,
  onWifiChange,
  onReload,
}: Props) {
  const [browse, setBrowse] = useState(false);
  const [dialog, setDialog] = useState<Dialog | null>(null);
  const [operation, setOperation] = useState<"scan" | "other" | { ssid: string } | null>(null);
  const busy = operation !== null;
  const [apRequest, setApRequest] = useState<"starting" | "timeout" | null>(null);
  const startingAp = apRequest === "starting";
  const [error, setError] = useState<string | null>(null);
  const [pollError, setPollError] = useState<string | null>(null);
  const [ssid, setSsid] = useState("");
  const [password, setPassword] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const target = operation && typeof operation === "object" ? operation.ssid : wifi?.switching_to;
  const disabled = busy || startingAp || !!target;
  const ap = wifi?.mode === "ap";
  const showAp = ap && !browse && !target;
  const remote = !isKiosk && !/^(localhost\.?|127(?:\.\d+){3}|\[::1\])$/i.test(hostname);
  const remoteAp = ap && remote;

  // 操作前に開始した取得の結果で、新しい接続先やスキャン結果を上書きしない。
  useEffect(() => {
    if (loading || busy || !wifi) return;
    let cancelled = false;
    let timer: number;
    const poll = async () => {
      try {
        const next = await fetchWifiState();
        if (cancelled) return;
        setPollError(null);
        onWifiChange(next);
        // 失敗から AP 復帰までの間に一度切断されても、再入力する一覧を保つ。
        if (next.mode !== "ap" && !next.switching_to && !next.last_error) setBrowse(false);
        if (next.mode === "ap" || next.last_error || !next.manual_ap) setApRequest(null);
      } catch (e) {
        if (!cancelled) {
          setPollError(
            e instanceof TypeError
              ? startingAp && remote
                ? "本体との通信が切れた。"
                : "本体と通信できない。Wi-Fi の接続先を確認する。"
              : String(e),
          );
          timer = window.setTimeout(poll, 3000);
        }
      }
    };
    timer = window.setTimeout(poll, target || startingAp ? 900 : 6000);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [busy, loading, wifi, target, startingAp, remote, onWifiChange]);

  useEffect(() => {
    if (!startingAp) return;
    const timer = window.setTimeout(() => {
      setApRequest("timeout");
    }, 45000);
    return () => window.clearTimeout(timer);
  }, [startingAp]);

  function open(next: Dialog | null) {
    setDialog(next);
    setError(null);
    setSsid("");
    setPassword("");
    setShowPassword(false);
  }

  async function run(action: () => Promise<void>, kind: NonNullable<typeof operation> = "other") {
    setOperation(kind);
    setApRequest(null);
    setError(null);
    try {
      await action();
      open(null);
    } catch (e) {
      setError(
        e instanceof TypeError && dialog?.kind === "ap" && remote
          ? "本体との通信が切れたため、切り替え結果を確認できない。"
          : e instanceof Error
            ? e.message
            : String(e),
      );
    } finally {
      setOperation(null);
    }
  }

  function join(name: string, saved?: SavedWifi, hidden?: boolean) {
    return run(
      async () => {
        const result =
          saved && !password
            ? await useSavedWifi(saved.uuid)
            : await connectWifi(name, password, hidden);
        onWifiChange((prev) => prev && { ...prev, switching_to: result.ssid, last_error: null });
      },
      { ssid: name },
    );
  }

  if (!wifi) {
    return wifiError ? (
      <div className="settings-stack">
        <Alert tone="warn">{wifiError}</Alert>
        <Button onClick={onReload}>再試行</Button>
      </div>
    ) : (
      <LoadingState fill message="Wi-Fi の状態を読み込んでいる…" />
    );
  }
  const cancelAp = wifi.manual_ap && !showAp && !target && (
    <Button
      variant="secondary"
      disabled={busy}
      onClick={() =>
        run(async () => {
          await cancelWifiAp();
          onWifiChange({ ...wifi, manual_ap: false });
        })
      }
    >
      {remoteAp ? "手動 AP を解除して切断する" : "手動 AP を解除"}
    </Button>
  );
  if (!wifi.available) {
    return (
      <>
        <EmptyState>{wifi.unavailable_reason ?? "Wi-Fi を利用できない"}</EmptyState>
        {error && <Alert tone="warn">{error}</Alert>}
        {cancelAp}
      </>
    );
  }

  const active = wifi.active_ssid;
  const savedFor = (name: string) => wifi.saved.find((s) => s.ssid === name);
  const networks = new Map(wifi.networks.map((n) => [n.ssid, n]));
  const nearby = [...networks.keys()].filter((name) => name !== active && name !== wifi.ap_ssid);
  const mine = nearby.filter((name) => savedFor(name));
  const others = nearby.filter((name) => !savedFor(name));
  const failed = wifi.last_error?.ssid;
  const pendingOrFailed = target ?? (failed && savedFor(failed) ? failed : null);
  if (pendingOrFailed && pendingOrFailed !== active && !networks.has(pendingOrFailed)) {
    mine.unshift(pendingOrFailed);
  }

  function selectNetwork(name: string, network?: WifiNetwork, saved?: SavedWifi) {
    const retry = wifi?.last_error?.ssid === name && (!network || secured(network));
    if (remoteAp || retry || (!saved && network && secured(network))) {
      open({ kind: "join", network, saved, retry });
    } else {
      void join(name, saved);
    }
  }

  function row(name: string) {
    const network = networks.get(name);
    const saved = savedFor(name);
    const info = () => open({ kind: "info", ssid: name });
    return (
      <div className="wifi-row" role="listitem" key={name}>
        <button
          className="wifi-network nui-pressable"
          disabled={disabled}
          onClick={() => {
            if (active === name || (!network && !saved)) info();
            else selectNetwork(name, network, saved);
          }}
        >
          <span className="settings-check-icon">
            {target === name ? (
              <Spinner size={18} label="接続処理中" />
            ) : (
              active === name && <Check size={19} aria-label="接続中" />
            )}
          </span>
          <span className="wifi-name">{name}</span>
          <Signal network={network} />
        </button>
        <IconButton
          label={`${name} の詳細`}
          icon={<Info size={20} />}
          onClick={info}
          disabled={disabled}
        />
      </div>
    );
  }

  const detail = dialog?.kind === "info" ? dialog.ssid : null;
  const saved = detail ? savedFor(detail) : undefined;
  const network = detail ? networks.get(detail) : undefined;
  const joining = dialog?.kind === "join" ? dialog.network : undefined;
  const joiningSsid = joining?.ssid ?? (dialog?.kind === "join" ? dialog.saved?.ssid : undefined);
  const needsPassword =
    dialog?.kind === "join" && (dialog.retry || (!dialog.saved && (!joining || secured(joining))));
  const message = error ?? wifiError ?? pollError;
  const title =
    dialog?.kind === "ap"
      ? "アクセスポイントに切り替える？"
      : dialog?.kind === "edit"
        ? "保存済みのネットワーク"
        : dialog?.kind === "delete"
          ? "ネットワーク設定を削除する？"
          : (detail ?? joiningSsid ?? "その他のネットワーク");

  return (
    <div className="settings-stack wifi-settings">
      <div className="wifi-toolbar">
        <SelectField
          aria-label="Wi-Fi モード"
          value={showAp || startingAp ? "ap" : "client"}
          disabled={disabled}
          onChange={(e) => {
            if (e.target.value === "client") setBrowse(true);
            else if (ap) setBrowse(false);
            else open({ kind: "ap" });
          }}
          options={[
            { value: "client", label: "Wi-Fi に接続" },
            { value: "ap", label: "アクセスポイント（AP）" },
          ]}
        />
        {!showAp && (
          <Button variant="ghost" disabled={disabled} onClick={() => open({ kind: "edit" })}>
            編集
          </Button>
        )}
      </div>
      {startingAp && <LoadingState message="AP を起動中…" />}
      {apRequest === "timeout" && (
        <Alert tone="warn">AP の起動を確認できない。本体の状態を確認する。</Alert>
      )}
      {apRequest && remote && <Alert tone="accent">{AP_GUIDE}</Alert>}
      {remoteAp && wifi.switching_to && (
        <Alert tone="accent">
          この端末も「{wifi.switching_to}」に戻り、{URL_LOCAL} を開く。
        </Alert>
      )}
      {message && !dialog && (
        <Alert tone={startingAp && remote && pollError === message ? "accent" : "warn"}>{message}</Alert>
      )}
      {wifi.last_error && !target && (
        <Alert tone="warn" title={`「${wifi.last_error.ssid}」の接続に失敗`}>
          <div className="settings-alert-row">
            <span>{wifi.last_error.reason}</span>
            <Button
              variant="ghost"
              size="sm"
              disabled={disabled}
              onClick={() =>
                run(async () => {
                  await dismissWifiError();
                  onWifiChange({ ...wifi, last_error: null });
                })
              }
            >
              閉じる
            </Button>
          </div>
        </Alert>
      )}
      {cancelAp}
      {showAp ? (
        <ApCode wifi={wifi} />
      ) : (
        <>
          {active && <ListSection>{row(active)}</ListSection>}
          {mine.length > 0 && <ListSection title="マイネットワーク">{mine.map(row)}</ListSection>}
          <ListSection
            title="ほかのネットワーク"
            footer={wifi.scan_from_cache || !nearby.length ? wifi.scan_note : null}
          >
            {others.map(row)}
            <ListItem title="その他…" disabled={disabled} onClick={() => open({ kind: "join" })} />
          </ListSection>
          <Button
            variant="ghost"
            disabled={disabled}
            loading={operation === "scan"}
            onClick={() => run(async () => onWifiChange(await scanWifi()), "scan")}
          >
            再スキャン
          </Button>
        </>
      )}
      <Modal
        open={dialog !== null}
        elevated
        size="sm"
        title={<span className="wifi-name">{title}</span>}
        closeDisabled={busy}
        onClose={() => open(null)}
      >
        {dialog && (
          <div className="wifi-dialog">
            {error && <Alert tone="warn">{error}</Alert>}
            {dialog.kind === "ap" && (
              <>
                <p>現在の Wi-Fi から切断する。Wi-Fi 経由で操作中の端末は本体との接続が切れる。</p>
                {remote && <p>{AP_GUIDE}</p>}
                <div className="wifi-actions">
                  <Button variant="secondary" disabled={busy} onClick={() => open(null)}>
                    キャンセル
                  </Button>
                  <Button
                    variant="primary"
                    loading={busy}
                    onClick={() =>
                      run(async () => {
                        await startWifiAp();
                        setBrowse(false);
                        setApRequest("starting");
                        onWifiChange({ ...wifi, manual_ap: true, last_error: null });
                      })
                    }
                  >
                    OK
                  </Button>
                </div>
              </>
            )}
            {dialog.kind === "join" && (
              <form
                className="wifi-dialog"
                onSubmit={(e) => {
                  e.preventDefault();
                  const name = joiningSsid ?? ssid.trim();
                  const newHidden = !joiningSsid && !savedFor(name);
                  void join(name, dialog.saved, newHidden ? true : undefined);
                }}
              >
                {!joiningSsid && (
                  <TextField
                    label="SSID"
                    value={ssid}
                    required
                    autoCapitalize="none"
                    autoCorrect="off"
                    onChange={(e) => setSsid(e.target.value)}
                  />
                )}
                {needsPassword && (
                  <div className="wifi-pw-field">
                    <TextField
                      className="wifi-pw-input"
                      label={joiningSsid ? "パスワード" : "パスワード（公開の場合は空欄）"}
                      type={showPassword ? "text" : "password"}
                      required={!!joining && !dialog.saved}
                      value={password}
                      autoCapitalize="none"
                      autoCorrect="off"
                      onChange={(e) => setPassword(e.target.value)}
                    />
                    <IconButton
                      type="button"
                      label={showPassword ? "パスワードを隠す" : "パスワードを表示"}
                      icon={showPassword ? <EyeOff size={18} /> : <Eye size={18} />}
                      onClick={() => setShowPassword(!showPassword)}
                    />
                  </div>
                )}
                {dialog.saved && needsPassword && (
                  <p>パスワードを入力し直すか、空欄のまま保存済みの設定で接続する。</p>
                )}
                {remoteAp && (
                  <Alert tone="accent">
                    接続すると AP が切れる。この端末も同じ Wi-Fi に戻り、{URL_LOCAL} を開く。
                  </Alert>
                )}
                <Button
                  type="submit"
                  variant="primary"
                  block
                  loading={busy}
                  disabled={!joiningSsid && !ssid.trim()}
                >
                  接続
                </Button>
              </form>
            )}
            {dialog.kind === "edit" &&
              (wifi.saved.length ? (
                <ListSection>
                  {wifi.saved.map((s) => (
                    <ListItem
                      key={s.uuid}
                      title={s.ssid}
                      subtitle={s.active ? "接続中" : networks.has(s.ssid) ? undefined : "圏外"}
                      end={
                        <div className="settings-inline-actions">
                          {!s.active && !networks.has(s.ssid) && (
                            <Button
                              size="sm"
                              disabled={disabled}
                              onClick={() => selectNetwork(s.ssid, undefined, s)}
                            >
                              接続
                            </Button>
                          )}
                          <Button
                            size="sm"
                            variant="danger"
                            disabled={disabled}
                            onClick={() => open({ kind: "delete", saved: s })}
                          >
                            削除
                          </Button>
                        </div>
                      }
                    />
                  ))}
                </ListSection>
              ) : (
                <EmptyState>保存済みのネットワークはない</EmptyState>
              ))}
            {detail && (
              <>
                <ListSection>
                  {detail === active && (
                    <>
                      <ListItem title="IP アドレス" end={wifi.ip ?? "未取得"} />
                      <ListItem
                        title="URL"
                        end={
                          <a className="wifi-url-link" href={URL_LOCAL}>
                            {URL_LOCAL}
                          </a>
                        }
                      />
                    </>
                  )}
                  {network && (
                    <>
                      <ListItem
                        title="セキュリティ"
                        end={secured(network) ? network.security : "公開"}
                      />
                      <ListItem title="電波の強さ" end={`${network.signal}%`} />
                    </>
                  )}
                </ListSection>
                {saved && network && secured(network) && detail !== active && (
                  <Button onClick={() => open({ kind: "join", network, saved, retry: true })}>
                    パスワードを入力し直す
                  </Button>
                )}
                {saved && (
                  <Button variant="danger" onClick={() => open({ kind: "delete", saved })}>
                    このネットワーク設定を削除
                  </Button>
                )}
              </>
            )}
            {dialog.kind === "delete" && (
              <>
                <p>
                  「{dialog.saved.ssid}」の設定を削除する。
                  {dialog.saved.active && "現在の Wi-Fi 接続も切れる。"}
                </p>
                <div className="wifi-actions">
                  <Button variant="secondary" disabled={busy} onClick={() => open(null)}>
                    キャンセル
                  </Button>
                  <Button
                    variant="danger"
                    loading={busy}
                    onClick={() =>
                      run(async () => {
                        await deleteSavedWifi(dialog.saved.uuid);
                        await onReload();
                      })
                    }
                  >
                    削除
                  </Button>
                </div>
              </>
            )}
          </div>
        )}
      </Modal>
    </div>
  );
}
