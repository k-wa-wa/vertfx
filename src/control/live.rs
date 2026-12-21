//! パッチ・シーン・曲・セットリスト・MIDI 設定の操作とライブ位置制御。

use std::collections::{BTreeMap, HashSet};

use anyhow::{Result, bail};

use super::model::{
    DEFAULT_SCENE_COLOR, INPUT, LivePosition, LiveView, MidiAction, MidiOverride, MidiSwitch,
    MidiTrigger, OUTPUT, Patch, PatchNodeSummaryView, PatchSummaryView, Scene, SceneNodeState,
    SceneSummaryView, Song, WAV,
};
use super::normalize::{apply_scene_to_graph, initial, normalize_live, scene_nodes_from_graph};
use super::store::{GraphStore, SongNavUndo};

/// 長押し時に「前半の短押しの結果を取り消す」ためのスナップショット
#[derive(Clone, Debug)]
pub struct LiveSnapshot {
    pub position: LivePosition,
    pub song_undo: Option<SongNavUndo>,
    pub boost: bool,
    pub scene_nodes: BTreeMap<String, SceneNodeState>,
}

/// 位置変更・シーン変更・パッチ変更などの結果（クライアントへの配信種別の判定に使う）
#[derive(Clone, Debug, Default)]
pub struct ChangeEffect {
    pub patch_changed: bool,
    pub graph_changed: bool,
    pub live_changed: bool,
    pub param_updates: Vec<(String, String, f64)>,
}

impl MidiTrigger {
    pub fn matches_cc(&self, channel: u8, number: u8) -> bool {
        matches!(
            self,
            MidiTrigger::Cc { channel: ch, number: n }
                if *n == number && ch.is_none_or(|c| c == channel)
        )
    }

    pub fn matches_pc(&self, channel: u8, program: u8) -> bool {
        matches!(
            self,
            MidiTrigger::Pc { channel: ch, program: p }
                if *p == program && ch.is_none_or(|c| c == channel)
        )
    }

    pub fn matches_note(&self, channel: u8, note: u8) -> bool {
        matches!(
            self,
            MidiTrigger::Note { channel: ch, note: nt }
                if *nt == note && ch.is_none_or(|c| c == channel)
        )
    }
}

impl GraphStore {
    pub fn live_view(&self) -> LiveView {
        let g = self.inner.lock().unwrap();
        let patches = g
            .file
            .patches
            .iter()
            .map(|p| PatchSummaryView {
                id: p.id.clone(),
                name: p.name.clone(),
                scenes: p
                    .scenes
                    .iter()
                    .map(|s| SceneSummaryView {
                        id: s.id.clone(),
                        name: s.name.clone(),
                        color: s.color.clone(),
                    })
                    .collect(),
                nodes: p
                    .graph
                    .nodes
                    .iter()
                    .map(|n| PatchNodeSummaryView {
                        id: n.id.clone(),
                        kind: n.kind.clone(),
                    })
                    .collect(),
                midi_overrides: p.midi_overrides.clone(),
            })
            .collect();
        LiveView {
            patches,
            songs: g.file.songs.clone(),
            setlists: g.file.setlists.clone(),
            position: g.file.position.clone(),
            midi_switches: g.file.midi_switches.clone(),
            boost: self.boost_on(),
            demo_mode: self.demo_mode,
        }
    }

    pub fn active_patch_id(&self) -> String {
        self.inner.lock().unwrap().file.position.patch_id.clone()
    }

    /// 現在のパッチに対するスイッチの（短押し・長押し）実効アクションを解決する
    pub fn resolve_switch_actions(&self, sw: &MidiSwitch) -> (MidiAction, MidiAction) {
        let g = self.inner.lock().unwrap();
        let patch = g.active_patch();
        let ov = patch.midi_overrides.get(&sw.id);
        let short = ov
            .and_then(|o| o.short.clone())
            .unwrap_or_else(|| sw.short.clone());
        let long = ov
            .and_then(|o| o.long.clone())
            .unwrap_or_else(|| sw.long.clone());
        (short, long)
    }

    pub fn midi_switches(&self) -> Vec<MidiSwitch> {
        self.inner.lock().unwrap().file.midi_switches.clone()
    }

    /// 短押し実行前のスナップショットを取る
    pub fn take_snapshot(&self) -> LiveSnapshot {
        let g = self.inner.lock().unwrap();
        let scene_nodes = scene_nodes_from_graph(&g.active_patch().graph.nodes);
        LiveSnapshot {
            position: g.file.position.clone(),
            song_undo: g.song_undo.clone(),
            boost: self.boost_on(),
            scene_nodes,
        }
    }

    /// スナップショットへ戻す（長押し成立時の取り消し）
    pub fn restore_snapshot(&self, snap: LiveSnapshot) -> Result<ChangeEffect> {
        let mut eff = ChangeEffect::default();
        if self.boost_on() != snap.boost {
            self.set_boost(snap.boost);
            eff.live_changed = true;
        }
        let prev_wav_on = self.wav_on();
        let patch_changed = {
            let mut g = self.inner.lock().unwrap();
            let cur_pos = g.file.position.clone();
            let patch_changed = cur_pos.patch_id != snap.position.patch_id;
            let pos_changed = cur_pos != snap.position;
            g.file.position = snap.position.clone();
            g.song_undo = snap.song_undo;

            let p_idx = g.active_patch_idx();
            let cur_nodes = &mut g.file.patches[p_idx].graph.nodes;
            if !patch_changed {
                for n in cur_nodes.iter_mut() {
                    if let Some(st) = snap.scene_nodes.get(&n.id) {
                        if n.kind != INPUT && n.kind != OUTPUT {
                            n.bypass = st.bypass;
                        }
                        n.params = st.params.clone();
                    }
                }
                Self::sync_active_scene_from_graph(&mut g);
                Self::push_scene_to_shared(&mut g, &self.res);
                eff.graph_changed = true;
            } else {
                // パッチも戻す場合は該当パッチのシーンを反映してリグ差し替え
                let sid = g.file.position.scene_id.clone();
                if let Some(scene) = g.file.patches[p_idx]
                    .scenes
                    .iter()
                    .find(|s| s.id == sid)
                    .cloned()
                {
                    apply_scene_to_graph(&mut g.file.patches[p_idx].graph.nodes, &scene);
                }
                if prev_wav_on {
                    ensure_wav_on(&mut g.file.patches[p_idx].graph.nodes);
                }
            }
            if pos_changed {
                eff.live_changed = true;
            }
            eff.patch_changed = patch_changed;
            patch_changed
        };
        if patch_changed {
            self.rebuild_active_patch_rig()?;
            eff.graph_changed = true;
        }
        self.save();
        Ok(eff)
    }

