//! WebSocket で受けた操作の適用。

use anyhow::Result;
use serde_json::json;

use super::App;
use super::protocol::{Command, state_json};
use crate::control::{ChangeEffect, INPUT, MidiOverride, NO_INTERFACE, parse_channel};
use crate::midi::MidiInputEvent;
use crate::realtime::MAX_BUFFER_SIZE;

fn send_graph(app: &App) {
    let _ = app
        .events_tx
        .send(json!({"t": "graph", "graph": app.shared.graph.view()}).to_string());
}

pub(super) fn send_live(app: &App) {
    let _ = app
        .events_tx
        .send(json!({"t": "live", "live": app.shared.graph.live_view()}).to_string());
}

pub(super) fn send_midi(app: &App) {
    let status = app.midi_router.lock().unwrap().status();
    let _ = app
        .events_tx
        .send(json!({"t": "midi", "midi": status}).to_string());
}

pub(super) fn broadcast_change_effect(app: &App, eff: ChangeEffect) -> Result<()> {
    if eff.patch_changed || eff.sync_interface {
        let iface_res = sync_interface_if_needed(app);
        let _ = app.events_tx.send(state_json(app).to_string());
        return iface_res;
    }
    if eff.graph_changed {
        send_graph(app);
    }
    if eff.live_changed {
        send_live(app);
    }
    for (id, param, v) in eff.param_updates {
        let _ = app
            .events_tx
            .send(json!({"t": "node_param", "id": id, "param": param, "v": v}).to_string());
    }
    Ok(())
}

