//! MIDI イベントのルーティング・MIDI ラーン・短押し/長押し(0.5秒)判定・タップテンポ計算。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::Result;

use super::{MidiDeviceInfo, MidiLastEvent, MidiMessage, MidiStatus, now_epoch_ms};
use crate::control::{ChangeEffect, GraphStore, MidiAction, MidiSwitch, ShortActionUndo};

/// 長押し判定までの時間（0.5 秒）
pub const HOLD_DURATION: Duration = Duration::from_millis(500);
/// タップテンポの間隔をリセットする無操作時間
const TAP_RESET_AFTER: Duration = Duration::from_millis(2500);

#[derive(Clone, Debug)]
pub struct HoldSchedule {
    pub switch_id: String,
    pub token: u64,
    pub due: Instant,
}

#[derive(Clone, Debug, Default)]
pub struct RouterOutcome {
    pub effect: ChangeEffect,
    pub learned: bool,
    pub status_changed: bool,
    pub schedules: Vec<HoldSchedule>,
}

struct ActivePress {
    token: u64,
    undo: Option<ShortActionUndo>,
    has_long: bool,
}

enum TriggerKind {
    Press,
    Release,
    Single,
}

pub struct MidiRouter {
    next_token: u64,
    active_presses: HashMap<String, ActivePress>,
    tap_times: Vec<Instant>,
    learning: Option<Option<String>>,
    status: MidiStatus,
}

impl Default for MidiRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl MidiRouter {
    pub fn new() -> Self {
        Self {
            next_token: 0,
            active_presses: HashMap::new(),
            tap_times: Vec::new(),
            learning: None,
            status: MidiStatus::default(),
        }
    }

    pub fn status(&self) -> MidiStatus {
        self.status.clone()
    }

    pub fn set_backend_state(
        &mut self,
        available: bool,
        unavailable_reason: Option<String>,
        devices: Vec<MidiDeviceInfo>,
    ) {
        let disconnected = !available
            || self
                .status
                .devices
                .iter()
                .any(|old| !devices.iter().any(|cur| cur.id == old.id));
        if disconnected {
            self.active_presses.clear();
        }
        self.status.available = available;
        self.status.unavailable_reason = unavailable_reason;
        self.status.devices = devices;
    }

    pub fn clear_switch(&mut self, switch_id: &str) {
        self.active_presses.remove(switch_id);
        if self.status.learning_target.as_deref() == Some(switch_id) {
            self.cancel_learn();
        }
    }

    pub fn start_learn(&mut self, target_switch_id: Option<String>) {
        self.learning = Some(target_switch_id.clone());
        self.status.learning = true;
        self.status.learning_target = target_switch_id;
    }

    pub fn cancel_learn(&mut self) {
        self.learning = None;
        self.status.learning = false;
        self.status.learning_target = None;
    }

