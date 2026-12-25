import {
  Alert,
  Button,
  ListItem,
  ListSection,
  LoadingState,
  Modal,
  NuageProvider,
  Toggle,
} from "@nuage/ui";
import { ExternalLink } from "lucide-react";
import { useRef, useState } from "react";
import { formatApiError, updateDeveloperSettings, type LiveOp, type SystemState } from "./api";
import { useT, type NoArgMessageId } from "./i18n/t";

const SCREEN_EXAMPLES: Array<
  | { title: string; titleId?: undefined; href: string }
  | { title?: undefined; titleId: NoArgMessageId; href: string }
> = [
  { title: "Storybook", href: "https://vertfx-demo.wpcapp.net/storybook/" },
  { titleId: "developer.examples.galleryTitle", href: "https://vertfx-demo.wpcapp.net/gallery/" },
];

interface Props {
  isKiosk: boolean;
  system: SystemState | null;
  systemError: string | null;
  onRetrySystem: () => void;
  onSystemChange: (s: SystemState) => void;
  /** 見本のパッチかセットリストが入っている */
  samples: boolean;
  onLiveOp: (op: LiveOp) => void;
}

type SettingKey = "metrics" | "ssh_enabled" | "foot_demo";

export function DeveloperSettings({
  isKiosk,
  system,
  systemError,
  onRetrySystem,
  onSystemChange,
  samples,
  onLiveOp,
}: Props) {
  const t = useT();
  const saving = useRef(false);
  const [busyKey, setBusyKey] = useState<SettingKey | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [removing, setRemoving] = useState(false);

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

  const handlePatch = async (
    key: SettingKey,
    patch: { metrics?: boolean; ssh_enabled?: boolean; foot_demo?: boolean },
  ) => {
    if (saving.current) return;
    saving.current = true;
    // 短い保存ではトグルが一瞬だけスピナーに変わるのを防ぐ。
    const timer = window.setTimeout(() => setBusyKey(key), 250);
    setError(null);
    try {
      const next = await updateDeveloperSettings(patch);
      onSystemChange(next);
    } catch (e) {
      setError(formatApiError(e));
    } finally {
      window.clearTimeout(timer);
      saving.current = false;
      setBusyKey(null);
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

      <ListSection title={t("settings.categories.developerTitle")}>
        <ListItem
          title={t("developer.metrics.title")}
          subtitle={t("developer.metrics.subtitle")}
          end={
            <Toggle
              label={t("developer.metrics.title")}
              checked={system.developer.metrics}
              loading={busyKey === "metrics"}
              disabled={busyKey !== null}
              onChange={(checked) => void handlePatch("metrics", { metrics: checked })}
            />
          }
        />
        <ListItem
          title={t("developer.ssh.title")}
          subtitle={
            system.ssh.available
              ? t("developer.ssh.subtitle")
              : (system.ssh.unavailable_reason ?? t("common.unavailable"))
          }
          end={
            <Toggle
              label={t("developer.ssh.title")}
              checked={system.developer.ssh_enabled}
              loading={busyKey === "ssh_enabled"}
              disabled={busyKey !== null || !system.ssh.available}
              onChange={(checked) => void handlePatch("ssh_enabled", { ssh_enabled: checked })}
            />
          }
        />
      </ListSection>

      {/* 試すためのもの: 画面から踏む足元スイッチと、見本のパッチ・セットリスト */}
      <ListSection title={t("developer.trial.title")}>
        <ListItem
          title={t("developer.trial.footDemoTitle")}
          end={
            <Toggle
              label={t("developer.trial.footDemoTitle")}
              checked={system.developer.foot_demo}
              loading={busyKey === "foot_demo"}
              disabled={busyKey !== null}
              onChange={(checked) => void handlePatch("foot_demo", { foot_demo: checked })}
            />
          }
        />
        <ListItem
          title={t("developer.trial.samplesTitle")}
          end={
            samples ? (
              <Button size="sm" variant="secondary" onClick={() => setRemoving(true)}>
                {t("developer.trial.removeLabel")}
              </Button>
            ) : (
              <Button size="sm" variant="secondary" onClick={() => onLiveOp({ op: "sample_add" })}>
                {t("developer.trial.addLabel")}
              </Button>
            )
          }
        />
      </ListSection>
      <Modal
        open={removing}
        elevated
        size="sm"
        title={t("developer.trial.remove.title")}
        onClose={() => setRemoving(false)}
        footer={
          <>
            <Button variant="secondary" onClick={() => setRemoving(false)}>
              {t("common.action.cancel")}
            </Button>
            <Button
              variant="danger"
              onClick={() => {
                onLiveOp({ op: "sample_remove" });
                setRemoving(false);
              }}
            >
              {t("developer.trial.remove.submitLabel")}
            </Button>
          </>
        }
      >
        <p className="settings-confirm-text">{t("developer.trial.remove.text")}</p>
      </Modal>

      {!isKiosk && (
        <ListSection title={t("developer.examples.title")}>
          <NuageProvider
            renderLink={(props) => <a {...props} target="_blank" rel="noopener noreferrer" />}
          >
            {SCREEN_EXAMPLES.map(({ title, titleId, href }) => (
              <ListItem
                key={href}
                title={titleId ? t(titleId) : title!}
                href={href}
                end={<ExternalLink size={16} aria-hidden="true" />}
              />
            ))}
          </NuageProvider>
        </ListSection>
      )}
    </div>
  );
}
