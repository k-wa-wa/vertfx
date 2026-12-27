import { Alert, Button, ListItem, ListSection, LoadingState, Stack, TextField } from "@nuage/ui";
import { useEffect, useState, type FormEvent } from "react";
import { formatApiError, updateHostname, type SystemState } from "./api";
import { useT } from "./i18n/t";

interface Props {
  system: SystemState | null;
  systemError: string | null;
  onRetrySystem: () => void;
  onSystemChange: (s: SystemState) => void;
}

export function formatDeviceUrl(hostname: string): string {
  return `http://${hostname}.local:8787`;
}

/** 本体のホスト名（`<名前>.local`）を確認・変更する画面 */
export function HostnameSettings({
  system,
  systemError,
  onRetrySystem,
  onSystemChange,
}: Props) {
  const t = useT();
  const configured = system?.hostname.configured ?? "vertfx";
  const [value, setValue] = useState(configured);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [savedUrl, setSavedUrl] = useState<string | null>(null);

  useEffect(() => {
    setValue(configured);
  }, [configured]);

  if (!system) {
    if (systemError) {
      return (
        <div className="settings-stack">
          <Alert tone="warn" title={t("common.systemState.loadErrorTitle")}>
            <div className="settings-alert-stack">
              <p>{systemError}</p>
              <div>
                <Button size="sm" variant="secondary" onClick={onRetrySystem}>
                  {t("common.action.retry")}
                </Button>
              </div>
            </div>
          </Alert>
        </div>
      );
    }
    return <LoadingState fill message={t("common.systemState.loading")} />;
  }

  const { hostname } = system;
  const activeUrl = formatDeviceUrl(hostname.active);
  const trimmed = value.trim();
  const unchanged = trimmed === hostname.configured && !hostname.error;

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (busy || !hostname.available) return;
    setBusy(true);
    setError(null);
    setSavedUrl(null);
    try {
      const res = await updateHostname(value);
      onSystemChange(res.system);
      setValue(res.system.hostname.configured);
      setSavedUrl(formatDeviceUrl(res.system.hostname.active));
    } catch (err) {
      setError(formatApiError(err));
      onRetrySystem();
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="settings-stack">
      {systemError && (
        <Alert tone="warn" title={t("common.systemState.loadErrorTitle")}>
          <div className="settings-alert-stack">
            <p>{systemError}</p>
            <div>
              <Button size="sm" variant="secondary" onClick={onRetrySystem}>
                {t("common.action.retry")}
              </Button>
            </div>
          </div>
        </Alert>
      )}

      {!hostname.available && (
        <Alert tone="warn">
          {hostname.unavailable_reason ?? t("hostname.unavailableText")}
        </Alert>
      )}

      {hostname.error && (
        <Alert tone="warn" title={t("hostname.applyErrorTitle")}>
          <div className="settings-alert-stack">
            <p>{hostname.error}</p>
            <p>
              {t("hostname.applyErrorDetailText", {
                configured: hostname.configured,
                active: hostname.active,
              })}
            </p>
          </div>
        </Alert>
      )}

      {error && (
        <Alert tone="warn">
          <div className="settings-alert-row">
            <span>{error}</span>
            <Button size="sm" variant="ghost" onClick={() => setError(null)}>
              {t("common.action.dismiss")}
            </Button>
          </div>
        </Alert>
      )}

      {savedUrl && (
        <Alert tone="accent">
          {t("hostname.savedText", { url: savedUrl })}
        </Alert>
      )}

      <ListSection title={t("hostname.current.title")}>
        <ListItem
          title={t("hostname.current.nameTitle")}
          end={`${hostname.active}.local`}
        />
        <ListItem
          title={t("hostname.current.urlTitle")}
          end={
            <a className="wifi-url-link" href={activeUrl}>
              {activeUrl}
            </a>
          }
        />
      </ListSection>

      <ListSection
        title={t("hostname.edit.title")}
        footer={t("hostname.edit.note")}
      >
        <form className="settings-stack" onSubmit={(e) => void handleSubmit(e)}>
          <Stack gap="sm">
            <TextField
              label={t("hostname.edit.label")}
              placeholder={t("hostname.edit.placeholder")}
              value={value}
              disabled={!hostname.available || busy}
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
              onChange={(e) => {
                setValue(e.target.value);
                setSavedUrl(null);
              }}
            />
            <div>
              <Button
                type="submit"
                variant="primary"
                loading={busy}
                disabled={!hostname.available || unchanged}
              >
                {t("hostname.edit.submitLabel")}
              </Button>
            </div>
          </Stack>
        </form>
      </ListSection>
    </div>
  );
}
