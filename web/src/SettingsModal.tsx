import {
  Alert,
  BackButton,
  Button,
  Chip,
  IconButton,
  ListItem,
  ListRadioGroup,
  ListRadioItem,
  ListSection,
  Modal,
  Page,
  SplitView,
  Stack,
  useIsExiting,
  useIsWide,
} from "@nuage/ui";
import { Check, X } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import {
  fetchSystemState,
  fetchWifiState,
  formatApiError,
  requestPoweroff,
  type Catalog,
  type Live,
  type LiveOp,
  type SystemState,
  type WifiState,
} from "./api";
import { DeveloperSettings } from "./DeveloperSettings";
import { HostnameSettings } from "./HostnameSettings";
import { useT, type NoArgMessageId, type TFunction } from "./i18n/t";
import {
  UpdateSettings,
  formatCurrentVersion,
  isSystemUpdateAvailable,
} from "./UpdateSettings";
import { ListDetail } from "./ListDetail";
import { MidiSettings, summarizeMidi, type MidiSignal } from "./MidiSettings";
import { WifiSettings } from "./WifiSettings";

const BUFFER_SIZES: { value: number; labelId: NoArgMessageId }[] = [
  { value: 32, labelId: "settings.audio.bufferPreset32Label" },
  { value: 64, labelId: "settings.audio.bufferPreset64Label" },
  { value: 128, labelId: "settings.audio.bufferPreset128Label" },
  { value: 256, labelId: "settings.audio.bufferPreset256Label" },
  { value: 512, labelId: "settings.audio.bufferPreset512Label" },
  { value: 0, labelId: "settings.audio.bufferDefaultLabel" },
];

export type SettingsCategory = "audio" | "midi" | "wifi" | "hostname" | "update" | "developer";

const CATEGORY_TITLE_IDS = {
  audio: "settings.categories.audioTitle",
  midi: "settings.categories.midiTitle",
  wifi: "settings.categories.wifiTitle",
  hostname: "settings.categories.hostnameTitle",
  update: "settings.categories.updateTitle",
  developer: "settings.categories.developerTitle",
} as const satisfies Record<SettingsCategory, NoArgMessageId>;

interface Props {
  bufferSize: number;
  live: Live;
  catalog: Catalog;
  midiSignal: MidiSignal | null;
  system: SystemState | null;
  initialCategory?: SettingsCategory;
  wifiHostname?: string;
  isKiosk?: boolean;
  onChangeBufferSize: (size: number) => void;
  onLiveOp: (op: LiveOp) => void;
  onSystemChange: (s: SystemState) => void;
  onClose: () => void;
}

function summarizeAudio(bufferSize: number, t: TFunction): string {
  return bufferSize === 0
    ? t("settings.audio.bufferDefaultLabel")
    : t("settings.audio.bufferSamplesText", { samples: String(bufferSize) });
}

function summarizeWifi(
  wifi: WifiState | null,
  loading: boolean,
  error: string | null,
  t: TFunction,
): string {
  if (!wifi) {
    if (error) return t("settings.wifi.summary.fetchFailedText");
    return t(loading ? "settings.wifi.summary.loadingText" : "settings.wifi.summary.unfetchedText");
  }
  if (!wifi.available) return t("settings.wifi.summary.unavailableText");
  switch (wifi.mode) {
    case "ap":
      return t("settings.wifi.summary.apModeText");
    case "client":
      return t("settings.wifi.summary.connectedText", { ssid: wifi.active_ssid ?? "" });
    case "disconnected":
      return t("settings.wifi.summary.disconnectedText");
    case "unavailable":
      return t("settings.wifi.summary.unavailableText");
  }
}