    /// 別のパッチ単体を開く
    pub fn select_patch(&self, patch_id: &str) -> Result<ChangeEffect> {
        let prev_wav_on = self.wav_on();
        let (patch_changed, scene_changed) = {
            let mut g = self.inner.lock().unwrap();
            let Some(patch) = g.file.patches.iter().find(|p| p.id == patch_id) else {
                bail!("知らないパッチ: {patch_id}");
            };
            let first_scene = patch.scenes[0].id.clone();
            let patch_changed = g.file.position.patch_id != patch_id;
            let scene_changed = patch_changed
                || g.file.position.scene_id != first_scene
                || g.file.position.song_id.is_some();

            g.file.position.song_id = None;
            g.file.position.flow_index = 0;
            g.file.position.patch_id = patch_id.to_string();
            g.file.position.scene_id = first_scene.clone();
            g.song_undo = None;

            let idx = g.active_patch_idx();
            let scene = g.file.patches[idx].scenes[0].clone();
            apply_scene_to_graph(&mut g.file.patches[idx].graph.nodes, &scene);
            if patch_changed {
                if prev_wav_on {
                    ensure_wav_on(&mut g.file.patches[idx].graph.nodes);
                }
            } else {
                Self::push_scene_to_shared(&mut g, &self.res);
            }
            (patch_changed, scene_changed)
        };
        if patch_changed {
            self.rebuild_active_patch_rig()?;
        }
        self.save();
        Ok(ChangeEffect {
            patch_changed,
            graph_changed: patch_changed || scene_changed,
            live_changed: true,
            ..Default::default()
        })
    }

    /// 同じパッチ内のシーンを切り替える（song_id が付いていてパッチ編集的に呼んだ場合もシーンを切り替える）
    pub fn select_scene(&self, scene_id: &str) -> Result<ChangeEffect> {
        let mut g = self.inner.lock().unwrap();
        let idx = g.active_patch_idx();
        let Some(scene) = g.file.patches[idx]
            .scenes
            .iter()
            .find(|s| s.id == scene_id)
            .cloned()
        else {
            bail!("知らないシーン: {scene_id}");
        };
        let changed = g.file.position.scene_id != scene_id;
        g.file.position.scene_id = scene_id.to_string();
        if changed && let Some(u) = g.song_undo.as_mut() {
            u.moved_scene_in_new_song = true;
        }
        apply_scene_to_graph(&mut g.file.patches[idx].graph.nodes, &scene);
        Self::push_scene_to_shared(&mut g, &self.res);
        drop(g);
        self.save();
        Ok(ChangeEffect {
            patch_changed: false,
            graph_changed: true,
            live_changed: true,
            ..Default::default()
        })
    }

    /// 曲を開き、流れの指定位置（省略時は先頭 0）へ移る
    pub fn select_song(&self, song_id: &str, flow_index: Option<usize>) -> Result<ChangeEffect> {
        let prev_wav_on = self.wav_on();
        let patch_changed = {
            let mut g = self.inner.lock().unwrap();
            let Some(song) = g.file.songs.iter().find(|s| s.id == song_id).cloned() else {
                bail!("知らない曲: {song_id}");
            };
            if song.flow.is_empty() {
                bail!("曲の流れが空である");
            }
            let fi = flow_index.unwrap_or(0).min(song.flow.len() - 1);
            let target_scene_id = song.flow[fi].clone();
            let patch_changed = g.file.position.patch_id != song.patch_id;

            g.file.position.song_id = Some(song.id);
            g.file.position.flow_index = fi;
            g.file.position.patch_id = song.patch_id;
            g.file.position.scene_id = target_scene_id.clone();
            g.song_undo = None;

            let idx = g.active_patch_idx();
            if let Some(scene) = g.file.patches[idx]
                .scenes
                .iter()
                .find(|s| s.id == target_scene_id)
                .cloned()
            {
                apply_scene_to_graph(&mut g.file.patches[idx].graph.nodes, &scene);
            }
            if patch_changed {
                if prev_wav_on {
                    ensure_wav_on(&mut g.file.patches[idx].graph.nodes);
                }
            } else {
                Self::push_scene_to_shared(&mut g, &self.res);
            }
            patch_changed
        };
        if patch_changed {
            self.rebuild_active_patch_rig()?;
        }
        self.save();
        Ok(ChangeEffect {
            patch_changed,
            graph_changed: true,
            live_changed: true,
            ..Default::default()
        })
    }

    /// 開いている曲の流れの指定位置へ移る
    pub fn select_flow_index(&self, flow_index: usize) -> Result<ChangeEffect> {
        let mut g = self.inner.lock().unwrap();
        let Some(song_id) = g.file.position.song_id.clone() else {
            bail!("今は曲を開いていない");
        };
        let Some(song) = g.file.songs.iter().find(|s| s.id == song_id).cloned() else {
            bail!("曲が見つからない: {song_id}");
        };
        if flow_index >= song.flow.len() {
            bail!("流れの位置が範囲外: {flow_index}");
        }
        let changed = g.file.position.flow_index != flow_index;
        let scene_id = song.flow[flow_index].clone();
        g.file.position.flow_index = flow_index;
        g.file.position.scene_id = scene_id.clone();
        if changed && let Some(u) = g.song_undo.as_mut() {
            u.moved_scene_in_new_song = true;
        }
        let idx = g.active_patch_idx();
        if let Some(scene) = g.file.patches[idx]
            .scenes
            .iter()
            .find(|s| s.id == scene_id)
            .cloned()
        {
            apply_scene_to_graph(&mut g.file.patches[idx].graph.nodes, &scene);
        }
        Self::push_scene_to_shared(&mut g, &self.res);
        drop(g);
        self.save();
        Ok(ChangeEffect {
            patch_changed: false,
            graph_changed: true,
            live_changed: true,
            ..Default::default()
        })
    }

