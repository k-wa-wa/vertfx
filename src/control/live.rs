//! パッチ・シーン・曲・スイッチの操作（制御スレッドで動く）。
//!
//! 同じパッチの中のシーンの切り替えは、つまみと ON / OFF の原子変数を書き換えるだけで行う。
//! パッチの切り替えは、新しい部品を先に作ってから、配線の変更と同じ短い絞りで差し替える。

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::Ordering;
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use vertfx_dsp::circuits::dm2::delay_and_clock;

use super::foot::Registered;
use super::library::{
    Action, COLORS, Nav, Patch, Position, Press, Scene, Song, Switch, Trigger, has_scene_power,
};
use super::model::{BROWSER, INPUT, NodeDesc, OUTPUT, SWITCHER, WAV};
use super::store::{GraphStore, Inner, Live, make_shared, send};
use crate::nodes::Display;
use crate::realtime::rig::{Cmd, Slot};

/// 音量ブーストの量
const BOOST_DB: f32 = 3.0;
/// タップテンポの間隔の上限（ディレイの時間の上限と同じ）
const MAX_BEAT: Duration = Duration::from_secs(2);
/// 平均を取る間隔の数
const BEATS: usize = 4;
/// 足すスイッチが踏まれるのを待つ時間
const LEARN_WAIT: Duration = Duration::from_secs(30);
/// 名前の長さの上限（文字）
const MAX_NAME: usize = 40;

/// 画面からの操作（WebSocket の `{ t: "live", op: { op: … } }`）
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum LiveOp {
    GotoPatch {
        patch: String,
    },
    GotoScene {
        scene: String,
    },
    GotoSong {
        song: String,
    },
    /// 開いている曲の、流れの step 番目（0 始まり）へ
    GotoStep {
        step: usize,
    },
    CloseSong,
    /// from があれば複製、無ければ今の入出力だけを置いたパッチを作る。作ったパッチを開く
    PatchAdd {
        name: String,
        #[serde(default)]
        from: Option<String>,
    },
    PatchRename {
        id: String,
        name: String,
    },
    /// 曲で使っているパッチは、with_songs が true のときだけ曲ごと消す
    PatchRemove {
        id: String,
        #[serde(default)]
        with_songs: bool,
    },
    /// 今のシーン（他のパッチなら最後のシーン）の複製を足す
    SceneAdd {
        patch: String,
    },
    SceneUpdate {
        id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        color: Option<String>,
    },
    SceneMove {
        id: String,
        to: usize,
    },
    SceneRemove {
        id: String,
    },
    /// 機材の今の設定を、今のパッチの全部のシーンに反映する
    SceneSpread {
        node: String,
    },
    SongAdd {
        name: String,
        patch: String,
    },
    /// パッチを替えると、流れは新しいパッチのシーンを順に並べたものになる
    SongUpdate {
        id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        patch: Option<String>,
    },
    SongMove {
        id: String,
        to: usize,
    },
    SongRemove {
        id: String,
    },
    FlowAdd {
        song: String,
        scene: String,
    },
    FlowMove {
        song: String,
        from: usize,
        to: usize,
    },
    FlowRemove {
        song: String,
        at: usize,
    },
    /// patch があればそのパッチだけの割り当て。その action を省くと「全パッチ共通」に戻す
    SwitchAssign {
        id: String,
        press: Press,
        #[serde(default)]
        action: Option<Action>,
        #[serde(default)]
        patch: Option<String>,
    },
    SwitchRemove {
        id: String,
    },
    /// 次に踏まれた番号を、スイッチとして覚える
    Learn {
        on: bool,
    },
}

