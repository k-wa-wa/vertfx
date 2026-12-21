//! 足元のスイッチの受け取り: 番号 → 割り当て → 動作。MIDI の機器と、試すための擬似スイッチが同じ経路を通る。

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::json;

use super::protocol::live_json;
use super::{App, publish};
use crate::control::foot::{Msg, Out, Switchboard};
use crate::control::library::{Action, Press};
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
        if action != Action::None {
            act(app, &action, undo, now);
        }
    }
}

fn act(app: &App, action: &Action, undo: Option<Undo>, at: Instant) -> Option<Undo> {
    if *action == Action::None && undo.is_none() {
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
    publish(
        app,
        || json!({"t": "live", "live": live_json(app), "graph": app.shared.graph.view()}),
    );
}
