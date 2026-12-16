import {
  Alert,
  Button,
  Chip,
  ListItem,
  ListRadioGroup,
  ListRadioItem,
  ListSection,
  LoadingState,
  Modal,
  Spinner,
  Stack,
} from "@nuage/ui";
import { Check } from "lucide-react";
import { useEffect, useState } from "react";
import {
  applySystemUpdate,
  checkSystemUpdates,
  dismissSystemRollback,
  fetchSystemState,
  updateDeveloperSettings,
  type ChannelInfo,
  type SystemState,
} from "./api";

export function shortCommit(commit: string): string {
  return commit.length > 8 ? commit.slice(0, 8) : commit;
}

export function formatTime(unixSecs: number): string {
  return new Date(unixSecs * 1000).toLocaleTimeString("ja-JP", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

export function channelLabel(id: string, channels: ChannelInfo[]): string {
  const found = channels.find((c) => c.id === id);
  if (found) return found.label;
  if (id === "master") return "master";
  const m = id.match(/^pr-(\d+)$/);
  return m ? `PR #${m[1]}` : id;
}

export function isSystemUpdateAvailable(system: SystemState | null): boolean {
  if (!system) return false;
  const selectedChannel = system.update.channels.find((c) => c.id === system.developer.channel);
  if (!selectedChannel) return false;
  return Boolean(
    selectedChannel.commit !== system.current_commit ||
      (system.current_toplevel != null && selectedChannel.toplevel !== system.current_toplevel),
  );
}

interface Props {
  system: SystemState | null;
  systemError: string | null;
  onRetrySystem: () => void;
  onSystemChange: (s: SystemState) => void;
}

export function UpdateSettings({ system, systemError, onRetrySystem, onSystemChange }: Props) {
  const [busy, setBusy] = useState(false);
  const [checking, setChecking] = useState(false);
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const selectedChannelId = system?.developer.channel ?? "";
  const channels = system?.update.channels ?? [];
  const selectedChannel = channels.find((c) => c.id === selectedChannelId) ?? null;
  const updatePhase = system?.update.status.state ?? "idle";
  const isUpdating = updatePhase === "running" || updatePhase === "rebooting";
  const isUpdateAvailable = isSystemUpdateAvailable(system);

  useEffect(() => {
    if (confirmOpen && (!selectedChannel || !isUpdateAvailable || isUpdating)) {
      setConfirmOpen(false);
    }
  }, [confirmOpen, selectedChannel, isUpdateAvailable, isUpdating]);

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

  const hasChecked = system.update.last_checked_at != null;

  // 「更新を確認」前でもいま選ばれているチャンネルが選択肢に出るようにする
  const channelOptions: { id: string; label: string }[] = [
    {
      id: "master",
      label: channels.find((c) => c.id === "master")?.label ?? "master",
    },
    ...channels
      .filter((c) => c.id !== "master")
      .map((c) => ({ id: c.id, label: c.label })),
  ];
  if (!channelOptions.some((o) => o.id === selectedChannelId)) {
    channelOptions.push({
      id: selectedChannelId,
      label: channelLabel(selectedChannelId, channels),
    });
  }

  const handleChannelChange = async (channel: string) => {
    setBusy(true);
    setError(null);
    setConfirmOpen(false);
    try {
      const next = await updateDeveloperSettings({ channel });
      onSystemChange(next);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleCheck = async () => {
    setChecking(true);
    setError(null);
    setConfirmOpen(false);
    try {
      const next = await checkSystemUpdates();
      onSystemChange(next);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      // check_error を反映させるため状態を再取得する
      fetchSystemState().then(onSystemChange).catch(() => {});
    } finally {
      setChecking(false);
    }
  };

  const handleApply = async () => {
    if (!selectedChannel) return;
    setBusy(true);
    setError(null);
    try {
      const res = await applySystemUpdate({
        channel: selectedChannel.id,
        commit: selectedChannel.commit,
        toplevel: selectedChannel.toplevel,
      });
      setConfirmOpen(false);
      onSystemChange(res.system);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleDismissRollback = async () => {
    setBusy(true);
    setError(null);
    try {
      const res = await dismissSystemRollback();
      onSystemChange(res.system);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const rollback = system.update.rollback;
  const updateStatus = system.update.status;

  const statusFooterParts: string[] = [];
  if (system.update.last_checked_at != null) {
    statusFooterParts.push(`最終確認: ${formatTime(system.update.last_checked_at)}`);
  }
  if (!system.update.available && system.update.unavailable_reason) {
    statusFooterParts.push(system.update.unavailable_reason);
  }
  const statusFooter = statusFooterParts.length > 0 ? statusFooterParts.join(" · ") : undefined;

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

      {rollback && (
        <Alert tone="warn" title="前の世代へ自動復帰した">
          <div className="settings-alert-stack">
            <p>
              更新後に起動を確認できなかったため、{shortCommit(rollback.from_commit)}（
              {channelLabel(rollback.from_channel, channels)}）から{" "}
              {shortCommit(rollback.to_commit)} へ自動復帰した。
            </p>
            <p>{rollback.reason}</p>
            <div>
              <Button
                size="sm"
                variant="secondary"
                disabled={busy}
                onClick={() => void handleDismissRollback()}
              >
                確認
              </Button>
            </div>
          </div>
        </Alert>
      )}

      <ListSection title="本体の状態" footer={statusFooter}>
        <ListItem
          title="現在のバージョン"
          htmlTitle={system.current_commit}
          end={<code className="settings-commit">{shortCommit(system.current_commit)}</code>}
        />
        <ListItem
          title="最新のバージョン"
          end={
            selectedChannel ? (
              <span className="settings-inline-actions">
                <code className="settings-commit" title={selectedChannel.commit}>
                  {shortCommit(selectedChannel.commit)}
                </code>
                {isUpdateAvailable ? (
                  <Chip tone="accent">更新あり</Chip>
                ) : (
                  <Chip tone="success">最新</Chip>
                )}
              </span>
            ) : hasChecked ? (
              <span className="settings-muted-text">このチャンネルのビルドがまだ無い</span>
            ) : (
              <span className="settings-muted-text">未確認</span>
            )
          }
        />
        <div className="settings-list-action">
          <Button
            size="sm"
            variant="secondary"
            loading={checking}
            disabled={busy || isUpdating}
            onClick={() => void handleCheck()}
          >
            更新を確認
          </Button>
        </div>
      </ListSection>

      {system.update.check_error && (
        <Alert tone="warn">確認に失敗した: {system.update.check_error}</Alert>
      )}

      {(updateStatus.state === "running" || updateStatus.state === "rebooting") && (
        <Alert tone="accent">
          <div className="settings-status-row">
            <Spinner size={16} />
            <div>
              <div className="nui-alert-title">
                {updateStatus.state === "rebooting" ? "再起動している…" : "更新を適用している…"}
              </div>
              <p>{updateStatus.message ?? "処理中"}</p>
            </div>
          </div>
        </Alert>
      )}

      {updateStatus.state === "failed" && updateStatus.error && (
        <Alert tone="warn" title="更新に失敗した（現在の環境のまま動作を続ける）">
          {updateStatus.error}
        </Alert>
      )}

      {selectedChannel && isUpdateAvailable && !isUpdating && (
        <Button
          variant="primary"
          block
          disabled={busy || !system.update.available}
          onClick={() => setConfirmOpen(true)}
        >
          更新
        </Button>
      )}

      <ListRadioGroup
        title="更新チャンネル"
        footer="既定は master。開いている PR は「更新を確認」で一覧を取得する。"
      >
        {channelOptions.map((opt) => {
          const checked = selectedChannelId === opt.id;
          return (
            <ListRadioItem
              key={opt.id}
              title={opt.label}
              value={opt.id}
              checked={checked}
              disabled={busy || isUpdating}
              end={checked ? <Check size={16} className="settings-check-icon" aria-hidden="true" /> : undefined}
              onChange={() => void handleChannelChange(opt.id)}
            />
          );
        })}
      </ListRadioGroup>

      <Modal
        open={confirmOpen && Boolean(selectedChannel) && isUpdateAvailable && !isUpdating}
        onClose={() => setConfirmOpen(false)}
        title="更新の確認"
        size="sm"
        elevated
        closeDisabled={busy}
        footer={
          <>
            <Button variant="secondary" disabled={busy} onClick={() => setConfirmOpen(false)}>
              キャンセル
            </Button>
            <Button
              variant="primary"
              loading={busy}
              disabled={!system.update.available || !isUpdateAvailable || isUpdating}
              onClick={() => void handleApply()}
            >
              更新して再起動する
            </Button>
          </>
        }
      >
        {selectedChannel && (
          <Stack gap="sm">
            <p>
              <strong>
                {channelLabel(selectedChannel.id, channels)}（
                {shortCommit(selectedChannel.commit)}）
              </strong>
              へ更新する。
            </p>
            <p className="settings-muted-text">
              {shortCommit(system.current_commit)} → {shortCommit(selectedChannel.commit)}
              。完了後に自動で再起動し、数十秒操作できなくなる。失敗した場合は元の環境のまま動き続ける。
            </p>
          </Stack>
        )}
      </Modal>
    </div>
  );
}