/// 短押しで行ったことの取り消し方
#[derive(Clone, Debug)]
pub enum Undo {
    Nav(Nav),
    Power {
        node: String,
        bypass: bool,
    },
    Param {
        node: String,
        param: String,
        v: f64,
    },
    Boost(f32),
    Tap {
        beats: Vec<Instant>,
        params: Vec<(String, &'static str, f64)>,
    },
}

/// スイッチを覚えようとした結果
#[derive(Debug, PartialEq)]
pub enum Learned {
    /// 待っていない
    Idle,
    Added,
    /// もう登録してある
    Known(String),
}

impl GraphStore {
    pub fn live_op(&self, op: LiveOp) -> Result<()> {
        let _ops = self.ops.lock().unwrap();
        match op {
            LiveOp::GotoPatch { patch } => {
                let nav = self.first_scene_of(&patch)?;
                self.go(nav)?;
            }
            LiveOp::GotoScene { scene } => {
                let mut nav = self.inner().nav.clone();
                if !self.inner().lib.goto_scene(&mut nav, &scene) {
                    bail!("指定したシーンが見つかりません: {scene}");
                }
                self.go(nav)?;
            }
            LiveOp::GotoSong { song } => self.open_song(&song, 0)?,
            LiveOp::GotoStep { step } => {
                let song = self.inner().nav.pos.song.clone();
                let song = song.ok_or_else(|| anyhow!("曲を開いていません"))?;
                self.open_song(&song, step)?;
            }
            LiveOp::CloseSong => {
                let pos = self.inner().nav.pos.clone();
                self.go(Nav::at(Position {
                    song: None,
                    step: 0,
                    ..pos
                }))?;
            }
            LiveOp::PatchAdd { name, from } => {
                let id = self.add_patch(&name, from.as_deref())?;
                self.go(self.first_scene_of(&id)?)?;
            }
            LiveOp::PatchRemove { id, with_songs } => self.remove_patch(&id, with_songs)?,
            LiveOp::SceneRemove { id } => self.remove_scene(&id)?,
            LiveOp::SongUpdate { id, name, patch } => self.update_song(&id, name, patch)?,
            LiveOp::FlowRemove { song, at } => {
                let target = {
                    let mut g = self.inner();
                    let here = g.nav.pos.song.as_ref() == Some(&song) && g.nav.pos.step == at;
                    edit(
                        &mut g,
                        LiveOp::FlowRemove {
                            song: song.clone(),
                            at,
                        },
                    )?;
                    // 今いる項目を外したら、詰めた後のその場所のシーンへ移る（寄り道のまま残さない）
                    here.then(|| g.lib.song_at(&song, g.nav.pos.step)).flatten()
                };
                if let Some(pos) = target {
                    self.go(Nav::at(pos))?;
                }
            }
            LiveOp::SceneSpread { node } => {
                let mut g = self.inner();
                let kind = g.patch().nodes.iter().find(|n| n.id == node);
                let kind = kind.map(|n| n.kind.clone());
                let kind = kind.ok_or_else(|| anyhow!("対象の機材が見つかりません: {node}"))?;
                // ON / OFF（スイッチャーのループを含む）はシーンの組み立てそのものなので写さない
                let knobs: Vec<&str> = self
                    .res
                    .params_of(&kind)
                    .unwrap_or(&[])
                    .iter()
                    .filter(|s| s.display != Display::Switch)
                    .map(|s| s.id)
                    .collect();
                g.patch_mut().spread_params(&node, &knobs);
            }
            LiveOp::SongRemove { id } => {
                let mut g = self.inner();
                find(&mut g.lib.songs, |s| s.id == id, "曲")?;
                if g.nav.pos.song.as_ref() == Some(&id) {
                    g.nav.pos.song = None;
                    g.nav.pos.step = 0;
                }
                g.nav = Nav::at(g.nav.pos.clone());
                g.lib.songs.retain(|s| s.id != id);
                g.lib
                    .setlists
                    .iter_mut()
                    .for_each(|l| l.songs.retain(|s| *s != id));
            }
            LiveOp::Learn { on } => {
                self.inner().learn_until = on.then(|| Instant::now() + LEARN_WAIT);
                return Ok(());
            }
            op => edit(&mut self.inner(), op)?,
        }
        self.save();
        Ok(())
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    fn first_scene_of(&self, patch: &str) -> Result<Nav> {
        let g = self.inner();
        let p = g
            .lib
            .patch(patch)
            .ok_or_else(|| anyhow!("指定したパッチが見つかりません: {patch}"))?;
        Ok(Nav::at(Position {
            patch: p.id.clone(),
            scene: p.scenes[0].id.clone(),
            ..Position::default()
        }))
    }

    fn open_song(&self, song: &str, step: usize) -> Result<()> {
        let pos = self.inner().lib.song_at(song, step);
        let pos =
            pos.ok_or_else(|| anyhow!("曲か、流れのその場所が見つかりません: {song} の {step}"))?;
        self.go(Nav::at(pos))
    }

    /// 位置を移し、音に反映する（`ops` を取ってから呼ぶ）
    fn go(&self, nav: Nav) -> Result<()> {
        let same_patch = {
            let mut g = self.inner();
            if !g.lib.is_valid(&nav.pos) {
                bail!("存在しない場所へは移れません");
            }
            let same = g.nav.pos.patch == nav.pos.patch;
            if same {
                self.apply_scene(&mut g, &nav.pos.scene);
                g.nav = nav.clone();
            }
            same
        };
        if !same_patch {
            self.switch_patch(nav)?;
        }
        self.mark_dirty();
        Ok(())
    }

    /// シーンの値を、機材の一覧と走っている音に写す
    fn apply_scene(&self, g: &mut Inner, scene: &str) {
        g.patch_mut().load_scene(scene);
        for n in &g.patch().nodes {
            let shared = &g.live[&n.id].shared;
            for (i, spec) in self
                .res
                .params_of(&n.kind)
                .unwrap_or(&[])
                .iter()
                .enumerate()
            {
                shared.set(i, n.params[spec.id]);
            }
            if has_scene_power(&n.kind) {
                shared.bypass.store(n.bypass, Ordering::Relaxed);
            }
        }
    }

    /// 別のパッチへ替える。部品を作る間は前のパッチが鳴り続ける
    fn switch_patch(&self, nav: Nav) -> Result<()> {
        let (nodes, epoch) = {
            let mut g = self.inner();
            // WAV の入力は、鳴っていれば替えた先でも鳴らす
            let playing: HashMap<String, u64> = g
                .patch()
                .nodes
                .iter()
                .filter(|n| n.kind == INPUT && n.port == WAV && !n.bypass)
                .map(|n| {
                    let wav = &g.live[&n.id].shared.wav;
                    (n.sample.clone(), wav.position.load(Ordering::Relaxed))
                })
                .collect();
            let p = g.lib.patch_mut(&nav.pos.patch).expect("確かめてある");
            p.load_scene(&nav.pos.scene);
            let mut nodes: Vec<(NodeDesc, Option<u64>)> = Vec::new();
            for n in &mut p.nodes {
                let is_wav = n.kind == INPUT && n.port == WAV;
                if is_wav {
                    n.bypass = playing.is_empty();
                }
                let pos = playing.get(&n.sample).copied().filter(|_| is_wav);
                nodes.push((n.clone(), pos));
            }
            (nodes, g.epoch + 1)
        };

        let mut parts: Vec<(String, Live, Box<Slot>)> = Vec::new();
        let mut taps = Vec::new();
        for (n, wav_pos) in nodes {
            let shared = Arc::new(make_shared(&self.res, &self.samples, &n));
            if let Some(pos) = wav_pos {
                shared.wav.seek.store(pos as i64, Ordering::Relaxed);
                shared.wav.position.store(pos, Ordering::Relaxed);
            }
            let (slot, tap) = self.make_slot(&n.kind, &n.id, shared.clone(), epoch);
            parts.push((n.id, Live { slot: 0, shared }, slot));
            taps.extend(tap);
        }

        let mut g = self.inner();
        let old: Vec<u16> = g.live.drain().map(|(_, l)| l.slot).collect();
        let mut installs = Vec::with_capacity(parts.len());
        for (id, mut live, slot) in parts {
            live.slot = g.free.pop().expect("新旧 2 パッチ分の場所がある");
            installs.push(Cmd::Install(live.slot, slot));
            g.live.insert(id, live);
        }
        g.nav = nav;
        g.epoch = epoch;
        g.beats.clear();
        let topo = Cmd::Topo(Box::new(g.topo()));
        g.free.extend(&old);
        {
            let mut cur = self.taps.lock().unwrap();
            let now = Instant::now();
            cur.retain(|t| t.retired.is_none());
            cur.iter_mut().for_each(|t| t.retired = Some(now));
            cur.extend(taps);
        }
        for c in installs
            .into_iter()
            .chain([topo])
            .chain(old.into_iter().map(Cmd::Remove))
        {
            send(&mut g, c)?;
        }
        Ok(())
    }

    fn add_patch(&self, name: &str, from: Option<&str>) -> Result<String> {
        let name = clean_name(name)?;
        let mut g = self.inner();
        let mut p = match from {
            Some(id) => {
                let p = g.lib.patch(id);
                p.ok_or_else(|| anyhow!("指定したパッチが見つかりません: {id}"))?
                    .clone()
            }
            None => {
                // 入出力の選び方は、今のパッチから引き継ぐ
                let mut p = g.patch().clone();
                let mut seen = [false; 2];
                p.nodes.retain(|n| match n.kind.as_str() {
                    INPUT => !std::mem::replace(&mut seen[0], true),
                    OUTPUT => !std::mem::replace(&mut seen[1], true),
                    _ => false,
                });
                p.cables.clear();
                p.assigns.clear();
                p.scenes.truncate(1);
                p.scenes[0].name = "シーン 1".into();
                p.scenes[0].color = COLORS[0].into();
                let ids: Vec<String> = p.nodes.iter().map(|n| n.id.clone()).collect();
                p.scenes[0].nodes.retain(|id, _| ids.contains(id));
                p
            }
        };
        renumber(&mut p, |prefix| g.lib.new_id(prefix));
        p.name = name;
        let id = p.id.clone();
        g.lib.patches.push(p);
        Ok(id)
    }

    fn remove_patch(&self, id: &str, with_songs: bool) -> Result<()> {
        let next = {
            let g = self.inner();
            let i = g.lib.patches.iter().position(|p| p.id == id);
            let i = i.ok_or_else(|| anyhow!("指定したパッチが見つかりません: {id}"))?;
            if g.lib.patches.len() == 1 {
                bail!("最後のパッチは削除できません");
            }
            let used: Vec<&str> = g
                .lib
                .songs
                .iter()
                .filter(|s| s.patch == id)
                .map(|s| s.name.as_str())
                .collect();
            if !with_songs && !used.is_empty() {
                bail!("曲で使っているパッチです: {}", used.join("、"));
            }
            (g.nav.pos.patch == id).then(|| {
                let near = if i == 0 { 1 } else { i - 1 };
                g.lib.patches[near].id.clone()
            })
        };
        if let Some(next) = next {
            self.go(self.first_scene_of(&next)?)?;
        }
        let mut g = self.inner();
        g.lib.patches.retain(|p| p.id != id);
        g.lib.songs.retain(|s| s.patch != id);
        let songs: Vec<String> = g.lib.songs.iter().map(|s| s.id.clone()).collect();
        for l in &mut g.lib.setlists {
            l.songs.retain(|s| songs.contains(s));
        }
        g.nav = Nav::at(g.nav.pos.clone());
        Ok(())
    }

    fn remove_scene(&self, id: &str) -> Result<()> {
        let move_to = {
            let mut g = self.inner();
            let p = g.lib.patch_of_scene(id);
            let p = p.ok_or_else(|| anyhow!("指定したシーンが見つかりません: {id}"))?;
            if p.scenes.len() == 1 {
                bail!("最後のシーンは削除できません");
            }
            let i = p.scenes.iter().position(|s| s.id == id).expect("ある");
            let near = p.scenes[if i == 0 { 1 } else { i - 1 }].id.clone();
            let patch = p.id.clone();
            let p = g.lib.patch_mut(&patch).expect("ある");
            p.scenes.retain(|s| s.id != id);
            p.drop_assigns(|a| matches!(a, Action::Scene { scene } if scene == id));

            // 流れから外した分だけ、開いている曲の位置を前へ詰める
            let mut pos = g.nav.pos.clone();
            for song in &mut g.lib.songs {
                if pos.song.as_ref() == Some(&song.id) {
                    let before = song.flow.iter().take(pos.step).filter(|s| *s == id);
                    pos.step -= before.count();
                }
                song.flow.retain(|s| s != id);
                if pos.song.as_ref() == Some(&song.id) {
                    pos.step = pos.step.min(song.flow.len().saturating_sub(1));
                }
            }
            if pos.scene == id {
                let flow = pos.song.as_ref().and_then(|s| g.lib.song_at(s, pos.step));
                pos.scene = flow.map_or(near, |p| p.scene);
            }
            Nav::at(pos)
        };
        self.go(move_to)
    }

    fn update_song(&self, id: &str, name: Option<String>, patch: Option<String>) -> Result<()> {
        let reopen = {
            let mut g = self.inner();
            let flow = match &patch {
                Some(p) => Some(all_scenes(&g, p)?),
                None => None,
            };
            let open = g.nav.pos.song.as_deref() == Some(id);
            let song = find(&mut g.lib.songs, |s| s.id == id, "曲")?;
            if let Some(name) = name {
                song.name = clean_name(&name)?;
            }
            let changed = match (patch, flow) {
                (Some(p), Some(flow)) if p != song.patch => {
                    song.patch = p;
                    song.flow = flow;
                    true
                }
                _ => false,
            };
            open && changed
        };
        if reopen {
            self.open_song(id, 0)?;
        }
        Ok(())
    }

    /// スイッチに割り当てた機能を行う。先に undo（短押しの結果）を取り消す。
    /// 返すものは、今行ったことの取り消し方（何も変わらなければ None）
    pub fn run_action(
        &self,
        action: &Action,
        undo: Option<Undo>,
        at: Instant,
    ) -> Result<Option<Undo>> {
        let _ops = self.ops.lock().unwrap();
        let mut nav = self.inner().nav.clone();
        match undo {
            // 位置は、行き先が決まってから 1 回だけ音に反映する
            Some(Undo::Nav(n)) if self.inner().lib.is_valid(&n.pos) => nav = n,
            Some(u) => self.revert(u),
            None => {}
        }
        let before = nav.clone();
        let mut done = None;
        let moved = {
            let g = self.inner();
            let lib = &g.lib;
            match action {
                Action::PrevScene => lib.step_scene(&mut nav, false),
                Action::NextScene => lib.step_scene(&mut nav, true),
                Action::PrevSong => lib.step_song(&mut nav, false),
                Action::NextSong => lib.step_song(&mut nav, true),
                Action::Scene { scene } => lib.goto_scene(&mut nav, scene),
                _ => false,
            }
        };
        if nav != self.inner().nav {
            self.go(nav)?;
        }
        if moved {
            done = Some(Undo::Nav(before));
        }
        match action {
            Action::Node { node, param } => done = Some(self.toggle_node(node, param)?),
            Action::Boost => {
                let old = self.boost.load();
                let on = 10f32.powf(BOOST_DB / 20.0);
                self.boost.store(if old > 1.0 { 1.0 } else { on });
                done = Some(Undo::Boost(old));
            }
            Action::Tap => done = Some(self.tap(at)),
            _ => {}
        }
        self.mark_dirty();
        Ok(done)
    }

    fn revert(&self, undo: Undo) {
        let mut g = self.inner();
        match undo {
            Undo::Nav(_) => {}
            Undo::Power { node, bypass } => set_power(&mut g, &node, bypass),
            Undo::Param { node, param, v } => self.write_param(&mut g, &node, &param, v),
            Undo::Boost(v) => self.boost.store(v),
            Undo::Tap { beats, params } => {
                g.beats = beats;
                for (node, param, v) in params {
                    self.write_param(&mut g, &node, param, v);
                }
            }
        }
    }

    fn toggle_node(&self, id: &str, param: &str) -> Result<Undo> {
        let mut g = self.inner();
        let n = g.patch().nodes.iter().find(|n| n.id == id);
        let n = n.ok_or_else(|| anyhow!("割り当てた機材が今のパッチにありません"))?;
        if !param.is_empty() {
            let v = n.params.get(param).copied();
            let v = v.ok_or_else(|| anyhow!("{} にパラメータ {param} がありません", n.kind))?;
            self.write_param(&mut g, id, param, if v >= 0.5 { 0.0 } else { 1.0 });
            return Ok(Undo::Param {
                node: id.to_string(),
                param: param.to_string(),
                v,
            });
        }
        if n.kind == SWITCHER || (n.kind == OUTPUT && n.port == BROWSER) {
            bail!("この機材は ON / OFF を切り替えられません");
        }
        let bypass = n.bypass;
        set_power(&mut g, id, !bypass);
        Ok(Undo::Power {
            node: id.to_string(),
            bypass,
        })
    }

    /// 踏んだ間隔の平均を、今のパッチのディレイの時間にする
    fn tap(&self, at: Instant) -> Undo {
        let mut g = self.inner();
        let beats = g.beats.clone();
        if g.beats
            .last()
            .is_some_and(|last| at.saturating_duration_since(*last) > MAX_BEAT)
        {
            g.beats.clear();
        }
        g.beats.push(at);
        let extra = g.beats.len().saturating_sub(BEATS + 1);
        g.beats.drain(..extra);
        let mut params = Vec::new();
        if g.beats.len() >= 2 {
            let span = at.saturating_duration_since(g.beats[0]).as_secs_f64();
            let beat = span / (g.beats.len() - 1) as f64;
            for n in g.patch().nodes.clone() {
                let Some((param, v)) = delay_param(&n.kind, beat) else {
                    continue;
                };
                params.push((n.id.clone(), param, n.params[param]));
                self.write_param(&mut g, &n.id, param, v);
            }
        }
        Undo::Tap { beats, params }
    }

    /// 今のシーンのつまみを書く（範囲に丸める）。無ければ何もしない
    fn write_param(&self, g: &mut Inner, id: &str, param: &str, v: f64) {
        let Some(n) = g.patch_mut().nodes.iter_mut().find(|n| n.id == id) else {
            return;
        };
        let specs = self.res.params_of(&n.kind).unwrap_or(&[]);
        let Some(i) = specs.iter().position(|s| s.id == param) else {
            return;
        };
        let v = specs[i].clamp(v);
        n.params.insert(param.to_string(), v);
        g.live[id].shared.set(i, v);
        g.record(id);
    }

    pub fn resolve(&self, switch: &str, press: Press) -> Action {
        let g = self.inner();
        g.lib.resolve(&g.nav.pos.patch, switch, press)
    }

    pub fn registered(&self, trigger: Trigger) -> Option<Registered> {
        let g = self.inner();
        g.lib
            .switches
            .iter()
            .find(|w| w.trigger == trigger)
            .map(|w| Registered {
                id: w.id.clone(),
                releases: w.releases,
            })
    }

    pub fn set_releases(&self, switch: &str, on: bool) {
        let mut g = self.inner();
        if let Some(w) = g.lib.switches.iter_mut().find(|w| w.id == switch) {
            w.releases = on;
            self.mark_dirty();
        }
    }

    /// 踏まれた番号を、待っていればスイッチとして覚える
    pub fn learn(&self, trigger: Trigger) -> Learned {
        {
            let mut g = self.inner();
            if g.learn_until.take_if(|t| *t > Instant::now()).is_none() {
                return Learned::Idle;
            }
            if let Some(i) = g.lib.switches.iter().position(|w| w.trigger == trigger) {
                return Learned::Known(format!("{trigger} はスイッチ {} に登録済みです", i + 1));
            }
            let id = g.lib.new_id("w");
            g.lib.switches.push(Switch {
                id,
                trigger,
                short: Action::None,
                long: Action::None,
                // 離した信号が来たら true にする（PC には離した信号が無い）
                releases: false,
            });
        }
        self.save();
        Learned::Added
    }

    /// 待ち時間が過ぎていれば、スイッチを待つのをやめて true を返す
    pub fn expire_learning(&self) -> bool {
        let mut g = self.inner();
        g.learn_until.take_if(|t| *t <= Instant::now()).is_some()
    }

    /// UI へ送るパッチ・曲・位置・割り当て（JSON）
    pub fn live_view(&self) -> Value {
        let g = self.inner();
        let patches: Vec<Value> = g
            .lib
            .patches
            .iter()
            .map(|p| {
                let scenes: Vec<Value> = p
                    .scenes
                    .iter()
                    .map(|s| json!({"id": s.id, "name": s.name, "color": s.color}))
                    .collect();
                let nodes: Vec<Value> = p
                    .nodes
                    .iter()
                    .filter(|n| has_scene_power(&n.kind) || n.kind == SWITCHER)
                    .map(|n| json!({"id": n.id, "kind": n.kind}))
                    .collect();
                json!({
                    "id": p.id, "name": p.name, "scenes": scenes,
                    "nodes": nodes, "assigns": p.assigns,
                })
            })
            .collect();
        let songs: Vec<&Song> = g
            .lib
            .order()
            .iter()
            .filter_map(|id| g.lib.song(id))
            .collect();
        json!({
            "patches": patches,
            "songs": songs,
            "switches": g.lib.switches,
            "position": g.nav.pos,
            "boost": self.boost.load() > 1.0,
            "learning": g.learn_until.is_some(),
        })
    }
}

/// 位置も音も変わらない編集
fn edit(g: &mut Inner, op: LiveOp) -> Result<()> {
    match op {
        LiveOp::PatchRename { id, name } => {
            find(&mut g.lib.patches, |p| p.id == id, "パッチ")?.name = clean_name(&name)?;
        }
        LiveOp::SceneAdd { patch } => {
            let here = g.nav.pos.clone();
            let id = g.lib.new_id("s");
            let p = find(&mut g.lib.patches, |p| p.id == patch, "パッチ")?;
            let i = p.scenes.iter().position(|s| s.id == here.scene);
            let i = i.unwrap_or(p.scenes.len() - 1);
            let copy = Scene {
                id,
                name: format!("シーン {}", p.scenes.len() + 1),
                color: COLORS[p.scenes.len() % COLORS.len()].into(),
                nodes: p.scenes[i].nodes.clone(),
            };
            p.scenes.push(copy);
        }
        LiveOp::SceneUpdate { id, name, color } => {
            let scenes = g.lib.patches.iter_mut().flat_map(|p| &mut p.scenes);
            let s = scenes.into_iter().find(|s| s.id == id);
            let s = s.ok_or_else(|| anyhow!("指定したシーンが見つかりません: {id}"))?;
            if let Some(name) = name {
                s.name = clean_name(&name)?;
            }
            if let Some(color) = color {
                if !COLORS.contains(&color.as_str()) {
                    bail!("対応していない色です: {color}");
                }
                s.color = color;
            }
        }
        LiveOp::SceneMove { id, to } => {
            let p = g.lib.patches.iter_mut().find(|p| p.scene(&id).is_some());
            let p = p.ok_or_else(|| anyhow!("指定したシーンが見つかりません: {id}"))?;
            let from = p.scenes.iter().position(|s| s.id == id).expect("ある");
            move_item(&mut p.scenes, from, to)?;
        }
        LiveOp::SongAdd { name, patch } => {
            let name = clean_name(&name)?;
            let flow = all_scenes(g, &patch)?;
            let id = g.lib.new_id("g");
            g.lib.songs.push(Song {
                id: id.clone(),
                name,
                patch,
                flow,
            });
            g.lib.setlists[0].songs.push(id);
        }
        LiveOp::SongMove { id, to } => {
            let list = &mut g.lib.setlists[0].songs;
            let from = list.iter().position(|s| *s == id);
            move_item(
                list,
                from.ok_or_else(|| anyhow!("指定した曲が見つかりません: {id}"))?,
                to,
            )?;
            g.nav = Nav::at(g.nav.pos.clone());
        }
        LiveOp::FlowAdd { song, scene } => {
            let patch = g.lib.patch_of_scene(&scene).map(|p| p.id.clone());
            let s = find(&mut g.lib.songs, |s| s.id == song, "曲")?;
            if patch.as_ref() != Some(&s.patch) {
                bail!("曲のパッチに無いシーンです: {scene}");
            }
            s.flow.push(scene);
        }
        LiveOp::FlowMove { song, from, to } => {
            let s = find(&mut g.lib.songs, |s| s.id == song, "曲")?;
            move_item(&mut s.flow, from, to)?;
            if g.nav.pos.song.as_ref() == Some(&song) {
                let step = &mut g.nav.pos.step;
                // 並べ替えても、同じ項目にとどまる
                if *step == from {
                    *step = to;
                } else if from < *step && *step <= to {
                    *step -= 1;
                } else if to <= *step && *step < from {
                    *step += 1;
                }
            }
            g.nav = Nav::at(g.nav.pos.clone());
        }
        LiveOp::FlowRemove { song, at } => {
            let s = find(&mut g.lib.songs, |s| s.id == song, "曲")?;
            if at >= s.flow.len() {
                bail!("流れのその場所が見つかりません: {at}");
            }
            s.flow.remove(at);
            let last = s.flow.len().saturating_sub(1);
            if g.nav.pos.song.as_ref() == Some(&song) {
                let step = &mut g.nav.pos.step;
                if at < *step {
                    *step -= 1;
                }
                *step = (*step).min(last);
            }
            g.nav = Nav::at(g.nav.pos.clone());
        }
        LiveOp::SwitchAssign {
            id,
            press,
            action,
            patch,
        } => {
            let w = find(&mut g.lib.switches, |w| w.id == id, "スイッチ")?;
            match patch {
                None => {
                    let action = action.unwrap_or_default();
                    if action.is_patch_only() {
                        bail!("シーンと機材は、パッチごとの割り当てでだけ選べます");
                    }
                    match press {
                        Press::Short => w.short = action,
                        Press::Long => w.long = action,
                    }
                }
                Some(patch) => {
                    let p = find(&mut g.lib.patches, |p| p.id == patch, "パッチ")?;
                    let known = match &action {
                        Some(Action::Scene { scene }) => p.scene(scene).is_some(),
                        Some(Action::Node { node, .. }) => p.nodes.iter().any(|n| n.id == *node),
                        _ => true,
                    };
                    if !known {
                        bail!("このパッチに無いものは割り当てられません");
                    }
                    *p.assigns.entry(id).or_default().slot(press) = action;
                    p.drop_assigns(|_| false);
                }
            }
        }
        LiveOp::SwitchRemove { id } => {
            find(&mut g.lib.switches, |w| w.id == id, "スイッチ")?;
            g.lib.switches.retain(|w| w.id != id);
            for p in &mut g.lib.patches {
                p.assigns.remove(&id);
            }
        }
        _ => unreachable!("live_op で扱う"),
    }
    Ok(())
}

fn set_power(g: &mut Inner, id: &str, bypass: bool) {
    let Some(n) = g.patch_mut().nodes.iter_mut().find(|n| n.id == id) else {
        return;
    };
    n.bypass = bypass;
    let in_scene = has_scene_power(&n.kind);
    g.live[id].shared.bypass.store(bypass, Ordering::Relaxed);
    if in_scene {
        g.record(id);
    }
}

/// 拍の長さ（秒）に合わせる、ディレイのつまみと値
fn delay_param(kind: &str, beat: f64) -> Option<(&'static str, f64)> {
    match kind {
        "delay" => Some(("time", beat * 1000.0)),
        "dm2" => {
            let (max, _) = delay_and_clock(0.0);
            let (min, _) = delay_and_clock(1.0);
            // 実物の上限（300ms）より長い拍は、半分ずつ細かくして収める
            let mut t = beat;
            while t > max {
                t /= 2.0;
            }
            Some(("repeat_rate", (max - t) / (max - min)))
        }
        _ => None,
    }
}

fn all_scenes(g: &Inner, patch: &str) -> Result<Vec<String>> {
    let p = g.lib.patch(patch);
    let p = p.ok_or_else(|| anyhow!("指定したパッチが見つかりません: {patch}"))?;
    Ok(p.scenes.iter().map(|s| s.id.clone()).collect())
}

/// パッチの中の id を全部付け直す（どのパッチの id とも重ならないようにする）。
/// 知らない id を指すもの（手で直したファイルなど）は、落とさずに捨てる
fn renumber(p: &mut Patch, mut new_id: impl FnMut(&str) -> String) {
    p.id = new_id("p");
    let mut nodes: HashMap<String, String> = HashMap::new();
    for n in &mut p.nodes {
        let id = new_id("n");
        nodes.insert(std::mem::replace(&mut n.id, id.clone()), id);
    }
    p.cables
        .retain(|c| nodes.contains_key(&c.from) && nodes.contains_key(&c.to));
    for c in &mut p.cables {
        c.id = new_id("c");
        c.from.clone_from(&nodes[&c.from]);
        c.to.clone_from(&nodes[&c.to]);
    }
    let mut scenes: HashMap<String, String> = HashMap::new();
    for s in &mut p.scenes {
        let id = new_id("s");
        scenes.insert(std::mem::replace(&mut s.id, id.clone()), id);
        s.nodes = std::mem::take(&mut s.nodes)
            .into_iter()
            .filter_map(|(n, v)| Some((nodes.get(&n)?.clone(), v)))
            .collect::<BTreeMap<_, _>>();
    }
    for a in p.assigns.values_mut() {
        for slot in [&mut a.short, &mut a.long] {
            let (old, map) = match slot {
                Some(Action::Scene { scene }) => (scene, &scenes),
                Some(Action::Node { node, .. }) => (node, &nodes),
                _ => continue,
            };
            match map.get(old.as_str()) {
                Some(id) => old.clone_from(id),
                None => *slot = None,
            }
        }
    }
    p.drop_assigns(|_| false);
}

fn clean_name(name: &str) -> Result<String> {
    let name: String = name.trim().chars().take(MAX_NAME).collect();
    if name.is_empty() {
        bail!("名前を入力してください");
    }
    Ok(name)
}

fn find<'a, T>(list: &'a mut [T], f: impl Fn(&T) -> bool, what: &str) -> Result<&'a mut T> {
    list.iter_mut()
        .find(|x| f(x))
        .ok_or_else(|| anyhow!("{what}が見つかりません（別の端末で削除された可能性があります）"))
}

