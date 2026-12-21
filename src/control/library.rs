//! パッチ・シーン・曲・セットリスト・スイッチの割り当ての保存形式と、ライブ中の位置の動き。
//! 音にもファイルにも触らない（適用は `live.rs`、読み書きは `store.rs`）。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::model::{Cable, GraphFile, INPUT, NodeDesc, OUTPUT, SWITCHER};

/// 保存形式の版。読めない版のファイルはエラーにする
pub const LIBRARY_VERSION: u32 = 2;

/// シーンに付けられる色（UI の `--accent` などの変数と対応する）
pub const COLORS: &[&str] = &["blue", "green", "orange", "red", "gray"];

/// 機材 1 つの、シーンごとの設定
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SceneNode {
    #[serde(default)]
    pub bypass: bool,
    #[serde(default)]
    pub params: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scene {
    pub id: String,
    pub name: String,
    pub color: String,
    #[serde(default)]
    pub nodes: BTreeMap<String, SceneNode>,
}

/// ボード 1 枚と、そのシーン
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Patch {
    pub id: String,
    pub name: String,
    /// つまみと ON / OFF は今のシーンの値の写しで、正本は `scenes` である
    pub nodes: Vec<NodeDesc>,
    pub cables: Vec<Cable>,
    #[serde(default)]
    pub scenes: Vec<Scene>,
    /// スイッチの割り当ての上書き（スイッチの id → 割り当て）
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub assigns: BTreeMap<String, Assign>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Song {
    pub id: String,
    pub name: String,
    pub patch: String,
    /// シーンの id の並び（同じシーンを何度でも置ける）
    pub flow: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Setlist {
    pub id: String,
    pub name: String,
    pub songs: Vec<String>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerKind {
    Cc,
    Pc,
    Note,
}

/// スイッチャーが送ってくる番号。チャンネルは見分けない
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Trigger {
    pub kind: TriggerKind,
    pub number: u8,
}

impl std::fmt::Display for Trigger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self.kind {
            TriggerKind::Cc => "CC",
            TriggerKind::Pc => "PC",
            TriggerKind::Note => "ノート",
        };
        write!(f, "{kind} {}", self.number)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    #[default]
    None,
    PrevScene,
    NextScene,
    PrevSong,
    NextSong,
    /// 決めたシーンへ
    Scene {
        scene: String,
    },
    /// 機材の ON / OFF。param はスイッチャーのループ（loop1..loop4）。空なら機材そのもの
    Node {
        node: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        param: String,
    },
    Boost,
    Tap,
}

impl Action {
    /// パッチの中のものを指すので、パッチごとの割り当てでだけ選べる
    pub fn is_patch_only(&self) -> bool {
        matches!(self, Action::Scene { .. } | Action::Node { .. })
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Press {
    Short,
    Long,
}

/// パッチごとの上書き。None は「全パッチ共通」のまま
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Assign {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short: Option<Action>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long: Option<Action>,
}

impl Assign {
    pub fn slot(&mut self, press: Press) -> &mut Option<Action> {
        match press {
            Press::Short => &mut self.short,
            Press::Long => &mut self.long,
        }
    }
}

/// 足元のスイッチ 1 つと、全パッチ共通の割り当て
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Switch {
    pub id: String,
    pub trigger: Trigger,
    pub short: Action,
    pub long: Action,
    /// 離した信号を送ってくるか。送らなければ長押しは効かない
    pub releases: bool,
}

/// ライブ中の位置
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub patch: String,
    pub scene: String,
    /// 開いている曲（無ければパッチを直に開いている）
    #[serde(default)]
    pub song: Option<String>,
    /// 流れの何番目か（0 始まり）
    #[serde(default)]
    pub step: usize,
}

/// 保存する全体
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Library {
    pub version: u32,
    /// オーディオインターフェースのバッファサイズ（サンプル数。0 でデバイスの既定値）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer_size: Option<u32>,
    pub next_id: u64,
    pub patches: Vec<Patch>,
    #[serde(default)]
    pub songs: Vec<Song>,
    /// 今は先頭の 1 つだけを使う
    #[serde(default)]
    pub setlists: Vec<Setlist>,
    #[serde(default)]
    pub switches: Vec<Switch>,
    /// 保存したときの位置。動いている間の正本は `store::Inner::nav` にある
    #[serde(default)]
    pub position: Position,
}

/// 曲を替える前の位置（反対向きに戻るときに使う）
#[derive(Clone, Debug, PartialEq)]
struct Trail {
    from: Position,
    forward: bool,
}

/// 今の位置と、曲を替えてきた道のり
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Nav {
    pub pos: Position,
    trail: Vec<Trail>,
}

impl Nav {
    pub fn at(pos: Position) -> Self {
        Self {
            pos,
            trail: Vec::new(),
        }
    }
}

/// 機材が自分の ON / OFF をシーンに持つか。入出力の ON / OFF は「鳴らす・聴く」の操作なので、シーンで変えない
pub fn has_scene_power(kind: &str) -> bool {
    kind != INPUT && kind != OUTPUT && kind != SWITCHER
}

pub fn scene_node(n: &NodeDesc) -> SceneNode {
    SceneNode {
        bypass: has_scene_power(&n.kind) && n.bypass,
        params: n.params.clone(),
    }
}

/// 最初のスイッチ（CC 20〜23）
pub fn default_switches() -> Vec<Switch> {
    let actions = [
        (Action::PrevScene, Action::PrevSong),
        (Action::NextScene, Action::NextSong),
        (Action::None, Action::None),
        (Action::None, Action::None),
    ];
    actions
        .into_iter()
        .zip(1u8..)
        .map(|((short, long), i)| Switch {
            id: format!("w{i}"),
            trigger: Trigger {
                kind: TriggerKind::Cc,
                number: 19 + i,
            },
            short,
            long,
            releases: true,
        })
        .collect()
}

impl Patch {
    pub fn scene(&self, id: &str) -> Option<&Scene> {
        self.scenes.iter().find(|s| s.id == id)
    }

    /// シーンの値を、機材の一覧に写す
    pub fn load_scene(&mut self, id: &str) {
        let Some(scene) = self.scenes.iter().find(|s| s.id == id) else {
            return;
        };
        for n in &mut self.nodes {
            let Some(v) = scene.nodes.get(&n.id) else {
                continue;
            };
            n.params.clone_from(&v.params);
            if has_scene_power(&n.kind) {
                n.bypass = v.bypass;
            }
        }
    }

    /// 機材の今の値を、全部のシーンに写す
    pub fn spread_node(&mut self, id: &str) {
        if let Some(n) = self.nodes.iter().find(|n| n.id == id) {
            let v = scene_node(n);
            for s in &mut self.scenes {
                s.nodes.insert(id.to_string(), v.clone());
            }
        }
    }

    /// 機材の今のつまみのうち keys だけを、全部のシーンに写す（ON / OFF は写さない）
    pub fn spread_params(&mut self, id: &str, keys: &[&str]) {
        let Some(n) = self.nodes.iter().find(|n| n.id == id) else {
            return;
        };
        let values: Vec<(String, f64)> = keys
            .iter()
            .filter_map(|k| Some((k.to_string(), *n.params.get(*k)?)))
            .collect();
        for s in &mut self.scenes {
            let v = s
                .nodes
                .entry(id.to_string())
                .or_insert_with(|| scene_node(n));
            v.params.extend(values.iter().cloned());
        }
    }

    /// 無くなった機材・シーンを指す割り当てを外す（共通の割り当てに戻る）
    pub fn drop_assigns(&mut self, gone: impl Fn(&Action) -> bool) {
        for a in self.assigns.values_mut() {
            for slot in [&mut a.short, &mut a.long] {
                if slot.as_ref().is_some_and(&gone) {
                    *slot = None;
                }
            }
        }
        self.assigns.retain(|_, a| *a != Assign::default());
    }
}

impl Library {
    /// 1 枚のボードから、パッチ 1 つ・シーン 1 つで始める
    pub fn from_graph(file: GraphFile) -> Self {
        let scene = Scene {
            id: "s1".into(),
            name: "シーン 1".into(),
            color: COLORS[0].into(),
            nodes: file
                .nodes
                .iter()
                .map(|n| (n.id.clone(), scene_node(n)))
                .collect(),
        };
        Self {
            version: LIBRARY_VERSION,
            buffer_size: file.buffer_size,
            next_id: file.next_id,
            position: Position {
                patch: "p1".into(),
                scene: scene.id.clone(),
                song: None,
                step: 0,
            },
            patches: vec![Patch {
                id: "p1".into(),
                name: "パッチ 1".into(),
                nodes: file.nodes,
                cables: file.cables,
                scenes: vec![scene],
                assigns: BTreeMap::new(),
            }],
            songs: vec![],
            setlists: vec![Setlist {
                id: "l1".into(),
                name: "セットリスト".into(),
                songs: vec![],
            }],
            switches: default_switches(),
        }
    }

    /// 新しい id（接頭辞は種類を表す。番号は全体で重ならない）
    pub fn new_id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}{}", self.next_id)
    }

    pub fn patch(&self, id: &str) -> Option<&Patch> {
        self.patches.iter().find(|p| p.id == id)
    }

    pub fn patch_mut(&mut self, id: &str) -> Option<&mut Patch> {
        self.patches.iter_mut().find(|p| p.id == id)
    }

    /// シーンを持つパッチ
    pub fn patch_of_scene(&self, scene: &str) -> Option<&Patch> {
        self.patches.iter().find(|p| p.scene(scene).is_some())
    }

    pub fn song(&self, id: &str) -> Option<&Song> {
        self.songs.iter().find(|s| s.id == id)
    }

    /// 曲の id を並びの順で返す
    pub fn order(&self) -> &[String] {
        self.setlists.first().map_or(&[], |l| &l.songs)
    }

    pub fn is_valid(&self, pos: &Position) -> bool {
        self.patch(&pos.patch)
            .is_some_and(|p| p.scene(&pos.scene).is_some())
            && pos.song.as_ref().is_none_or(|s| {
                self.song(s).is_some_and(|s| {
                    s.patch == pos.patch && (pos.step == 0 || pos.step < s.flow.len())
                })
            })
    }

    /// 流れから外れたシーン（直に選んだシーン）にいるか
    fn is_detour(&self, pos: &Position) -> bool {
        self.flow_scene(pos).is_some_and(|s| s != pos.scene)
    }

    /// 開いている曲の、今の位置のシーン
    fn flow_scene(&self, pos: &Position) -> Option<&str> {
        let song = self.song(pos.song.as_deref()?)?;
        song.flow.get(pos.step).map(String::as_str)
    }

    /// 曲の流れの step 番目の位置。流れが空なら、パッチの最初のシーン
    pub fn song_at(&self, id: &str, step: usize) -> Option<Position> {
        let song = self.song(id)?;
        let patch = self.patch(&song.patch)?;
        let scene = match song.flow.get(step) {
            Some(s) => s.clone(),
            None if step == 0 => patch.scenes.first()?.id.clone(),
            None => return None,
        };
        Some(Position {
            patch: patch.id.clone(),
            scene,
            song: Some(song.id.clone()),
            step,
        })
    }

    /// 前後のシーンへ。端では動かず false を返す
    pub fn step_scene(&self, nav: &mut Nav, forward: bool) -> bool {
        let pos = &nav.pos;
        let next = match &pos.song {
            Some(song) if self.is_detour(pos) && !forward => self.song_at(song, pos.step),
            Some(song) => step_index(pos.step, forward)
                .filter(|i| self.song(song).is_some_and(|s| *i < s.flow.len()))
                .and_then(|i| self.song_at(song, i)),
            None => self.patch(&pos.patch).and_then(|p| {
                let i = p.scenes.iter().position(|s| s.id == pos.scene)?;
                let s = p.scenes.get(step_index(i, forward)?)?;
                Some(Position {
                    scene: s.id.clone(),
                    ..pos.clone()
                })
            }),
        };
        match next {
            Some(p) => {
                *nav = Nav::at(p);
                true
            }
            None => false,
        }
    }

    /// 前後の曲へ。曲を替えてからシーンを動かさずに反対へ戻すと、替える前の位置に戻る。
    /// 曲を開いていなければ、次へで最初の曲を開く。端では動かず false を返す
    pub fn step_song(&self, nav: &mut Nav, forward: bool) -> bool {
        if let Some(t) = nav.trail.last()
            && t.forward != forward
            && self.is_valid(&t.from)
        {
            nav.pos = nav.trail.pop().expect("最後の要素がある").from;
            return true;
        }
        let order = self.order();
        let target = match &nav.pos.song {
            Some(id) => order
                .iter()
                .position(|s| s == id)
                .and_then(|i| order.get(step_index(i, forward)?)),
            None if forward => order.first(),
            None => None,
        };
        let Some(pos) = target.and_then(|id| self.song_at(id, 0)) else {
            return false;
        };
        let from = std::mem::replace(&mut nav.pos, pos);
        nav.trail.push(Trail { from, forward });
        true
    }

    /// 決めたシーンへ。曲を開いていてパッチが同じなら、流れの位置は覚えたまま寄り道する
    pub fn goto_scene(&self, nav: &mut Nav, scene: &str) -> bool {
        let Some(patch) = self.patch_of_scene(scene) else {
            return false;
        };
        let pos = if patch.id == nav.pos.patch {
            Position {
                scene: scene.to_string(),
                ..nav.pos.clone()
            }
        } else {
            Position {
                patch: patch.id.clone(),
                scene: scene.to_string(),
                song: None,
                step: 0,
            }
        };
        *nav = Nav::at(pos);
        true
    }

    /// パッチを開いているときの、スイッチの割り当て
    pub fn resolve(&self, patch: &str, switch: &str, press: Press) -> Action {
        let Some(w) = self.switches.iter().find(|w| w.id == switch) else {
            return Action::None;
        };
        let common = match press {
            Press::Short => &w.short,
            Press::Long => &w.long,
        };
        self.patch(patch)
            .and_then(|p| p.assigns.get(switch))
            .and_then(|a| match press {
                Press::Short => a.short.as_ref(),
                Press::Long => a.long.as_ref(),
            })
            .unwrap_or(common)
            .clone()
    }
}

fn step_index(i: usize, forward: bool) -> Option<usize> {
    if forward {
        i.checked_add(1)
    } else {
        i.checked_sub(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(id: &str, scenes: &[&str]) -> Patch {
        Patch {
            id: id.into(),
            name: id.into(),
            scenes: scenes
                .iter()
                .map(|s| Scene {
                    id: s.to_string(),
                    name: s.to_string(),
                    color: "blue".into(),
                    nodes: BTreeMap::new(),
                })
                .collect(),
            ..Patch::default()
        }
    }

    /// パッチ p1（a b c）と p2（x y）、曲は g1（p1: a b a）・g2（p1: c a）・g3（p2: x y）
    fn library() -> Library {
        let song = |id: &str, patch: &str, flow: &[&str]| Song {
            id: id.into(),
            name: id.into(),
            patch: patch.into(),
            flow: flow.iter().map(ToString::to_string).collect(),
        };
        let mut lib = Library::from_graph(GraphFile::default());
        lib.patches = vec![patch("p1", &["a", "b", "c"]), patch("p2", &["x", "y"])];
        lib.songs = vec![
            song("g3", "p2", &["x", "y"]),
            song("g1", "p1", &["a", "b", "a"]),
            song("g2", "p1", &["c", "a"]),
        ];
        lib.setlists[0].songs = ["g1", "g2", "g3"].map(String::from).to_vec();
        lib
    }

    fn at(lib: &Library, song: &str, step: usize) -> Nav {
        Nav::at(lib.song_at(song, step).unwrap())
    }

    fn place(nav: &Nav) -> (Option<&str>, usize, &str) {
        (nav.pos.song.as_deref(), nav.pos.step, &nav.pos.scene)
    }

    #[test]
    fn flow_repeats_a_scene_and_stops_at_both_ends() {
        let lib = library();
        let mut nav = at(&lib, "g1", 0);
        assert!(!lib.step_scene(&mut nav, false), "先頭より前へ動いた");
        assert!(lib.step_scene(&mut nav, true));
        assert!(lib.step_scene(&mut nav, true));
        assert_eq!(place(&nav), (Some("g1"), 2, "a"));
        assert!(!lib.step_scene(&mut nav, true), "勝手に次の曲へ進んだ");
        assert_eq!(place(&nav), (Some("g1"), 2, "a"));
    }

    #[test]
    fn songs_follow_the_setlist_and_start_from_the_top() {
        let lib = library();
        let mut nav = at(&lib, "g1", 1);
        assert!(!lib.step_song(&mut nav, false));
        assert!(lib.step_song(&mut nav, true));
        assert_eq!(place(&nav), (Some("g2"), 0, "c"));
        assert!(lib.step_song(&mut nav, true));
        assert_eq!(place(&nav), (Some("g3"), 0, "x"));
        assert_eq!(nav.pos.patch, "p2");
        assert!(!lib.step_song(&mut nav, true));
    }

    #[test]
    fn returning_right_after_changing_songs_restores_the_scene() {
        let lib = library();
        let mut nav = at(&lib, "g1", 2);
        lib.step_song(&mut nav, true);
        // 流れの端で動かなかった操作は、シーンを動かしたことにしない
        assert!(!lib.step_scene(&mut nav, false));
        lib.step_song(&mut nav, true);
        lib.step_song(&mut nav, false);
        assert_eq!(place(&nav), (Some("g2"), 0, "c"));
        lib.step_song(&mut nav, false);
        assert_eq!(place(&nav), (Some("g1"), 2, "a"));

        // シーンを動かした後は、前の曲も先頭から始まる
        lib.step_song(&mut nav, true);
        lib.step_scene(&mut nav, true);
        lib.step_song(&mut nav, false);
        assert_eq!(place(&nav), (Some("g1"), 0, "a"));
    }

    #[test]
    fn detour_keeps_the_place_in_the_flow() {
        let lib = library();
        let mut nav = at(&lib, "g1", 1);
        assert!(lib.goto_scene(&mut nav, "c"));
        assert_eq!(place(&nav), (Some("g1"), 1, "c"));
        let mut back = nav.clone();
        assert!(lib.step_scene(&mut back, false));
        assert_eq!(place(&back), (Some("g1"), 1, "b"));
        assert!(lib.step_scene(&mut nav, true));
        assert_eq!(place(&nav), (Some("g1"), 2, "a"));
        // 別のパッチのシーンを選ぶと、曲を閉じる
        assert!(lib.goto_scene(&mut nav, "y"));
        assert_eq!(place(&nav), (None, 0, "y"));
    }

    #[test]
    fn without_a_song_scenes_go_in_order() {
        let lib = library();
        let mut nav = Nav::at(Position {
            patch: "p1".into(),
            scene: "b".into(),
            ..Position::default()
        });
        assert!(!lib.step_song(&mut nav, false));
        assert!(lib.step_scene(&mut nav, true));
        assert!(!lib.step_scene(&mut nav, true));
        assert_eq!(place(&nav), (None, 0, "c"));
        assert!(lib.step_song(&mut nav, true));
        assert_eq!(place(&nav), (Some("g1"), 0, "a"));
        assert!(lib.step_song(&mut nav, false));
        assert_eq!(place(&nav), (None, 0, "c"));
    }

    #[test]
    fn patch_assignment_overrides_only_what_it_sets() {
        let mut lib = library();
        let boost = Assign {
            short: Some(Action::Boost),
            long: None,
        };
        lib.patches[1].assigns.insert("w2".into(), boost);
        assert_eq!(lib.resolve("p1", "w2", Press::Short), Action::NextScene);
        assert_eq!(lib.resolve("p2", "w2", Press::Short), Action::Boost);
        assert_eq!(lib.resolve("p2", "w2", Press::Long), Action::NextSong);
        assert_eq!(lib.resolve("p2", "無い", Press::Short), Action::None);
    }
}