pub(super) fn apply_command(app: &App, cmd: Command) -> Result<()> {
    let sh = &app.shared;
    match cmd {
        Command::AddNode { kind, x, y, link } => {
            let r = sh.graph.add_node_with_link(&kind, x, y, link.as_ref());
            send_graph(app);
            if r.is_ok() {
                send_live(app);
            }
            r?;
        }
        Command::RemoveNode { id } => {
            let r = sh.graph.remove_node(&id);
            send_graph(app);
            if r.is_ok() {
                send_live(app);
            }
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
        Command::SelectPatch { patch_id } => {
            let eff = sh.graph.select_patch(&patch_id)?;
            broadcast_change_effect(app, eff)?;
        }
        Command::SelectScene { scene_id } => {
            let eff = sh.graph.select_scene(&scene_id)?;
            broadcast_change_effect(app, eff)?;
        }
        Command::SelectSong {
            song_id,
            flow_index,
        } => {
            let eff = sh.graph.select_song(&song_id, flow_index)?;
            broadcast_change_effect(app, eff)?;
        }
        Command::SelectFlowIndex { flow_index } => {
            let eff = sh.graph.select_flow_index(flow_index)?;
            broadcast_change_effect(app, eff)?;
        }
        Command::StepScene { delta } => {
            let eff = sh.graph.step_scene(delta)?;
            broadcast_change_effect(app, eff)?;
        }
        Command::StepSong { delta } => {
            let eff = sh.graph.step_song(delta)?;
            broadcast_change_effect(app, eff)?;
        }
        Command::CreatePatch { name } => {
            let (_, eff) = sh.graph.create_patch(&name)?;
            broadcast_change_effect(app, eff)?;
        }
        Command::DuplicatePatch { patch_id, name } => {
            let (_, eff) = sh.graph.duplicate_patch(&patch_id, name.as_deref())?;
            broadcast_change_effect(app, eff)?;
        }
        Command::RenamePatch { patch_id, name } => {
            sh.graph.rename_patch(&patch_id, &name)?;
            send_live(app);
        }
        Command::DeletePatch { patch_id, force } => {
            let eff = sh.graph.delete_patch(&patch_id, force)?;
            broadcast_change_effect(app, eff)?;
        }
        Command::AddScene { name, color } => {
            sh.graph.add_scene(name.as_deref(), color.as_deref())?;
            send_live(app);
        }
        Command::RenameScene { scene_id, name } => {
            sh.graph.rename_scene(&scene_id, &name)?;
            send_live(app);
        }
        Command::SetSceneColor { scene_id, color } => {
            sh.graph.set_scene_color(&scene_id, &color)?;
            send_live(app);
        }
        Command::ReorderScenes { scene_ids } => {
            sh.graph.reorder_scenes(&scene_ids)?;
            send_live(app);
        }
        Command::DeleteScene { scene_id } => {
            let eff = sh.graph.delete_scene(&scene_id)?;
            broadcast_change_effect(app, eff)?;
        }
        Command::ApplySceneToAll => {
            sh.graph.apply_scene_to_all()?;
            send_live(app);
        }
        Command::CreateSong { name, patch_id } => {
            let (_, eff) = sh.graph.create_song(&name, &patch_id)?;
            broadcast_change_effect(app, eff)?;
        }
        Command::UpdateSong {
            song_id,
            name,
            patch_id,
        } => {
            let eff = sh
                .graph
                .update_song(&song_id, name.as_deref(), patch_id.as_deref())?;
            broadcast_change_effect(app, eff)?;
        }
        Command::ReorderSongs { song_ids } => {
            sh.graph.reorder_songs(&song_ids)?;
            send_live(app);
        }
        Command::DeleteSong { song_id } => {
            let eff = sh.graph.delete_song(&song_id)?;
            broadcast_change_effect(app, eff)?;
        }
        Command::SetSongFlow { song_id, flow } => {
            let eff = sh.graph.set_song_flow(&song_id, &flow)?;
            broadcast_change_effect(app, eff)?;
        }
        Command::MidiLearn {
            on,
            target_switch_id,
        } => {
            {
                let mut r = app.midi_router.lock().unwrap();
                if on {
                    r.start_learn(target_switch_id);
                } else {
                    r.cancel_learn();
                }
            }
            send_midi(app);
        }
        Command::AddMidiSwitch {
            label,
            trigger,
            short,
            long,
            momentary,
        } => {
            sh.graph
                .add_midi_switch(label.as_deref(), trigger, short, long, momentary)?;
            send_live(app);
        }
        Command::UpdateMidiSwitch {
            id,
            label,
            trigger,
            short,
            long,
            momentary,
        } => {
            sh.graph
                .update_midi_switch(&id, label, trigger, short, long, momentary)?;
            if momentary == Some(false) {
                app.midi_router.lock().unwrap().clear_switch(&id);
            }
            send_live(app);
        }
        Command::RemoveMidiSwitch { id } => {
            sh.graph.remove_midi_switch(&id)?;
            app.midi_router.lock().unwrap().clear_switch(&id);
            send_live(app);
            send_midi(app);
        }
        Command::SetPatchMidiOverride {
            patch_id,
            switch_id,
            short,
            long,
        } => {
            sh.graph.set_patch_midi_override(
                &patch_id,
                &switch_id,
                MidiOverride { short, long },
            )?;
            send_live(app);
        }
        Command::MidiSim { message } => {
            if !sh.graph.demo_mode() {
                anyhow::bail!("擬似 MIDI はライブデモモードでのみ使える");
            }
            message.validate()?;
            app.midi_tx
                .try_send(MidiInputEvent::Message(message))
                .map_err(|_| anyhow::anyhow!("MIDI 入力キューが満杯である"))?;
        }
        Command::ToggleBoost => {
            sh.graph.toggle_boost();
            send_live(app);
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

/// 入出力の箱が使っているデバイスに合わせて、インターフェースを開き直す（変わったときだけ）
fn sync_interface_if_needed(app: &App) -> Result<()> {
    let want = app
        .shared
        .graph
        .required_device()
        .unwrap_or_else(|| NO_INTERFACE.to_string());
    if want == app.audio.current() && (want != NO_INTERFACE || app.audio.last_error().is_none()) {
        return Ok(());
    }
    app.audio.select(&want)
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