    /// 次のシーン (+1) / 前のシーン (-1)。流れやシーン一覧の端では止まる
    pub fn step_scene(&self, delta: isize) -> Result<ChangeEffect> {
        let mut g = self.inner.lock().unwrap();
        if let Some(song_id) = g.file.position.song_id.clone()
            && let Some(song) = g.file.songs.iter().find(|s| s.id == song_id).cloned()
        {
            let cur = g.file.position.flow_index as isize;
            let next = cur + delta;
            if next < 0 || next as usize >= song.flow.len() {
                return Ok(ChangeEffect::default());
            }
            let next = next as usize;
            let scene_id = song.flow[next].clone();
            g.file.position.flow_index = next;
            g.file.position.scene_id = scene_id.clone();
            if let Some(u) = g.song_undo.as_mut() {
                u.moved_scene_in_new_song = true;
            }
            let idx = g.active_patch_idx();
            if let Some(scene) = g.file.patches[idx]
                .scenes
                .iter()
                .find(|s| s.id == scene_id)
                .cloned()
            {
                apply_scene_to_graph(&mut g.file.patches[idx].graph.nodes, &scene);
            }
            Self::push_scene_to_shared(&mut g, &self.res);
            drop(g);
            self.save();
            return Ok(ChangeEffect {
                patch_changed: false,
                graph_changed: true,
                live_changed: true,
                ..Default::default()
            });
        }

        // パッチ単体モードのとき
        let idx = g.active_patch_idx();
        let scenes = &g.file.patches[idx].scenes;
        let cur = scenes
            .iter()
            .position(|s| s.id == g.file.position.scene_id)
            .unwrap_or(0) as isize;
        let next = cur + delta;
        if next < 0 || next as usize >= scenes.len() {
            return Ok(ChangeEffect::default());
        }
        let scene = scenes[next as usize].clone();
        g.file.position.scene_id = scene.id.clone();
        apply_scene_to_graph(&mut g.file.patches[idx].graph.nodes, &scene);
        Self::push_scene_to_shared(&mut g, &self.res);
        drop(g);
        self.save();
        Ok(ChangeEffect {
            patch_changed: false,
            graph_changed: true,
            live_changed: true,
            ..Default::default()
        })
    }

    /// 次の曲 (+1) / 前の曲 (-1)。
    /// 曲を替えた直後（新しい曲でまだシーンを動かしていない間）に反対向きへ戻すと、元いた位置に戻る
    pub fn step_song(&self, delta: isize) -> Result<ChangeEffect> {
        if delta == 0 {
            return Ok(ChangeEffect::default());
        }
        let dir: i8 = if delta > 0 { 1 } else { -1 };
        let prev_wav_on = self.wav_on();
        let (moved, patch_changed) = {
            let mut g = self.inner.lock().unwrap();
            let setlist = g
                .file
                .setlists
                .iter()
                .find(|s| s.id == g.file.position.setlist_id)
                .cloned();
            let Some(sl) = setlist else {
                return Ok(ChangeEffect::default());
            };
            if sl.song_ids.is_empty() {
                return Ok(ChangeEffect::default());
            }

            // 直前に逆方向へ曲を替えていて、まだシーンを動かしていなければ元のシーンへ戻る
            let undo_target = g.song_undo.as_ref().and_then(|u| {
                if u.direction == -dir && !u.moved_scene_in_new_song {
                    Some((u.from_song_id.clone(), u.from_flow_index))
                } else {
                    None
                }
            });

            let (target_song_id, target_flow_idx, next_undo) =
                if let Some((from_sid, from_fi)) = undo_target {
                    (from_sid, from_fi, None)
                } else if let Some(cur_sid) = g.file.position.song_id.clone() {
                    let Some(cur_idx) = sl.song_ids.iter().position(|id| id == &cur_sid) else {
                        return Ok(ChangeEffect::default());
                    };
                    let next_idx = cur_idx as isize + dir as isize;
                    if next_idx < 0 || next_idx as usize >= sl.song_ids.len() {
                        return Ok(ChangeEffect::default());
                    }
                    let next_sid = sl.song_ids[next_idx as usize].clone();
                    let undo = SongNavUndo {
                        direction: dir,
                        from_song_id: cur_sid,
                        from_flow_index: g.file.position.flow_index,
                        moved_scene_in_new_song: false,
                    };
                    (next_sid, 0, Some(undo))
                } else if dir > 0 {
                    // パッチ単体モードから「次の曲」を押したときはセットリストの先頭の曲を開く
                    (sl.song_ids[0].clone(), 0, None)
                } else {
                    return Ok(ChangeEffect::default());
                };

            let Some(song) = g
                .file
                .songs
                .iter()
                .find(|s| s.id == target_song_id)
                .cloned()
            else {
                return Ok(ChangeEffect::default());
            };
            if song.flow.is_empty() {
                return Ok(ChangeEffect::default());
            }
            let fi = target_flow_idx.min(song.flow.len() - 1);
            let scene_id = song.flow[fi].clone();
            let patch_changed = g.file.position.patch_id != song.patch_id;

            g.file.position.song_id = Some(song.id);
            g.file.position.flow_index = fi;
            g.file.position.patch_id = song.patch_id;
            g.file.position.scene_id = scene_id.clone();
            g.song_undo = next_undo;

            let idx = g.active_patch_idx();
            if let Some(scene) = g.file.patches[idx]
                .scenes
                .iter()
                .find(|s| s.id == scene_id)
                .cloned()
            {
                apply_scene_to_graph(&mut g.file.patches[idx].graph.nodes, &scene);
            }
            if patch_changed {
                if prev_wav_on {
                    ensure_wav_on(&mut g.file.patches[idx].graph.nodes);
                }
            } else {
                Self::push_scene_to_shared(&mut g, &self.res);
            }
            (true, patch_changed)
        };
        if !moved {
            return Ok(ChangeEffect::default());
        }
        if patch_changed {
            self.rebuild_active_patch_rig()?;
        }
        self.save();
        Ok(ChangeEffect {
            patch_changed,
            graph_changed: true,
            live_changed: true,
            ..Default::default()
        })
    }

