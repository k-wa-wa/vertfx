import { Alert, Button, IconButton, ListItem, ListSection, LoadingState, Stack } from "@nuage/ui";
import { X } from "lucide-react";
import { useEffect, useId, useState, type ClipboardEvent, type FormEvent } from "react";
import { ApiError, formatApiError, updateHostname, type SystemState } from "./api";
import { useT, type TFunction } from "./i18n/t";

interface Props {
  system: SystemState | null;
  systemError: string | null;
  onRetrySystem: () => void;
  onSystemChange: (s: SystemState) => void;
}

export function formatDeviceUrl(hostname: string): string {
  return `http://${hostname}.local:8787`;
}

export function stripLocalSuffix(raw: string): string {
  return raw.trim().replace(/\.local$/i, "");
}

function validateHostnameInput(
  raw: string,
  mode: "live" | "submit",
  t: TFunction,
): string | null {
  const normalized = stripLocalSuffix(raw);
  if (!normalized) {
    return mode === "submit" ? t("hostname.validation.emptyText") : null;
  }
  if (normalized.includes(".")) {
    return t("hostname.validation.dotText");
  }
  if (normalized.length > 63) {
    return t("hostname.validation.lengthText");
  }
  if (normalized.startsWith("-") || (mode === "submit" && normalized.endsWith("-"))) {
    return t("hostname.validation.edgeHyphenText");
  }
  if (!/^[a-z0-9-]+$/.test(normalized)) {
    return t("hostname.validation.charsText");
  }
  if (mode === "submit" && normalized === "localhost") {
    return t("hostname.validation.localhostText");
  }
  return null;
}

/** 本体のホスト名（`<名前>.local`）を確認・変更する画面 */
export function HostnameSettings({
  system,
  systemError,
  onRetrySystem,
  onSystemChange,
}: Props) {
  const t = useT();
  const inputId = useId();
  const errorId = useId();
  const configured = system?.hostname.configured ?? "vertfx";
  const [value, setValue] = useState(configured);
  const [busy, setBusy] = useState(false);
  const [fieldError, setFieldError] = useState<string | null>(null);
  const [error, setError] = useState<{ message: string; fromServerApply: boolean } | null>(null);
  const [saved, setSaved] = useState(false);

  useEffect(() => {
    setValue(configured);
    setFieldError(null);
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
  const normalized = stripLocalSuffix(value);
  const unchanged = normalized === hostname.configured && !hostname.error;
  const showInlineError =
    error !== null &&
    !(error.fromServerApply && hostname.error && error.message.includes(hostname.error));

  const applyInputValue = (nextRaw: string) => {
    const next = nextRaw.replace(/\.local$/i, "");
    setValue(next);
    setSaved(false);
    setFieldError(validateHostnameInput(next, "live", t));
  };

  const handlePaste = (e: ClipboardEvent<HTMLInputElement>) => {
    const pasted = e.clipboardData.getData("text");
    const trimmed = pasted.trim();
    if (!/\.local$/i.test(trimmed)) return;
    e.preventDefault();
    const cleaned = trimmed.replace(/\.local$/i, "");
    const el = e.currentTarget;
    const start = el.selectionStart ?? value.length;
    const end = el.selectionEnd ?? value.length;
    applyInputValue(value.slice(0, start) + cleaned + value.slice(end));
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (busy || !hostname.available) return;
    const validationError = validateHostnameInput(value, "submit", t);
    if (validationError) {
      setFieldError(validationError);
      setSaved(false);
      return;
    }
    setBusy(true);
    setFieldError(null);
    setError(null);
    setSaved(false);
    try {
      const res = await updateHostname(normalized);
      onSystemChange(res.system);
      setValue(res.system.hostname.configured);
      setSaved(true);
    } catch (err) {
      if (err instanceof ApiError && err.status === 400) {
        setFieldError(formatApiError(err));
      } else {
        setError({
          message: formatApiError(err),
          fromServerApply: err instanceof ApiError && err.status >= 500,
        });
        onRetrySystem();
      }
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

      {showInlineError && error && (
        <Alert tone="warn">
          <div className="settings-alert-row">
            <span>{error.message}</span>
            <IconButton
              label={t("common.action.dismiss")}
              icon={<X size={16} aria-hidden="true" />}
              onClick={() => setError(null)}
            />
          </div>
        </Alert>
      )}

      {saved && <Alert tone="accent">{t("hostname.savedText")}</Alert>}

      <ListSection title={t("hostname.current.title")}>
        <ListItem
          title={t("hostname.current.urlTitle")}
          end={
            <a className="wifi-url-link" href={activeUrl}>
              {activeUrl}
            </a>
          }
        />
      </ListSection>

      <ListSection title={t("hostname.edit.title")}>
        <form
          className="hostname-form"
          onSubmit={(e) => void handleSubmit(e)}
          noValidate
        >
          <Stack gap="sm">
            <div
              className="nui-field"
              data-invalid={fieldError ? "true" : "false"}
            >
              <label className="hostname-sr-only" htmlFor={inputId}>
                {t("hostname.edit.label")}
              </label>
              <div className="hostname-form-row">
                <div className="hostname-input-group">
                  <input
                    id={inputId}
                    className="hostname-input"
                    placeholder={t("hostname.edit.placeholder")}
                    value={value}
                    disabled={!hostname.available || busy}
                    autoCapitalize="none"
                    autoCorrect="off"
                    spellCheck={false}
                    aria-invalid={fieldError ? "true" : undefined}
                    aria-describedby={fieldError ? errorId : undefined}
                    onPaste={handlePaste}
                    onChange={(e) => applyInputValue(e.target.value)}
                  />
                  <span className="hostname-suffix" aria-hidden="true">
                    {/* nuage-i18n-ignore: mDNS の固定接尾辞（翻訳しない） */}
                    .local
                  </span>
                </div>
                <Button
                  type="submit"
                  variant="primary"
                  loading={busy}
                  disabled={!hostname.available || unchanged}
                >
                  {t("hostname.edit.submitLabel")}
                </Button>
              </div>
              {fieldError && (
                <div id={errorId} className="nui-field-error" role="alert">
                  {fieldError}
                </div>
              )}
            </div>
          </Stack>
        </form>
      </ListSection>
    </div>
  );
}
