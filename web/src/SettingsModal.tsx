import {
  BackButton,
  Chip,
  IconButton,
  ListItem,
  ListRadioGroup,
  ListRadioItem,
  ListSection,
  Modal,
  Page,
  SplitView,
  useIsExiting,
  useIsWide,
} from "@nuage/ui";
import { Check, X } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { fetchSystemState, fetchWifiState, type SystemState, type WifiState } from "./api";
import { DeveloperSettings } from "./DeveloperSettings";
import {
  UpdateSettings,
  isSystemUpdateAvailable,
  shortCommit,
} from "./UpdateSettings";
import { ListDetail } from "./ListDetail";
import { WifiSettings } from "./WifiSettings";

const BUFFER_SIZES: { value: number; label: string }[] = [
  { value: 32, label: "32（約 0.7ms）" },
  { value: 64, label: "64（約 1.3ms）" },
  { value: 128, label: "128（約 2.7ms・既定）" },
  { value: 256, label: "256（約 5.3ms）" },
  { value: 512, label: "512（約 10.7ms）" },
  { value: 0, label: "デバイスの既定" },
];

export type SettingsCategory = "audio" | "wifi" | "update" | "developer";

const CATEGORY_TITLES: Record<SettingsCategory, string> = {
  audio: "オーディオ",
  wifi: "Wi-Fi",
  update: "ソフトウェア・アップデート",
  developer: "開発者設定",
};

interface Props {
  bufferSize: number;
  system: SystemState | null;
  initialCategory?: SettingsCategory;
  wifiHostname?: string;
  isKiosk?: boolean;
  onChangeBufferSize: (size: number) => void;
  onSystemChange: (s: SystemState) => void;
  onClose: () => void;
}

function summarizeAudio(bufferSize: number): string {
  return bufferSize === 0 ? "デバイスの既定" : `${bufferSize} サンプル`;
}

function summarizeWifi(
  wifi: WifiState | null,
  loading: boolean,
  error: string | null,
): string {
  if (!wifi) {
    if (error) return "取得失敗";
    return loading ? "読み込み中…" : "未取得";
  }
  if (!wifi.available) return "利用不可";
  switch (wifi.mode) {
    case "ap":
      return "AP モード";
    case "client":
      return `接続中（${wifi.active_ssid ?? ""}）`;
    case "disconnected":
      return "未接続";
    case "unavailable":
      return "利用不可";
  }
}

