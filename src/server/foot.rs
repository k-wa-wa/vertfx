//! 足元のスイッチの受け取り: 番号 → 割り当て → 動作。MIDI の機器と、試すための擬似スイッチが同じ経路を通る。

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::json;

use super::protocol::live_json;
use super::{App, publish};
use crate::control::foot::{Msg, Out, Switchboard};
use crate::control::library::{FootAction, Press};
use crate::control::live::{Learned, Undo};
use crate::midi::Input;

/// 何も届かなくても、覚える待ち時間の終わりに気づけるように起きる間隔
const IDLE: Duration = Duration::from_secs(1);

pub(super) fn run(app: &Arc<App>, rx: &Receiver<Input>) {
    let mut board: Switchboard<Undo> = Switchboard::default();
    loop {
        let wait = board.next_due().map_or(IDLE, |t| {
            t.saturating_duration_since(Instant::now()).min(IDLE)
        });
        match rx.recv_timeout(wait) {
            Ok(Input::Message { source, msg, at }) => {
                // パッチを作っている間に離していたら、長押しにしない（届いた時刻で比べる）
                long_presses(app, &mut board, at);
                message(app, &mut board, source, msg, at);
            }
            Ok(Input::Gone { source }) => board.gone(source),
            Ok(Input::Devices) => send_live(app),
            Err(RecvTimeoutError::Timeout) => {
                long_presses(app, &mut board, Instant::now());
                if app.shared.graph.expire_learning() {
                    send_live(app);
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn message(app: &App, board: &mut Switchboard<Undo>, source: u64, msg: Msg, at: Instant) {
    let graph = &app.shared.graph;
    let _ = app
        .events_tx
        .send(json!({"t": "midi_in", "trigger": msg.trigger, "value": msg.value}).to_string());
    let learned = if msg.value >= 64 {
        graph.learn(msg.trigger)
    } else {
        Learned::Idle
    };
    let out = board.message(source, msg, at, graph.registered(msg.trigger));
    match learned {
        Learned::Idle => {}
        Learned::Added => return send_live(app),
        Learned::Known(m) => {
            // 登録を確かめるために踏んだだけなので、長押しでも動かさない
            board.cancel(source, msg.trigger);
            send_error(app, &m);
            return send_live(app);
        }
    }
    for o in out {
        match o {
            Out::Short { switch } => {
                let action = graph.resolve(&switch, Press::Short);
                let undo = act(app, &action, None, at);
                board.set_undo(source, msg.trigger, undo);
            }
            Out::Double { switch, undo } => {
                let action = graph.resolve(&switch, Press::Double);
                if action != FootAction::None {
                    act(app, &action, undo, at);
                }
            }
            Out::Releases { switch, on } => {
                graph.set_releases(&switch, on);
                send_live(app);
            }
            Out::Long { .. } => unreachable!("due だけが返す"),
        }
    }
}

fn long_presses(app: &App, board: &mut Switchboard<Undo>, now: Instant) {
    for o in board.due(now) {
        let Out::Long { switch, undo } = o else {
            continue;
        };
        let action = app.shared.graph.resolve(&switch, Press::Long);
        // 長押しに何も無ければ、短押しのままにする
        if action != FootAction::None {
            act(app, &action, undo, now);
        }
    }
}

fn act(app: &App, action: &FootAction, undo: Option<Undo>, at: Instant) -> Option<Undo> {
    if *action == FootAction::None && undo.is_none() {
        return None;
    }
    let r = app.shared.graph.run_action(action, undo, at);
    send_live(app);
    r.unwrap_or_else(|e| {
        send_error(app, &e.to_string());
        None
    })
}

fn send_error(app: &App, message: &str) {
    let _ = app
        .events_tx
        .send(json!({"t": "error", "message": message}).to_string());
}

/// 位置と、その位置での配線（つまみ・ON / OFF）をまとめて配る
pub(super) fn send_live(app: &App) {
    // 下書きを始めたことも、これで伝わる
    app.shared.graph.take_draft_started();
    publish(
        app,
        || json!({"t": "live", "live": live_json(app), "graph": app.shared.graph.view()}),
    );
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};

    use super::run;
    use crate::assets::wav::Sample;
    use crate::control::foot::Msg;
    use crate::control::library::{Trigger, TriggerKind};
    use crate::control::{GraphStore, LiveOp, demo};
    use crate::midi::Input;
    use crate::nodes::Resources;
    use crate::realtime::MAX_BLOCK;
    use crate::server::App;
    use crate::server::tests::test_app_with;

    /// 見本（夜明けの道の 1 番目）で始める
    fn app() -> Arc<App> {
        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
        });
        let samples = ["riff1", "riff3"]
            .iter()
            .map(|name| {
                Arc::new(Sample {
                    name: name.to_string(),
                    path: PathBuf::from(name),
                    frames: vec![0.0; 4800],
                    source_rate: 48000,
                    source_channels: 1,
                })
            })
            .collect();
        let graph =
            GraphStore::load_or(None, res, Arc::new(samples), MAX_BLOCK, demo::library()).unwrap();
        Arc::new(test_app_with(graph))
    }

    fn op(app: &App, v: Value) {
        app.shared
            .graph
            .live_op(serde_json::from_value::<LiveOp>(v).unwrap())
            .unwrap();
    }

    fn cc(number: u8, value: u8, at: Instant) -> Input {
        Input::Message {
            source: 1,
            msg: Msg {
                trigger: Trigger {
                    kind: TriggerKind::Cc,
                    number,
                },
                value,
            },
            at,
        }
    }

    /// 受け取りのスレッドを回し、届いた順に処理させる。終わったら（送り手を閉じたら）戻る
    fn play(app: &Arc<App>, inputs: impl FnOnce(&mpsc::Sender<Input>)) {
        let (tx, rx) = mpsc::channel();
        let worker = {
            let app = app.clone();
            std::thread::spawn(move || run(&app, &rx))
        };
        inputs(&tx);
        drop(tx);
        worker.join().unwrap();
    }

    fn place(app: &App) -> (Value, Value) {
        let pos = app.shared.graph.live_view()["position"].clone();
        (pos["at"].clone(), pos["scene"].clone())
    }

    #[test]
    fn holding_a_switch_turns_its_short_press_into_the_long_one() {
        let app = app();
        play(&app, |tx| {
            tx.send(cc(21, 127, Instant::now())).unwrap();
            // 離した信号が来ないまま 0.5 秒過ぎたら、待っている間に長押しにする
            std::thread::sleep(Duration::from_millis(800));
            tx.send(cc(21, 0, Instant::now())).unwrap();
        });
        assert_eq!(place(&app), (json!(1), json!("s25")));
    }

    #[test]
    fn a_release_judged_by_its_arrival_time_is_not_a_long_press() {
        let app = app();
        // 処理が遅れて、0.5 秒を過ぎてから届いた分を読んでも、離した時刻で比べる
        let t0 = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        play(&app, |tx| {
            tx.send(cc(21, 127, t0)).unwrap();
            tx.send(cc(21, 0, t0 + Duration::from_millis(300))).unwrap();
        });
        assert_eq!(place(&app), (json!(0), json!("s22")));
    }

    #[test]
    fn a_long_press_with_nothing_assigned_keeps_the_short_press() {
        let app = app();
        op(
            &app,
            json!({"op": "switch_assign", "id": "w2", "press": "long", "action": {"do": "none"}}),
        );
        let t0 = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        play(&app, |tx| {
            tx.send(cc(21, 127, t0)).unwrap();
            tx.send(cc(21, 0, t0 + Duration::from_millis(900))).unwrap();
        });
        assert_eq!(place(&app), (json!(0), json!("s22")));
    }

    #[test]
    fn learning_adds_the_switch_and_notices_that_it_sends_releases() {
        let app = app();
        op(&app, json!({"op": "learn", "on": true}));
        let t0 = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        play(&app, |tx| {
            tx.send(cc(30, 127, t0)).unwrap();
            tx.send(cc(30, 0, t0 + Duration::from_millis(100))).unwrap();
        });
        let live = app.shared.graph.live_view();
        let added = live["switches"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(
            (&added["trigger"], &added["releases"], &live["learning"]),
            (
                &json!({"kind": "cc", "number": 30}),
                &json!(true),
                &json!(false)
            )
        );
        // 覚えるための踏みでは、位置を動かさない
        assert_eq!(place(&app), (json!(0), json!("s21")));
    }

    #[test]
    fn stepping_on_a_known_switch_while_learning_does_nothing() {
        let app = app();
        op(&app, json!({"op": "learn", "on": true}));
        let before = app.shared.graph.live_view()["switches"].clone();
        let t0 = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        play(&app, |tx| {
            tx.send(cc(21, 127, t0)).unwrap();
            tx.send(cc(21, 0, t0 + Duration::from_millis(900))).unwrap();
        });
        assert_eq!(app.shared.graph.live_view()["switches"], before);
        // 短押しも長押しも効かせない
        assert_eq!(place(&app), (json!(0), json!("s21")));
    }

    #[test]
    fn double_tap_reverts_the_short_press_and_applies_the_double_action() {
        let app = app();
        // ボタン 2 の 2 回踏みに「ブースト」を割り当てる（短押しは「次のシーン」）
        op(
            &app,
            json!({"op": "switch_assign", "id": "w2", "press": "double", "action": {"do": "boost"}}),
        );
        let t0 = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        play(&app, |tx| {
            tx.send(cc(21, 127, t0)).unwrap();
            tx.send(cc(21, 0, t0 + Duration::from_millis(80))).unwrap();
            tx.send(cc(21, 127, t0 + Duration::from_millis(200)))
                .unwrap();
            tx.send(cc(21, 0, t0 + Duration::from_millis(280))).unwrap();
        });
        // 短押しのシーン移動が取り消され、ブーストが有効になる
        assert_eq!(place(&app), (json!(0), json!("s21")));
        assert_eq!(app.shared.graph.live_view()["boost"], json!(true));
    }

    #[test]
    fn double_tap_without_assignment_acts_as_two_short_presses() {
        let app = app();
        let t0 = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        play(&app, |tx| {
            tx.send(cc(21, 127, t0)).unwrap();
            tx.send(cc(21, 0, t0 + Duration::from_millis(80))).unwrap();
            tx.send(cc(21, 127, t0 + Duration::from_millis(200)))
                .unwrap();
            tx.send(cc(21, 0, t0 + Duration::from_millis(280))).unwrap();
        });
        // s21 -> s22 -> s23 と 2 回進む
        assert_eq!(place(&app), (json!(0), json!("s23")));
    }
}
