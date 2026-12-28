//! WebSocket で受けた操作の適用。

use anyhow::Result;
use serde_json::json;

use super::foot::send_live;
use super::protocol::{Command, state_json};
use super::{App, publish};
use crate::control::{INPUT, NO_INTERFACE, parse_channel};
use crate::realtime::MAX_BUFFER_SIZE;

fn send_graph(app: &App) {
    publish(
        app,
        || json!({"t": "graph", "graph": app.shared.graph.view()}),
    );
}

pub(super) fn apply_command(app: &App, cmd: Command) -> Result<()> {
    let r = apply(app, cmd);
    // つまみなどで下書きが始まったら、保存の操作を出せるように知らせる
    if app.shared.graph.take_draft_started() {
        send_live(app);
    }
    r
}

fn apply(app: &App, cmd: Command) -> Result<()> {
    let sh = &app.shared;
    match cmd {
        Command::AddNode { kind, x, y, link } => {
            let r = sh.graph.add_node_with_link(&kind, x, y, link.as_ref());
            // 割り当てに選べる機材も変わる
            send_live(app);
            r?;
        }
        Command::RemoveNode { id } => {
            let r = sh.graph.remove_node(&id);
            send_live(app);
            r?;
            sync_interface(app)?;
        }
        Command::MoveNode { id, x, y } => {
            sh.graph.move_node(&id, x, y)?;
            send_graph(app);
        }
        Command::Connect {
            from,
            to,
            from_port,
            to_port,
        } => {
            let r = sh.graph.connect_ports(&from, &from_port, &to, &to_port);
            send_graph(app);
            r?;
        }
        Command::Disconnect { id } => {
            let r = sh.graph.disconnect(&id);
            send_graph(app);
            r?;
        }
        Command::Rewire { remove, add } => {
            let r = sh.graph.rewire(&remove, &add);
            send_graph(app);
            r?;
        }
        Command::NodeParam { id, param, v } => {
            if param == "variant" {
                // モデル読み込みは重くなりうるため publishing ロックの外で行う。
                // 配信はロック取得後に最新値を読み直し、途中で割り込んだシーン切替を古い値で上書きしない。
                // 直前に dsp_error があった場合は警告を消すため graph 全体を送る
                let had_dsp_error = sh.graph.has_dsp_error(&id);
                let result = sh.graph.set_param(&id, &param, v);
                let _order = app.publishing.lock().unwrap();
                match result {
                    Ok(_) => {
                        if had_dsp_error {
                            let _ = app.events_tx.send(
                                json!({"t": "graph", "graph": app.shared.graph.view()}).to_string(),
                            );
                        } else if let Some(cur_v) = sh.graph.param_value(&id, &param) {
                            let _ = app.events_tx.send(
                                json!({"t": "node_param", "id": id, "param": param, "v": cur_v})
                                    .to_string(),
                            );
                        } else {
                            let _ = app.events_tx.send(
                                json!({"t": "graph", "graph": app.shared.graph.view()}).to_string(),
                            );
                        }
                    }
                    Err(e) => {
                        // 画面の先行更新を実際の選択状態へ戻す
                        let _ = app.events_tx.send(
                            json!({"t": "graph", "graph": app.shared.graph.view()}).to_string(),
                        );
                        return Err(e);
                    }
                }
            } else {
                // 書いてから配るまでの間に、シーンの切り替えの知らせを割り込ませない
                let _order = app.publishing.lock().unwrap();
                let v = sh.graph.set_param(&id, &param, v)?;
                let _ = app
                    .events_tx
                    .send(json!({"t": "node_param", "id": id, "param": param, "v": v}).to_string());
            }
        }
        Command::NodeBypass { id, on } => {
            sh.graph.set_bypass(&id, on)?;
            send_graph(app);
        }
        Command::NodePort { id, port } => {
            check_port(app, &id, &port)?;
            sh.graph.set_port(&id, &port)?;
            send_graph(app);
            sync_interface(app)?;
        }
        Command::NodeSample { id, sample } => {
            sh.graph.set_sample(&id, sample)?;
            send_graph(app);
        }
        Command::Seek { id, pos } => sh.graph.seek(&id, pos)?,
        Command::SetBufferSize { size } => {
            if size > MAX_BUFFER_SIZE {
                anyhow::bail!(
                    "バッファサイズは 0〜{MAX_BUFFER_SIZE} の範囲で指定してください（指定値: {size}）"
                );
            }
            // 保存に失敗しても音への反映は止めず、保存の失敗は別に知らせる
            let clamped = size.min(MAX_BUFFER_SIZE);
            let audio_res = app.audio.set_buffer_size(clamped);
            let save_res = app.system.set_buffer_size(clamped);
            publish(app, || state_json(app));
            audio_res?;
            save_res?;
        }
        Command::Live { op } => {
            let r = sh.graph.live_op(op);
            send_live(app);
            r?;
        }
        Command::Listen { .. } | Command::Debug { .. } | Command::MidiSim { .. } => unreachable!(),
    }
    Ok(())
}

/// デバイスのチャンネルなら、そのデバイスがあり、チャンネルが範囲内かを確かめる
fn check_port(app: &App, id: &str, port: &str) -> Result<()> {
    let Some((ch, dev)) = parse_channel(port) else {
        return Ok(());
    };
    let devices = app.devices.read().unwrap();
    let d = devices
        .iter()
        .find(|d| d.id == dev)
        .ok_or_else(|| anyhow::anyhow!("インターフェースが見つかりません: {dev}"))?;
    let is_input = app.shared.graph.kind_of(id).as_deref() == Some(INPUT);
    let max = if is_input { d.inputs } else { d.outputs };
    if ch == 0 || ch > max {
        anyhow::bail!(
            "{} のチャンネルは 1〜{max} の範囲で指定してください（指定値: {ch}）",
            d.label
        );
    }
    Ok(())
}

/// 入出力の箱が使っているデバイスに合わせて、インターフェースを開き直す（変わったときだけ。エンジンを作り直すので一瞬途切れる）
fn sync_interface(app: &App) -> Result<()> {
    let want = app
        .shared
        .graph
        .required_device()
        .unwrap_or_else(|| NO_INTERFACE.to_string());
    if want == app.audio.current() && (want != NO_INTERFACE || app.audio.last_error().is_none()) {
        return Ok(());
    }
    let r = app.audio.select(&want);
    publish(app, || state_json(app));
    r
}
