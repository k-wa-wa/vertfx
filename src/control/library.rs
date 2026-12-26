//! パッチ・シーン・セットリスト・スイッチの割り当ての保存形式と、ライブ中の位置の動き。
//! 音にもファイルにも触らない（適用は `live.rs`、読み書きは `store.rs`）。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::model::{Cable, GraphFile, INPUT, NodeDesc, OUTPUT, SWITCHER};

/// 保存形式の版。読めない版のファイルはエラーにする
pub const LIBRARY_VERSION: u32 = 3;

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
    /// 試すために足した見本。開発者設定の「見本を消す」で、これだけを消す
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sample: bool,
}

/// ライブ 1 本ぶんの、パッチの演奏順。同じパッチを複数のセットリストで使える
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Setlist {
    pub id: String,
    pub name: String,
    /// パッチの id の並び（同じパッチを 2 回置いてもよい）
    pub patches: Vec<String>,
    /// 試すために足した見本。開発者設定の「見本を消す」で、これだけを消す
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sample: bool,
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
    PrevPatch,
    NextPatch,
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
    Tuner,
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
    /// 開いているセットリスト（無ければパッチを直に開いている）
    #[serde(default)]
    pub setlist: Option<String>,
    /// セットリストの何番目か（0 始まり）
    #[serde(default)]
    pub at: usize,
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
    pub setlists: Vec<Setlist>,
    #[serde(default)]
    pub switches: Vec<Switch>,
    /// 保存したときの位置。動いている間の正本は `store::Inner::nav` にある
    #[serde(default)]
    pub position: Position,
    /// 今のパッチ（`position.patch`）の、まだ保存していない姿。`patches` には保存した姿を置く。
    /// 動いている間は逆に、`patches` に下書きを置き、保存した姿を `store::Inner::saved` に持つ
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<Patch>,
}

/// パッチを替える前の位置（反対向きに戻るときに使う）
#[derive(Clone, Debug, PartialEq)]
struct Trail {
    from: Position,
    forward: bool,
}

