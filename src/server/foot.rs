//! 足元のスイッチの受け取り: 番号 → 割り当て → 動作。MIDI の機器と、試すための擬似スイッチが同じ経路を通る。

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::json;

use super::protocol::live_json;
use super::{App, publish};
use crate::control::foot::{Msg, Out, Registered, Switchboard};
use crate::control::library::{FootAction, Press, TriggerKind};
use crate::control::live::{Learned, Undo};
use crate::midi::Input;

/// 踏み始めた時点のモードとパッチで解決した 2 回踏み・長押しの操作を短押しの undo と一緒に持つ
#[derive(Clone, Debug)]
struct Pending {
    undo: Option<Undo>,
    double: FootAction,
    long: FootAction,
}

/// 何も届かなくても、覚える待ち時間の終わりに気づけるように起きる間隔
const IDLE: Duration = Duration::from_secs(1);

pub(super) fn run(app: &Arc<App>, rx: &Receiver<Input>) {
    let mut board: Switchboard<Pending> = Switchboard::default();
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

fn message(app: &App, board: &mut Switchboard<Pending>, source: u64, msg: Msg, at: Instant) {
    let graph = &app.shared.graph;
    let _ = app
        .events_tx
        .send(json!({"t": "midi_in", "trigger": msg.trigger, "value": msg.value}).to_string());
    let learned = if msg.value >= 64 {
        graph.learn(msg.trigger)
    } else {
        Learned::Idle
    };
    let tuner_open = graph.tuner_open();
    let prev = board.last_value(source, msg.trigger);
    let registered = graph.registered(msg.trigger);
    let unregistered_cc = tuner_open && registered.is_none() && msg.trigger.kind == TriggerKind::Cc;
    // チューナー中は未登録のスイッチ（PC・ノート、および 0→127 の明確な CC 踏み）でも閉じる
    let reg = registered.or_else(|| {
        (tuner_open && !unregistered_cc).then(|| Registered {
            id: String::new(),
            releases: false,
            has_double: false,
        })
    });
    let out = board.message(source, msg, at, reg);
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
    if tuner_open {
        let mut pressed = unregistered_cc && prev == 0 && msg.value == 127;
        let mut double_from_tuner = None;
        for o in out {
            match o {
                Out::Short { .. } => pressed = true,
                Out::Double { undo, .. } => {
                    if let Some(p) = undo
                        && matches!(p.undo, Some(Undo::Tuner(_)))
                        && p.double != FootAction::None
                    {
                        double_from_tuner = Some(p);
                    } else {
                        pressed = true;
                    }
                }
                Out::Releases { switch, on } if !switch.is_empty() => {
                    graph.set_releases(&switch, on);
                    send_live(app);
                }
                Out::Releases { .. } => {}
                Out::Long { .. } => unreachable!("due だけが返す"),
            }
        }
        if let Some(p) = double_from_tuner {
            let was_open = graph.tuner_open();
            act(app, &p.double, p.undo, at);
            if !was_open && graph.tuner_open() {
                board.cancel_all();
            }
            return;
        }
        if pressed {
            // 閉じた踏みでは本来の動作も長押しも起こさない
            board.cancel(source, msg.trigger);
            graph.set_tuner(false);
            send_live(app);
        }
        return;
    }
    for o in out {
        match o {
            Out::Short { switch } => {
                let was_open = graph.tuner_open();
                // 踏み始めた時点のモードとパッチで 3 つとも解決しておく
                let short = graph.resolve(&switch, Press::Short);
                let double = graph.resolve(&switch, Press::Double);
                let long = graph.resolve(&switch, Press::Long);
                // 2 回踏みも長押しも未割り当てなら取り消し不要（全消去で領域を即解放できる）
                let undo = if double == FootAction::None && long == FootAction::None {
                    act(app, &short, None, at)
                } else {
                    act_short(app, &short, at)
                };
                if !was_open && graph.tuner_open() {
                    // 短押しで開いた本人の長押し待ちは残し、他スイッチだけ取り消す
                    board.cancel_except(source, msg.trigger);
                }
                board.set_undo(source, msg.trigger, Some(Pending { undo, double, long }));
            }
            Out::Double { undo, .. } => {
                if let Some(p) = undo
                    && p.double != FootAction::None
                {
                    let was_open = graph.tuner_open();
                    act(app, &p.double, p.undo, at);
                    if !was_open && graph.tuner_open() {
                        board.cancel_all();
                    }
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

fn long_presses(app: &App, board: &mut Switchboard<Pending>, now: Instant) {
    let graph = &app.shared.graph;
    for o in board.due(now) {
        let Out::Long { undo, .. } = o else {
            continue;
        };
        let Some(p) = undo else {
            continue;
        };
        let from_tuner_short = matches!(p.undo, Some(Undo::Tuner(_)));
        if graph.tuner_open() && !from_tuner_short {
            continue;
        }
        // 長押しに何も無ければ、短押しのままにする
        if p.long != FootAction::None {
            let was_open = graph.tuner_open();
            act(app, &p.long, p.undo, now);
            if !was_open && graph.tuner_open() {
                board.cancel_all();
            }
        }
    }
}

fn act_short(app: &App, action: &FootAction, at: Instant) -> Option<Undo> {
    if *action == FootAction::None {
        return None;
    }
    let r = app.shared.graph.run_short_action(action, at);
    send_live(app);
    r.unwrap_or_else(|e| {
        send_error(app, &e.to_string());
        None
    })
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
            nam_packs: vec![],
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
        assert_eq!(place(&app), (json!(0), json!("s23")));
    }

    #[test]
    fn long_and_double_resolve_in_the_mode_where_press_started() {
        let app = app();
        app.shared.graph.add_node("looper", 0.0, 0.0).unwrap();
        op(
            &app,
            json!({"op": "switch_assign", "id": "w4", "press": "short", "action": {"do": "looper"}}),
        );
        op(
            &app,
            json!({"op": "switch_assign", "id": "w4", "press": "double", "action": {"do": "boost"}}),
        );
        op(
            &app,
            json!({"op": "switch_assign", "id": "w4", "press": "long", "action": {"do": "boost"}}),
        );

        let t0 = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        play(&app, |tx| {
            tx.send(cc(23, 127, t0)).unwrap();
            tx.send(cc(23, 0, t0 + Duration::from_millis(80))).unwrap();
            tx.send(cc(23, 127, t0 + Duration::from_millis(200)))
                .unwrap();
            tx.send(cc(23, 0, t0 + Duration::from_millis(280))).unwrap();
        });
        assert_eq!(app.shared.graph.live_view()["boost"], json!(true));
        assert_eq!(app.shared.graph.live_view()["looper_mode"], json!(false));

        play(&app, |tx| {
            tx.send(cc(23, 127, t0 + Duration::from_secs(2))).unwrap();
            tx.send(cc(23, 0, t0 + Duration::from_secs(3))).unwrap();
        });
        assert_eq!(app.shared.graph.live_view()["boost"], json!(false));
        assert_eq!(app.shared.graph.live_view()["looper_mode"], json!(false));
    }

    #[test]
    fn relearning_after_deleting_switch_one_restores_record_defaults() {
        let app = app();
        op(&app, json!({"op": "switch_remove", "id": "w1"}));
        op(&app, json!({"op": "learn", "on": true}));
        let t0 = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        play(&app, |tx| {
            tx.send(cc(40, 127, t0)).unwrap();
            tx.send(cc(40, 0, t0 + Duration::from_millis(80))).unwrap();
        });
        let live = app.shared.graph.live_view();
        let added = live["switches"].as_array().unwrap().last().unwrap();
        assert_eq!(added["looper"]["short"], json!({"do": "looper_rec"}));
        assert_eq!(added["looper"]["double"], json!({"do": "looper_overdub"}));
        assert_eq!(added["looper"]["long"], json!({"do": "looper_undo"}));
    }

    fn pc(number: u8, at: Instant) -> Input {
        Input::Message {
            source: 1,
            msg: Msg {
                trigger: Trigger {
                    kind: TriggerKind::Pc,
                    number,
                },
                value: 127,
            },
            at,
        }
    }

    #[test]
    fn holding_switch_four_opens_tuner_and_release_keeps_it_open() {
        let app = app();
        play(&app, |tx| {
            tx.send(cc(23, 127, Instant::now())).unwrap();
            std::thread::sleep(Duration::from_millis(700));
            // チューナーを開いたスイッチを離しても閉じない
            tx.send(cc(23, 0, Instant::now())).unwrap();
        });
        assert!(app.shared.graph.tuner_open());
        assert_eq!(app.shared.graph.live_view()["tuner"], json!(true));
    }

    #[test]
    fn pressing_any_switch_closes_tuner_without_running_short_or_long_action() {
        let app = app();
        op(&app, json!({"op": "tuner", "open": true}));
        assert!(app.shared.graph.tuner_open());

        play(&app, |tx| {
            tx.send(cc(21, 127, Instant::now())).unwrap();
            // そのまま 0.5 秒以上踏み続けても、長押しのパッチ切り替えが起きない
            std::thread::sleep(Duration::from_millis(700));
            tx.send(cc(21, 0, Instant::now())).unwrap();
        });
        assert!(!app.shared.graph.tuner_open());
        assert_eq!(place(&app), (json!(0), json!("s21")));

        // 未登録の PC スイッチでも閉じる
        op(&app, json!({"op": "tuner", "open": true}));
        play(&app, |tx| {
            tx.send(pc(5, Instant::now())).unwrap();
        });
        assert!(!app.shared.graph.tuner_open());
        assert_eq!(place(&app), (json!(0), json!("s21")));

        // 未登録の CC の連続変化（エクスプレッションペダル等）では閉じない
        op(&app, json!({"op": "tuner", "open": true}));
        play(&app, |tx| {
            let t0 = Instant::now();
            for (i, v) in [10u8, 40, 80, 127].into_iter().enumerate() {
                tx.send(cc(11, v, t0 + Duration::from_millis(i as u64 * 20)))
                    .unwrap();
            }
        });
        assert!(app.shared.graph.tuner_open());

        // 未登録の CC スイッチ（0→127 の跳び）では閉じる
        play(&app, |tx| {
            tx.send(cc(99, 127, Instant::now())).unwrap();
        });
        assert!(!app.shared.graph.tuner_open());
        assert_eq!(place(&app), (json!(0), json!("s21")));
    }

    #[test]
    fn short_press_tuner_still_cancels_into_its_own_long_press() {
        let app = app();
        op(
            &app,
            json!({"op": "switch_assign", "id": "w2", "press": "short", "action": {"do": "tuner"}}),
        );
        play(&app, |tx| {
            tx.send(cc(21, 127, Instant::now())).unwrap();
            std::thread::sleep(Duration::from_millis(700));
            tx.send(cc(21, 0, Instant::now())).unwrap();
        });
        // 長押し（次のパッチ）が成立し、短押しで開いたチューナーは取り消される
        assert!(!app.shared.graph.tuner_open());
        assert_eq!(place(&app), (json!(1), json!("s25")));
    }

    #[test]
    fn short_press_tuner_still_cancels_into_its_own_double_tap() {
        let app = app();
        op(
            &app,
            json!({"op": "switch_assign", "id": "w2", "press": "short", "action": {"do": "tuner"}}),
        );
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
        // 短押しで開いたチューナーは取り消され、2 回踏み（ブースト）が効く
        assert!(!app.shared.graph.tuner_open());
        assert_eq!(app.shared.graph.live_view()["boost"], json!(true));
    }

    #[test]
    fn opening_tuner_cancels_other_held_switches() {
        let app = app();
        let t0 = Instant::now();
        play(&app, |tx| {
            // スイッチ 4 を先に踏み、途中でスイッチ 2 も踏み始める
            tx.send(cc(23, 127, t0)).unwrap();
            tx.send(cc(21, 127, t0 + Duration::from_millis(150)))
                .unwrap();
            // スイッチ 4 の長押し（0.5s）でチューナーが開き、スイッチ 2 の長押しは取り消される
            std::thread::sleep(Duration::from_millis(800));
            tx.send(cc(23, 0, Instant::now())).unwrap();
            tx.send(cc(21, 0, Instant::now())).unwrap();
        });
        assert!(app.shared.graph.tuner_open());
        // スイッチ 2 の短押しは既に起きたが、長押し（次のパッチ）は暴発しない
        assert_eq!(place(&app), (json!(0), json!("s22")));
    }
}