/** 設定（オーディオ・Wi-Fi・ソフトウェア・アップデート・開発者設定） */
export function SettingsModal({
  bufferSize,
  system,
  initialCategory,
  wifiHostname = location.hostname,
  isKiosk = false,
  onChangeBufferSize,
  onSystemChange,
  onClose,
}: Props) {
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

  const loadSystem = useCallback(() => {
    setSystemError(null);
    fetchSystemState()
      .then((s) => {
        setSystemError(null);
        onSystemChange(s);
      })
      .catch((e) => {
        setSystemError(
          `システム状態を取得できない: ${e instanceof Error ? e.message : String(e)}`,
        );
      });
  }, [onSystemChange]);

  const reloadWifi = useCallback(async () => {
    setWifiLoading(true);
    setWifiError(null);
    try {
      const data = await fetchWifiState();
      setWifi(data);
    } catch (e) {
      setWifiError(
        `Wi-Fi 状態を取得できない: ${e instanceof Error ? e.message : String(e)}`,
      );
    } finally {
      setWifiLoading(false);
    }
  }, []);

  useEffect(() => {
    loadSystem();
    void reloadWifi();
  }, [loadSystem, reloadWifi]);

  const updatePhase = system?.update.status.state ?? "idle";
  const isUpdating = updatePhase === "running" || updatePhase === "rebooting";

  // 更新の実行中・再起動待ちのあいだは定期的に進み具合を取る
  useEffect(() => {
    if (!isUpdating) return;
    const id = window.setInterval(() => {
      fetchSystemState()
        .then(onSystemChange)
        .catch(() => {
          // 再起動中は一時的に通信が切れるので次の接続回復を待つ
        });
    }, 600);
    return () => clearInterval(id);
  }, [isUpdating, onSystemChange]);

  // スマホ・キオスク全画面表示時の Escape キー処理（elevated な確認モーダルがあるときは閉じない）
  useEffect(() => {
    if (isWide || exiting) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      if (document.querySelector('[data-elevated="true"]:not([data-state="exiting"])')) return;
      e.preventDefault();
      onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [isWide, exiting, onClose]);

  const audioSummary = summarizeAudio(bufferSize);
  const wifiSummary = summarizeWifi(wifi, wifiLoading, wifiError);
  const commitSummary = system ? shortCommit(system.current_commit) : undefined;
  const hasRollback = Boolean(system?.update.rollback);
  const hasUpdate = isSystemUpdateAvailable(system);
  const updateChip = hasRollback ? (
    <Chip tone="warn">要確認</Chip>
  ) : hasUpdate ? (
    <Chip tone="accent">更新あり</Chip>
  ) : undefined;

  const hasPreset = BUFFER_SIZES.some((o) => o.value === bufferSize);

  const renderCategoryContent = (cat: SettingsCategory) => {
    switch (cat) {
      case "audio":
        return (
          <div className="settings-stack">
            <ListRadioGroup
              title="I/F バッファサイズ"
              footer="小さいほど低遅延、大きいほど安定する。変更時は音声が一瞬途切れ、サーバー全体に反映される。"
            >
              {!hasPreset && (
                <ListRadioItem
                  title={`${bufferSize} サンプル`}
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
                    title={o.label}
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
      case "wifi":
        return (
          <WifiSettings
            wifi={wifi}
            loading={wifiLoading}
            wifiError={wifiError}
            hostname={wifiHostname}
            isKiosk={isKiosk}
            onWifiChange={setWifi}
            onReload={reloadWifi}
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
        aria-label="設定"
      >
        <ListDetail
          list={
            <Page
              className="settings-page"
              title="設定"
              end={
                <IconButton
                  label="閉じる"
                  icon={<X size={18} aria-hidden="true" />}
                  onClick={onClose}
                />
              }
            >
              <div className="settings-stack">
                <ListSection title="オーディオ">
                  <ListItem
                    title="I/F バッファサイズ"
                    end={audioSummary}
                    chevron
                    onClick={() => {
                      setCategory("audio");
                      setMobileShowDetail(true);
                    }}
                  />
                </ListSection>
                <ListSection title="ネットワーク">
                  <ListItem
                    title="Wi-Fi"
                    end={wifiSummary}
                    chevron
                    onClick={() => {
                      setCategory("wifi");
                      setMobileShowDetail(true);
                    }}
                  />
                </ListSection>
                <ListSection title="本体">
                  <ListItem
                    title="ソフトウェア・アップデート"
                    subtitle={commitSummary}
                    end={updateChip}
                    chevron
                    onClick={() => {
                      setCategory("update");
                      setMobileShowDetail(true);
                    }}
                  />
                  <ListItem
                    title="開発者設定"
                    chevron
                    onClick={() => {
                      setCategory("developer");
                      setMobileShowDetail(true);
                    }}
                  />
                </ListSection>
              </div>
            </Page>
          }
          detail={mobileShowDetail ? (
            <Page
              className="settings-page"
              start={<BackButton onClick={() => setMobileShowDetail(false)} />}
              title={CATEGORY_TITLES[category]}
              end={
                <IconButton
                  label="閉じる"
                  icon={<X size={18} aria-hidden="true" />}
                  onClick={onClose}
                />
              }
            >
              {renderCategoryContent(category)}
            </Page>
          ) : null}
        />
      </div>
    );
  }

  return (
    <Modal open size="lg" onClose={onClose} title="設定">
      <div className="settings-split">
        <SplitView
          sidebar={
            <div className="settings-sidebar nui-scroll">
              <ListSection title="オーディオ">
                <ListItem
                  title="I/F バッファサイズ"
                  subtitle={audioSummary}
                  selected={category === "audio"}
                  onClick={() => {
                    setCategory("audio");
                    setMobileShowDetail(true);
                  }}
                />
              </ListSection>
              <ListSection title="ネットワーク">
                <ListItem
                  title="Wi-Fi"
                  subtitle={wifiSummary}
                  selected={category === "wifi"}
                  onClick={() => {
                    setCategory("wifi");
                    setMobileShowDetail(true);
                  }}
                />
              </ListSection>
              <ListSection title="本体">
                <ListItem
                  title="ソフトウェア・アップデート"
                  subtitle={commitSummary}
                  end={updateChip}
                  selected={category === "update"}
                  onClick={() => {
                    setCategory("update");
                    setMobileShowDetail(true);
                  }}
                />
                <ListItem
                  title="開発者設定"
                  selected={category === "developer"}
                  onClick={() => {
                    setCategory("developer");
                    setMobileShowDetail(true);
                  }}
                />
              </ListSection>
            </div>
          }
          main={
            <Page className="settings-page" title={CATEGORY_TITLES[category]}>
              {renderCategoryContent(category)}
            </Page>
          }
        />
      </div>
    </Modal>
  );
}
