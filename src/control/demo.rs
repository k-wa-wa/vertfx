//! 画面を試すための見本（`VERTFX_LIVE_DEMO=1` で、保存したファイルが無いときに使う）。
//! 同梱の WAV とブラウザ出力だけで鳴る。1 コアの Pod でも動くよう、重い回路モデルのアンプは使わない。

use std::collections::BTreeMap;

use super::library::{
    Action, Assign, LIBRARY_VERSION, Library, Patch, Position, Scene, SceneNode, Setlist, Song,
    default_switches, has_scene_power,
};
use super::model::{BROWSER, Cable, INPUT, NodeDesc, OUTPUT, WAV};

type Params<'a> = &'a [(&'a str, f64)];

fn params(p: Params<'_>) -> BTreeMap<String, f64> {
    p.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

fn node(id: &str, kind: &str, x: f64, y: f64, sample: &str) -> NodeDesc {
    NodeDesc {
        id: id.into(),
        kind: kind.into(),
        x,
        y,
        bypass: false,
        params: BTreeMap::new(),
        port: match kind {
            INPUT => WAV.into(),
            OUTPUT => BROWSER.into(),
            _ => String::new(),
        },
        sample: sample.into(),
        missing: false,
    }
}

fn cables(first: u64, pairs: &[(&str, &str)]) -> Vec<Cable> {
    pairs
        .iter()
        .zip(first..)
        .map(|((from, to), i)| Cable {
            id: format!("c{i}"),
            from: from.to_string(),
            to: to.to_string(),
            from_port: String::new(),
            to_port: String::new(),
        })
        .collect()
}

/// knobs に載せた機材だけを ON にしたシーン。always は、いつも ON の機材
fn scene(
    id: &str,
    name: &str,
    color: &str,
    nodes: &[NodeDesc],
    always: &[&str],
    knobs: &[(&str, Params<'_>)],
) -> Scene {
    Scene {
        id: id.into(),
        name: name.into(),
        color: color.into(),
        nodes: nodes
            .iter()
            .map(|n| {
                let set = knobs.iter().find(|(id, _)| *id == n.id);
                let v = SceneNode {
                    bypass: has_scene_power(&n.kind)
                        && set.is_none()
                        && !always.contains(&n.id.as_str()),
                    params: set.map(|(_, p)| params(p)).unwrap_or_default(),
                };
                (n.id.clone(), v)
            })
            .collect(),
    }
}

/// パッチ 2 つ（直列・並列）、曲 3 つの見本
pub fn library() -> Library {
    let drive = vec![
        node("n1", INPUT, 40.0, 200.0, "riff1"),
        node("n2", "ts808", 270.0, 150.0, ""),
        node("n3", "bd2", 450.0, 150.0, ""),
        node("n4", "cab_eq", 630.0, 180.0, ""),
        node("n5", "delay", 860.0, 150.0, ""),
        node("n6", "reverb", 1040.0, 150.0, ""),
        node("n7", OUTPUT, 1220.0, 200.0, ""),
    ];
    let on = ["n4"];
    let drive_scenes = vec![
        scene(
            "s21",
            "クリーン",
            "blue",
            &drive,
            &on,
            &[("n6", &[("mix", 0.2)])],
        ),
        scene(
            "s22",
            "クランチ",
            "green",
            &drive,
            &on,
            &[
                ("n2", &[("drive", 0.35), ("level", 0.6)]),
                ("n6", &[("mix", 0.12)]),
            ],
        ),
        scene(
            "s23",
            "サビ",
            "orange",
            &drive,
            &on,
            &[
                ("n3", &[("gain", 0.75), ("level", 0.45)]),
                ("n6", &[("mix", 0.15)]),
            ],
        ),
        scene(
            "s24",
            "ソロ",
            "red",
            &drive,
            &on,
            &[
                ("n2", &[("drive", 0.5), ("level", 0.75)]),
                ("n3", &[("gain", 0.7), ("level", 0.5)]),
                ("n5", &[("time", 380.0), ("mix", 0.32)]),
                ("n6", &[("mix", 0.22)]),
            ],
        ),
    ];

    let space = vec![
        node("n8", INPUT, 40.0, 260.0, "riff3"),
        node("n9", "rcbooster", 270.0, 60.0, ""),
        node("n10", "cab_eq", 450.0, 110.0, ""),
        node("n11", "dm2", 270.0, 330.0, ""),
        node("n12", "spring", 450.0, 330.0, ""),
        node("n13", OUTPUT, 700.0, 260.0, ""),
    ];
    let space_scenes = vec![
        scene("s25", "しずか", "blue", &space, &["n10", "n12"], &[]),
        scene(
            "s26",
            "ひろがり",
            "green",
            &space,
            &["n10"],
            &[
                ("n11", &[("echo", 0.6), ("intensity", 0.45)]),
                ("n12", &[("mix", 0.6), ("dwell", 0.6)]),
            ],
        ),
        scene(
            "s27",
            "山場",
            "orange",
            &space,
            &["n10"],
            &[
                ("n9", &[("gain", 0.8), ("volume", 0.3)]),
                ("n11", &[("echo", 0.5), ("intensity", 0.4)]),
                ("n12", &[("mix", 0.4)]),
            ],
        ),
    ];

    let song = |id: &str, name: &str, patch: &str, flow: &[&str]| Song {
        id: id.into(),
        name: name.into(),
        patch: patch.into(),
        flow: flow.iter().map(ToString::to_string).collect(),
    };
    let mut switches = default_switches();
    switches[2].short = Action::Boost;
    switches[3].short = Action::Tap;
    let echo = Action::Node {
        node: "n11".into(),
        param: String::new(),
    };
    let solo = Action::Scene {
        scene: "s24".into(),
    };
    let assign = |short: Option<Action>, long: Option<Action>| Assign { short, long };

    Library {
        version: LIBRARY_VERSION,
        buffer_size: None,
        next_id: 60,
        patches: vec![
            Patch {
                id: "p31".into(),
                name: "歪み（直列）".into(),
                cables: cables(
                    40,
                    &[
                        ("n1", "n2"),
                        ("n2", "n3"),
                        ("n3", "n4"),
                        ("n4", "n5"),
                        ("n5", "n6"),
                        ("n6", "n7"),
                    ],
                ),
                nodes: drive,
                scenes: drive_scenes,
                assigns: BTreeMap::from([("w3".into(), assign(None, Some(solo)))]),
            },
            Patch {
                id: "p32".into(),
                name: "広がり（並列）".into(),
                cables: cables(
                    50,
                    &[
                        ("n8", "n9"),
                        ("n9", "n10"),
                        ("n10", "n13"),
                        ("n8", "n11"),
                        ("n11", "n12"),
                        ("n12", "n13"),
                    ],
                ),
                nodes: space,
                scenes: space_scenes,
                assigns: BTreeMap::from([("w3".into(), assign(Some(echo), None))]),
            },
        ],
        songs: vec![
            song(
                "g33",
                "夜明けの道",
                "p31",
                &["s21", "s22", "s23", "s22", "s23", "s24", "s23"],
            ),
            song("g34", "遠い灯", "p32", &["s25", "s26", "s25", "s27"]),
            song("g35", "帰り道", "p31", &["s22", "s23", "s24", "s21"]),
        ],
        setlists: vec![Setlist {
            id: "l36".into(),
            name: "セットリスト".into(),
            songs: ["g33", "g34", "g35"].map(String::from).to_vec(),
        }],
        switches,
        position: Position {
            patch: "p31".into(),
            scene: "s21".into(),
            song: Some("g33".into()),
            step: 0,
        },
    }
}
