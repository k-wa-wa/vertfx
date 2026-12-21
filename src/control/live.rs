//! パッチ・シーン・曲順と演奏位置。配線はパッチで共有し、シーンには可変の値だけを持つ。
use super::model::{BROWSER, GraphFile, INPUT, NodeDesc, OUTPUT, SWITCHER, WAV};
use super::normalize::{initial, normalize};
use crate::{assets::wav::Sample, nodes::Resources};
use anyhow::{Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

type Id = u64;
#[derive(Clone, Serialize, Deserialize)]
struct Sound {
    bypass: bool,
    params: BTreeMap<String, f64>,
}

impl From<&NodeDesc> for Sound {
    fn from(n: &NodeDesc) -> Self {
        Self {
            bypass: n.bypass,
            params: n.params.clone(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Scene {
    id: Id,
    name: String,
    color: String,
    values: BTreeMap<String, Sound>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Patch {
    pub id: Id,
    name: String,
    pub graph: GraphFile,
    scenes: Vec<Scene>,
    overrides: Vec<Binding>,
}

impl Patch {
    fn new(id: Id, graph: GraphFile) -> Self {
        let values = graph
            .nodes
            .iter()
            .map(|n| (n.id.clone(), Sound::from(n)))
            .collect();
        Self {
            id,
            name: format!("パッチ {id}"),
            graph,
            scenes: vec![Scene {
                id: 1,
                name: "シーン 1".into(),
                color: "blue".into(),
                values,
            }],
            overrides: vec![],
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Song {
    id: Id,
    name: String,
    patch: Id,
    flow: Vec<Id>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Position {
    pub patch: Id,
    scene: Id,
    song: Option<Id>,
    step: usize,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Library {
    pub patches: Vec<Patch>,
    setlists: Vec<Vec<Song>>,
    pub position: Position,
    next: Id,
    pub buffer_size: Option<u32>,
    bindings: Vec<Binding>,
    #[serde(skip)]
    back: Option<Position>,
    #[serde(skip)]
    pub boost: bool,
    #[serde(skip)]
    tap: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MidiKind {
    Cc,
    Pc,
    Note,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub kind: MidiKind,
    pub number: u8,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    None,
    PrevScene,
    NextScene,
    PrevSong,
    NextSong,
    Scene(Id),
    Toggle(String),
    Boost,
    Tap,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Binding {
    key: Key,
    short: Action,
    long: Action,
    short_only: bool,
}
impl Binding {
    fn new(key: Key) -> Self {
        Self {
            key,
            short: Action::None,
            long: Action::None,
            short_only: key.kind == MidiKind::Pc,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Edit {
    SelectPatch { id: Id },
    NewPatch,
    CopyPatch,
    RenamePatch { name: String },
    DeletePatch { confirmed: bool },
    SelectScene { id: Id },
    NewScene,
    AllScenes,
    RenameScene { id: Id, name: String },
    Color { id: Id, color: String },
    MoveScene { id: Id, down: bool },
    DeleteScene { id: Id },
    SelectSong { id: Id },
    NewSong,
    RenameSong { id: Id, name: String },
    MoveSong { id: Id, down: bool },
    DeleteSong { id: Id },
    SongPatch { id: Id, patch: Id },
    Step { song: Id, index: usize },
    AddStep { song: Id, scene: Id },
    MoveStep { song: Id, index: usize, down: bool },
    DeleteStep { song: Id, index: usize },
    Learn { on: bool },
    Bind { local: bool, binding: Binding },
    Unbind { local: bool, key: Key },
}

fn shift<T>(list: &mut [T], i: usize, down: bool) -> Result<usize> {
    let j = if down {
        i.checked_add(1)
    } else {
        i.checked_sub(1)
    }
    .filter(|&j| j < list.len())
    .ok_or_else(|| anyhow!("これ以上移動できません"))?;
    list.swap(i, j);
    Ok(j)
}
fn name(s: &str) -> Result<String> {
    ensure!(!s.trim().is_empty(), "名前を入力してください");
    Ok(s.trim().into())
}

impl Library {
    pub fn read(text: &str, res: &Resources, samples: &[Arc<Sample>], demo: bool) -> Result<Self> {
        let value: Value = serde_json::from_str(text)?;
        if value.get("patches").is_none() {
            let mut graph = serde_json::from_value(value)?;
            normalize(&mut graph, res, samples);
            return Ok(Self::new(graph));
        }
        let mut lib: Self = serde_json::from_value(value)?;
        ensure!(
            !lib.setlists.is_empty() && !lib.patches.is_empty(),
            "パッチまたはセットリストが無い"
        );
        let mut ids = HashSet::new();
        for p in &mut lib.patches {
            ensure!(
                ids.insert(p.id) && !p.scenes.is_empty(),
                "パッチが重複またはシーンが見つかりません"
            );
            normalize(&mut p.graph, res, samples);
            let mut scenes = HashSet::new();
            for s in &mut p.scenes {
                ensure!(scenes.insert(s.id), "シーンが重複している");
                for n in &p.graph.nodes {
                    let v = s
                        .values
                        .get_mut(&n.id)
                        .ok_or_else(|| anyhow!("シーンの機材が見つかりません"))?;
                    if n.kind == INPUT && n.port == WAV && !demo {
                        v.bypass = true;
                    }
                    if n.kind == OUTPUT && n.port == BROWSER {
                        v.bypass = false;
                    }
                    for spec in res.params_of(&n.kind).unwrap_or_default() {
                        let x = v.params.entry(spec.id.into()).or_insert(spec.default);
                        *x = spec.clamp(*x);
                    }
                }
            }
        }
        let devices: HashSet<_> = lib
            .patches
            .iter()
            .flat_map(|p| super::normalize::devices_in_use(&p.graph.nodes, None))
            .collect();
        ensure!(
            devices.len() <= 1,
            "パッチ間で異なるインターフェースを指定している"
        );
        let mut songs = HashSet::new();
        for song in lib.setlists.iter().flatten() {
            ensure!(songs.insert(song.id), "曲の id が重複している");
            let p = lib.patch(song.patch)?;
            ensure!(
                !song.flow.is_empty()
                    && song
                        .flow
                        .iter()
                        .all(|id| p.scenes.iter().any(|s| s.id == *id)),
                "曲の流れが不正である"
            );
        }
        let highest = lib
            .patches
            .iter()
            .flat_map(|p| std::iter::once(p.id).chain(p.scenes.iter().map(|s| s.id)))
            .chain(songs)
            .max()
            .unwrap();
        ensure!(
            lib.next > highest && lib.next < u64::MAX,
            "次の id が不正である"
        );
        lib.validate_position()?;
        Ok(lib)
    }

    pub fn new(mut graph: GraphFile) -> Self {
        let mut bindings: Vec<_> = (20..24)
            .map(|number| {
                Binding::new(Key {
                    kind: MidiKind::Cc,
                    number,
                })
            })
            .collect();
        bindings[0].short = Action::PrevScene;
        bindings[0].long = Action::PrevSong;
        bindings[1].short = Action::NextScene;
        bindings[1].long = Action::NextSong;
        Self {
            buffer_size: graph.buffer_size.take(),
            patches: vec![Patch::new(1, graph)],
            setlists: vec![vec![]],
            position: Position {
                patch: 1,
                scene: 1,
                song: None,
                step: 0,
            },
            next: 2,
            bindings,
            back: None,
            boost: false,
            tap: None,
        }
    }

    fn patch(&self, id: Id) -> Result<&Patch> {
        self.patches
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| anyhow!("パッチが見つかりません"))
    }
    fn active(&self) -> &Patch {
        self.patch(self.position.patch).expect("選択中のパッチ")
    }
    fn current(&mut self) -> &mut Patch {
        self.patches
            .iter_mut()
            .find(|p| p.id == self.position.patch)
            .expect("選択中のパッチ")
    }
    fn song_index(&self, id: Id) -> Result<usize> {
        self.setlists[0]
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| anyhow!("曲が見つかりません"))
    }
    fn scene_index(&self, id: Id) -> Result<usize> {
        self.active()
            .scenes
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| anyhow!("シーンが見つかりません"))
    }
    fn validate_position(&self) -> Result<()> {
        let pos = self.position;
        self.patch(pos.patch)?;
        self.scene_index(pos.scene)?;
        if let Some(id) = pos.song {
            let s = &self.setlists[0][self.song_index(id)?];
            ensure!(
                s.patch == pos.patch && s.flow.get(pos.step) == Some(&pos.scene),
                "曲の位置が不正である"
            );
        }
        Ok(())
    }
    fn fresh(&mut self) -> Id {
        let i = self.next;
        self.next += 1;
        i
    }

    // 通常のボード編集をシーンへ取り込む。新しい機材の初期値は全シーンで共有する。
    pub fn capture(&mut self, file: &GraphFile) {
        let id = self.position.scene;
        self.buffer_size = file.buffer_size;
        let p = self.current();
        for s in &mut p.scenes {
            s.values
                .retain(|key, _| file.nodes.iter().any(|n| &n.id == key));
            for n in &file.nodes {
                if s.id == id || !s.values.contains_key(&n.id) {
                    s.values.insert(n.id.clone(), Sound::from(n));
                } else if n.kind == OUTPUT && n.port == BROWSER {
                    s.values.get_mut(&n.id).unwrap().bypass = false;
                }
            }
        }
        p.overrides.retain(|b| {
            [&b.short, &b.long]
                .iter()
                .all(|a| !matches!(a,Action::Toggle(key) if !file.nodes.iter().any(|n|&n.id==key)))
        });
        p.graph = file.clone();
        p.graph.buffer_size = None;
    }

    pub fn materialize(&self) -> GraphFile {
        let p = self.active();
        let mut file = p.graph.clone();
        file.buffer_size = self.buffer_size;
        let scene = &p.scenes[self.scene_index(self.position.scene).unwrap()];
        for n in &mut file.nodes {
            let v = &scene.values[&n.id];
            n.bypass = v.bypass;
            n.params.clone_from(&v.params);
        }
        file
    }
    pub fn view(&self, r: &Midi, demo: bool) -> Value {
        let patches: Vec<_> = self
            .patches
            .iter()
            .map(|p| {
                let scenes: Vec<_> = p
                    .scenes
                    .iter()
                    .map(|s| json!({"id": s.id, "name": s.name, "color": s.color}))
                    .collect();
                json!({"id": p.id, "name": p.name, "scenes": scenes})
            })
            .collect();
        json!({
            "patches": patches,
            "songs": self.setlists[0],
            "position": self.position,
            "bindings": self.bindings,
            "overrides": self.active().overrides,
            "boost": self.boost,
            "demo": demo,
            "learning": r.learning,
            "devices": r.devices,
        })
    }

    fn select_patch(&mut self, id: Id) -> Result<()> {
        self.position = Position {
            patch: id,
            scene: self.patch(id)?.scenes[0].id,
            song: None,
            step: 0,
        };
        Ok(())
    }
    fn step(&mut self, id: Id, index: usize) -> Result<()> {
        let song = &self.setlists[0][self.song_index(id)?];
        let scene = *song
            .flow
            .get(index)
            .ok_or_else(|| anyhow!("流れの範囲外です"))?;
        self.position = Position {
            song: Some(id),
            patch: song.patch,
            step: index,
            scene,
        };
        Ok(())
    }
    fn scene(&mut self, id: Id) -> Result<()> {
        self.scene_index(id)?;
        if let Some(song) = self.position.song
            && let Some(index) = self.setlists[0][self.song_index(song)?]
                .flow
                .iter()
                .position(|&s| s == id)
        {
            return self.step(song, index);
        }
        self.position = Position {
            scene: id,
            song: None,
            step: 0,
            ..self.position
        };
        Ok(())
    }
    fn song(&mut self, id: Id) -> Result<()> {
        let before = self.position;
        if let Some(back) = self.back
            && back.song == Some(id)
        {
            self.position = back;
        } else {
            self.step(id, 0)?;
        }
        self.back = Some(before);
        Ok(())
    }
    fn edit(&mut self, edit: Edit, samples: &[Arc<Sample>], res: &Resources) -> Result<()> {
        use Edit::*;
        let pos = self.position;
        if !matches!(
            edit,
            SelectSong { .. }
                | RenamePatch { .. }
                | RenameScene { .. }
                | RenameSong { .. }
                | Color { .. }
                | Bind { .. }
                | Unbind { .. }
        ) {
            self.back = None;
        }
        match edit {
            SelectPatch { id } => self.select_patch(id)?,
            NewPatch | CopyPatch => {
                let id = self.fresh();
                let mut p = if matches!(edit, CopyPatch) {
                    let mut p = self.active().clone();
                    p.name.push_str(" コピー");
                    p
                } else {
                    let mut graph = initial(samples);
                    normalize(&mut graph, res, samples);
                    Patch::new(id, graph)
                };
                p.id = id;
                self.patches.push(p);
                self.select_patch(id)?;
                if matches!(edit, CopyPatch) {
                    self.position.scene = pos.scene;
                }
            }
            RenamePatch { name: s } => self.current().name = name(&s)?,
            DeletePatch { confirmed } => {
                ensure!(self.patches.len() > 1, "最後のパッチは削除できません");
                ensure!(
                    confirmed || !self.setlists.iter().flatten().any(|s| s.patch == pos.patch),
                    "使用中の曲を削除するには確認が必要です"
                );
                for list in &mut self.setlists {
                    list.retain(|s| s.patch != pos.patch);
                }
                self.patches.retain(|p| p.id != pos.patch);
                self.select_patch(self.patches[0].id)?;
            }
            SelectScene { id } => self.scene(id)?,
            NewScene => {
                let mut s = self.active().scenes[self.scene_index(pos.scene)?].clone();
                s.id = self.fresh();
                s.name.push_str(" コピー");
                self.position = Position {
                    scene: s.id,
                    song: None,
                    step: 0,
                    ..pos
                };
                self.current().scenes.push(s);
            }
            AllScenes => {
                let values = self.active().scenes[self.scene_index(pos.scene)?]
                    .values
                    .clone();
                for s in &mut self.current().scenes {
                    s.values.clone_from(&values);
                }
            }
            RenameScene { id, name: s } => {
                let i = self.scene_index(id)?;
                self.current().scenes[i].name = name(&s)?;
            }
            Color { id, color } => {
                let i = self.scene_index(id)?;
                self.current().scenes[i].color = color;
            }
            MoveScene { id, down } => {
                let i = self.scene_index(id)?;
                shift(&mut self.current().scenes, i, down)?;
            }
            DeleteScene { id } => {
                ensure!(
                    self.active().scenes.len() > 1,
                    "最後のシーンは削除できません"
                );
                let i = self.scene_index(id)?;
                self.current().scenes.remove(i);
                self.current()
                    .overrides
                    .retain(|b| b.short != Action::Scene(id) && b.long != Action::Scene(id));
                let first = self.active().scenes[0].id;
                for song in self
                    .setlists
                    .iter_mut()
                    .flatten()
                    .filter(|s| s.patch == pos.patch)
                {
                    if Some(song.id) == pos.song {
                        self.position.step -=
                            song.flow[..pos.step].iter().filter(|&&s| s == id).count();
                    }
                    song.flow.retain(|&s| s != id);
                    if song.flow.is_empty() {
                        song.flow.push(first);
                    }
                    if Some(song.id) == pos.song {
                        self.position.step = self.position.step.min(song.flow.len() - 1);
                        self.position.scene = song.flow[self.position.step];
                    }
                }
                if pos.song.is_none() && pos.scene == id {
                    self.position.scene = first;
                }
            }
            SelectSong { id } => self.song(id)?,
            NewSong => {
                let id = self.fresh();
                let flow = self.active().scenes.iter().map(|s| s.id).collect();
                let n = self.setlists[0].len() + 1;
                self.setlists[0].push(Song {
                    id,
                    name: format!("曲 {n}"),
                    patch: pos.patch,
                    flow,
                });
                self.step(id, 0)?;
            }
            RenameSong { id, name: s } => {
                let i = self.song_index(id)?;
                self.setlists[0][i].name = name(&s)?;
            }
            MoveSong { id, down } => {
                let i = self.song_index(id)?;
                shift(&mut self.setlists[0], i, down)?;
            }
            DeleteSong { id } => {
                let i = self.song_index(id)?;
                self.setlists[0].remove(i);
                if pos.song == Some(id) {
                    self.position.song = None;
                    self.position.step = 0;
                }
            }
            SongPatch { id, patch } => {
                let i = self.song_index(id)?;
                let flow = self.patch(patch)?.scenes.iter().map(|s| s.id).collect();
                let song = &mut self.setlists[0][i];
                song.patch = patch;
                song.flow = flow;
                if pos.song == Some(id) {
                    self.step(id, 0)?;
                }
            }
            Step { song, index } => self.step(song, index)?,
            AddStep { song, scene } => {
                let i = self.song_index(song)?;
                self.patch(self.setlists[0][i].patch)?
                    .scenes
                    .iter()
                    .find(|s| s.id == scene)
                    .ok_or_else(|| anyhow!("別のパッチのシーンです"))?;
                self.setlists[0][i].flow.push(scene);
            }
            MoveStep { song, index, down } => {
                let i = self.song_index(song)?;
                let flow = &mut self.setlists[0][i].flow;
                ensure!(index < flow.len(), "流れの範囲外です");
                let j = shift(flow, index, down)?;
                if pos.song == Some(song) {
                    if pos.step == index {
                        self.position.step = j;
                    } else if pos.step == j {
                        self.position.step = index;
                    }
                }
            }
            DeleteStep { song, index } => {
                let i = self.song_index(song)?;
                let flow = &mut self.setlists[0][i].flow;
                ensure!(
                    index < flow.len() && flow.len() > 1,
                    "シーンを1つ以上残してください"
                );
                flow.remove(index);
                if pos.song == Some(song) {
                    let next = (pos.step - usize::from(index < pos.step)).min(flow.len() - 1);
                    self.step(song, next)?;
                }
            }
            Bind { local, binding } => {
                ensure!(
                    self.bindings.iter().any(|b| b.key == binding.key),
                    "スイッチが登録されていません"
                );
                for a in [&binding.short, &binding.long] {
                    match a {
                        Action::Scene(id) => {
                            ensure!(local, "パッチごとの割り当てを選んでください");
                            self.scene_index(*id)?;
                        }
                        Action::Toggle(id) => ensure!(
                            local
                                && self.active().graph.nodes.iter().any(|n| n.id == *id
                                    && !matches!(n.kind.as_str(), INPUT | OUTPUT | SWITCHER)),
                            "機材が見つかりません"
                        ),
                        _ => {}
                    }
                }
                let list = if local {
                    &mut self.current().overrides
                } else {
                    &mut self.bindings
                };
                if let Some(b) = list.iter_mut().find(|b| b.key == binding.key) {
                    *b = binding;
                } else {
                    list.push(binding);
                }
            }
            Unbind { local, key } => {
                if local {
                    self.current().overrides.retain(|b| b.key != key);
                } else {
                    self.bindings.retain(|b| b.key != key);
                    for p in &mut self.patches {
                        p.overrides.retain(|b| b.key != key);
                    }
                }
            }
            Learn { .. } => unreachable!(),
        }
        Ok(())
    }
}

#[derive(Clone, Default)]
pub(super) struct Midi {
    learning: bool,
    devices: Vec<String>,
    held: Vec<Press>,
}
#[derive(Clone)]
struct Press {
    key: Key,
    at: Instant,
    long: Action,
    position: Position,
    back: Option<Position>,
    undo: Undo,
}

#[derive(Clone)]
enum Undo {
    Nothing,
    Boost,
    Toggle(String),
    Tap(Option<Instant>, Vec<(String, f64)>),
}

pub enum Event {
    Edit(Id, Edit),
    Signal(Key, bool),
    Tick,
    Devices(Vec<String>),
}

impl Midi {
    pub fn same_devices(&self, devices: &[String]) -> bool {
        self.devices == devices
    }
    pub fn due(&self, now: Instant) -> bool {
        self.held
            .iter()
            .any(|p| now.duration_since(p.at) >= Duration::from_millis(500))
    }
}

impl Library {
    fn resolve(&self, key: Key) -> Option<&Binding> {
        self.active()
            .overrides
            .iter()
            .chain(&self.bindings)
            .find(|b| b.key == key)
    }

    fn sound(&mut self, pos: Position, id: &str) -> Result<&mut Sound> {
        self.patches
            .iter_mut()
            .find(|p| p.id == pos.patch)
            .and_then(|p| p.scenes.iter_mut().find(|s| s.id == pos.scene))
            .and_then(|s| s.values.get_mut(id))
            .ok_or_else(|| anyhow!("対象の機材が見つかりません"))
    }

    fn perform(&mut self, a: &Action, now: Instant) -> Result<Undo> {
        let pos = self.position;
        match a {
            Action::None => {}
            Action::PrevSong | Action::NextSong => {
                let down = *a == Action::NextSong;
                let i = if let Some(id) = pos.song {
                    self.song_index(id)?
                        .checked_add_signed(if down { 1 } else { -1 })
                } else {
                    Some(0)
                };
                if let Some(s) = i.and_then(|i| self.setlists[0].get(i)) {
                    self.song(s.id)?;
                }
            }
            Action::PrevScene | Action::NextScene => {
                let delta = if *a == Action::NextScene { 1 } else { -1 };
                if let Some(id) = pos.song {
                    if let Some(i) = pos.step.checked_add_signed(delta)
                        && i < self.setlists[0][self.song_index(id)?].flow.len()
                    {
                        self.step(id, i)?;
                        self.back = None;
                    }
                } else if let Some(i) = self.scene_index(pos.scene)?.checked_add_signed(delta)
                    && let Some(s) = self.active().scenes.get(i)
                {
                    self.position.scene = s.id;
                    self.back = None;
                }
            }
            Action::Scene(id) => {
                self.scene(*id)?;
                self.back = None;
            }
            Action::Boost => {
                self.boost = !self.boost;
                return Ok(Undo::Boost);
            }
            Action::Toggle(id) => {
                let v = self.sound(pos, id)?;
                v.bypass = !v.bypass;
                return Ok(Undo::Toggle(id.clone()));
            }
            Action::Tap => {
                let prev = self.tap.replace(now);
                let mut values = vec![];
                if let Some(t) = prev {
                    let ms = now.duration_since(t).as_secs_f64() * 1000.;
                    if (20.0..=2000.).contains(&ms) {
                        let ids: Vec<_> = self
                            .active()
                            .graph
                            .nodes
                            .iter()
                            .filter(|n| n.kind == "delay")
                            .map(|n| n.id.clone())
                            .collect();
                        for id in ids {
                            let v = self.sound(pos, &id)?;
                            if let Some(old) = v.params.insert("time".into(), ms) {
                                values.push((id, old));
                            }
                        }
                    }
                }
                return Ok(Undo::Tap(prev, values));
            }
        }
        Ok(Undo::Nothing)
    }

    fn hold(&mut self, p: Press, now: Instant) -> Result<()> {
        self.position = p.position;
        self.back = p.back;
        self.validate_position()?;
        match p.undo {
            Undo::Nothing => {}
            Undo::Boost => self.boost = !self.boost,
            Undo::Toggle(id) => {
                let v = self.sound(p.position, &id)?;
                v.bypass = !v.bypass;
            }
            Undo::Tap(prev, values) => {
                self.tap = prev;
                for (id, time) in values {
                    self.sound(p.position, &id)?
                        .params
                        .insert("time".into(), time);
                }
            }
        }
        self.perform(&p.long, now)?;
        Ok(())
    }

    pub fn update(
        &mut self,
        midi: &mut Midi,
        event: Event,
        now: Instant,
        samples: &[Arc<Sample>],
        res: &Resources,
    ) -> Result<bool> {
        match event {
            Event::Devices(devices) => {
                if devices == midi.devices {
                    return Ok(false);
                }
                midi.devices = devices;
            }
            Event::Edit(_, Edit::Learn { on }) => midi.learning = on,
            Event::Edit(patch, e) => {
                ensure!(patch == self.position.patch, "選択中のパッチが変わりました");
                self.edit(e, samples, res)?;
                midi.held.clear();
            }
            Event::Signal(key, true) => {
                ensure!(key.number < 128, "番号は 0〜127 です");
                if midi.learning {
                    midi.learning = false;
                    if self.resolve(key).is_none() {
                        self.bindings.push(Binding::new(key));
                    }
                } else {
                    let Some(b) = self.resolve(key).cloned() else {
                        return Ok(false);
                    };
                    let position = self.position;
                    let back = self.back;
                    let undo = self.perform(&b.short, now)?;
                    if !b.short_only && key.kind != MidiKind::Pc && b.long != Action::None {
                        midi.held.retain(|p| p.key != key);
                        midi.held.push(Press {
                            key,
                            at: now,
                            long: b.long,
                            position,
                            back,
                            undo,
                        });
                    }
                }
            }
            Event::Signal(key, false) => {
                let Some(i) = midi.held.iter().position(|p| p.key == key) else {
                    return Ok(false);
                };
                let p = midi.held.remove(i);
                if now.duration_since(p.at) >= Duration::from_millis(500) {
                    self.hold(p, now)?;
                } else {
                    return Ok(false);
                }
            }
            Event::Tick => {
                while midi.due(now) {
                    let p = midi.held.remove(0);
                    self.hold(p, now)?;
                }
            }
        }
        self.validate_position()?;
        Ok(true)
    }

    pub fn demo(res: &Resources, samples: &[Arc<Sample>]) -> Result<Self> {
        ensure!(!samples.is_empty(), "ライブ見本には WAV が必要である");
        let mut lib = Self::new(initial(samples));
        lib.patches.clear();
        for (id, title, parallel) in [(1, "Club", false), (2, "Echo", true)] {
            let mut graph = initial(samples);
            graph.nodes[1].x = 870.;
            for (index, kind) in ["ts808", "delay", "reverb"].iter().enumerate() {
                let n = NodeDesc {
                    id: format!("n{}", 3 + index),
                    kind: (*kind).into(),
                    x: if parallel && index == 2 {
                        496.
                    } else {
                        300. + index as f64 * 188.
                    },
                    y: if parallel && index > 0 {
                        if index == 1 { 40. } else { 324. }
                    } else {
                        186.
                    },
                    ..graph.nodes[0].clone()
                };
                graph.nodes.push(n);
            }
            let mut links = vec![(1, 3), (3, 4), (5, 2)];
            if parallel {
                links.extend([(3, 5), (4, 2)]);
            } else {
                links.push((4, 5));
            }
            for (i, (from, to)) in links.into_iter().enumerate() {
                graph.cables.push(super::Cable {
                    id: format!("c{}", 6 + i),
                    from: format!("n{from}"),
                    to: format!("n{to}"),
                    from_port: String::new(),
                    to_port: String::new(),
                });
            }
            normalize(&mut graph, res, samples);
            graph.nodes[0].bypass = false;
            graph.nodes[1]
                .params
                .insert("master_db".into(), if parallel { -10. } else { -4. });
            let mut p = Patch::new(id, graph);
            p.name = title.into();
            let mut base = p.scenes.remove(0);
            for (i, (name, color)) in (if parallel {
                [("Air", "green"), ("Pulse", "blue"), ("Lead", "orange")]
            } else {
                [("Clean", "blue"), ("Drive", "orange"), ("Solo", "red")]
            })
            .into_iter()
            .enumerate()
            {
                base.id = i as u64 + 1;
                base.name = name.into();
                base.color = color.into();
                base.values.get_mut("n3").unwrap().bypass = if parallel { i < 2 } else { i == 0 };
                let delay = base.values.get_mut("n4").unwrap();
                delay.bypass = i < 2 && !(parallel && i == 1);
                delay.params.insert("mix".into(), 0.48);
                let reverb = base.values.get_mut("n5").unwrap();
                reverb.bypass = i == 1;
                reverb
                    .params
                    .insert("mix".into(), if parallel { 0.72 } else { 0.24 });
                p.scenes.push(base.clone());
            }
            lib.patches.push(p);
        }
        lib.next = 4;
        lib.setlists[0] = vec![
            Song {
                id: 1,
                name: "Opening".into(),
                patch: 1,
                flow: vec![1, 2, 1, 2, 3],
            },
            Song {
                id: 2,
                name: "Afterglow".into(),
                patch: 2,
                flow: vec![1, 2, 1, 3],
            },
            Song {
                id: 3,
                name: "Encore".into(),
                patch: 1,
                flow: vec![2, 1, 2, 3],
            },
        ];
        lib.step(1, 0)?;
        lib.bindings[2].short = Action::Boost;
        lib.bindings[3].short = Action::Tap;
        Ok(lib)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::GraphStore;
    fn resources() -> Resources {
        Resources {
            nams: vec![],
            irs: vec![],
        }
    }
    fn samples() -> Vec<Arc<Sample>> {
        vec![Arc::new(Sample {
            name: "riff".into(),
            path: "riff".into(),
            frames: vec![0.1; 48000],
            source_rate: 48000,
            source_channels: 1,
        })]
    }
    fn cc(number: u8) -> Key {
        Key {
            kind: MidiKind::Cc,
            number,
        }
    }

    #[test]
    fn long_press_returns_to_position_before_short_press() {
        let res = resources();
        let samples = samples();
        let mut lib = Library::demo(&res, &samples).unwrap();
        let mut midi = Midi::default();
        let start = Instant::now();
        let mut run = |event, ms| {
            lib.update(
                &mut midi,
                event,
                start + Duration::from_millis(ms),
                &samples,
                &res,
            )
            .unwrap();
            let p = lib.position;
            (p.song, p.step, p.scene)
        };
        assert_eq!(run(Event::Signal(cc(20), true), 0), (Some(1), 0, 1));
        run(Event::Signal(cc(20), false), 100);
        for i in 1..=5 {
            assert_eq!(
                run(Event::Signal(cc(21), true), i * 200).1,
                i.min(4) as usize
            );
            run(Event::Signal(cc(21), false), i * 200 + 100);
        }
        assert_eq!(
            run(Event::Edit(1, Edit::Step { song: 1, index: 2 }), 1200),
            (Some(1), 2, 1)
        );
        assert_eq!(run(Event::Signal(cc(21), true), 1300), (Some(1), 3, 2));
        assert_eq!(run(Event::Tick, 1799), (Some(1), 3, 2));
        assert_eq!(run(Event::Tick, 1800), (Some(2), 0, 1));
        run(Event::Signal(cc(21), false), 1860);
        run(Event::Signal(cc(20), true), 2000);
        assert_eq!(run(Event::Tick, 2500), (Some(1), 2, 1));
        run(Event::Signal(cc(21), true), 2600);
        run(Event::Signal(cc(21), false), 2700);
        assert_eq!(
            run(Event::Edit(1, Edit::SelectSong { id: 2 }), 2900),
            (Some(2), 0, 1)
        );
    }

    #[test]
    fn learn_override_and_short_only() {
        let res = resources();
        let samples = samples();
        let mut lib = Library::demo(&res, &samples).unwrap();
        let mut midi = Midi::default();
        let now = Instant::now();
        let key = Key {
            kind: MidiKind::Pc,
            number: 8,
        };
        lib.update(
            &mut midi,
            Event::Edit(1, Edit::Learn { on: true }),
            now,
            &samples,
            &res,
        )
        .unwrap();
        lib.update(&mut midi, Event::Signal(key, true), now, &samples, &res)
            .unwrap();
        let b = Binding {
            key,
            short: Action::Scene(3),
            long: Action::NextSong,
            short_only: false,
        };
        assert!(
            lib.edit(
                Edit::Bind {
                    local: false,
                    binding: b.clone()
                },
                &samples,
                &res
            )
            .is_err()
        );
        lib.edit(
            Edit::Bind {
                local: true,
                binding: b,
            },
            &samples,
            &res,
        )
        .unwrap();
        lib.update(&mut midi, Event::Signal(key, true), now, &samples, &res)
            .unwrap();
        assert_eq!(lib.position.scene, 3);
        assert!(!midi.due(now + Duration::from_secs(1)));
        lib.song(2).unwrap();
        assert!(lib.resolve(key).unwrap().short == Action::None);
    }

    #[test]
    fn legacy_board_round_trip_and_scene_isolation() {
        let path = std::env::temp_dir().join(format!("vertfx-live-{}.json", std::process::id()));
        let load =
            || GraphStore::load(Some(&path), Arc::new(resources()), Arc::new(samples()), 512);
        std::fs::write(&path, "{").unwrap();
        assert!(load().is_err());
        std::fs::write(&path,r#"{"nodes":[{"id":"n1","kind":"input","x":1,"y":2},{"id":"n2","kind":"output","x":3,"y":4}],"cables":[{"id":"c3","from":"n1","to":"n2"}],"buffer_size":128}"#).unwrap();
        let g = load().unwrap();
        assert_eq!(
            g.view()["live"]["patches"][0]["scenes"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let id = g.add_node("switcher", 0., 0.).unwrap();
        g.perform(Event::Edit(1, Edit::NewScene)).unwrap();
        let delay = g.add_node("delay", 0., 0.).unwrap();
        g.set_bypass(&delay, true).unwrap();
        g.set_param(&id, "loop1", 1.).unwrap();
        g.perform(Event::Edit(1, Edit::SelectScene { id: 1 }))
            .unwrap();
        let g = load().unwrap();
        assert_eq!(g.view()["cables"][0]["id"], "c3");
        assert_eq!(g.buffer_size(), Some(128));
        assert_eq!(g.view()["nodes"][2]["params"]["loop1"], 0.);
        assert_eq!(g.view()["nodes"][3]["bypass"], false);
        g.perform(Event::Edit(1, Edit::SelectScene { id: 2 }))
            .unwrap();
        assert_eq!(g.view()["nodes"][2]["params"]["loop1"], 1.);
        assert_eq!(g.view()["nodes"][3]["bypass"], true);
        g.perform(Event::Edit(1, Edit::AllScenes)).unwrap();
        g.remove_node(&delay).unwrap();
        g.perform(Event::Edit(1, Edit::SelectScene { id: 1 }))
            .unwrap();
        assert_eq!(g.view()["nodes"][2]["params"]["loop1"], 1.);
        assert_eq!(g.view()["nodes"].as_array().unwrap().len(), 3);
        std::fs::remove_file(path).unwrap();
    }
}