    // ---------------------------------------------------------------- パッチ CRUD

    pub fn create_patch(&self, name: &str) -> Result<(String, ChangeEffect)> {
        let name = name.trim();
        if name.is_empty() {
            bail!("パッチ名が空である");
        }
        let prev_wav_on = self.wav_on();
        let pid = {
            let mut g = self.inner.lock().unwrap();
            g.file.next_patch_id += 1;
            let pid = format!("p{}", g.file.next_patch_id);
            let mut graph = initial(&self.samples);
            if prev_wav_on {
                ensure_wav_on(&mut graph.nodes);
            }
            let scene_nodes = scene_nodes_from_graph(&graph.nodes);
            let patch = Patch {
                id: pid.clone(),
                name: name.to_string(),
                graph,
                scenes: vec![Scene {
                    id: "s1".into(),
                    name: "Scene 1".into(),
                    color: DEFAULT_SCENE_COLOR.into(),
                    nodes: scene_nodes,
                }],
                next_scene_id: 1,
                midi_overrides: BTreeMap::new(),
            };
            g.file.patches.push(patch);
            g.file.position.song_id = None;
            g.file.position.flow_index = 0;
            g.file.position.patch_id = pid.clone();
            g.file.position.scene_id = "s1".into();
            g.song_undo = None;
            pid
        };
        self.rebuild_active_patch_rig()?;
        self.save();
        Ok((
            pid,
            ChangeEffect {
                patch_changed: true,
                graph_changed: true,
                live_changed: true,
                ..Default::default()
            },
        ))
    }

