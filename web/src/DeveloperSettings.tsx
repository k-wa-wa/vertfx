import { Alert, Button, ListItem, ListSection, LoadingState, NuageProvider, Toggle } from "@nuage/ui";
import { ExternalLink } from "lucide-react";
import { useState } from "react";
import { updateDeveloperSettings, type SystemState } from "./api";

const SCREEN_EXAMPLES = [
  { title: "Storybook", href: "https://vertfx-demo.wpcapp.net/storybook/" },
  { title: "画面ギャラリー", href: "https://vertfx-demo.wpcapp.net/gallery/" },
];

interface Props {
  isKiosk: boolean;
  system: SystemState | null;
  systemError: string | null;
  onRetrySystem: () => void;
  onSystemChange: (s: SystemState) => void;
}

export function DeveloperSettings({
  isKiosk,
  system,
  systemError,
  onRetrySystem,
  onSystemChange,
}: Props) {
  const [busyKey, setBusyKey] = useState<"metrics" | "ssh_enabled" | null>(null);
  const [error, setError] = useState<string | null>(null);

  if (!system) {
    if (systemError) {
      return (
        <div className="settings-stack">
          <Alert tone="warn" title="システム状態を取得できない">
            <div className="settings-alert-stack">
              <p>{systemError}</p>
              <div>
                <Button size="sm" variant="secondary" onClick={onRetrySystem}>
                  再試行
                </Button>
              </div>
            </div>
          </Alert>
        </div>
      );
    }
    return <LoadingState fill message="システムの状態を読み込んでいる…" />;
  }

  const handlePatch = async (
    key: "metrics" | "ssh_enabled",
    patch: { metrics?: boolean; ssh_enabled?: boolean },
  ) => {
    setBusyKey(key);
    setError(null);
    try {
      const next = await updateDeveloperSettings(patch);
      onSystemChange(next);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusyKey(null);
    }
  };

  return (
    <div className="settings-stack">
      {systemError && (
        <Alert tone="warn" title="システム状態を取得できない">
          <div className="settings-alert-stack">
            <p>{systemError}</p>
            <div>
              <Button size="sm" variant="secondary" onClick={onRetrySystem}>
                再試行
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
              閉じる
            </Button>
          </div>
        </Alert>
      )}

      <ListSection
        title="開発者設定"
        footer="設定は本体に保存され、再起動しても残る。"
      >
        <ListItem
          title="計測表示"
          subtitle="上部に負荷・リミッター・未収束を表示し、ノード負荷とタップ記録を有効化"
          end={
            <Toggle
              label="計測表示"
              checked={system.developer.metrics}
              loading={busyKey === "metrics"}
              disabled={busyKey !== null}
              onChange={(checked) => void handlePatch("metrics", { metrics: checked })}
            />
          }
        />
        <ListItem
          title="SSH を許可"
          subtitle={
            system.ssh.available
              ? `公開鍵認証のみで root への SSH を受け付ける（現在: ${
                  system.ssh.active ? "起動中" : "停止中"
                }）`
              : (system.ssh.unavailable_reason ?? "この環境では利用できない")
          }
          end={
            <Toggle
              label="SSH を許可"
              checked={system.developer.ssh_enabled}
              loading={busyKey === "ssh_enabled"}
              disabled={busyKey !== null || !system.ssh.available}
              onChange={(checked) => void handlePatch("ssh_enabled", { ssh_enabled: checked })}
            />
          }
        />
      </ListSection>

      {!isKiosk && (
        <ListSection
          title="画面の見本"
          footer="master の公開版を新しいタブで開く。AP モードなどでインターネットに接続できないときは開けない。"
        >
          <NuageProvider
            renderLink={(props) => <a {...props} target="_blank" rel="noopener noreferrer" />}
          >
            {SCREEN_EXAMPLES.map(({ title, href }) => (
              <ListItem
                key={href}
                title={title}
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
