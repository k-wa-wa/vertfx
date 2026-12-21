//! WebSocket で受けた操作の適用。

use anyhow::Result;
use serde_json::json;
use std::time::Instant;

use super::App;
use super::protocol::{Command, Target, state_json};
use crate::control::live::{Event, Key, MidiKind};
use crate::control::{INPUT, NO_INTERFACE, parse_channel};
use crate::realtime::MAX_BUFFER_SIZE;

pub(super) fn send_graph(app: &App) {
    let _ = app
        .events_tx
        .send(json!({"t": "graph", "graph": app.shared.graph.view()}).to_string());
}

pub(super) fn perform(app: &App, event: Event, at: Instant) -> Result<()> {
    let _guard = app.commands.lock().unwrap();
    let sync = matches!(
        event,
        Event::Edit(_, crate::control::live::Edit::DeletePatch { .. })
    );
    if app.shared.graph.perform_at(event, at)? {
        send_graph(app);
        if sync {
            sync_interface(app)?;
        }
    }
    Ok(())
}

pub(super) fn apply_command(
    app: &App,
    cmd: Command,
    target: Option<&Target>,
    owner: u64,
) -> Result<()> {
    let sh = &app.shared;
    let cmd = match cmd {
        Command::Live {
            edit: crate::control::live::Edit::Learn { on },
            ..
        } => return perform(app, Event::Learn(owner, on), Instant::now()),
        Command::Live { patch, edit } => {
            return perform(app, Event::Edit(patch, edit), Instant::now());
        }
        Command::Foot { number, down } => {
            anyhow::ensure!(
                sh.graph.demo() && (20..24).contains(&number),
                "デモスイッチを使用できません"
            );
            let input = app
                .midi
                .get()
                .ok_or_else(|| anyhow::anyhow!("MIDI 入力を開始していません"))?;
            input
                .send((
                    Event::Signal(
                        Key {
                            kind: MidiKind::Cc,
                            number,
                        },
                        down,
                    ),
                    Instant::now(),
                ))
                .map_err(|_| anyhow::anyhow!("MIDI 入力が停止しました"))?;
            return Ok(());
        }
        other => other,
    };
    let _guard = app.commands.lock().unwrap();
    if !matches!(cmd, Command::SetBufferSize { .. } | Command::RetrySave)
        && !target.is_some_and(|t| sh.graph.matches_target(t.patch, t.scene))
    {
        send_graph(app);
        anyhow::bail!("パッチまたはシーンが変わったため、操作を反映できませんでした");
    }
    match cmd {
        Command::RetrySave => sh.graph.retry_save(),
        Command::Live { .. } | Command::Foot { .. } => unreachable!(),
        Command::AddNode { kind, x, y, link } => {
            let r = sh.graph.add_node_with_link(&kind, x, y, link.as_ref());
            send_graph(app);
            r?;
        }
        Command::RemoveNode { id } => {
            let r = sh.graph.remove_node(&id);
            send_graph(app);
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
            let v = sh.graph.set_param(&id, &param, v)?;
            let _ = app
                .events_tx
                .send(json!({"t": "node_param", "id": id, "param": param, "v": v}).to_string());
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
            let size = sh.graph.set_buffer_size(size);
            let r = app.audio.set_buffer_size(size);
            let _ = app.events_tx.send(state_json(app).to_string());
            r?;
        }
        Command::Listen { .. } | Command::Debug { .. } => unreachable!(),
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
    let _ = app.events_tx.send(state_json(app).to_string());
    r
}
