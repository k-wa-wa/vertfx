//! 開発・デモ表示用のシステム設定擬似モード（`VERTFX_SYSTEM_FAKE=1`）。
//!
//! `systemctl` や `nix-store`・`/run/vertfx-system`・`/boot/firmware` に触れず、
//! メモリ上で SSH 状態、OTA 更新の段階遷移（`checking_boot` → `downloading` →
//! `switching` → `rebooting` → `idle`）および電源オフ状態（`shutting_down` → `idle`）を再現する。

use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use super::{
    ApplyUpdateRequest, DEFAULT_HOSTNAME, PoweroffPhaseState, UpdatePhaseState, UpdateStatus,
};

/// 擬似更新の各ステージ間の既定待ち時間。
pub const DEFAULT_FAKE_STEP_DURATION: Duration = Duration::from_millis(800);

/// 擬似電源オフで「終了中…」を出してから自動で `idle` に戻すまでの既定待ち時間。
pub const DEFAULT_FAKE_POWEROFF_DURATION: Duration = Duration::from_secs(4);

#[derive(Debug)]
struct FakeInner {
    current_commit: String,
    current_toplevel: Option<String>,
    status: UpdateStatus,
    poweroff_state: PoweroffPhaseState,
    hostname: String,
    #[cfg(test)]
    history: Vec<(UpdatePhaseState, Option<String>)>,
    #[cfg(test)]
    poweroff_history: Vec<PoweroffPhaseState>,
}

type ChangeNotifier = Arc<dyn Fn() + Send + Sync>;

/// メモリ上で保持する擬似システム更新・電源オフ状態。
#[derive(Clone)]
pub struct FakeSystemState {
    inner: Arc<Mutex<FakeInner>>,
    step_duration: Duration,
    poweroff_duration: Duration,
    notifier: Arc<RwLock<Option<ChangeNotifier>>>,
}

impl std::fmt::Debug for FakeSystemState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeSystemState")
            .field("step_duration", &self.step_duration)
            .field("poweroff_duration", &self.poweroff_duration)
            .finish_non_exhaustive()
    }
}

impl FakeSystemState {
    /// 現在のコミット・システムパス・段階待ち時間から擬似状態を初期化する。
    pub fn new(
        current_commit: String,
        current_toplevel: Option<String>,
        step_duration: Duration,
        poweroff_duration: Duration,
    ) -> Self {
        Self {
            inner: Arc::new(Mutex::new(FakeInner {
                current_commit,
                current_toplevel,
                status: UpdateStatus::default(),
                poweroff_state: PoweroffPhaseState::Idle,
                hostname: DEFAULT_HOSTNAME.to_string(),
                #[cfg(test)]
                history: Vec::new(),
                #[cfg(test)]
                poweroff_history: Vec::new(),
            })),
            step_duration,
            poweroff_duration,
            notifier: Arc::new(RwLock::new(None)),
        }
    }

    pub fn set_notifier(&self, notifier: ChangeNotifier) {
        *self.notifier.write().unwrap() = Some(notifier);
    }

    fn notify(&self) {
        let cb = self.notifier.read().unwrap().clone();
        if let Some(cb) = cb {
            cb();
        }
    }

    /// 現在の擬似版情報・更新状態・電源オフ状態・ホスト名を返す。
    pub fn snapshot(
        &self,
    ) -> (
        String,
        Option<String>,
        UpdateStatus,
        PoweroffPhaseState,
        String,
    ) {
        let guard = self.inner.lock().unwrap();
        (
            guard.current_commit.clone(),
            guard.current_toplevel.clone(),
            guard.status.clone(),
            guard.poweroff_state.clone(),
            guard.hostname.clone(),
        )
    }

    /// 擬似ホスト名を更新する。
    pub fn set_hostname(&self, hostname: String) {
        let mut guard = self.inner.lock().unwrap();
        guard.hostname = hostname;
    }

    #[cfg(test)]
    pub fn history(&self) -> Vec<(UpdatePhaseState, Option<String>)> {
        self.inner.lock().unwrap().history.clone()
    }

    #[cfg(test)]
    pub fn poweroff_history(&self) -> Vec<PoweroffPhaseState> {
        self.inner.lock().unwrap().poweroff_history.clone()
    }

