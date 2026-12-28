//! オーディオインターフェースの監視・列挙・自動再接続。

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use serde_json::json;

use super::protocol::state_json;
use super::{App, publish};
use crate::audio_io::{DeviceInfo, FailureRx, alsa_topology_signature, list_devices};
use crate::control::NO_INTERFACE;

/// 使うデバイスを開いていないか。配線がどのデバイスも使っていないときも、挿した機器を選べるよう一覧を追う
pub(super) fn needs_device_poll(app: &App) -> bool {
    let want = app
        .shared
        .graph
        .required_device()
        .unwrap_or_else(|| NO_INTERFACE.to_string());
    let current = app.audio.current();
    current == NO_INTERFACE || (want != NO_INTERFACE && current != want)
}

async fn refresh_devices_with<F>(app: &App, list_fn: F) -> bool
where
    F: FnOnce() -> Vec<DeviceInfo> + Send + 'static,
{
    let Ok(new_devices) = tokio::task::spawn_blocking(list_fn).await else {
        return false;
    };
    let mut cur = app.devices.write().unwrap();
    if *cur == new_devices {
        return false;
    }
    *cur = new_devices;
    true
}

pub(super) async fn reconcile_devices(app: &App, force_broadcast: bool) {
    let in_use = app.shared.graph.required_device();
    reconcile_devices_with(app, force_broadcast, move || {
        list_devices(in_use.as_deref())
    })
    .await;
}

/// 構成変化（および起動・切断直後）に目当ての機器がまだ一覧に出てこないとき、
/// udev の権限付与などの遅れに追従するため再列挙を続ける回数（2 秒 × 5 回 = 10 秒）。
pub(super) const RELIST_RETRIES_AFTER_CHANGE: u8 = 5;

#[derive(Default)]
pub(super) struct DevicePollState {
    pub(super) last_topology: Option<String>,
    pub(super) initialized: bool,
    pub(super) relist_retries_left: u8,
}

impl DevicePollState {
    pub(super) fn after_initial_listing(topology: Option<String>, waiting_unlisted: bool) -> Self {
        Self {
            last_topology: topology,
            initialized: true,
            relist_retries_left: if waiting_unlisted {
                RELIST_RETRIES_AFTER_CHANGE
            } else {
                0
            },
        }
    }
}

pub(super) fn is_waiting_for_unlisted_device(app: &App) -> bool {
    if !needs_device_poll(app) {
        return false;
    }
    let Some(want) = app.shared.graph.required_device() else {
        // どの機器が現れるか分からないので、遅れて使えるようになる機器を待つ
        return true;
    };
    !app.devices.read().unwrap().iter().any(|d| d.id == want)
}

fn select_required_device<S>(app: &App, want: &str, select_fn: S) -> bool
where
    S: FnOnce(&str) -> Result<()>,
{
    let prev_err = app.audio.last_error();
    let res = select_fn(want);
    match res {
        Ok(()) => {
            // 列挙時に使用中で 0ch のまま載っていた機器も、開けた時点の実測チャンネル数へ更新する
            let (ch_in, ch_out) = app.audio.channels();
            if ch_out > 0 {
                let mut devices = app.devices.write().unwrap();
                if let Some(d) = devices.iter_mut().find(|d| d.id == want) {
                    d.inputs = ch_in;
                    d.outputs = ch_out;
                }
            }
            tracing::info!("待機していたインターフェース {want} を開いた");
            true
        }
        Err(e) => {
            let msg = format!("{e:#}");
            if prev_err.as_deref() != Some(msg.as_str()) {
                tracing::warn!("インターフェース {want} を開けなかった: {msg}");
                let _ = app
                    .events_tx
                    .send(json!({"t": "error", "message": e.to_string()}).to_string());
                true
            } else {
                false
            }
        }
    }
}

