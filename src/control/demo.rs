//! 画面を試すための見本（`VERTFX_LIVE_DEMO=1` で、保存したファイルが無いときに使う）。
//! 同梱の WAV とブラウザ出力だけで鳴る。1 コアの Pod でも動くよう、重い回路モデルのアンプは使わない。

use std::collections::BTreeMap;

use super::library::{
    LIBRARY_VERSION, Library, Patch, Position, Scene, SceneNode, Setlist, default_switches,
    has_scene_power,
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

/// id の番号を offset だけずらす（「n3」→「n103」）
fn shift(id: &str, offset: u64) -> String {
    let (prefix, n) = id.split_at(1);
    format!(
        "{prefix}{}",
        n.parse::<u64>().expect("見本の id は番号付き") + offset
    )
}

/// ボードを写した、別のパッチ（id は offset だけずらす）。scenes は（元のシーンの id, 名前）の並び
fn copy(from: &Patch, id: &str, name: &str, offset: u64, scenes: &[(&str, &str)]) -> Patch {
    let mut nodes = from.nodes.clone();
    nodes.iter_mut().for_each(|n| n.id = shift(&n.id, offset));
    let mut cables = from.cables.clone();
    for c in &mut cables {
        c.id = shift(&c.id, offset);
        c.from = shift(&c.from, offset);
        c.to = shift(&c.to, offset);
    }
    let scenes = scenes
        .iter()
        .map(|(src, name)| {
            let s = from.scene(src).expect("見本のシーン");
            Scene {
                id: shift(&s.id, offset),
                name: (*name).into(),
                color: s.color.clone(),
                nodes: s
                    .nodes
                    .iter()
                    .map(|(n, v)| (shift(n, offset), v.clone()))
                    .collect(),
            }
        })
        .collect();
    Patch {
        id: id.into(),
        name: name.into(),
        nodes,
        cables,
        scenes,
        assigns: BTreeMap::new(),
        sample: true,
    }
}

/// 曲名を付けたパッチ 4 つ（直列・並列のボードを 2 つずつ）と、それを使うセットリスト 2 つの見本
pub fn library() -> Library {
    let drive = vec![
        node("n1", INPUT, 40.0, 200.0, "riff1"),
        node("n2", "ts808", 270.0, 150.0, ""),
        node("n3", "bd2", 450.0, 150.0, ""),
        node("n4", "ir:04-greenback-e606", 630.0, 180.0, ""),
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
        node("n10", "ir:04-greenback-e606", 450.0, 110.0, ""),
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

    let mut lib = Library {
        version: LIBRARY_VERSION,
        buffer_size: None,
        next_id: 300,
        patches: vec![
            Patch {
                id: "p31".into(),
                name: "夜明けの道".into(),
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
                assigns: BTreeMap::new(),
                sample: true,
            },
            Patch {
                id: "p32".into(),
                name: "遠い灯".into(),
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
                assigns: BTreeMap::new(),
                sample: true,
            },
        ],
        setlists: vec![
            Setlist {
                id: "l40".into(),
                name: "1/12 下北沢".into(),
                patches: ["p31", "p32", "p33"].map(String::from).to_vec(),
                sample: true,
            },
            Setlist {
                id: "l41".into(),
                name: "2/3 渋谷".into(),
                patches: ["p34", "p33", "p31"].map(String::from).to_vec(),
                sample: true,
            },
        ],
        switches: default_switches(),
        position: Position {
            patch: "p31".into(),
            scene: "s21".into(),
            setlist: Some("l40".into()),
            at: 0,
        },
        draft: None,
    };
    let more = [
        copy(
            &lib.patches[0],
            "p33",
            "帰り道",
            100,
            &[
                ("s22", "Aメロ"),
                ("s23", "サビ"),
                ("s24", "ソロ"),
                ("s21", "アウトロ"),
            ],
        ),
        copy(
            &lib.patches[1],
            "p34",
            "サイレン",
            200,
            &[("s25", "イントロ"), ("s27", "サビ")],
        ),
    ];
    lib.patches.extend(more);
    lib
}