    pub fn duplicate_patch(
        &self,
        patch_id: &str,
        name: Option<&str>,
    ) -> Result<(String, ChangeEffect)> {
        let pid = {
            let mut g = self.inner.lock().unwrap();
            let Some(src) = g.file.patches.iter().find(|p| p.id == patch_id).cloned() else {
                bail!("知らないパッチ: {patch_id}");
            };
            g.file.next_patch_id += 1;
            let pid = format!("p{}", g.file.next_patch_id);
            let new_name = name
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("{} コピー", src.name));
            let first_scene = src.scenes[0].id.clone();
            let mut copy = src;
            copy.id = pid.clone();
            copy.name = new_name;
            g.file.patches.push(copy);
            g.file.position.song_id = None;
            g.file.position.flow_index = 0;
            g.file.position.patch_id = pid.clone();
            g.file.position.scene_id = first_scene;
            g.song_undo = None;
            pid
        };
        self.rebuild_active_patch_rig()?;
        self.save();
        Ok((
            pid,
            ChangeEffect {
                patch_changed: true,
                graph_changed: true,
                live_changed: true,
                ..Default::default()
            },
        ))
    }

    pub fn rename_patch(&self, patch_id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            bail!("パッチ名が空である");
        }
        let mut g = self.inner.lock().unwrap();
        let Some(p) = g.file.patches.iter_mut().find(|p| p.id == patch_id) else {
            bail!("知らないパッチ: {patch_id}");
        };
        p.name = name.to_string();
        drop(g);
        self.save();
        Ok(())
    }

    pub fn delete_patch(&self, patch_id: &str, force: bool) -> Result<ChangeEffect> {
        let (was_active, remaining_pid) = {
            let mut g = self.inner.lock().unwrap();
            if g.file.patches.len() <= 1 {
                bail!("最後のパッチは削除できない");
            }
            if !g.file.patches.iter().any(|p| p.id == patch_id) {
                bail!("知らないパッチ: {patch_id}");
            }
            let used_by: Vec<String> = g
                .file
                .songs
                .iter()
                .filter(|s| s.patch_id == patch_id)
                .map(|s| s.name.clone())
                .collect();
            if !used_by.is_empty() && !force {
                bail!("曲（{}）で使っているため確認が必要", used_by.join("・"));
            }
            g.file.patches.retain(|p| p.id != patch_id);
            let removed_songs: HashSet<String> = g
                .file
                .songs
                .iter()
                .filter(|s| s.patch_id == patch_id)
                .map(|s| s.id.clone())
                .collect();
            g.file.songs.retain(|s| s.patch_id != patch_id);
            for sl in &mut g.file.setlists {
                sl.song_ids.retain(|id| !removed_songs.contains(id));
            }
            let was_active = g.file.position.patch_id == patch_id;
            let next_pid = if was_active {
                let first_pid = g.file.patches[0].id.clone();
                let first_sid = g.file.patches[0].scenes[0].id.clone();
                g.file.position.song_id = None;
                g.file.position.flow_index = 0;
                g.file.position.patch_id = first_pid.clone();
                g.file.position.scene_id = first_sid;
                g.song_undo = None;
                Some(first_pid)
            } else {
                None
            };
            if let Some(sid) = &g.file.position.song_id
                && removed_songs.contains(sid)
            {
                g.file.position.song_id = None;
                g.file.position.flow_index = 0;
            }
            (was_active, next_pid)
        };
        if was_active && remaining_pid.is_some() {
            let mut g = self.inner.lock().unwrap();
            let idx = g.active_patch_idx();
            let sc = g.file.patches[idx].scenes[0].clone();
            apply_scene_to_graph(&mut g.file.patches[idx].graph.nodes, &sc);
            drop(g);
            self.rebuild_active_patch_rig()?;
        }
        self.save();
        Ok(ChangeEffect {
            patch_changed: was_active,
            graph_changed: was_active,
            live_changed: true,
            ..Default::default()
        })
    }

    // ---------------------------------------------------------------- シーン CRUD

    /// 今のシーンを複製して追加し、そのシーンへ移る
    pub fn add_scene(&self, name: Option<&str>, color: Option<&str>) -> Result<String> {
        let mut g = self.inner.lock().unwrap();
        let cur_nodes = scene_nodes_from_graph(&g.active_patch().graph.nodes);
        let p = g.active_patch_mut();
        p.next_scene_id += 1;
        let sid = format!("s{}", p.next_scene_id);
        let scene_name = name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("Scene {}", p.scenes.len() + 1));
        let scene_color = color
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_SCENE_COLOR)
            .to_string();
        p.scenes.push(Scene {
            id: sid.clone(),
            name: scene_name,
            color: scene_color,
            nodes: cur_nodes,
        });
        g.file.position.scene_id = sid.clone();
        drop(g);
        self.save();
        Ok(sid)
    }

    pub fn rename_scene(&self, scene_id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            bail!("シーン名が空である");
        }
        let mut g = self.inner.lock().unwrap();
        let p = g.active_patch_mut();
        let Some(sc) = p.scenes.iter_mut().find(|s| s.id == scene_id) else {
            bail!("知らないシーン: {scene_id}");
        };
        sc.name = name.to_string();
        drop(g);
        self.save();
        Ok(())
    }

    pub fn set_scene_color(&self, scene_id: &str, color: &str) -> Result<()> {
        let color = color.trim();
        if color.is_empty() {
            bail!("色が空である");
        }
        let mut g = self.inner.lock().unwrap();
        let p = g.active_patch_mut();
        let Some(sc) = p.scenes.iter_mut().find(|s| s.id == scene_id) else {
            bail!("知らないシーン: {scene_id}");
        };
        sc.color = color.to_string();
        drop(g);
        self.save();
        Ok(())
    }

    pub fn reorder_scenes(&self, scene_ids: &[String]) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let p = g.active_patch_mut();
        if scene_ids.len() != p.scenes.len() {
            bail!("シーンの数が一致しない");
        }
        let mut by_id: BTreeMap<String, Scene> =
            p.scenes.drain(..).map(|s| (s.id.clone(), s)).collect();
        for id in scene_ids {
            let Some(sc) = by_id.remove(id) else {
                bail!("知らないシーン: {id}");
            };
            p.scenes.push(sc);
        }
        drop(g);
        self.save();
        Ok(())
    }

    pub fn delete_scene(&self, scene_id: &str) -> Result<ChangeEffect> {
        let mut g = self.inner.lock().unwrap();
        let pid = g.file.position.patch_id.clone();
        let active_changed = {
            let p = g.active_patch_mut();
            if p.scenes.len() <= 1 {
                bail!("最後のシーンは削除できない");
            }
            let Some(pos) = p.scenes.iter().position(|s| s.id == scene_id) else {
                bail!("知らないシーン: {scene_id}");
            };
            p.scenes.remove(pos);
            p.midi_overrides.retain(|_, ov| {
                if matches!(&ov.short, Some(MidiAction::SelectScene { scene_id: s }) if s == scene_id) {
                    ov.short = None;
                }
                if matches!(&ov.long, Some(MidiAction::SelectScene { scene_id: s }) if s == scene_id) {
                    ov.long = None;
                }
                ov.short.is_some() || ov.long.is_some()
            });
            let fallback_id = p.scenes[pos.min(p.scenes.len() - 1)].id.clone();
            if g.file.position.scene_id == scene_id {
                g.file.position.scene_id = fallback_id;
                true
            } else {
                false
            }
        };
        let fallback_scene_id = g.active_patch().scenes[0].id.clone();
        for song in &mut g.file.songs {
            if song.patch_id == pid {
                song.flow.retain(|sid| sid != scene_id);
                if song.flow.is_empty() {
                    song.flow.push(fallback_scene_id.clone());
                }
            }
        }
        if let Some(sid) = g.file.position.song_id.clone()
            && let Some(song) = g.file.songs.iter().find(|s| s.id == sid).cloned()
        {
            if g.file.position.flow_index >= song.flow.len() {
                g.file.position.flow_index = song.flow.len() - 1;
            }
            g.file.position.scene_id = song.flow[g.file.position.flow_index].clone();
        }
        if active_changed {
            let idx = g.active_patch_idx();
            let sid = g.file.position.scene_id.clone();
            if let Some(sc) = g.file.patches[idx]
                .scenes
                .iter()
                .find(|s| s.id == sid)
                .cloned()
            {
                apply_scene_to_graph(&mut g.file.patches[idx].graph.nodes, &sc);
                Self::push_scene_to_shared(&mut g, &self.res);
            }
        }
        drop(g);
        self.save();
        Ok(ChangeEffect {
            patch_changed: false,
            graph_changed: active_changed,
            live_changed: true,
            ..Default::default()
        })
    }

    /// 今のシーンのつまみ・ON/OFF を、同じパッチ内の全シーンに反映する
    pub fn apply_scene_to_all(&self) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let snapshot = scene_nodes_from_graph(&g.active_patch().graph.nodes);
        let p = g.active_patch_mut();
        for sc in &mut p.scenes {
            sc.nodes = snapshot.clone();
        }
        drop(g);
        self.save();
        Ok(())
    }

    // ---------------------------------------------------------------- 曲・セットリスト CRUD

    pub fn create_song(&self, name: &str, patch_id: &str) -> Result<(String, ChangeEffect)> {
        let name = name.trim();
        if name.is_empty() {
            bail!("曲名が空である");
        }
        let sid = {
            let mut g = self.inner.lock().unwrap();
            let Some(patch) = g.file.patches.iter().find(|p| p.id == patch_id) else {
                bail!("知らないパッチ: {patch_id}");
            };
            let first_scene = patch.scenes[0].id.clone();
            g.file.next_song_id += 1;
            let sid = format!("song{}", g.file.next_song_id);
            g.file.songs.push(Song {
                id: sid.clone(),
                name: name.to_string(),
                patch_id: patch_id.to_string(),
                flow: vec![first_scene],
            });
            let sl_id = g.file.position.setlist_id.clone();
            if let Some(sl) = g.file.setlists.iter_mut().find(|s| s.id == sl_id) {
                sl.song_ids.push(sid.clone());
            }
            sid
        };
        let eff = self.select_song(&sid, Some(0))?;
        Ok((sid, eff))
    }

    pub fn update_song(
        &self,
        song_id: &str,
        name: Option<&str>,
        patch_id: Option<&str>,
    ) -> Result<ChangeEffect> {
        let prev_wav_on = self.wav_on();
        let patch_changed = {
            let mut g = self.inner.lock().unwrap();
            let new_patch_first_scene = if let Some(pid) = patch_id {
                let Some(p) = g.file.patches.iter().find(|p| p.id == pid) else {
                    bail!("知らないパッチ: {pid}");
                };
                Some((pid.to_string(), p.scenes[0].id.clone()))
            } else {
                None
            };
            let Some(song) = g.file.songs.iter_mut().find(|s| s.id == song_id) else {
                bail!("知らない曲: {song_id}");
            };
            if let Some(n) = name {
                let n = n.trim();
                if n.is_empty() {
                    bail!("曲名が空である");
                }
                song.name = n.to_string();
            }
            let mut switched_patch = false;
            if let Some((pid, first_scene)) = new_patch_first_scene
                && song.patch_id != pid
            {
                song.patch_id = pid.clone();
                song.flow = vec![first_scene.clone()];
                if g.file.position.song_id.as_deref() == Some(song_id) {
                    switched_patch = g.file.position.patch_id != pid;
                    g.file.position.patch_id = pid;
                    g.file.position.flow_index = 0;
                    g.file.position.scene_id = first_scene;
                    g.song_undo = None;
                }
            }
            if switched_patch {
                let idx = g.active_patch_idx();
                let sc = g.file.patches[idx].scenes[0].clone();
                apply_scene_to_graph(&mut g.file.patches[idx].graph.nodes, &sc);
                if prev_wav_on {
                    ensure_wav_on(&mut g.file.patches[idx].graph.nodes);
                }
            }
            switched_patch
        };
        if patch_changed {
            self.rebuild_active_patch_rig()?;
        }
        self.save();
        Ok(ChangeEffect {
            patch_changed,
            graph_changed: patch_changed,
            live_changed: true,
            ..Default::default()
        })
    }

    pub fn reorder_songs(&self, song_ids: &[String]) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let valid: HashSet<String> = g.file.songs.iter().map(|s| s.id.clone()).collect();
        for id in song_ids {
            if !valid.contains(id) {
                bail!("知らない曲: {id}");
            }
        }
        let sl_id = g.file.position.setlist_id.clone();
        let Some(sl) = g.file.setlists.iter_mut().find(|s| s.id == sl_id) else {
            bail!("セットリストが見つからない");
        };
        if song_ids.len() != sl.song_ids.len() {
            bail!("曲数が一致しない");
        }
        sl.song_ids = song_ids.to_vec();
        drop(g);
        self.save();
        Ok(())
    }

    pub fn delete_song(&self, song_id: &str) -> Result<ChangeEffect> {
        let mut g = self.inner.lock().unwrap();
        if !g.file.songs.iter().any(|s| s.id == song_id) {
            bail!("知らない曲: {song_id}");
        }
        g.file.songs.retain(|s| s.id != song_id);
        for sl in &mut g.file.setlists {
            sl.song_ids.retain(|id| id != song_id);
        }
        if g.file.position.song_id.as_deref() == Some(song_id) {
            g.file.position.song_id = None;
            g.file.position.flow_index = 0;
            g.song_undo = None;
        }
        drop(g);
        self.save();
        Ok(ChangeEffect {
            patch_changed: false,
            graph_changed: false,
            live_changed: true,
            ..Default::default()
        })
    }

    pub fn set_song_flow(&self, song_id: &str, flow: &[String]) -> Result<ChangeEffect> {
        if flow.is_empty() {
            bail!("曲の流れは 1 つ以上必要である");
        }
        let mut g = self.inner.lock().unwrap();
        let Some(song) = g.file.songs.iter().find(|s| s.id == song_id).cloned() else {
            bail!("知らない曲: {song_id}");
        };
        let Some(patch) = g.file.patches.iter().find(|p| p.id == song.patch_id) else {
            bail!("パッチが見つからない");
        };
        let valid: HashSet<&str> = patch.scenes.iter().map(|s| s.id.as_str()).collect();
        for sid in flow {
            if !valid.contains(sid.as_str()) {
                bail!("このパッチに無いシーン: {sid}");
            }
        }
        if let Some(s) = g.file.songs.iter_mut().find(|s| s.id == song_id) {
            s.flow = flow.to_vec();
        }
        let mut graph_changed = false;
        if g.file.position.song_id.as_deref() == Some(song_id) {
            if g.file.position.flow_index >= flow.len() {
                g.file.position.flow_index = flow.len() - 1;
            }
            let target_sid = flow[g.file.position.flow_index].clone();
            if g.file.position.scene_id != target_sid {
                g.file.position.scene_id = target_sid.clone();
                let idx = g.active_patch_idx();
                if let Some(sc) = g.file.patches[idx]
                    .scenes
                    .iter()
                    .find(|s| s.id == target_sid)
                    .cloned()
                {
                    apply_scene_to_graph(&mut g.file.patches[idx].graph.nodes, &sc);
                    Self::push_scene_to_shared(&mut g, &self.res);
                    graph_changed = true;
                }
            }
        }
        drop(g);
        self.save();
        Ok(ChangeEffect {
            patch_changed: false,
            graph_changed,
            live_changed: true,
            ..Default::default()
        })
    }

    // ---------------------------------------------------------------- MIDI 設定 CRUD & タップテンポ

    pub fn add_midi_switch(
        &self,
        label: Option<&str>,
        trigger: MidiTrigger,
        short: MidiAction,
        long: MidiAction,
    ) -> Result<String> {
        if short.is_patch_specific() || long.is_patch_specific() {
            bail!("機材やシーンを指す機能はパッチごとの上書きで指定する");
        }
        let mut g = self.inner.lock().unwrap();
        g.file.next_switch_id += 1;
        let id = format!("sw{}", g.file.next_switch_id);
        let label = label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("スイッチ {}", g.file.midi_switches.len() + 1));
        g.file.midi_switches.push(MidiSwitch {
            id: id.clone(),
            label,
            trigger,
            short,
            long,
        });
        drop(g);
        self.save();
        Ok(id)
    }

    pub fn update_midi_switch(
        &self,
        id: &str,
        label: Option<String>,
        trigger: Option<MidiTrigger>,
        short: Option<MidiAction>,
        long: Option<MidiAction>,
    ) -> Result<()> {
        if short.as_ref().is_some_and(MidiAction::is_patch_specific)
            || long.as_ref().is_some_and(MidiAction::is_patch_specific)
        {
            bail!("機材やシーンを指す機能はパッチごとの上書きで指定する");
        }
        let mut g = self.inner.lock().unwrap();
        let Some(sw) = g.file.midi_switches.iter_mut().find(|s| s.id == id) else {
            bail!("知らないスイッチ: {id}");
        };
        if let Some(l) = label {
            let t = l.trim();
            if !t.is_empty() {
                sw.label = t.to_string();
            }
        }
        if let Some(tr) = trigger {
            sw.trigger = tr;
        }
        if let Some(s) = short {
            sw.short = s;
        }
        if let Some(l) = long {
            sw.long = l;
        }
        drop(g);
        self.save();
        Ok(())
    }

    pub fn remove_midi_switch(&self, id: &str) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let before = g.file.midi_switches.len();
        g.file.midi_switches.retain(|s| s.id != id);
        if g.file.midi_switches.len() == before {
            bail!("知らないスイッチ: {id}");
        }
        for p in &mut g.file.patches {
            p.midi_overrides.remove(id);
        }
        drop(g);
        self.save();
        Ok(())
    }

    pub fn set_patch_midi_override(
        &self,
        patch_id: &str,
        switch_id: &str,
        ov: MidiOverride,
    ) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        if !g.file.midi_switches.iter().any(|s| s.id == switch_id) {
            bail!("知らないスイッチ: {switch_id}");
        }
        let Some(patch) = g.file.patches.iter().find(|p| p.id == patch_id) else {
            bail!("知らないパッチ: {patch_id}");
        };
        for act in [&ov.short, &ov.long].into_iter().flatten() {
            match act {
                MidiAction::SelectScene { scene_id }
                    if !patch.scenes.iter().any(|s| &s.id == scene_id) =>
                {
                    bail!("パッチに無いシーン: {scene_id}");
                }
                MidiAction::ToggleBypass { node_id }
                    if !patch.graph.nodes.iter().any(|n| &n.id == node_id) =>
                {
                    bail!("パッチに無いノード: {node_id}");
                }
                _ => {}
            }
        }
        let patch = g
            .file
            .patches
            .iter_mut()
            .find(|p| p.id == patch_id)
            .unwrap();
        if ov.short.is_none() && ov.long.is_none() {
            patch.midi_overrides.remove(switch_id);
        } else {
            patch.midi_overrides.insert(switch_id.to_string(), ov);
        }
        drop(g);
        self.save();
        Ok(())
    }

    /// タップテンポ（ms）を現在パッチのディレイ（`delay` / `dm2`）に適用する
    pub fn apply_tap_tempo(&self, interval_ms: f64) -> Vec<(String, String, f64)> {
        let targets: Vec<(String, String, f64)> = {
            let g = self.inner.lock().unwrap();
            g.active_patch()
                .graph
                .nodes
                .iter()
                .filter_map(|n| match n.kind.as_str() {
                    "delay" => Some((
                        n.id.clone(),
                        "time".to_string(),
                        interval_ms.clamp(20.0, 2000.0),
                    )),
                    "dm2" => {
                        let delay_sec = (interval_ms / 1000.0).clamp(0.020, 0.300);
                        let rate = ((0.300 - delay_sec) / (0.300 - 0.020)).clamp(0.0, 1.0);
                        Some((n.id.clone(), "repeat_rate".to_string(), rate))
                    }
                    _ => None,
                })
                .collect()
        };
        let mut applied = Vec::new();
        for (id, param, v) in targets {
            if let Ok(clamped) = self.set_param(&id, &param, v) {
                applied.push((id, param, clamped));
            }
        }
        applied
    }

    /// MIDI アクション（短押し / 長押し / テスト）を 1 回実行する
    pub fn execute_midi_action(&self, action: &MidiAction) -> Result<ChangeEffect> {
        match action {
            MidiAction::None => Ok(ChangeEffect::default()),
            MidiAction::PrevScene => self.step_scene(-1),
            MidiAction::NextScene => self.step_scene(1),
            MidiAction::PrevSong => self.step_song(-1),
            MidiAction::NextSong => self.step_song(1),
            MidiAction::SelectScene { scene_id } => self.select_scene(scene_id),
            MidiAction::ToggleBypass { node_id } => {
                let next_bypass = {
                    let g = self.inner.lock().unwrap();
                    let Some(n) = g
                        .active_patch()
                        .graph
                        .nodes
                        .iter()
                        .find(|n| n.id == *node_id)
                    else {
                        return Ok(ChangeEffect::default());
                    };
                    !n.bypass
                };
                self.set_bypass(node_id, next_bypass)?;
                Ok(ChangeEffect {
                    graph_changed: true,
                    ..Default::default()
                })
            }
            MidiAction::BoostToggle => {
                self.toggle_boost();
                Ok(ChangeEffect {
                    live_changed: true,
                    ..Default::default()
                })
            }
            MidiAction::TapTempo => Ok(ChangeEffect::default()),
        }
    }

    /// 受け取った曲・パッチの整合性を保ったまま全ファイルを再正規化する（テスト用にも使用）
    pub fn renormalize_for_test(&self) {
        let mut g = self.inner.lock().unwrap();
        let res = self.res.clone();
        let samples = self.samples.clone();
        normalize_live(&mut g.file, &res, &samples, true);
    }
}

