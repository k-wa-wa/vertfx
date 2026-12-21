import {
  Alert,
  Button,
  Chip,
  IconButton,
  ListItem,
  ListSection,
  LoadingState,
  Modal,
  Spinner,
  Stack,
} from "@nuage/ui";
import { RefreshCw } from "lucide-react";
import { useEffect, useState, useCallback, useRef } from "react";
import {
  applySystemUpdate,
  checkSystemUpdates,
  dismissSystemRollback,
  fetchSystemState,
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
  });
}

export function channelLabel(id: string, channels: ChannelInfo[]): string {
  const found = channels.find((c) => c.id === id);
  if (found) return found.label;
  if (id === "master") return "master";
  const m = id.match(/^pr-(\d+)$/);
  return m ? `PR #${m[1]}` : id;
}

function isInstalled(system: SystemState, version: ChannelInfo): boolean {
  return version.commit === system.current_commit &&
    (system.current_toplevel == null || version.toplevel === system.current_toplevel);
}

function versionName(version: ChannelInfo): string {
  return version.id.replace(/^pr-/, "PR #");
}

export function installedVersion(system: SystemState): ChannelInfo | undefined {
  return system.update.channels.find((v) => isInstalled(system, v));
}

export function formatCurrentVersion(system: SystemState): string {
  const commit = shortCommit(system.current_commit);
  const installed = installedVersion(system);
  return installed ? `${commit} (${versionName(installed)})` : commit;
}

function buildInfo(version: ChannelInfo) {
  const date = new Date(version.created_at);
  return (
    <>
      <code title={version.commit}>{shortCommit(version.commit)}</code>
      {Number.isFinite(date.getTime()) && ` · ${date.toLocaleDateString("ja-JP")}`}
    </>
  );
}

export function isSystemUpdateAvailable(system: SystemState | null): boolean {
  if (!system || system.update.check_error) return false;
  const versions = system.update.channels;
  return versions.some((v) => v.id === "master") && !versions.some((v) => isInstalled(system, v));
}

interface Props {
  system: SystemState | null;
  systemError: string | null;
  onRetrySystem: () => void;
  onSystemChange: (s: SystemState) => void;
}