/** 設定（オーディオ・MIDI・Wi-Fi・ソフトウェア・アップデート・開発者設定） */
export function SettingsModal({
  bufferSize,
  live,
  catalog,
  midiSignal,
  system,
  initialCategory,
  wifiHostname = location.hostname,
  isKiosk = false,
  onChangeBufferSize,
  onLiveOp,
  onSystemChange,
  onClose,
}: Props) {
  const t = useT();
  const exiting = useIsExiting();
  const isWide = useIsWide();
  const [category, setCategory] = useState<SettingsCategory>(initialCategory ?? "audio");
  const [mobileShowDetail, setMobileShowDetail] = useState<boolean>(
    initialCategory !== undefined,
  );

  const [systemError, setSystemError] = useState<string | null>(null);
  const [wifi, setWifi] = useState<WifiState | null>(null);
  const [wifiLoading, setWifiLoading] = useState(true);
  const [wifiError, setWifiError] = useState<string | null>(null);
  const [poweroffOpen, setPoweroffOpen] = useState(false);
  const [poweroffBusy, setPoweroffBusy] = useState(false);
  const [poweroffError, setPoweroffError] = useState<string | null>(null);

  const loadSystem = useCallback((): Promise<SystemState | null> => {
    setSystemError(null);
    return fetchSystemState()
      .then((s) => {
        setSystemError(null);
        onSystemChange(s);
        return s;
      })
      .catch((e) => {
        setSystemError(
          t("common.systemState.fetchFailed", {
            detail: formatApiError(e),
          }),
        );
        return null;
      });
  }, [onSystemChange, t]);

  const reloadWifi = useCallback(async () => {
    setWifiLoading(true);
    setWifiError(null);
    try {
      const data = await fetchWifiState();
      setWifi(data);
    } catch (e) {
      setWifiError(
        t("settings.wifi.fetchErrorText", {
          detail: formatApiError(e),
        }),
      );
    } finally {
      setWifiLoading(false);
    }
  }, [t]);

  useEffect(() => {
    loadSystem();
    void reloadWifi();
  }, [loadSystem, reloadWifi]);

  // スマホ・キオスク全画面表示時の Escape キー処理（全画面ロックや elevated な確認モーダルがあるときは閉じない）
  useEffect(() => {
    if (isWide || exiting) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      if (document.querySelector('[data-system-overlay="true"]')) return;
      if (document.querySelector('[data-elevated="true"]:not([data-state="exiting"])')) return;
      e.preventDefault();
      onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [isWide, exiting, onClose]);

  const audioSummary = summarizeAudio(bufferSize, t);
  const wifiSummary = summarizeWifi(wifi, wifiLoading, wifiError, t);
  const deviceHostname = system ? system.hostname.active : null;
  const hostnameSummary = deviceHostname
    ? `${deviceHostname}.local`
    : systemError
      ? t("settings.hostname.summary.fetchFailedText")
      : t("settings.hostname.summary.loadingText");
  const hostnameChip = system?.hostname.error ? (
    <Chip tone="warn">{t("settings.hostname.errorChipLabel")}</Chip>
  ) : undefined;
  const commitSummary = system ? formatCurrentVersion(system) : undefined;
  const poweroffAvailable = Boolean(system?.poweroff?.available);
  const poweroffSubtitle =
    system && !system.poweroff?.available
      ? (system.poweroff?.unavailable_reason ?? t("common.unavailable"))
      : undefined;
  const hasRollback = Boolean(system?.update.rollback);
  const hasUpdate = isSystemUpdateAvailable(system);
  const updateChip = hasRollback ? (
    <Chip tone="warn">{t("settings.update.rollbackChipLabel")}</Chip>
  ) : hasUpdate ? (
    <Chip tone="accent">{t("settings.update.availableChipLabel")}</Chip>
  ) : undefined;

  const handlePoweroff = async () => {
    if (poweroffBusy || !poweroffAvailable) return;
    setPoweroffBusy(true);
    setPoweroffError(null);
    try {
      const res = await requestPoweroff();
      onSystemChange(res.system);
      setPoweroffOpen(false);
    } catch (e) {
      setPoweroffError(formatApiError(e));
    } finally {
      setPoweroffBusy(false);
    }
  };

  const openPoweroffConfirm = () => {
    setPoweroffError(null);
    setPoweroffOpen(true);
  };

  const poweroffModal = (
    <Modal
      open={poweroffOpen && !exiting}
      onClose={() => setPoweroffOpen(false)}
      title={t("settings.poweroff.confirm.title")}
      size="sm"
      elevated
      closeDisabled={poweroffBusy}
      footer={
        <>
          <Button
            variant="secondary"
            disabled={poweroffBusy}
            onClick={() => setPoweroffOpen(false)}
          >
            {t("common.action.cancel")}
          </Button>
          <Button
            variant="danger"
            loading={poweroffBusy}
            disabled={!poweroffAvailable}
            onClick={() => void handlePoweroff()}
          >
            {t("settings.poweroff.confirm.submitLabel")}
          </Button>
        </>
      }
    >
      <Stack gap="sm">
        <p className="settings-confirm-text">{t("settings.poweroff.confirm.text")}</p>
        {system && !system.poweroff?.available && (
          <Alert tone="warn">
            {system.poweroff?.unavailable_reason ?? t("settings.poweroff.unavailableText")}
          </Alert>
        )}
        {poweroffError && <Alert tone="warn">{poweroffError}</Alert>}
      </Stack>
    </Modal>
  );

  const hasPreset = BUFFER_SIZES.some((o) => o.value === bufferSize);

  const renderCategoryContent = (cat: SettingsCategory) => {
    switch (cat) {
      case "audio":
        return (
          <div className="settings-stack">
            <ListRadioGroup
              title={t("settings.audio.bufferSizeTitle")}
              footer={t("settings.audio.bufferSizeNote")}
            >
              {!hasPreset && (
                <ListRadioItem
                  title={t("settings.audio.bufferSamplesText", { samples: String(bufferSize) })}
                  value={String(bufferSize)}
                  checked
                  end={<Check size={16} className="settings-check-icon" aria-hidden="true" />}
                  onChange={() => onChangeBufferSize(bufferSize)}
                />
              )}
              {BUFFER_SIZES.map((o) => {
                const checked = bufferSize === o.value;
                return (
                  <ListRadioItem
                    key={o.value}
                    title={t(o.labelId)}
                    value={String(o.value)}
                    checked={checked}
                    end={
                      checked ? (
                        <Check size={16} className="settings-check-icon" aria-hidden="true" />
                      ) : undefined
                    }
                    onChange={() => onChangeBufferSize(o.value)}
                  />
                );
              })}
            </ListRadioGroup>
          </div>
        );
      case "midi":
        return (
          <MidiSettings live={live} catalog={catalog} signal={midiSignal} onOp={onLiveOp} />
        );
      case "wifi":
        return (
          <WifiSettings
            wifi={wifi}
            loading={wifiLoading}
            wifiError={wifiError}
            hostname={wifiHostname}
            deviceHostname={deviceHostname}
            isKiosk={isKiosk}
            onWifiChange={setWifi}
            onReload={reloadWifi}
          />
        );
      case "hostname":
        return (
          <HostnameSettings
            system={system}
            systemError={systemError}
            onRetrySystem={loadSystem}
            onSystemChange={onSystemChange}
          />
        );
      case "update":
        return (
          <UpdateSettings
            system={system}
            systemError={systemError}
            onRetrySystem={loadSystem}
            onSystemChange={onSystemChange}
          />
        );
      case "developer":
        return (
          <DeveloperSettings
            isKiosk={isKiosk}
            system={system}
            systemError={systemError}
            onRetrySystem={loadSystem}
            onSystemChange={onSystemChange}
            samples={live.samples}
            onLiveOp={onLiveOp}
          />
        );
    }
  };

  if (!isWide) {
    return (
      <div
        className="settings-overlay"
        role={exiting ? undefined : "dialog"}
        aria-modal={exiting ? undefined : true}
        aria-label={t("settings.title")}
      >
        <ListDetail
          list={
            <Page
              className="settings-page"
              title={t("settings.title")}
              end={
                <IconButton
                  label={t("settings.closeAriaLabel")}
                  icon={<X size={18} aria-hidden="true" />}
                  onClick={onClose}
                />
              }
            >
              <div className="settings-stack">
                <ListSection title={t("settings.sections.audioTitle")}>
                  <ListItem
                    title={t("settings.audio.bufferSizeTitle")}
                    end={audioSummary}
                    chevron
                    onClick={() => {
                      setCategory("audio");
                      setMobileShowDetail(true);
                    }}
                  />
                  <ListItem
                    title={t(CATEGORY_TITLE_IDS.midi)}
                    end={summarizeMidi(live, t)}
                    chevron
                    onClick={() => {
                      setCategory("midi");
                      setMobileShowDetail(true);
                    }}
                  />
                </ListSection>
                <ListSection title={t("settings.sections.networkTitle")}>
                  <ListItem
                    title={t("settings.categories.wifiTitle")}
                    end={wifiSummary}
                    chevron
                    onClick={() => {
                      setCategory("wifi");
                      setMobileShowDetail(true);
                    }}
                  />
                  <ListItem
                    className="settings-hostname-item"
                    title={t("settings.categories.hostnameTitle")}
                    end={
                      hostnameChip ?? (
                        <span className="settings-hostname-summary">{hostnameSummary}</span>
                      )
                    }
                    chevron
                    onClick={() => {
                      setCategory("hostname");
                      setMobileShowDetail(true);
                    }}
                  />
                </ListSection>
                <ListSection title={t("settings.sections.systemTitle")}>
                  <ListItem
                    title={t("settings.categories.updateTitle")}
                    subtitle={commitSummary}
                    end={updateChip}
                    chevron
                    onClick={() => {
                      setCategory("update");
                      setMobileShowDetail(true);
                    }}
                  />
                  <ListItem
                    title={t("settings.categories.developerTitle")}
                    chevron
                    onClick={() => {
                      setCategory("developer");
                      setMobileShowDetail(true);
                    }}
                  />
                  <ListItem
                    title={t("settings.poweroff.label")}
                    subtitle={poweroffSubtitle}
                    disabled={!system}
                    onClick={openPoweroffConfirm}
                  />
                </ListSection>
              </div>
            </Page>
          }
          detail={mobileShowDetail ? (
            <Page
              className="settings-page"
              start={<BackButton onClick={() => setMobileShowDetail(false)} />}
              title={t(CATEGORY_TITLE_IDS[category])}
              end={
                <IconButton
                  label={t("settings.closeAriaLabel")}
                  icon={<X size={18} aria-hidden="true" />}
                  onClick={onClose}
                />
              }
            >
              {renderCategoryContent(category)}
            </Page>
          ) : null}
        />
        {poweroffModal}
      </div>
    );
  }

  return (
    <Modal open size="lg" onClose={onClose} title={t("settings.title")}>
      <div className="settings-split">
        <SplitView
          sidebar={
            <div className="settings-sidebar nui-scroll">
              <ListSection title={t("settings.sections.audioTitle")}>
                <ListItem
                  title={t("settings.audio.bufferSizeTitle")}
                  subtitle={audioSummary}
                  selected={category === "audio"}
                  onClick={() => {
                    setCategory("audio");
                    setMobileShowDetail(true);
                  }}
                />
                <ListItem
                  title={t(CATEGORY_TITLE_IDS.midi)}
                  subtitle={summarizeMidi(live, t)}
                  selected={category === "midi"}
                  onClick={() => {
                    setCategory("midi");
                    setMobileShowDetail(true);
                  }}
                />
              </ListSection>
              <ListSection title={t("settings.sections.networkTitle")}>
                <ListItem
                  title={t("settings.categories.wifiTitle")}
                  subtitle={wifiSummary}
                  selected={category === "wifi"}
                  onClick={() => {
                    setCategory("wifi");
                    setMobileShowDetail(true);
                  }}
                />
                <ListItem
                  title={t("settings.categories.hostnameTitle")}
                  subtitle={hostnameSummary}
                  end={hostnameChip}
                  selected={category === "hostname"}
                  onClick={() => {
                    setCategory("hostname");
                    setMobileShowDetail(true);
                  }}
                />
              </ListSection>
              <ListSection title={t("settings.sections.systemTitle")}>
                <ListItem
                  title={t("settings.categories.updateTitle")}
                  subtitle={commitSummary}
                  end={updateChip}
                  selected={category === "update"}
                  onClick={() => {
                    setCategory("update");
                    setMobileShowDetail(true);
                  }}
                />
                <ListItem
                  title={t("settings.categories.developerTitle")}
                  selected={category === "developer"}
                  onClick={() => {
                    setCategory("developer");
                    setMobileShowDetail(true);
                  }}
                />
                <ListItem
                  title={t("settings.poweroff.label")}
                  subtitle={poweroffSubtitle}
                  disabled={!system}
                  onClick={openPoweroffConfirm}
                />
              </ListSection>
            </div>
          }
          main={
            <Page className="settings-page" title={t(CATEGORY_TITLE_IDS[category])}>
              {renderCategoryContent(category)}
            </Page>
          }
        />
      </div>
      {poweroffModal}
    </Modal>
  );
}