/// 今の位置と、パッチを替えてきた道のり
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
        (Action::PrevScene, Action::PrevPatch),
        (Action::NextScene, Action::NextPatch),
        (Action::None, Action::None),
        (Action::None, Action::Tuner),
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

    /// 機材の今の設定（つまみ・ON / OFF・スイッチャーのループ）を、全部のシーンに写す
    pub fn spread_node(&mut self, id: &str) {
        if let Some(n) = self.nodes.iter().find(|n| n.id == id) {
            let v = scene_node(n);
            for s in &mut self.scenes {
                s.nodes.insert(id.to_string(), v.clone());
            }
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
                setlist: None,
                at: 0,
            },
            patches: vec![Patch {
                id: "p1".into(),
                name: "パッチ 1".into(),
                nodes: file.nodes,
                cables: file.cables,
                scenes: vec![scene],
                assigns: BTreeMap::new(),
                sample: false,
            }],
            setlists: vec![],
            switches: default_switches(),
            draft: None,
        }
    }

    /// 新しい id（接頭辞は種類を表す。番号は全体で重ならない）
    pub fn new_id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}{}", self.next_id)
    }

    /// 見本のパッチかセットリストが入っているか
    pub fn has_samples(&self) -> bool {
        self.patches.iter().any(|p| p.sample) || self.setlists.iter().any(|l| l.sample)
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

    pub fn setlist(&self, id: &str) -> Option<&Setlist> {
        self.setlists.iter().find(|l| l.id == id)
    }

    pub fn is_valid(&self, pos: &Position) -> bool {
        self.patch(&pos.patch)
            .is_some_and(|p| p.scene(&pos.scene).is_some())
            && pos.setlist.as_ref().is_none_or(|l| {
                self.setlist(l)
                    .is_some_and(|l| l.patches.get(pos.at) == Some(&pos.patch))
            })
    }

    /// パッチの最初のシーン。setlist があれば、その at 番目として開く
    pub fn first_scene(&self, patch: &str, setlist: Option<(&str, usize)>) -> Option<Position> {
        let p = self.patch(patch)?;
        Some(Position {
            patch: p.id.clone(),
            scene: p.scenes.first()?.id.clone(),
            setlist: setlist.map(|(l, _)| l.to_string()),
            at: setlist.map_or(0, |(_, at)| at),
        })
    }

    /// セットリストの at 番目の位置
    pub fn setlist_at(&self, id: &str, at: usize) -> Option<Position> {
        let patch = self.setlist(id)?.patches.get(at)?;
        self.first_scene(patch, Some((id, at)))
    }

    /// パッチを開く。今のセットリストにあればその中の位置として、無ければセットリストを閉じて開く
    pub fn open_patch(&self, patch: &str) -> Option<Position> {
        self.first_scene(patch, None)
    }

    /// 前後のシーンへ。パッチのシーンの並びの順に進み、端では動かず false を返す
    pub fn step_scene(&self, nav: &mut Nav, forward: bool) -> bool {
        let pos = &nav.pos;
        let next = self.patch(&pos.patch).and_then(|p| {
            let i = p.scenes.iter().position(|s| s.id == pos.scene)?;
            let s = p.scenes.get(step_index(i, forward)?)?;
            Some(Position {
                scene: s.id.clone(),
                ..pos.clone()
            })
        });
        match next {
            Some(p) => {
                *nav = Nav::at(p);
                true
            }
            None => false,
        }
    }

    /// 前後のパッチへ。セットリストを開いていればその順に、開いていなければパッチの一覧の順に進む。
    /// パッチを替えてからシーンを動かさずに反対へ戻すと、替える前の位置に戻る。端では動かず false を返す
    pub fn step_patch(&self, nav: &mut Nav, forward: bool) -> bool {
        if let Some(t) = nav.trail.last()
            && t.forward != forward
            && self.is_valid(&t.from)
        {
            nav.pos = nav.trail.pop().expect("最後の要素がある").from;
            return true;
        }
        let target = match &nav.pos.setlist {
            Some(l) => step_index(nav.pos.at, forward).and_then(|at| self.setlist_at(l, at)),
            None => self
                .patches
                .iter()
                .position(|p| p.id == nav.pos.patch)
                .and_then(|i| step_index(i, forward))
                .and_then(|i| self.patches.get(i))
                .and_then(|p| self.first_scene(&p.id, None)),
        };
        let Some(pos) = target else {
            return false;
        };
        let from = std::mem::replace(&mut nav.pos, pos);
        nav.trail.push(Trail { from, forward });
        true
    }

    /// 決めたシーンへ。別のパッチのシーンなら、そのパッチを開いてから移る
    pub fn goto_scene(&self, nav: &mut Nav, scene: &str) -> bool {
        let Some(patch) = self.patch_of_scene(scene) else {
            return false;
        };
        let base = if patch.id == nav.pos.patch {
            Some(nav.pos.clone())
        } else {
            self.open_patch(&patch.id)
        };
        let Some(base) = base else {
            return false;
        };
        *nav = Nav::at(Position {
            scene: scene.to_string(),
            ..base
        });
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

    /// パッチ p1（a b c）・p2（x y）・p3（z）。セットリスト l1 は p1 p2 p1、l2 は p3 p1
    fn library() -> Library {
        let list = |id: &str, patches: &[&str]| Setlist {
            id: id.into(),
            name: id.into(),
            patches: patches.iter().map(ToString::to_string).collect(),
            sample: false,
        };
        let mut lib = Library::from_graph(GraphFile::default());
        lib.patches = vec![
            patch("p1", &["a", "b", "c"]),
            patch("p2", &["x", "y"]),
            patch("p3", &["z"]),
        ];
        lib.setlists = vec![list("l1", &["p1", "p2", "p1"]), list("l2", &["p3", "p1"])];
        lib
    }

    fn at(lib: &Library, setlist: &str, at: usize) -> Nav {
        Nav::at(lib.setlist_at(setlist, at).unwrap())
    }

    fn place(nav: &Nav) -> (Option<&str>, usize, &str) {
        (nav.pos.setlist.as_deref(), nav.pos.at, &nav.pos.scene)
    }

    #[test]
    fn scenes_go_in_order_and_stop_at_both_ends() {
        let lib = library();
        let mut nav = at(&lib, "l1", 0);
        assert!(!lib.step_scene(&mut nav, false), "先頭より前へ動いた");
        assert!(lib.step_scene(&mut nav, true));
        assert!(lib.step_scene(&mut nav, true));
        assert_eq!(place(&nav), (Some("l1"), 0, "c"));
        assert!(!lib.step_scene(&mut nav, true), "勝手に次のパッチへ進んだ");
        assert_eq!(place(&nav), (Some("l1"), 0, "c"));
    }

    #[test]
    fn patches_follow_the_setlist_and_start_from_the_top() {
        let lib = library();
        let mut nav = at(&lib, "l1", 0);
        lib.step_scene(&mut nav, true);
        assert!(!lib.step_patch(&mut nav, false));
        assert!(lib.step_patch(&mut nav, true));
        assert_eq!(place(&nav), (Some("l1"), 1, "x"));
        lib.step_scene(&mut nav, true);
        // 同じパッチが 2 回出てきても、並びの次へ進む
        assert!(lib.step_patch(&mut nav, true));
        assert_eq!(place(&nav), (Some("l1"), 2, "a"));
        assert_eq!(nav.pos.patch, "p1");
        assert!(!lib.step_patch(&mut nav, true), "セットリストの端を越えた");
    }

    #[test]
    fn returning_right_after_changing_patches_restores_the_scene() {
        let lib = library();
        let mut nav = at(&lib, "l1", 0);
        lib.step_scene(&mut nav, true);
        lib.step_scene(&mut nav, true);
        lib.step_patch(&mut nav, true);
        // パッチの端で動かなかった操作は、シーンを動かしたことにしない
        assert!(!lib.step_scene(&mut nav, false));
        lib.step_patch(&mut nav, true);
        lib.step_patch(&mut nav, false);
        assert_eq!(place(&nav), (Some("l1"), 1, "x"));
        lib.step_patch(&mut nav, false);
        assert_eq!(place(&nav), (Some("l1"), 0, "c"));

        // シーンを動かした後は、前のパッチも先頭から始まる
        lib.step_patch(&mut nav, true);
        lib.step_scene(&mut nav, true);
        lib.step_patch(&mut nav, false);
        assert_eq!(place(&nav), (Some("l1"), 0, "a"));
    }

    #[test]
    fn without_a_setlist_patches_go_in_library_order() {
        let lib = library();
        let mut nav = Nav::at(lib.first_scene("p2", None).unwrap());
        assert!(lib.step_patch(&mut nav, true));
        assert_eq!(
            (nav.pos.patch.as_str(), place(&nav)),
            ("p3", (None, 0, "z"))
        );
        assert!(!lib.step_patch(&mut nav, true));
    }

    #[test]
    fn opening_a_patch_closes_the_setlist() {
        let lib = library();
        let mut nav = at(&lib, "l1", 2);
        // 1 つのパッチは複数のセットリストに入りうるので、パッチを選んでもセットリストは選ばない
        let pos = lib.open_patch("p1").unwrap();
        assert_eq!((pos.setlist.as_deref(), pos.at), (None, 0));
        // 同じパッチの中のシーンへ移るだけなら、セットリストはそのまま
        assert!(lib.goto_scene(&mut nav, "b"));
        assert_eq!(place(&nav), (Some("l1"), 2, "b"));
        // 別のパッチのシーンへ移ると、セットリストを閉じる
        assert!(lib.goto_scene(&mut nav, "y"));
        assert_eq!(place(&nav), (None, 0, "y"));
    }

    #[test]
    fn a_position_must_match_its_setlist() {
        let lib = library();
        let mut pos = lib.setlist_at("l1", 1).unwrap();
        assert!(lib.is_valid(&pos));
        pos.at = 0;
        assert!(
            !lib.is_valid(&pos),
            "セットリストのその場所に無いパッチを有効にした"
        );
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
        assert_eq!(lib.resolve("p2", "w2", Press::Long), Action::NextPatch);
        assert_eq!(lib.resolve("p2", "無い", Press::Short), Action::None);
    }
}