    pub fn on_message(
        &mut self,
        store: &GraphStore,
        msg: &MidiMessage,
        now: Instant,
    ) -> Result<RouterOutcome> {
        let mut out = RouterOutcome::default();
        if let Some(trig) = msg.to_trigger() {
            self.status.last_event = Some(MidiLastEvent {
                trigger: trig.clone(),
                summary: msg.summary(),
                at_ms: now_epoch_ms(),
            });
            out.status_changed = true;
        }

        // MIDI ラーン中であれば、押下系信号（CC >= 64 / PC / NoteOn）で学習する
        if let Some(target_opt) = self.learning.clone()
            && let Some(trig) = msg.to_trigger()
        {
            match target_opt {
                Some(sw_id) => {
                    store.update_midi_switch(&sw_id, None, Some(trig), None, None, None)?;
                }
                None => {
                    store.add_midi_switch(None, trig, MidiAction::None, MidiAction::None, true)?;
                }
            }
            self.cancel_learn();
            out.learned = true;
            out.status_changed = true;
            out.effect.live_changed = true;
            return Ok(out);
        }

        let switches = store.midi_switches();
        let matched = matching_switches(&switches, msg);
        if matched.is_empty() {
            return Ok(out);
        }

        for (sw, kind) in matched {
            match kind {
                TriggerKind::Release => {
                    self.active_presses.remove(&sw.id);
                }
                TriggerKind::Single => {
                    let (short, _) = store.resolve_switch_actions(&sw);
                    self.run_action(store, &short, now, &mut out.effect)?;
                }
                TriggerKind::Press => {
                    if self.active_presses.contains_key(&sw.id) {
                        continue;
                    }
                    let (short, long) = store.resolve_switch_actions(&sw);
                    let has_long = long != MidiAction::None;
                    let undo = if matches!(short, MidiAction::TapTempo) {
                        self.run_action(store, &short, now, &mut out.effect)?;
                        None
                    } else {
                        let (eff, undo) = store.execute_short_with_undo(&short, has_long)?;
                        merge_effect(&mut out.effect, eff);
                        undo
                    };

                    self.next_token += 1;
                    let token = self.next_token;
                    self.active_presses.insert(
                        sw.id.clone(),
                        ActivePress {
                            token,
                            undo,
                            has_long,
                        },
                    );
                    if has_long {
                        out.schedules.push(HoldSchedule {
                            switch_id: sw.id,
                            token,
                            due: now + HOLD_DURATION,
                        });
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn on_hold_timeout(
        &mut self,
        store: &GraphStore,
        switch_id: &str,
        token: u64,
        now: Instant,
    ) -> Result<Option<ChangeEffect>> {
        let Some(press) = self.active_presses.get(switch_id) else {
            return Ok(None);
        };
        if press.token != token || !press.has_long {
            return Ok(None);
        }
        let press = self.active_presses.remove(switch_id).unwrap();
        let mut effect = ChangeEffect::default();
        if let Some(undo) = press.undo {
            let r = store.undo_short_action(undo)?;
            merge_effect(&mut effect, r);
        }
        let switches = store.midi_switches();
        if let Some(sw) = switches.into_iter().find(|s| s.id == switch_id) {
            let (_, long) = store.resolve_switch_actions(&sw);
            self.run_action(store, &long, now, &mut effect)?;
        }
        Ok(Some(effect))
    }

    fn run_action(
        &mut self,
        store: &GraphStore,
        action: &MidiAction,
        now: Instant,
        effect: &mut ChangeEffect,
    ) -> Result<()> {
        if matches!(action, MidiAction::TapTempo) {
            if let Some(interval_ms) = self.record_tap(now) {
                let updates = store.apply_tap_tempo(interval_ms);
                effect.param_updates.extend(updates);
            }
            return Ok(());
        }
        let r = store.execute_midi_action(action)?;
        merge_effect(effect, r);
        Ok(())
    }

    fn record_tap(&mut self, now: Instant) -> Option<f64> {
        if let Some(&last) = self.tap_times.last()
            && now.duration_since(last) > TAP_RESET_AFTER
        {
            self.tap_times.clear();
        }
        self.tap_times.push(now);
        if self.tap_times.len() > 4 {
            let excess = self.tap_times.len() - 4;
            self.tap_times.drain(..excess);
        }
        if self.tap_times.len() < 2 {
            return None;
        }
        let span = self
            .tap_times
            .last()?
            .duration_since(*self.tap_times.first()?);
        let intervals = (self.tap_times.len() - 1) as f64;
        Some(span.as_secs_f64() * 1000.0 / intervals)
    }
}

fn matching_switches(switches: &[MidiSwitch], msg: &MidiMessage) -> Vec<(MidiSwitch, TriggerKind)> {
    let mut out = Vec::new();
    for sw in switches {
        let kind = match msg {
            MidiMessage::Cc {
                channel,
                number,
                value,
            } if sw.trigger.matches_cc(*channel, *number) => {
                if !sw.momentary {
                    (*value >= 64).then_some(TriggerKind::Single)
                } else if *value >= 64 {
                    Some(TriggerKind::Press)
                } else {
                    Some(TriggerKind::Release)
                }
            }
            MidiMessage::Pc { channel, program } if sw.trigger.matches_pc(*channel, *program) => {
                Some(TriggerKind::Single)
            }
            MidiMessage::NoteOn {
                channel,
                note,
                velocity,
            } if sw.trigger.matches_note(*channel, *note) => {
                if !sw.momentary {
                    (*velocity > 0).then_some(TriggerKind::Single)
                } else if *velocity > 0 {
                    Some(TriggerKind::Press)
                } else {
                    Some(TriggerKind::Release)
                }
            }
            MidiMessage::NoteOff { channel, note }
                if sw.momentary && sw.trigger.matches_note(*channel, *note) =>
            {
                Some(TriggerKind::Release)
            }
            _ => None,
        };
        if let Some(k) = kind {
            out.push((sw.clone(), k));
        }
    }
    out
}

fn merge_effect(dst: &mut ChangeEffect, src: ChangeEffect) {
    dst.patch_changed |= src.patch_changed;
    dst.graph_changed |= src.graph_changed;
    dst.live_changed |= src.live_changed;
    dst.param_updates.extend(src.param_updates);
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use super::*;
    use crate::assets::wav::Sample;
    use crate::control::MidiTrigger;
    use crate::nodes::Resources;
    use crate::realtime::MAX_BLOCK;

    fn test_store() -> GraphStore {
        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
        });
        let samples = Arc::new(vec![
            Arc::new(Sample {
                name: "riff1".into(),
                path: PathBuf::from("riff1"),
                frames: vec![0.0; 256],
                source_rate: 48000,
                source_channels: 1,
            }),
            Arc::new(Sample {
                name: "riff2".into(),
                path: PathBuf::from("riff2"),
                frames: vec![0.0; 256],
                source_rate: 48000,
                source_channels: 1,
            }),
        ]);
        GraphStore::load_with_options(None, res, samples, MAX_BLOCK, true).unwrap()
    }

    #[test]
    fn hold_reverts_short_press_and_preserves_return_origin() {
        let store = test_store();
        let mut router = MidiRouter::new();
        let t0 = Instant::now();

        // 曲 1 のシーン index 2 へ進める（SW2 短押し×2）
        for i in 0..2 {
            let t = t0 + Duration::from_millis(i * 100);
            router
                .on_message(
                    &store,
                    &MidiMessage::Cc {
                        channel: 0,
                        number: 21,
                        value: 127,
                    },
                    t,
                )
                .unwrap();
            router
                .on_message(
                    &store,
                    &MidiMessage::Cc {
                        channel: 0,
                        number: 21,
                        value: 0,
                    },
                    t + Duration::from_millis(40),
                )
                .unwrap();
        }
        assert_eq!(store.live_view().position.flow_index, 2);

        // SW2 を押した瞬間に短押し（index 3）が即座に効く
        let t1 = t0 + Duration::from_millis(500);
        let res = router
            .on_message(
                &store,
                &MidiMessage::Cc {
                    channel: 0,
                    number: 21,
                    value: 127,
                },
                t1,
            )
            .unwrap();
        assert_eq!(store.live_view().position.song_id.as_deref(), Some("song1"));
        assert_eq!(store.live_view().position.flow_index, 3);
        assert_eq!(res.schedules.len(), 1);

        // 0.5 秒踏み続けると短押しの分（index 3）を取り消して踏む前の位置（index 2）を記憶し、曲 2 の先頭へ移る
        let hold = &res.schedules[0];
        router
            .on_hold_timeout(&store, &hold.switch_id, hold.token, hold.due)
            .unwrap();
        assert_eq!(store.live_view().position.song_id.as_deref(), Some("song2"));
        assert_eq!(store.live_view().position.flow_index, 0);

        // 曲 2 の先頭で SW1（短: PrevScene, 長: PrevSong）を長押しする
        let t2 = t1 + Duration::from_millis(800);
        let res2 = router
            .on_message(
                &store,
                &MidiMessage::Cc {
                    channel: 0,
                    number: 20,
                    value: 127,
                },
                t2,
            )
            .unwrap();
        assert_eq!(res2.schedules.len(), 1);
        let hold2 = &res2.schedules[0];
        router
            .on_hold_timeout(&store, &hold2.switch_id, hold2.token, hold2.due)
            .unwrap();

        // 曲 1 の index 2（長押し前の元いた場所）に戻っている
        assert_eq!(store.live_view().position.song_id.as_deref(), Some("song1"));
        assert_eq!(store.live_view().position.flow_index, 2);
    }

    #[test]
    fn pc_message_triggers_only_short_press_without_hold_schedule() {
        let store = test_store();
        let mut router = MidiRouter::new();
        store
            .add_midi_switch(
                Some("PC Next"),
                MidiTrigger::Pc {
                    channel: None,
                    program: 5,
                },
                MidiAction::NextScene,
                MidiAction::NextSong,
                true,
            )
            .unwrap();

        let res = router
            .on_message(
                &store,
                &MidiMessage::Pc {
                    channel: 0,
                    program: 5,
                },
                Instant::now(),
            )
            .unwrap();
        assert!(res.schedules.is_empty());
        assert_eq!(store.live_view().position.flow_index, 1);
    }

    #[test]
    fn midi_learn_boost_and_tap_tempo() {
        let store = test_store();
        let mut router = MidiRouter::new();
        let t0 = Instant::now();

        // MIDI ラーンで Note 60 を登録
        router.start_learn(None);
        let res = router
            .on_message(
                &store,
                &MidiMessage::NoteOn {
                    channel: 2,
                    note: 60,
                    velocity: 100,
                },
                t0,
            )
            .unwrap();
        assert!(res.learned);
        assert!(!router.status().learning);
        assert!(store.midi_switches().iter().any(|s| {
            s.trigger
                == MidiTrigger::Note {
                    channel: None,
                    note: 60,
                }
        }));

        // ブースト (SW3 = CC 22)
        assert!(!store.boost_on());
        router
            .on_message(
                &store,
                &MidiMessage::Cc {
                    channel: 0,
                    number: 22,
                    value: 127,
                },
                t0 + Duration::from_millis(100),
            )
            .unwrap();
        assert!(store.boost_on());

        // タップテンポ (SW4 = CC 23, 500ms 間隔で 2 回)
        router
            .on_message(
                &store,
                &MidiMessage::Cc {
                    channel: 0,
                    number: 23,
                    value: 127,
                },
                t0 + Duration::from_millis(200),
            )
            .unwrap();
        router
            .on_message(
                &store,
                &MidiMessage::Cc {
                    channel: 0,
                    number: 23,
                    value: 0,
                },
                t0 + Duration::from_millis(250),
            )
            .unwrap();
        let tap2 = router
            .on_message(
                &store,
                &MidiMessage::Cc {
                    channel: 0,
                    number: 23,
                    value: 127,
                },
                t0 + Duration::from_millis(700),
            )
            .unwrap();
        assert_eq!(tap2.effect.param_updates.len(), 1);
        assert!((tap2.effect.param_updates[0].2 - 500.0).abs() < 1e-3);
    }

    #[test]
    fn non_momentary_cc_executes_without_stuck_press_or_hold() {
        let store = test_store();
        let mut router = MidiRouter::new();
        let sw_id = store
            .add_midi_switch(
                Some("CC Only Press"),
                MidiTrigger::Cc {
                    channel: None,
                    number: 30,
                },
                MidiAction::NextScene,
                MidiAction::NextSong,
                false,
            )
            .unwrap();
        let t0 = Instant::now();
        // 1 回目の CC 127（離す信号なし）で即実行、長押し予約なし
        let r1 = router
            .on_message(
                &store,
                &MidiMessage::Cc {
                    channel: 0,
                    number: 30,
                    value: 127,
                },
                t0,
            )
            .unwrap();
        assert!(r1.schedules.is_empty());
        assert_eq!(store.live_view().position.flow_index, 1);

        // 2 回目の CC 127 も active_presses に詰まらず即実行される
        let r2 = router
            .on_message(
                &store,
                &MidiMessage::Cc {
                    channel: 0,
                    number: 30,
                    value: 127,
                },
                t0 + Duration::from_millis(100),
            )
            .unwrap();
        assert!(r2.schedules.is_empty());
        assert_eq!(store.live_view().position.flow_index, 2);
        assert!(
            router
                .on_hold_timeout(&store, &sw_id, 1, t0 + HOLD_DURATION)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn disconnect_clears_active_press_and_hold_undo_is_scoped() {
        let store = test_store();
        let mut router = MidiRouter::new();
        let t0 = Instant::now();

        // 1. 機器が抜けたら押下中を破棄し、遅延タイマーが発火しても何もしない
        router.set_backend_state(
            true,
            None,
            vec![MidiDeviceInfo {
                id: "20:0".into(),
                name: "Pedal".into(),
                connected: true,
            }],
        );
        let r = router
            .on_message(
                &store,
                &MidiMessage::Cc {
                    channel: 0,
                    number: 21,
                    value: 127,
                },
                t0,
            )
            .unwrap();
        assert_eq!(r.schedules.len(), 1);
        assert_eq!(store.live_view().position.flow_index, 1);
        router.set_backend_state(true, None, vec![]);
        let held = router
            .on_hold_timeout(
                &store,
                &r.schedules[0].switch_id,
                r.schedules[0].token,
                t0 + HOLD_DURATION,
            )
            .unwrap();
        assert!(held.is_none());

        // 2. 短押し→長押し成立時、並行して入れた BoostToggle が消されないこと
        store.select_song("song1", Some(0)).unwrap();
        let r2 = router
            .on_message(
                &store,
                &MidiMessage::Cc {
                    channel: 0,
                    number: 21,
                    value: 127,
                },
                t0 + Duration::from_secs(1),
            )
            .unwrap();
        assert_eq!(store.live_view().position.flow_index, 1);
        store.set_boost(true);
        let held2 = router
            .on_hold_timeout(
                &store,
                &r2.schedules[0].switch_id,
                r2.schedules[0].token,
                t0 + Duration::from_secs(1) + HOLD_DURATION,
            )
            .unwrap()
            .unwrap();
        assert!(held2.patch_changed);
        assert!(
            store.boost_on(),
            "長押し取り消しで無関係な Boost が消えてはいけない"
        );

        // 3. ToggleBypass が入力 WAV ノードの場合も長押しで確実に元に戻ること
        store.select_song("song1", Some(0)).unwrap();
        store.set_boost(false);
        store.set_bypass("n1", true).unwrap();
        let sw_in = store
            .add_midi_switch(
                Some("Input Toggle"),
                MidiTrigger::Cc {
                    channel: None,
                    number: 31,
                },
                MidiAction::None,
                MidiAction::BoostToggle,
                true,
            )
            .unwrap();
        store
            .set_patch_midi_override(
                "p1",
                &sw_in,
                crate::control::MidiOverride {
                    short: Some(MidiAction::ToggleBypass {
                        node_id: "n1".into(),
                    }),
                    long: None,
                },
            )
            .unwrap();
        let r3 = router
            .on_message(
                &store,
                &MidiMessage::Cc {
                    channel: 0,
                    number: 31,
                    value: 127,
                },
                t0 + Duration::from_secs(2),
            )
            .unwrap();
        assert!(store.wav_on(), "n1 が ON になった時点では wav_on は true");
        assert_eq!(store.view()["nodes"][0]["bypass"], false);
        router
            .on_hold_timeout(
                &store,
                &r3.schedules[0].switch_id,
                r3.schedules[0].token,
                t0 + Duration::from_secs(2) + HOLD_DURATION,
            )
            .unwrap();
        assert_eq!(
            store.view()["nodes"][0]["bypass"],
            true,
            "入力ノードの bypass も戻ること"
        );
        assert!(store.boost_on());
    }
}