    /// 擬似更新を開始し、別スレッドで段階遷移を進める。
    pub fn start_update(&self, req: &ApplyUpdateRequest) -> Result<(), (u16, String)> {
        {
            let mut guard = self.inner.lock().unwrap();
            if guard.poweroff_state == PoweroffPhaseState::ShuttingDown {
                return Err((409, "電源を切っているため更新できません".to_string()));
            }
            if matches!(
                guard.status.state,
                UpdatePhaseState::Running | UpdatePhaseState::Rebooting
            ) {
                return Err((409, "すでに更新を実行しています".to_string()));
            }
            guard.status = UpdateStatus {
                state: UpdatePhaseState::Running,
                stage: Some("checking_boot".to_string()),
                message: Some("更新前の確認をしています…".to_string()),
                error: None,
                target_commit: Some(req.commit.clone()),
                target_channel: Some(req.channel.clone()),
            };
            #[cfg(test)]
            guard
                .history
                .push((UpdatePhaseState::Running, Some("checking_boot".to_string())));
        }

        let weak = Arc::downgrade(&self.inner);
        let notifier = Arc::downgrade(&self.notifier);
        let step_duration = self.step_duration;
        let commit = req.commit.clone();
        let channel = req.channel.clone();
        let toplevel = req.toplevel.clone();

        let notify_change = move || {
            if let Some(n) = notifier.upgrade()
                && let Some(cb) = n.read().unwrap().clone()
            {
                cb();
            }
        };

        let spawn_res = std::thread::Builder::new()
            .name("vertfx-system-fake".to_string())
            .spawn(move || {
                let stages = [
                    (
                        UpdatePhaseState::Running,
                        "downloading",
                        "新しいバージョンをダウンロードしています…",
                    ),
                    (
                        UpdatePhaseState::Running,
                        "switching",
                        "新しいバージョンを適用しています…",
                    ),
                    (
                        UpdatePhaseState::Rebooting,
                        "rebooting",
                        "更新を反映するため再起動しています…",
                    ),
                ];

                for (phase, stage, message) in stages {
                    if !step_duration.is_zero() {
                        std::thread::sleep(step_duration);
                    }
                    let Some(inner) = weak.upgrade() else {
                        return;
                    };
                    {
                        let mut guard = inner.lock().unwrap();
                        guard.status = UpdateStatus {
                            state: phase.clone(),
                            stage: Some(stage.to_string()),
                            message: Some(message.to_string()),
                            error: None,
                            target_commit: Some(commit.clone()),
                            target_channel: Some(channel.clone()),
                        };
                        #[cfg(test)]
                        guard.history.push((phase, Some(stage.to_string())));
                    }
                    notify_change();
                }

                if !step_duration.is_zero() {
                    std::thread::sleep(step_duration);
                }
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                {
                    let mut guard = inner.lock().unwrap();
                    guard.current_commit = commit;
                    guard.current_toplevel = Some(toplevel);
                    guard.status = UpdateStatus::default();
                    #[cfg(test)]
                    guard.history.push((UpdatePhaseState::Idle, None));
                }
                notify_change();
            });

        if let Err(e) = spawn_res {
            let mut guard = self.inner.lock().unwrap();
            guard.status = UpdateStatus::default();
            return Err((500, format!("擬似更新スレッドの起動に失敗しました: {e}")));
        }

        Ok(())
    }

    /// 擬似電源オフを開始し、一定時間後に自動で `idle` へ戻す。
    pub fn start_poweroff(&self) -> Result<(), (u16, String)> {
        {
            let mut guard = self.inner.lock().unwrap();
            if matches!(
                guard.status.state,
                UpdatePhaseState::Running | UpdatePhaseState::Rebooting
            ) {
                return Err((
                    409,
                    "ソフトウェアを更新中のため電源を切れません".to_string(),
                ));
            }
            if guard.poweroff_state == PoweroffPhaseState::ShuttingDown {
                return Err((409, "すでに電源を切っています".to_string()));
            }
            guard.poweroff_state = PoweroffPhaseState::ShuttingDown;
            #[cfg(test)]
            guard
                .poweroff_history
                .push(PoweroffPhaseState::ShuttingDown);
        }

        let weak = Arc::downgrade(&self.inner);
        let notifier = Arc::downgrade(&self.notifier);
        let poweroff_duration = self.poweroff_duration;

        let spawn_res = std::thread::Builder::new()
            .name("vertfx-poweroff-fake".to_string())
            .spawn(move || {
                if !poweroff_duration.is_zero() {
                    std::thread::sleep(poweroff_duration);
                }
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                {
                    let mut guard = inner.lock().unwrap();
                    guard.poweroff_state = PoweroffPhaseState::Idle;
                    #[cfg(test)]
                    guard.poweroff_history.push(PoweroffPhaseState::Idle);
                }
                if let Some(n) = notifier.upgrade()
                    && let Some(cb) = n.read().unwrap().clone()
                {
                    cb();
                }
            });

        if let Err(e) = spawn_res {
            let mut guard = self.inner.lock().unwrap();
            guard.poweroff_state = PoweroffPhaseState::Idle;
            self.notify();
            return Err((
                500,
                format!("擬似電源オフスレッドの起動に失敗しました: {e}"),
            ));
        }

        Ok(())
    }
}
