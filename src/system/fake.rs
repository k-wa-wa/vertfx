//! 開発・デモ表示用のシステム設定擬似モード（`VERTFX_SYSTEM_FAKE=1`）。
//!
//! `systemctl` や `nix-store`・`/run/vertfx-system`・`/boot/firmware` に触れず、
//! メモリ上で SSH 状態と OTA 更新の段階遷移（`checking_boot` → `downloading` →
//! `switching` → `rebooting` → `idle`）および更新後の `current_commit` /
//! `current_toplevel` 切り替えを再現する。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{ApplyUpdateRequest, UpdatePhaseState, UpdateStatus};

/// 擬似更新の各ステージ間の既定待ち時間。
pub const DEFAULT_FAKE_STEP_DURATION: Duration = Duration::from_millis(800);

#[derive(Debug)]
struct FakeInner {
    current_commit: String,
    current_toplevel: Option<String>,
    status: UpdateStatus,
    #[cfg(test)]
    history: Vec<(UpdatePhaseState, Option<String>)>,
}

/// メモリ上で保持する擬似システム更新状態。
#[derive(Clone, Debug)]
pub struct FakeSystemState {
    inner: Arc<Mutex<FakeInner>>,
    step_duration: Duration,
}

impl FakeSystemState {
    /// 現在のコミット・システムパス・段階待ち時間から擬似状態を初期化する。
    pub fn new(
        current_commit: String,
        current_toplevel: Option<String>,
        step_duration: Duration,
    ) -> Self {
        Self {
            inner: Arc::new(Mutex::new(FakeInner {
                current_commit,
                current_toplevel,
                status: UpdateStatus::default(),
                #[cfg(test)]
                history: Vec::new(),
            })),
            step_duration,
        }
    }

    /// 現在の擬似版情報と更新状態を返す。
    pub fn snapshot(&self) -> (String, Option<String>, UpdateStatus) {
        let guard = self.inner.lock().unwrap();
        (
            guard.current_commit.clone(),
            guard.current_toplevel.clone(),
            guard.status.clone(),
        )
    }

    #[cfg(test)]
    pub fn history(&self) -> Vec<(UpdatePhaseState, Option<String>)> {
        self.inner.lock().unwrap().history.clone()
    }

    /// 擬似更新を開始し、別スレッドで段階遷移を進める。
    pub fn start_update(&self, req: &ApplyUpdateRequest) -> Result<(), (u16, String)> {
        {
            let mut guard = self.inner.lock().unwrap();
            if matches!(
                guard.status.state,
                UpdatePhaseState::Running | UpdatePhaseState::Rebooting
            ) {
                return Err((409, "すでに更新を実行中である".to_string()));
            }
            guard.status = UpdateStatus {
                state: UpdatePhaseState::Running,
                stage: Some("checking_boot".to_string()),
                message: Some("起動区画（/boot/firmware）を確認している...".to_string()),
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
        let step_duration = self.step_duration;
        let commit = req.commit.clone();
        let channel = req.channel.clone();
        let toplevel = req.toplevel.clone();

        let spawn_res = std::thread::Builder::new()
            .name("vertfx-system-fake".to_string())
            .spawn(move || {
                let stages = [
                    (
                        UpdatePhaseState::Running,
                        "downloading",
                        "キャッシュから新しい OS をダウンロードしている...",
                    ),
                    (
                        UpdatePhaseState::Running,
                        "switching",
                        "新しい世代を起動設定へ反映している...",
                    ),
                    (
                        UpdatePhaseState::Rebooting,
                        "rebooting",
                        "更新を反映するため再起動している...",
                    ),
                ];

                for (phase, stage, message) in stages {
                    if !step_duration.is_zero() {
                        std::thread::sleep(step_duration);
                    }
                    let Some(inner) = weak.upgrade() else {
                        return;
                    };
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

                if !step_duration.is_zero() {
                    std::thread::sleep(step_duration);
                }
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let mut guard = inner.lock().unwrap();
                guard.current_commit = commit;
                guard.current_toplevel = Some(toplevel);
                guard.status = UpdateStatus::default();
                #[cfg(test)]
                guard.history.push((UpdatePhaseState::Idle, None));
            });

        if let Err(e) = spawn_res {
            let mut guard = self.inner.lock().unwrap();
            guard.status = UpdateStatus::default();
            return Err((500, format!("擬似更新スレッドの起動に失敗した: {e}")));
        }

        Ok(())
    }
}
