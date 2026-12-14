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

interface Props {
  system: SystemState | null;
  onSystemChange: (s: SystemState) => void;
}

function shortCommit(commit: string): string {
  return commit.length > 8 ? commit.slice(0, 8) : commit;
}

function formatTime(unixSecs: number): string {
  return new Date(unixSecs * 1000).toLocaleTimeString("ja-JP", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

function channelLabel(id: string, channels: ChannelInfo[]): string {
  const found = channels.find((c) => c.id === id);
  if (found) return found.label;
  if (id === "master") return "master";
  const m = id.match(/^pr-(\d+)$/);
  return m ? `PR #${m[1]}` : id;
}

export function SystemSettings({ system, onSystemChange }: Props) {
  const [busy, setBusy] = useState(false);
  const [checking, setChecking] = useState(false);
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    fetchSystemState()
      .then((s) => {
        if (active) onSystemChange(s);
      })
      .catch((e) => {
        if (active) setError(`システム状態を取得できない: ${e instanceof Error ? e.message : String(e)}`);
      });
    return () => {
      active = false;
    };
  }, [onSystemChange]);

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

  if (!system) {
    return <p className="settings-note">システムの状態を読み込んでいる…</p>;
  }

  const selectedChannelId = system.developer.channel;
  const channels = system.update.channels;
  const selectedChannel = channels.find((c) => c.id === selectedChannelId) ?? null;
  const hasChecked = system.update.last_checked_at != null;

  const isUpdateAvailable = Boolean(
    selectedChannel &&
      (selectedChannel.commit !== system.current_commit ||
        (system.current_toplevel != null &&
          selectedChannel.toplevel !== system.current_toplevel)),
  );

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

  const handlePatch = async (patch: Parameters<typeof updateDeveloperSettings>[0]) => {
    setBusy(true);
    setError(null);
    try {
      const next = await updateDeveloperSettings(patch);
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

  return (
    <div className="wifi-panel">
      {error && (
        <div className="wifi-alert wifi-alert-error" role="alert">
          <span>{error}</span>
          <button type="button" className="wifi-link-btn" onClick={() => setError(null)}>
            閉じる
          </button>
        </div>
      )}

      {rollback && (
        <div className="wifi-alert wifi-alert-warn" role="alert">
          <div>
            <strong>更新後に起動を確認できなかったため前の世代へ戻した</strong>
            <p>
              {shortCommit(rollback.from_commit)}（{channelLabel(rollback.from_channel, channels)}
              ）から {shortCommit(rollback.to_commit)} へ自動復帰した。
            </p>
            <p>{rollback.reason}</p>
          </div>
          <button
            type="button"
            className="wifi-link-btn"
            disabled={busy}
            onClick={() => void handleDismissRollback()}
          >
            確認
          </button>
        </div>
      )}

      <div className="wifi-box">
        <div className="wifi-status-row">
          <span className="settings-label">本体の更新</span>
          <button
            type="button"
            className="wifi-small-btn"
            disabled={checking || busy || isUpdating}
            onClick={() => void handleCheck()}
          >
            {checking ? "確認中…" : "更新を確認"}
          </button>
        </div>

        <dl className="wifi-status-grid">
          <dt>いまの版</dt>
          <dd title={system.current_commit}>
            <code>{shortCommit(system.current_commit)}</code>
          </dd>
          <dt>チャンネル</dt>
          <dd>{channelLabel(selectedChannelId, channels)}</dd>
          <dt>最新の版</dt>
          <dd>
            {selectedChannel ? (
              <>
                <code title={selectedChannel.commit}>{shortCommit(selectedChannel.commit)}</code>{" "}
                {isUpdateAvailable ? (
                  <span className="system-badge system-badge-update">更新あり</span>
                ) : (
                  <span className="wifi-badge">最新</span>
                )}
              </>
            ) : hasChecked ? (
              <span className="settings-desc">このチャンネルのビルドがまだ無い</span>
            ) : (
              <span className="settings-desc">未確認（「更新を確認」を押す）</span>
            )}
          </dd>
        </dl>

        {system.update.last_checked_at != null && (
          <p className="settings-note">
            最終確認: {formatTime(system.update.last_checked_at)}
          </p>
        )}

        {system.update.check_error && (
          <div className="wifi-alert wifi-alert-error" role="alert">
            <span>確認に失敗した: {system.update.check_error}</span>
          </div>
        )}

        {updateStatus.state === "running" || updateStatus.state === "rebooting" ? (
          <div className="wifi-alert wifi-alert-info" role="status">
            <strong>
              {updateStatus.state === "rebooting" ? "再起動している…" : "更新を適用している…"}
            </strong>
            <p>{updateStatus.message ?? "処理中"}</p>
          </div>
        ) : updateStatus.state === "failed" && updateStatus.error ? (
          <div className="wifi-alert wifi-alert-error" role="alert">
            <div>
              <strong>更新に失敗した（現在の環境のまま動作を続ける）</strong>
              <p>{updateStatus.error}</p>
            </div>
          </div>
        ) : null}

        {!system.update.available && system.update.unavailable_reason && (
          <p className="settings-desc">{system.update.unavailable_reason}</p>
        )}

        {selectedChannel && isUpdateAvailable && !isUpdating && (
          confirmOpen ? (
            <div className="wifi-alert wifi-alert-warn" role="region" aria-label="更新の確認">
              <div>
                <strong>
                  {channelLabel(selectedChannel.id, channels)}（
                  {shortCommit(selectedChannel.commit)}）へ更新する
                </strong>
                <p>
                  {shortCommit(system.current_commit)} → {shortCommit(selectedChannel.commit)}
                  。完了後に自動で再起動し、数十秒操作できなくなる。失敗した場合は元の環境のまま動き続ける。
                </p>
                <div className="system-confirm-actions">
                  <button
                    type="button"
                    className="wifi-small-btn"
                    disabled={busy}
                    onClick={() => setConfirmOpen(false)}
                  >
                    キャンセル
                  </button>
                  <button
                    type="button"
                    className="wifi-primary-btn system-apply-btn"
                    disabled={busy || !system.update.available}
                    onClick={() => void handleApply()}
                  >
                    {busy ? "開始中…" : "更新して再起動する"}
                  </button>
                </div>
              </div>
            </div>
          ) : (
            <button
              type="button"
              className="wifi-primary-btn"
              disabled={busy || !system.update.available}
              onClick={() => setConfirmOpen(true)}
            >
              更新
            </button>
          )
        )}
      </div>

      <div className="wifi-box">
        <span className="settings-label">開発者モード</span>

        <label className="settings-row">
          <span className="settings-text">
            <span className="settings-label">計測表示</span>
            <span className="settings-desc">
              上のバーにリミッター・DSP 負荷・未収束を出し、箱の負荷とタップ記録を出す
            </span>
          </span>
          <input
            type="checkbox"
            className="settings-switch"
            role="switch"
            checked={system.developer.metrics}
            disabled={busy}
            onChange={(e) => void handlePatch({ metrics: e.target.checked })}
          />
        </label>

        <label className="settings-row">
          <span className="settings-text">
            <span className="settings-label">SSH を許可</span>
            <span className="settings-desc">
              {system.ssh.available
                ? `公開鍵認証のみで root への SSH を受け付ける（現在: ${
                    system.ssh.active ? "起動中" : "停止中"
                  }）`
                : system.ssh.unavailable_reason ?? "この環境では利用できない"}
            </span>
          </span>
          <input
            type="checkbox"
            className="settings-switch"
            role="switch"
            checked={system.developer.ssh_enabled}
            disabled={busy || !system.ssh.available}
            onChange={(e) => void handlePatch({ ssh_enabled: e.target.checked })}
          />
        </label>

        <div className="settings-row settings-row-static">
          <label className="settings-text" htmlFor="settings-update-channel">
            <span className="settings-label">更新のチャンネル</span>
            <span className="settings-desc">
              既定は master。開いている PR は「更新を確認」で一覧を取得する
            </span>
          </label>
          <select
            id="settings-update-channel"
            className="settings-select system-channel-select"
            value={selectedChannelId}
            disabled={busy || isUpdating}
            onChange={(e) => {
              setConfirmOpen(false);
              void handlePatch({ channel: e.target.value });
            }}
          >
            {channelOptions.map((opt) => (
              <option key={opt.id} value={opt.id}>
                {opt.label}
              </option>
            ))}
          </select>
        </div>

        <p className="settings-note">
          開発者モードの設定は本体に保存され、再起動しても残る（どの端末からも操作できる）。
        </p>
      </div>
    </div>
  );
}