pub(super) async fn reconcile_devices_with<F>(app: &App, force_broadcast: bool, list_fn: F)
where
    F: FnOnce() -> Vec<DeviceInfo> + Send + 'static,
{
    // デバイスを開いている間は ALSA を再列挙しない（使用中の PCM を開いて一覧がちらついたりログが出たりするのを防ぐ）
    if app.audio.current() != NO_INTERFACE {
        if force_broadcast {
            publish(app, || state_json(app));
        }
        return;
    }
    let mut changed = refresh_devices_with(app, list_fn).await;
    let want = app
        .shared
        .graph
        .required_device()
        .unwrap_or_else(|| NO_INTERFACE.to_string());
    if want != NO_INTERFACE && app.audio.current() != want {
        let present = app.devices.read().unwrap().iter().any(|d| d.id == want);
        if present {
            changed |= select_required_device(app, &want, |id| {
                tokio::task::block_in_place(|| app.audio.select(id))
            });
        }
    }
    if force_broadcast || changed {
        publish(app, || state_json(app));
    }
}

pub(super) async fn poll_devices_with<T, L, S>(
    app: &App,
    poll: &mut DevicePollState,
    topology_fn: T,
    list_fn: L,
    select_fn: S,
) where
    T: FnOnce() -> Option<String>,
    L: FnOnce() -> Vec<DeviceInfo> + Send + 'static,
    S: FnOnce(&str) -> Result<()>,
{
    if !needs_device_poll(app) {
        poll.relist_retries_left = 0;
        return;
    }
    // 列挙前に構成を読むことで、列挙中に機器が挿さっても次の拍で変化として拾える
    let topology = topology_fn();
    let want = app
        .shared
        .graph
        .required_device()
        .unwrap_or_else(|| NO_INTERFACE.to_string());
    let waiting = want != NO_INTERFACE;
    let topology_changed = match (&topology, poll.initialized) {
        // 構成を読めない環境で、待つ機器も無いのに列挙し続けない
        (None, true) if !waiting => false,
        (None, _) | (Some(_), false) => true,
        (Some(cur), true) => poll.last_topology.as_ref() != Some(cur),
    };
    poll.last_topology = topology;
    poll.initialized = true;

    let should_relist = topology_changed || poll.relist_retries_left > 0;
    if should_relist {
        let mut changed = refresh_devices_with(app, list_fn).await;
        let present = app.devices.read().unwrap().iter().any(|d| d.id == want);
        if present && app.audio.current() != want {
            changed |= select_required_device(app, &want, select_fn);
        }
        if waiting && (app.audio.current() == want || present) {
            poll.relist_retries_left = 0;
        } else if topology_changed {
            poll.relist_retries_left = RELIST_RETRIES_AFTER_CHANGE;
        } else {
            poll.relist_retries_left = poll.relist_retries_left.saturating_sub(1);
        }
        if changed {
            let _ = app.events_tx.send(state_json(app).to_string());
        }
        return;
    }

    // 構成が変わらなくても、既に一覧にある機器（使用中などで開けなかった機器）は列挙せずに開き直す
    let present = app.devices.read().unwrap().iter().any(|d| d.id == want);
    if present && select_required_device(app, &want, select_fn) {
        let _ = app.events_tx.send(state_json(app).to_string());
    }
}

/// デバイスの抜き差しや遅れて見えた USB オーディオに追従する
pub(super) async fn device_watch_loop(
    app: Arc<App>,
    mut fail_rx: FailureRx,
    mut poll: DevicePollState,
) {
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // 起動直後は app::serve で列挙済みなので、最初の 1 拍目は飛ばす
    tick.tick().await;
    loop {
        tokio::select! {
            Some((epoch, msg)) = fail_rx.recv() => {
                let stopped = tokio::task::block_in_place(|| app.audio.handle_stream_failure(epoch, &msg));
                if stopped {
                    let _ = app
                        .events_tx
                        .send(json!({"t": "error", "message": msg}).to_string());
                    let before = alsa_topology_signature();
                    reconcile_devices(&app, true).await;
                    poll = DevicePollState::after_initial_listing(
                        before,
                        is_waiting_for_unlisted_device(&app),
                    );
                }
            }
            _ = tick.tick() => {
                let in_use = app.shared.graph.required_device();
                poll_devices_with(
                    &app,
                    &mut poll,
                    alsa_topology_signature,
                    move || list_devices(in_use.as_deref()),
                    |id| tokio::task::block_in_place(|| app.audio.select(id)),
                )
                .await;
            }
        }
    }
}