fn ensure_wav_on(nodes: &mut [super::model::NodeDesc]) {
    for n in nodes {
        if n.kind == INPUT && n.port == WAV {
            n.bypass = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use super::*;
    use crate::assets::wav::Sample;
    use crate::nodes::Resources;
    use crate::realtime::MAX_BLOCK;

    fn test_store(demo: bool) -> GraphStore {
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
        GraphStore::load_with_options(None, res, samples, MAX_BLOCK, demo).unwrap()
    }

    #[test]
    fn legacy_graph_json_loads_as_single_patch_and_scene() {
        let dir = std::env::temp_dir().join(format!("vertfx-legacy-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("graph.json");

        std::fs::write(
            &path,
            r#"{
                "nodes": [
                    { "id": "n1", "kind": "input", "x": 10, "y": 20, "port": "wav", "sample": "riff1" },
                    { "id": "n3", "kind": "ts808", "x": 100, "y": 20, "bypass": false, "params": { "drive": 0.8 } },
                    { "id": "n2", "kind": "output", "x": 200, "y": 20, "port": "browser" }
                ],
                "cables": [
                    { "id": "c1", "from": "n1", "to": "n3" },
                    { "id": "c2", "from": "n3", "to": "n2" }
                ],
                "next_id": 3,
                "buffer_size": 256
            }"#,
        )
        .unwrap();

        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
        });
        let samples = Arc::new(vec![Arc::new(Sample {
            name: "riff1".into(),
            path: PathBuf::from("riff1"),
            frames: vec![0.0; 128],
            source_rate: 48000,
            source_channels: 1,
        })]);
        let store = GraphStore::load(Some(&path), res, samples, MAX_BLOCK).unwrap();
        let view = store.live_view();
        assert_eq!(view.patches.len(), 1);
        assert_eq!(view.patches[0].scenes.len(), 1);
        assert_eq!(store.buffer_size(), Some(256));
        let graph = store.view();
        assert_eq!(graph["nodes"].as_array().unwrap().len(), 3);
        assert_eq!(graph["cables"].as_array().unwrap().len(), 2);
        assert!((graph["nodes"][1]["params"]["drive"].as_f64().unwrap() - 0.8).abs() < 1e-6);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_json_is_not_discarded_silently() {
        let dir = std::env::temp_dir().join(format!("vertfx-corrupt-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("graph.json");
        std::fs::write(&path, "{ invalid json").unwrap();

        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
        });
        let samples = Arc::new(vec![]);
        let err = GraphStore::load(Some(&path), res, samples, MAX_BLOCK);
        assert!(err.is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn song_navigation_stops_at_edges_and_returns_to_previous_scene() {
        let store = test_store(true);
        // 曲 1 (flow len=5) の index 2 まで進む
        store.step_scene(1).unwrap();
        store.step_scene(1).unwrap();
        assert_eq!(store.live_view().position.song_id.as_deref(), Some("song1"));
        assert_eq!(store.live_view().position.flow_index, 2);

        // 先頭で前へ戻しても端で止まる、末尾で次へ進んでも止まる
        store.step_song(-1).unwrap();
        assert_eq!(store.live_view().position.song_id.as_deref(), Some("song1"));

        // 次の曲（曲 2）へ行くと先頭（flow_index=0）から始まる
        store.step_song(1).unwrap();
        assert_eq!(store.live_view().position.song_id.as_deref(), Some("song2"));
        assert_eq!(store.live_view().position.flow_index, 0);

        // シーンを動かさずに反対向きへ戻すと、曲 1 の元いた位置（index=2）に戻る
        store.step_song(-1).unwrap();
        assert_eq!(store.live_view().position.song_id.as_deref(), Some("song1"));
        assert_eq!(store.live_view().position.flow_index, 2);

        // もう一度曲 2 へ行き、シーンを 1 つ進めてから戻すと曲 1 の先頭（0）になる
        store.step_song(1).unwrap();
        store.step_scene(1).unwrap();
        assert_eq!(store.live_view().position.flow_index, 1);
        store.step_song(-1).unwrap();
        assert_eq!(store.live_view().position.song_id.as_deref(), Some("song1"));
        assert_eq!(store.live_view().position.flow_index, 0);
    }

    #[test]
    fn midi_override_resolution_and_node_sync_across_scenes() {
        let store = test_store(true);
        // 機材を足すと全シーンに入り、消すと全シーンから消える
        let added = store.add_node("bd2", 10.0, 20.0).unwrap();
        store.set_param(&added, "gain", 0.9).unwrap();
        store.select_scene("s2").unwrap();
        let g = store.view();
        let node_in_s2 = g["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == added)
            .unwrap();
        // シーン 2 では初期値のまま（0.5）
        assert!((node_in_s2["params"]["gain"].as_f64().unwrap() - 0.5).abs() < 1e-6);

        // 全シーンに反映
        store.set_param(&added, "gain", 0.88).unwrap();
        store.apply_scene_to_all().unwrap();
        store.select_scene("s1").unwrap();
        let g1 = store.view();
        let node_in_s1 = g1["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == added)
            .unwrap();
        assert!((node_in_s1["params"]["gain"].as_f64().unwrap() - 0.88).abs() < 1e-6);

        // パッチ上書きの解決
        store
            .set_patch_midi_override(
                "p1",
                "sw3",
                MidiOverride {
                    short: Some(MidiAction::SelectScene {
                        scene_id: "s4".into(),
                    }),
                    long: None,
                },
            )
            .unwrap();
        let sw3 = store
            .midi_switches()
            .into_iter()
            .find(|s| s.id == "sw3")
            .unwrap();
        let (short, long) = store.resolve_switch_actions(&sw3);
        assert_eq!(
            short,
            MidiAction::SelectScene {
                scene_id: "s4".into()
            }
        );
        assert_eq!(long, MidiAction::None);

        // 別のパッチへ移ると共通設定に戻る
        store.select_patch("p2").unwrap();
        let (short2, _) = store.resolve_switch_actions(&sw3);
        assert_eq!(short2, MidiAction::BoostToggle);
    }

    #[test]
    fn save_writes_atomically_and_reloads() {
        let dir = std::env::temp_dir().join(format!("vertfx-store-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("graph.json");

        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
        });
        let samples = Arc::new(vec![Arc::new(Sample {
            name: "s".into(),
            path: PathBuf::from("s"),
            frames: vec![0.0; 128],
            source_rate: 48000,
            source_channels: 1,
        })]);

        let store = GraphStore::load(Some(&path), res.clone(), samples.clone(), MAX_BLOCK).unwrap();
        store.set_buffer_size(256);
        assert!(path.exists());
        assert!(!path.with_extension("json.tmp").exists());

        let reloaded = GraphStore::load(Some(&path), res, samples, MAX_BLOCK).unwrap();
        assert_eq!(reloaded.buffer_size(), Some(256));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
