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
  formatApiError,
  scanWifi,
  startWifiAp,
  useSavedWifi,
  type SavedWifi,
  type WifiNetwork,
  type WifiState,
} from "./api";
import { useT } from "./i18n/t";

interface Props {
  wifi: WifiState | null;
  loading: boolean;
  wifiError: string | null;
  hostname: string;
  deviceHostname: string | null;
  isKiosk: boolean;
  onWifiChange: Dispatch<SetStateAction<WifiState | null>>;
  onReload: () => Promise<void>;
}

type Dialog =
  | { kind: "ap" | "edit" }
  | { kind: "info"; ssid: string }
  | { kind: "delete"; saved: SavedWifi }
  | { kind: "join"; network?: WifiNetwork; saved?: SavedWifi; retry?: boolean };

function escapeQr(value: string) {
  return value.replace(/[\\;,":]/g, "\\$&");
}

function ApCode({ wifi }: { wifi: WifiState }) {
  const t = useT();
  const { ap_ssid: ssid, ap_passphrase: pass } = wifi;
  if (!ssid || !pass) return <Alert tone="warn">{t("wifi.ap.missingCredentialsText")}</Alert>;
  return (
    <div className="wifi-ap">
      <QRCodeSVG
        title={t("wifi.ap.qrAriaLabel")}
        value={`WIFI:T:WPA;S:${escapeQr(ssid)};P:${escapeQr(pass)};;`}
        size={260}
        marginSize={4}
        level="M"
      />
      <div>
        <strong>{ssid}</strong>
        {"　"}
        {t("wifi.ap.passphraseText", { passphrase: pass })}
      </div>
    </div>
  );
}

function secured(network: WifiNetwork) {
  return Boolean(network.security && network.security !== "--");
}

function Signal({ network }: { network?: WifiNetwork }) {
  const t = useT();
  const strength = network?.signal;
  const Icon =
    strength === undefined ? WifiZero : strength >= 70 ? Wifi : strength >= 45 ? WifiHigh : WifiLow;
  return (
    <span className="settings-inline-actions">
      {network && secured(network) && (
        <LockKeyhole size={15} aria-label={t("wifi.network.securedAriaLabel")} />
      )}
      <Icon
        size={20}
        aria-label={
          strength === undefined
            ? t("wifi.network.signalUnknownAriaLabel")
            : t("wifi.network.signalAriaLabel", { signal: String(strength) })
        }
      />
    </span>
  );
}

export function WifiSettings({
  wifi,
  loading,
  wifiError,
  hostname,
  deviceHostname,
  isKiosk,
  onWifiChange,
  onReload,
}: Props) {
  const t = useT();
  const urlLocal = deviceHostname ? `http://${deviceHostname}.local:8787` : null;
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
                ? t("wifi.poll.disconnectedDuringApText")
                : t("wifi.poll.unreachableText")
              : formatApiError(e),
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
  }, [busy, loading, wifi, target, startingAp, remote, onWifiChange, t]);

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
          ? t("wifi.ap.actionFailedText")
          : formatApiError(e),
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
        <Button onClick={onReload}>{t("common.action.retry")}</Button>
      </div>
    ) : (
      <LoadingState fill message={t("wifi.loadingText")} />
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
      {t(remoteAp ? "wifi.ap.cancelRemoteLabel" : "wifi.ap.cancelLabel")}
    </Button>
  );
  if (!wifi.available) {
    return (
      <>
        <EmptyState>{wifi.unavailable_reason ?? t("wifi.unavailableEmpty")}</EmptyState>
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
              <Spinner size={18} label={t("wifi.network.connectingLabel")} />
            ) : (
              active === name && <Check size={19} aria-label={t("wifi.network.connectedAriaLabel")} />
            )}
          </span>
          <span className="wifi-name">{name}</span>
          <Signal network={network} />
        </button>
        <IconButton
          label={t("wifi.network.detailsAriaLabel", { ssid: name })}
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
      ? t("wifi.ap.confirm.title")
      : dialog?.kind === "edit"
        ? t("wifi.saved.title")
        : dialog?.kind === "delete"
          ? t("wifi.delete.confirm.title")
          : (detail ?? joiningSsid ?? t("wifi.join.otherTitle"));

  return (
    <div className="settings-stack wifi-settings">
      <div className="wifi-toolbar">
        <SelectField
          aria-label={t("wifi.mode.ariaLabel")}
          value={showAp || startingAp ? "ap" : "client"}
          disabled={disabled}
          onChange={(e) => {
            if (e.target.value === "client") setBrowse(true);
            else if (ap) setBrowse(false);
            else open({ kind: "ap" });
          }}
          options={[
            { value: "client", label: t("wifi.mode.clientLabel") },
            { value: "ap", label: t("wifi.mode.apLabel") },
          ]}
        />
        {!showAp && (
          <Button variant="ghost" disabled={disabled} onClick={() => open({ kind: "edit" })}>
            {t("wifi.editLabel")}
          </Button>
        )}
      </div>
      {startingAp && <LoadingState message={t("wifi.ap.startingText")} />}
      {apRequest === "timeout" && (
        <Alert tone="warn">{t("wifi.ap.timeoutText")}</Alert>
      )}
      {apRequest && remote && <Alert tone="accent">{t("wifi.ap.guideText")}</Alert>}
      {remoteAp && wifi.switching_to && (
        <Alert tone="accent">
          {urlLocal
            ? t("wifi.ap.switchingText", { ssid: wifi.switching_to, url: urlLocal })
            : t("wifi.ap.switchingUnknownHostText", { ssid: wifi.switching_to })}
        </Alert>
      )}
      {message && !dialog && (
        <Alert tone={startingAp && remote && pollError === message ? "accent" : "warn"}>{message}</Alert>
      )}
      {wifi.last_error && !target && (
        <Alert
          tone="warn"
          title={
            wifi.last_error.kind === "ap"
              ? t("wifi.lastError.apTitle")
              : t("wifi.lastError.title", { ssid: wifi.last_error.ssid })
          }
        >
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
              {t("common.action.dismiss")}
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
          {mine.length > 0 && (
            <ListSection title={t("wifi.sections.mineTitle")}>{mine.map(row)}</ListSection>
          )}
          <ListSection
            title={t("wifi.sections.othersTitle")}
            footer={wifi.scan_from_cache || !nearby.length ? wifi.scan_note : null}
          >
            {others.map(row)}
            <ListItem
              title={t("wifi.otherNetworkLabel")}
              disabled={disabled}
              onClick={() => open({ kind: "join" })}
            />
          </ListSection>
          <Button
            variant="ghost"
            disabled={disabled}
            loading={operation === "scan"}
            onClick={() => run(async () => onWifiChange(await scanWifi()), "scan")}
          >
            {t("wifi.rescanLabel")}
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
                <p>{t("wifi.ap.confirm.text")}</p>
                {remote && <p>{t("wifi.ap.guideText")}</p>}
                <div className="wifi-actions">
                  <Button variant="secondary" disabled={busy} onClick={() => open(null)}>
                    {t("common.action.cancel")}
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
                    {t("wifi.ap.confirm.submitLabel")}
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
                    label={t("wifi.join.ssidLabel")}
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
                      label={t(
                        joiningSsid
                          ? "wifi.join.passwordLabel"
                          : "wifi.join.passwordOptionalLabel",
                      )}
                      type={showPassword ? "text" : "password"}
                      required={!!joining && !dialog.saved}
                      value={password}
                      autoCapitalize="none"
                      autoCorrect="off"
                      onChange={(e) => setPassword(e.target.value)}
                    />
                    <IconButton
                      type="button"
                      label={t(
                        showPassword
                          ? "wifi.join.passwordHideAriaLabel"
                          : "wifi.join.passwordShowAriaLabel",
                      )}
                      icon={showPassword ? <EyeOff size={18} /> : <Eye size={18} />}
                      onClick={() => setShowPassword(!showPassword)}
                    />
                  </div>
                )}
                {dialog.saved && needsPassword && <p>{t("wifi.join.savedHintText")}</p>}
                {remoteAp && (
                  <Alert tone="accent">
                    {urlLocal
                      ? t("wifi.join.remoteApWarningText", { url: urlLocal })
                      : t("wifi.join.remoteApWarningUnknownHostText")}
                  </Alert>
                )}
                <Button
                  type="submit"
                  variant="primary"
                  block
                  loading={busy}
                  disabled={!joiningSsid && !ssid.trim()}
                >
                  {t("wifi.join.submitLabel")}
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
                      subtitle={
                        s.active
                          ? t("wifi.saved.connectedSubtitle")
                          : networks.has(s.ssid)
                            ? undefined
                            : t("wifi.saved.outOfRangeSubtitle")
                      }
                      end={
                        <div className="settings-inline-actions">
                          {!s.active && !networks.has(s.ssid) && (
                            <Button
                              size="sm"
                              disabled={disabled}
                              onClick={() => selectNetwork(s.ssid, undefined, s)}
                            >
                              {t("wifi.saved.connectLabel")}
                            </Button>
                          )}
                          <Button
                            size="sm"
                            variant="danger"
                            disabled={disabled}
                            onClick={() => open({ kind: "delete", saved: s })}
                          >
                            {t("wifi.saved.deleteLabel")}
                          </Button>
                        </div>
                      }
                    />
                  ))}
                </ListSection>
              ) : (
                <EmptyState>{t("wifi.saved.empty")}</EmptyState>
              ))}
            {detail && (
              <>
                <ListSection>
                  {detail === active && (
                    <>
                      <ListItem
                        title={t("wifi.info.ipTitle")}
                        end={wifi.ip ?? t("wifi.info.ipUnsetText")}
                      />
                      <ListItem
                        className="hostname-url-item"
                        title={t("wifi.info.urlTitle")}
                        end={
                          urlLocal ? (
                            <a className="wifi-url-link hostname-url-link" href={urlLocal}>
                              {urlLocal}
                            </a>
                          ) : (
                            t("wifi.info.ipUnsetText")
                          )
                        }
                      />
                    </>
                  )}
                  {network && (
                    <>
                      <ListItem
                        title={t("wifi.info.securityTitle")}
                        end={secured(network) ? network.security : t("wifi.info.securityOpenText")}
                      />
                      <ListItem title={t("wifi.info.signalTitle")} end={`${network.signal}%`} />
                    </>
                  )}
                </ListSection>
                {saved && network && secured(network) && detail !== active && (
                  <Button onClick={() => open({ kind: "join", network, saved, retry: true })}>
                    {t("wifi.info.reenterPasswordLabel")}
                  </Button>
                )}
                {saved && (
                  <Button variant="danger" onClick={() => open({ kind: "delete", saved })}>
                    {t("wifi.info.deleteLabel")}
                  </Button>
                )}
              </>
            )}
            {dialog.kind === "delete" && (
              <>
                <p>
                  {t(
                    dialog.saved.active
                      ? "wifi.delete.confirm.activeText"
                      : "wifi.delete.confirm.text",
                    { ssid: dialog.saved.ssid },
                  )}
                </p>
                <div className="wifi-actions">
                  <Button variant="secondary" disabled={busy} onClick={() => open(null)}>
                    {t("common.action.cancel")}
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
                    {t("wifi.delete.confirm.submitLabel")}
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