fn move_item<T>(list: &mut Vec<T>, from: usize, to: usize) -> Result<()> {
    if from >= list.len() || to >= list.len() {
        bail!("並べ替えの場所が範囲の外です");
    }
    let item = list.remove(from);
    list.insert(to, item);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::library::{Assign, SceneNode};
    use crate::control::model::Cable;

    #[test]
    fn renumber_drops_what_points_nowhere_instead_of_panicking() {
        let desc = |id: &str| NodeDesc {
            id: id.into(),
            kind: "bd2".into(),
            x: 0.0,
            y: 0.0,
            bypass: false,
            params: BTreeMap::new(),
            port: String::new(),
            sample: String::new(),
            missing: false,
        };
        let cable = |from: &str, to: &str| Cable {
            id: "c".into(),
            from: from.into(),
            to: to.into(),
            from_port: String::new(),
            to_port: String::new(),
        };
        let mut p = Patch {
            id: "p1".into(),
            name: "p".into(),
            nodes: vec![desc("n1"), desc("n2")],
            cables: vec![cable("n1", "n2"), cable("n1", "n9")],
            scenes: vec![Scene {
                id: "s1".into(),
                name: "s".into(),
                color: "blue".into(),
                nodes: BTreeMap::from([
                    ("n1".into(), SceneNode::default()),
                    ("n9".into(), SceneNode::default()),
                ]),
            }],
            assigns: BTreeMap::from([
                (
                    "w1".into(),
                    Assign {
                        short: Some(Action::Scene { scene: "s9".into() }),
                        long: Some(Action::Node {
                            node: "n2".into(),
                            param: String::new(),
                        }),
                    },
                ),
                (
                    "w2".into(),
                    Assign {
                        short: Some(Action::Node {
                            node: "n9".into(),
                            param: String::new(),
                        }),
                        long: None,
                    },
                ),
            ]),
        };
        let mut next = 10;
        renumber(&mut p, |prefix| {
            next += 1;
            format!("{prefix}{next}")
        });
        // n1 → n12、n2 → n13、s1 → s16
        assert_eq!(p.cables.len(), 1);
        assert_eq!(
            (p.cables[0].from.as_str(), p.cables[0].to.as_str()),
            ("n12", "n13")
        );
        assert_eq!(p.scenes[0].nodes.keys().collect::<Vec<_>>(), ["n12"]);
        let w1 = Assign {
            short: None,
            long: Some(Action::Node {
                node: "n13".into(),
                param: String::new(),
            }),
        };
        assert_eq!(p.assigns, BTreeMap::from([("w1".to_string(), w1)]));
    }
}