export function UpdateSettings({ system, systemError, onRetrySystem, onSystemChange }: Props) {
  const [busy, setBusy] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [checking, setChecking] = useState(true);
  const [selected, setSelected] = useState<ChannelInfo | null>(null);
  const [error, setError] = useState<string | null>(null);

  const updatePhase = system?.update.status.state;
  const isUpdating = updatePhase === "running" || updatePhase === "rebooting";
  const mounted = useRef(false);
  const opened = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  const handleCheck = useCallback(async () => {
    setChecking(true);
    setCheckError(null);
    setError(null);
    setSelected(null);
    try {
      const next = await checkSystemUpdates();
      if (mounted.current) onSystemChange(next);
    } catch (e) {
      setCheckError(e instanceof Error ? e.message : String(e));
      // check_error を反映させるため状態を再取得する
      const snapshot = await fetchSystemState().catch(() => null);
      if (snapshot && mounted.current) onSystemChange(snapshot);
    } finally {
      setChecking(false);
    }
  }, [onSystemChange]);

  useEffect(() => {
    if (!system || opened.current) return;
    opened.current = true;
    // 設定を行き来するたびに GitHub の取得枠を消費しない。
    const lastCheck = system.update.last_checked_at;
    const age = lastCheck == null ? Infinity : Date.now() / 1000 - lastCheck;
    if (isUpdating || (age >= 0 && age < 300 && !system.update.checking)) setChecking(false);
    else void handleCheck();
  }, [system, isUpdating, handleCheck]);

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

  const channels = system.update.channels;
  const installed = installedVersion(system);
  const versions = channels.filter((v) => !isInstalled(system, v))
    .sort((a, b) => Number(b.id === "master") - Number(a.id === "master"));
  // 一覧の再取得で同じ PR のビルドが変わった場合は、再選択を求める。
  const target = versions.find((v) => v.id === selected?.id &&
    v.commit === selected.commit && v.toplevel === selected.toplevel);

  const handleApply = async () => {
    if (!target || isUpdating) return;
    setBusy(true);
    setError(null);
    try {
      const res = await applySystemUpdate({
        channel: target.id,
        commit: target.commit,
        toplevel: target.toplevel,
      });
      setSelected(null);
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

  const checkFailed = checkError ?? system.update.check_error;
  const waiting = checking || system.update.checking;
  const closeDetails = () => {
    setSelected(null);
    setError(null);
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

      {error && !target && (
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
              更新後に起動を確認できなかったため、{shortCommit(rollback.from_commit)} (
              {channelLabel(rollback.from_channel, channels)}) から{" "}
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

      <ListSection title="現在のバージョン">
        <ListItem
          title="vertfx"
          subtitle={installed?.pr_title}
          htmlTitle={system.current_commit}
          end={
            <span className="settings-version">
              <code className="settings-commit">{shortCommit(system.current_commit)}</code>
              {installed && ` (${versionName(installed)})`}
            </span>
          }
        />
      </ListSection>

      {isUpdating && (
        <ListSection>
          <ListItem
            title={updatePhase === "rebooting" ? "再起動中…" : "インストール中…"}
            subtitle={updateStatus.message}
            start={<Spinner size={16} />}
          />
        </ListSection>
      )}

      {checkFailed && !waiting && !isUpdating && (
        <Alert tone="warn">
          <details className="update-error">
            <summary>最新情報を取得できませんでした</summary>
            {checkFailed}
          </details>
        </Alert>
      )}
      {!system.update.available && system.update.unavailable_reason && (
        <Alert tone="warn">{system.update.unavailable_reason}</Alert>
      )}
      {updateStatus.state === "failed" && updateStatus.error && (
        <Alert tone="warn" title="更新に失敗した（現在の環境のまま動作を続ける）">
          {updateStatus.error}
        </Alert>
      )}

      {!isUpdating && (
        <ListSection
          className="update-versions"
          title={
            <>
              <span>{checkFailed ? "前回取得したバージョン" : "インストール可能なバージョン"}</span>
              <IconButton
                label="バージョン一覧を更新"
                icon={<RefreshCw size={16} />}
                loading={waiting}
                disabled={busy || waiting}
                onClick={() => void handleCheck()}
              />
            </>
          }
          footer={!waiting && !checkFailed && system.update.last_checked_at != null
            ? `最終確認 ${formatTime(system.update.last_checked_at)}`
            : undefined}
        >
          {waiting && versions.length === 0 ? (
            <ListItem title="バージョンを確認中…" />
          ) : versions.length === 0 ? (
            <ListItem title={installed && !checkFailed ? "最新の状態です" : "候補がありません"} />
          ) : versions.map((version) => (
            <ListItem
              key={version.id}
              title={versionName(version)}
              subtitle={
                <>
                  {version.pr_title && <>{version.pr_title}<br /></>}
                  {buildInfo(version)}
                </>
              }
              end={version.commit === system.current_commit ? (
                <Chip>別ビルド</Chip>
              ) : version.id === "master" && !checkFailed ? (
                <Chip tone="accent">最新</Chip>
              ) : undefined}
              chevron
              disabled={busy || waiting}
              onClick={() => {
                setError(null);
                setSelected(version);
              }}
            />
          ))}
        </ListSection>
      )}

      <Modal
        open={Boolean(target) && !isUpdating && !waiting}
        onClose={closeDetails}
        title="バージョンの詳細"
        size="sm"
        elevated
        closeDisabled={busy}
        footer={
          <>
            <Button variant="secondary" disabled={busy} onClick={closeDetails}>
              キャンセル
            </Button>
            <Button
              variant="primary"
              loading={busy}
              disabled={!system.update.available}
              onClick={() => void handleApply()}
            >
              インストールして再起動
            </Button>
          </>
        }
      >
        {target && (
          <Stack gap="sm">
            <strong>{versionName(target)}</strong>
            {target.pr_title && <p>{target.pr_title}</p>}
            <p className="settings-muted-text">{buildInfo(target)}</p>
            {checkFailed && <Alert tone="warn">前回取得したバージョンです。</Alert>}
            {target.commit === system.current_commit && <p>現在と同じコミットの別ビルドです。</p>}
            {!system.update.available && (
              <Alert tone="warn">{system.update.unavailable_reason ?? "インストールできません"}</Alert>
            )}
            {error && <Alert tone="warn">{error}</Alert>}
          </Stack>
        )}
      </Modal>
    </div>
  );
}
