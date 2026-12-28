//! 計測値と状態の定期配信（10Hz）および音声スレッド状態の記録。

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::json;

use super::protocol::state_json;
use super::{App, publish};
use crate::realtime::{AudioRtSnapshot, CpuSet, RtState};

fn log_audio_rt_change(snap: &AudioRtSnapshot) {
    let cpus = snap.cpus.as_deref().unwrap_or("指定なし");
    let thread = snap.thread.as_str();
    match snap.state {
        RtState::Pending => {}
        RtState::Active => {
            let prio = snap.priority.unwrap_or(0);
            tracing::info!(
                "音声スレッド（{thread}）を SCHED_FIFO（優先度 {prio}）に設定した（コア: {cpus}）"
            );
        }
        RtState::Failed => {
            let policy = if snap.policy_ok {
                format!("SCHED_FIFO {} 成功", snap.priority.unwrap_or(0))
            } else {
                format!(
                    "SCHED_FIFO 失敗: {}",
                    snap.policy_error.as_deref().unwrap_or("不明なエラー")
                )
            };
            let affinity = if !snap.affinity_configured {
                "コア固定なし".to_string()
            } else if snap.affinity_ok {
                format!("コア {cpus} 固定成功")
            } else {
                format!(
                    "コア {cpus} 固定失敗: {}",
                    snap.affinity_error.as_deref().unwrap_or("不明なエラー")
                )
            };
            tracing::warn!(
                "音声スレッド（{thread}）のリアルタイム設定に失敗した: {policy} / {affinity}"
            );
        }
        RtState::Unsupported => {
            tracing::info!(
                "音声スレッド（{thread}）のリアルタイム設定はこの OS では OS 側に任せる"
            );
        }
    }
}

/// 前回の計測からの増分と累計は同じ読み取り値から求める。
fn sample_xruns(side: &str, counter: &AtomicU64, previous: &mut u64) -> (u64, u64) {
    let total = counter.load(Ordering::Relaxed);
    let count = total.wrapping_sub(*previous);
    *previous = total;
    if count > 0 {
        tracing::warn!(
            "{side}ストリームのアンダーラン/オーバーラン: {count} 回（累計 {total} 回）"
        );
    }
    (count, total)
}

/// 計測値を 10Hz で全クライアントに配る
pub(super) async fn status_loop(app: Arc<App>) {
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut last_amp_failures = 0u64;
    let mut last_underruns = 0u64;
    let mut last_input_xruns = 0;
    let mut last_output_xruns = 0;
    let mut last_rt_gen = 0u64;
    let mut last_input_rt_gen = 0u64;
    let mut last_thermal_read: Option<std::time::Instant> = None;
    let mut cached_thermal: Option<crate::system::thermal::ThermalReading> = None;
    let mut tick_count = 0u64;
    loop {
        tick.tick().await;
        let sh = &app.shared;
        // 画面を開いていなくても、足元のスイッチで動いた位置を保存する
        tick_count += 1;
        if tick_count.is_multiple_of(10) {
            sh.graph.save_if_dirty();
        }
        let audio_cpus = sh.rt_config.audio_cpus().map(CpuSet::as_str);
        let rt_gen = sh.audio_rt.generation();
        if rt_gen != last_rt_gen {
            last_rt_gen = rt_gen;
            log_audio_rt_change(&sh.audio_rt.snapshot(audio_cpus));
        }
        let input_rt_gen = sh.audio_input_rt.generation();
        if input_rt_gen != last_input_rt_gen {
            last_input_rt_gen = input_rt_gen;
            log_audio_rt_change(&sh.audio_input_rt.snapshot(audio_cpus));
        }
        let m = &sh.meters;
        // 計測画面を開いていないときもストリームの警告を残す。
        let (input_xruns, input_xruns_total) =
            sample_xruns("入力", &m.input_xruns, &mut last_input_xruns);
        let (output_xruns, output_xruns_total) =
            sample_xruns("出力", &m.output_xruns, &mut last_output_xruns);
        let (mem_full, max_len) = sh.graph.maintain_looper();
        // 画面が接続していなくても（MIDI のみ・キオスク再起動中など）実測重みを更新する
        sh.graph.poll_weights();
        let stalled = m.helper_stalled.load(Ordering::Acquire);
        if !stalled && app.events_tx.receiver_count() == 0 {
            continue;
        }
        // `build_rig` で NAM パックの読み込み失敗状態が変わったら、接続中の画面へ知らせる
        if sh.graph.take_dsp_errors_changed() {
            publish(&app, || json!({"t": "graph", "graph": sh.graph.view()}));
        }
        if let Some(save_error) = sh.graph.take_save_error_changed() {
            publish(&app, || json!({"t": "save_error", "error": save_error}));
        }
        if mem_full {
            let _ = app.events_tx.send(
                json!({"t": "error", "message": "ルーパーのメモリ枠を使い切りました。鳴っているループはそのまま再生されます"})
                    .to_string(),
            );
        }
        if max_len {
            let _ = app.events_tx.send(
                json!({"t": "error", "message": "ループの最長（5 分）に達したため録音を終えて再生へ移りました"})
                    .to_string(),
            );
        }
        // 前回の配信からの増分（エンジンが作り直されて累計が減ったときは今の値）
        let fails = m.amp_failures.load(Ordering::Relaxed);
        let amp_failures = fails.checked_sub(last_amp_failures).unwrap_or(fails);
        last_amp_failures = fails;
        let underruns = m.input_underruns.load(Ordering::Relaxed);
        let input_underruns = underruns.saturating_sub(last_underruns);
        last_underruns = underruns;
        let node_loads = sh.graph.take_loads();
        let node_meters = sh.graph.take_meters();
        let audio_rt = sh.audio_rt.snapshot(audio_cpus);
        let audio_input_rt = sh.audio_input_rt.snapshot(audio_cpus);
        if last_thermal_read.is_none_or(|t| t.elapsed() >= Duration::from_secs(2)) {
            last_thermal_read = Some(std::time::Instant::now());
            cached_thermal = crate::system::thermal::read_thermal();
        }
        let msg = json!({
            "t": "status",
            "dsp_load": m.dsp_load.take(0.0),
            "pipeline": sh.rt_config.helper_cpu().map(|cpu| json!({
                "cpu": cpu,
                "main_load": m.main_load.take(0.0),
                "helper_load": m.helper_load.take(0.0),
                "wait_misses": m.wait_misses.load(Ordering::Relaxed),
                "error": sh.helper_error.lock().unwrap().clone(),
                "stalled": stalled,
            })),
            "amp_failures": amp_failures,
            "input_underruns": input_underruns,
            "input_xruns": input_xruns,
            "input_xruns_total": input_xruns_total,
            "output_xruns": output_xruns,
            "output_xruns_total": output_xruns_total,
            "node_loads": node_loads,
            "node_meters": node_meters,
            "clients": app.audio_tx.receiver_count(),
            "audio_rt": audio_rt,
            "audio_input_rt": audio_input_rt,
            "thermal": cached_thermal,
        });
        let _ = app.events_tx.send(msg.to_string());
        // 作り直しに時間がかかる場合も、先に停止理由を表示する。
        if stalled {
            tracing::error!("補助が応答しないため、同じ入出力で音声エンジンを作り直す");
            if let Err(e) = tokio::task::block_in_place(|| app.audio.recover_helper()) {
                tracing::error!("音声の再開に失敗した: {e:#}");
                let _ = app
                    .events_tx
                    .send(json!({"t":"error","message":e.to_string()}).to_string());
            }
            publish(&app, || state_json(&app));
        }
    }
}
