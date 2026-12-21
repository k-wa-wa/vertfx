//! 配線・ライブ設定ファイルの初期化と正規化（足りないつまみの補完、不正ケーブルの除去、シーン整合）。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use super::compile::{edges, reaches};
use super::model::{
    BROWSER, Cable, DEFAULT_SCENE_COLOR, GraphFile, INPUT, LIVE_FILE_VERSION, LiveFile,
    LivePosition, MidiAction, MidiSwitch, MidiTrigger, NodeDesc, OUTPUT, Patch, SWITCHER, Scene,
    SceneNodeState, Setlist, Song, WAV,
};
use super::ports::{in_port, out_port, parse_channel, port_value};
use crate::assets::wav::Sample;
use crate::nodes::Resources;
use crate::realtime::MAX_BUFFER_SIZE;
use crate::realtime::rig::MAX_NODES;

/// 入出力の箱が使っているデバイス（except の箱を除く）
pub(super) fn devices_in_use(nodes: &[NodeDesc], except: Option<&str>) -> BTreeSet<String> {
    nodes
        .iter()
        .filter(|n| (n.kind == INPUT || n.kind == OUTPUT) && Some(n.id.as_str()) != except)
        .filter_map(|n| parse_channel(&n.port).map(|(_, d)| d.to_string()))
        .collect()
}

/// ファイルが無いときの配線: WAV の入力 1 つとブラウザの出力 1 つ（つながっていない）
pub(super) fn initial(samples: &[Arc<Sample>]) -> GraphFile {
    let input = NodeDesc {
        id: "n1".into(),
        kind: INPUT.into(),
        x: 40.0,
        y: 240.0,
        bypass: false,
        params: BTreeMap::new(),
        port: WAV.into(),
        sample: samples.first().map(|s| s.name.clone()).unwrap_or_default(),
        missing: false,
    };
    let output = NodeDesc {
        id: "n2".into(),
        kind: OUTPUT.into(),
        x: 420.0,
        port: BROWSER.into(),
        sample: String::new(),
        ..input.clone()
    };
    GraphFile {
        nodes: vec![input, output],
        cables: vec![],
        next_id: 2,
        buffer_size: None,
    }
}

/// 既定の MIDI スイッチ 4 つ（CC 20〜23）
pub(super) fn default_midi_switches() -> Vec<MidiSwitch> {
    vec![
        MidiSwitch {
            id: "sw1".into(),
            label: "スイッチ 1".into(),
            trigger: MidiTrigger::Cc {
                channel: None,
                number: 20,
            },
            short: MidiAction::PrevScene,
            long: MidiAction::PrevSong,
            momentary: true,
        },
        MidiSwitch {
            id: "sw2".into(),
            label: "スイッチ 2".into(),
            trigger: MidiTrigger::Cc {
                channel: None,
                number: 21,
            },
            short: MidiAction::NextScene,
            long: MidiAction::NextSong,
            momentary: true,
        },
        MidiSwitch {
            id: "sw3".into(),
            label: "スイッチ 3".into(),
            trigger: MidiTrigger::Cc {
                channel: None,
                number: 22,
            },
            short: MidiAction::None,
            long: MidiAction::None,
            momentary: true,
        },
        MidiSwitch {
            id: "sw4".into(),
            label: "スイッチ 4".into(),
            trigger: MidiTrigger::Cc {
                channel: None,
                number: 23,
            },
            short: MidiAction::None,
            long: MidiAction::None,
            momentary: true,
        },
    ]
}

/// グラフの現在状態からシーン 1 つ分のスナップショットを作る
pub(super) fn scene_nodes_from_graph(nodes: &[NodeDesc]) -> BTreeMap<String, SceneNodeState> {
    nodes
        .iter()
        .map(|n| {
            (
                n.id.clone(),
                SceneNodeState {
                    bypass: n.bypass,
                    params: n.params.clone(),
                },
            )
        })
        .collect()
}

/// グラフにシーンの状態を反映する（入出力ノードの bypass は維持する）
pub(super) fn apply_scene_to_graph(nodes: &mut [NodeDesc], scene: &Scene) {
    for n in nodes {
        let Some(st) = scene.nodes.get(&n.id) else {
            continue;
        };
        if n.kind != INPUT && n.kind != OUTPUT {
            n.bypass = st.bypass;
        }
        n.params = st.params.clone();
    }
}

/// 旧 `GraphFile` を 1 パッチ・1 シーンの `LiveFile` へ変換する
pub(super) fn from_legacy_graph(
    mut graph: GraphFile,
    res: &Resources,
    samples: &[Arc<Sample>],
) -> LiveFile {
    let buffer_size = graph.buffer_size.take().map(|v| v.min(MAX_BUFFER_SIZE));
    normalize(&mut graph, res, samples);
    let scene_nodes = scene_nodes_from_graph(&graph.nodes);
    let patch = Patch {
        id: "p1".into(),
        name: "パッチ 1".into(),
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
    LiveFile {
        version: LIVE_FILE_VERSION,
        patches: vec![patch],
        songs: Vec::new(),
        setlists: vec![Setlist {
            id: "sl1".into(),
            name: "セットリスト 1".into(),
            song_ids: Vec::new(),
        }],
        position: LivePosition {
            setlist_id: "sl1".into(),
            song_id: None,
            flow_index: 0,
            patch_id: "p1".into(),
            scene_id: "s1".into(),
        },
        midi_switches: default_midi_switches(),
        buffer_size,
        next_patch_id: 1,
        next_song_id: 0,
        next_setlist_id: 1,
        next_switch_id: 4,
    }
}

/// 通常時の初期 `LiveFile`（WAV 入力とブラウザ出力だけの 1 パッチ・1 シーン）
pub(super) fn initial_live(res: &Resources, samples: &[Arc<Sample>]) -> LiveFile {
    from_legacy_graph(initial(samples), res, samples)
}

fn demo_node(
    id: &str,
    kind: &str,
    x: f64,
    y: f64,
    port: &str,
    sample: &str,
    bypass: bool,
) -> NodeDesc {
    NodeDesc {
        id: id.into(),
        kind: kind.into(),
        x,
        y,
        bypass,
        params: BTreeMap::new(),
        port: port.into(),
        sample: sample.into(),
        missing: false,
    }
}

fn demo_cable(id: &str, from: &str, from_port: &str, to: &str, to_port: &str) -> Cable {
    Cable {
        id: id.into(),
        from: from.into(),
        to: to.into(),
        from_port: from_port.into(),
        to_port: to_port.into(),
    }
}

/// `VERTFX_LIVE_DEMO=1` でファイルが無いときに作る見本データ
pub(super) fn demo_live(res: &Resources, samples: &[Arc<Sample>]) -> LiveFile {
    let sample1 = samples
        .iter()
        .find(|s| s.name == "riff1")
        .or_else(|| samples.first())
        .map(|s| s.name.clone())
        .unwrap_or_default();
    let sample2 = samples
        .iter()
        .find(|s| s.name == "riff2")
        .or_else(|| samples.first())
        .map(|s| s.name.clone())
        .unwrap_or_default();
    let cab_kind = res
        .irs
        .first()
        .map(|ir| format!("ir:{}", ir.name))
        .unwrap_or_else(|| "cab_eq".into());

    // パッチ 1（直列）: INPUT -> TS808 -> Cab -> Delay -> Reverb -> OUTPUT
    let mut g1 = GraphFile {
        nodes: vec![
            demo_node("n1", INPUT, 30.0, 180.0, WAV, &sample1, false),
            demo_node("n2", "ts808", 240.0, 130.0, "", "", true),
            demo_node("n3", &cab_kind, 430.0, 145.0, "", "", false),
            demo_node("n4", "delay", 640.0, 130.0, "", "", true),
            demo_node("n5", "reverb", 830.0, 130.0, "", "", false),
            demo_node("n6", OUTPUT, 1020.0, 180.0, BROWSER, "", false),
        ],
        cables: vec![
            demo_cable("c1", "n1", "", "n2", ""),
            demo_cable("c2", "n2", "", "n3", ""),
            demo_cable("c3", "n3", "", "n4", ""),
            demo_cable("c4", "n4", "", "n5", ""),
            demo_cable("c5", "n5", "", "n6", ""),
        ],
        next_id: 6,
        buffer_size: None,
    };
    normalize(&mut g1, res, samples);
    // 見本はすぐ聴けるように WAV 入力を再生状態にしておく
    if let Some(n) = g1.nodes.iter_mut().find(|n| n.id == "n1") {
        n.bypass = false;
    }

    type SceneEdit<'a> = (&'a str, bool, Vec<(&'a str, f64)>);

    let make_scene_from =
        |base: &[NodeDesc], id: &str, name: &str, color: &str, edits: Vec<SceneEdit<'_>>| {
            let mut nodes = scene_nodes_from_graph(base);
            for (nid, bypass, params) in edits {
                if let Some(st) = nodes.get_mut(nid) {
                    st.bypass = bypass;
                    for (k, v) in params {
                        st.params.insert(k.into(), v);
                    }
                }
            }
            Scene {
                id: id.into(),
                name: name.into(),
                color: color.into(),
                nodes,
            }
        };

    let p1_scenes = vec![
        make_scene_from(
            &g1.nodes,
            "s1",
            "Clean",
            "slate",
            vec![
                ("n2", true, vec![("drive", 0.35), ("level", 0.7)]),
                ("n4", true, vec![("time", 380.0), ("mix", 0.25)]),
                ("n5", false, vec![("decay", 2.2), ("mix", 0.22)]),
            ],
        ),
        make_scene_from(
            &g1.nodes,
            "s2",
            "Crunch",
            "amber",
            vec![
                (
                    "n2",
                    false,
                    vec![("drive", 0.55), ("tone", 0.5), ("level", 0.72)],
                ),
                ("n4", true, vec![("time", 380.0), ("mix", 0.25)]),
                ("n5", false, vec![("decay", 2.4), ("mix", 0.25)]),
            ],
        ),
        make_scene_from(
            &g1.nodes,
            "s3",
            "Lead",
            "rose",
            vec![
                (
                    "n2",
                    false,
                    vec![("drive", 0.85), ("tone", 0.58), ("level", 0.82)],
                ),
                (
                    "n4",
                    false,
                    vec![("time", 360.0), ("feedback", 0.42), ("mix", 0.35)],
                ),
                ("n5", false, vec![("decay", 2.8), ("mix", 0.32)]),
            ],
        ),
        make_scene_from(
            &g1.nodes,
            "s4",
            "Ambient",
            "blue",
            vec![
                ("n2", true, vec![]),
                (
                    "n4",
                    false,
                    vec![("time", 480.0), ("feedback", 0.56), ("mix", 0.46)],
                ),
                ("n5", false, vec![("decay", 4.6), ("mix", 0.45)]),
            ],
        ),
    ];

    // パッチ 2（並列・スイッチャー含む）:
    // INPUT -> Switcher (Loop1: BD-2, Loop2: Delay) -> Cab EQ -> OUTPUT
    //       \-> Reverb（並列アンビエント）----------------------^
    let mut g2 = GraphFile {
        nodes: vec![
            demo_node("n1", INPUT, 30.0, 220.0, WAV, &sample2, false),
            demo_node("n2", SWITCHER, 250.0, 200.0, "", "", false),
            demo_node("n3", "bd2", 260.0, -40.0, "", "", false),
            demo_node("n4", "delay", 450.0, -40.0, "", "", false),
            demo_node("n5", "cab_eq", 660.0, 190.0, "", "", false),
            demo_node("n6", "reverb", 450.0, 390.0, "", "", false),
            demo_node("n7", OUTPUT, 900.0, 220.0, BROWSER, "", false),
        ],
        cables: vec![
            demo_cable("c1", "n1", "", "n2", ""),
            demo_cable("c2", "n2", "send1", "n3", ""),
            demo_cable("c3", "n3", "", "n2", "ret1"),
            demo_cable("c4", "n2", "send2", "n4", ""),
            demo_cable("c5", "n4", "", "n2", "ret2"),
            demo_cable("c6", "n2", "", "n5", ""),
            demo_cable("c7", "n5", "", "n7", ""),
            demo_cable("c8", "n1", "", "n6", ""),
            demo_cable("c9", "n6", "", "n7", ""),
        ],
        next_id: 7,
        buffer_size: None,
    };
    normalize(&mut g2, res, samples);
    if let Some(n) = g2.nodes.iter_mut().find(|n| n.id == "n1") {
        n.bypass = false;
    }

    let p2_scenes = vec![
        make_scene_from(
            &g2.nodes,
            "s1",
            "Backing",
            "emerald",
            vec![
                ("n2", false, vec![("loop1", 1.0), ("loop2", 0.0)]),
                (
                    "n3",
                    false,
                    vec![("gain", 0.45), ("tone", 0.5), ("level", 0.65)],
                ),
                ("n6", false, vec![("decay", 2.0), ("mix", 0.22)]),
            ],
        ),
        make_scene_from(
            &g2.nodes,
            "s2",
            "Drive + Echo",
            "violet",
            vec![
                ("n2", false, vec![("loop1", 1.0), ("loop2", 1.0)]),
                (
                    "n3",
                    false,
                    vec![("gain", 0.82), ("tone", 0.56), ("level", 0.76)],
                ),
                (
                    "n4",
                    false,
                    vec![("time", 380.0), ("feedback", 0.4), ("mix", 0.36)],
                ),
                ("n6", false, vec![("decay", 2.8), ("mix", 0.3)]),
            ],
        ),
        make_scene_from(
            &g2.nodes,
            "s3",
            "Space Clean",
            "cyan",
            vec![
                ("n2", false, vec![("loop1", 0.0), ("loop2", 1.0)]),
                (
                    "n4",
                    false,
                    vec![("time", 440.0), ("feedback", 0.54), ("mix", 0.48)],
                ),
                ("n6", false, vec![("decay", 4.2), ("mix", 0.42)]),
            ],
        ),
    ];

    let mut switches = default_midi_switches();
    switches[2].short = MidiAction::BoostToggle;
    switches[3].short = MidiAction::TapTempo;

    let mut p1 = Patch {
        id: "p1".into(),
        name: "メイン・ドライブ".into(),
        graph: g1,
        scenes: p1_scenes,
        next_scene_id: 4,
        midi_overrides: BTreeMap::new(),
    };
    apply_scene_to_graph(&mut p1.graph.nodes, &p1.scenes[0]);

    let mut p2 = Patch {
        id: "p2".into(),
        name: "パラレル・ボード".into(),
        graph: g2,
        scenes: p2_scenes,
        next_scene_id: 3,
        midi_overrides: BTreeMap::new(),
    };
    apply_scene_to_graph(&mut p2.graph.nodes, &p2.scenes[0]);

    LiveFile {
        version: LIVE_FILE_VERSION,
        patches: vec![p1, p2],
        songs: vec![
            Song {
                id: "song1".into(),
                name: "Opening Riff".into(),
                patch_id: "p1".into(),
                flow: vec![
                    "s1".into(),
                    "s2".into(),
                    "s3".into(),
                    "s2".into(),
                    "s4".into(),
                ],
            },
            Song {
                id: "song2".into(),
                name: "Parallel Groove".into(),
                patch_id: "p2".into(),
                flow: vec!["s1".into(), "s2".into(), "s1".into(), "s3".into()],
            },
            Song {
                id: "song3".into(),
                name: "Encore Drive".into(),
                patch_id: "p1".into(),
                flow: vec!["s2".into(), "s3".into(), "s2".into(), "s3".into()],
            },
        ],
        setlists: vec![Setlist {
            id: "sl1".into(),
            name: "見本セットリスト".into(),
            song_ids: vec!["song1".into(), "song2".into(), "song3".into()],
        }],
        position: LivePosition {
            setlist_id: "sl1".into(),
            song_id: Some("song1".into()),
            flow_index: 0,
            patch_id: "p1".into(),
            scene_id: "s1".into(),
        },
        midi_switches: switches,
        buffer_size: None,
        next_patch_id: 2,
        next_song_id: 3,
        next_setlist_id: 1,
        next_switch_id: 4,
    }
}

/// つまみの値を範囲に収めて足りない分を既定値で埋め、入出力の port と音源を整える。WAV の入力は OFF にする
pub(super) fn fill_node(n: &mut NodeDesc, res: &Resources, samples: &[Arc<Sample>]) {
    let Some(specs) = res.params_of(&n.kind) else {
        tracing::warn!(
            "製品が見つからないノードがある（{} の {}）。無音を出す",
            n.id,
            n.kind
        );
        // 製品が戻ってきたときのために値は残す
        n.missing = true;
        return;
    };
    let old = std::mem::take(&mut n.params);
    for s in specs {
        let v = old.get(s.id).map_or(s.default, |v| s.clamp(*v));
        n.params.insert(s.id.to_string(), v);
    }
    match n.kind.as_str() {
        INPUT | OUTPUT => {
            if port_value(&n.kind, &n.port).is_err() {
                n.port = if n.kind == INPUT { WAV } else { BROWSER }.into();
            }
            if n.kind == INPUT {
                if !samples.iter().any(|s| s.name == n.sample) {
                    n.sample = samples.first().map(|s| s.name.clone()).unwrap_or_default();
                }
                // 置いただけ・起動しただけで WAV が鳴り出さないようにする
                if n.port == WAV {
                    n.bypass = true;
                }
            } else {
                n.sample.clear();
                // ブラウザ出力には OFF を戻す操作が無い
                if n.port == BROWSER {
                    n.bypass = false;
                }
            }
        }
        _ => {
            n.port.clear();
            n.sample.clear();
        }
    }
}

/// 読み込んだ配線を整える: ノードを整え、知らないノードへのケーブル・ループを外す
pub(super) fn normalize(file: &mut GraphFile, res: &Resources, samples: &[Arc<Sample>]) {
    file.buffer_size = file.buffer_size.map(|v| v.min(MAX_BUFFER_SIZE));
    let mut seen = HashSet::new();
    file.nodes.retain(|n| {
        let ok = seen.insert(n.id.clone());
        if !ok {
            tracing::warn!("同じ id のノードが 2 つある。後のものを外す: {}", n.id);
        }
        ok
    });
    if file.nodes.len() > MAX_NODES {
        tracing::warn!("ノードが {MAX_NODES} 個を超えている。超えた分を外す");
        file.nodes.truncate(MAX_NODES);
    }
    for n in &mut file.nodes {
        fill_node(n, res, samples);
    }
    let kinds: HashMap<String, String> = file
        .nodes
        .iter()
        .map(|n| (n.id.clone(), n.kind.clone()))
        .collect();
    let mut kept: Vec<Cable> = Vec::new();
    for c in std::mem::take(&mut file.cables) {
        let ends = match (kinds.get(&c.from), kinds.get(&c.to)) {
            (Some(f), Some(t)) => out_port(f, &c.from_port)
                .zip(in_port(t, &c.to_port))
                .filter(|_| c.from != c.to || f == SWITCHER),
            _ => None,
        };
        let ok = ends.is_some_and(|((fs, _), ts)| {
            !kept.iter().any(|k| {
                k.from == c.from
                    && k.to == c.to
                    && k.from_port == c.from_port
                    && k.to_port == c.to_port
            }) && !reaches(&edges(&file.nodes, &kept), (&c.to, ts), (&c.from, fs))
        });
        if ok {
            kept.push(c);
        } else {
            tracing::warn!(
                "使えないケーブルを外す: {}.{} → {}.{}",
                c.from,
                c.from_port,
                c.to,
                c.to_port
            );
        }
    }
    file.cables = kept;
    // id の番号が重ならないようにする
    let max_id = file
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .chain(file.cables.iter().map(|c| c.id.as_str()))
        .filter_map(|id| id.get(1..).and_then(|s| s.parse::<u64>().ok()))
        .max()
        .unwrap_or(0);
    file.next_id = file.next_id.max(max_id);
}

fn max_num_id<'a>(ids: impl Iterator<Item = &'a str>, prefix: &str) -> u64 {
    ids.filter_map(|id| id.strip_prefix(prefix)?.parse::<u64>().ok())
        .max()
        .unwrap_or(0)
}

/// ライブ全体（パッチ・シーン・曲・セットリスト・MIDI）の整合性を整える
pub(super) fn normalize_live(
    live: &mut LiveFile,
    res: &Resources,
    samples: &[Arc<Sample>],
    preserve_wav_bypass: bool,
) {
    live.version = LIVE_FILE_VERSION;
    live.buffer_size = live.buffer_size.map(|v| v.min(MAX_BUFFER_SIZE));

    if live.patches.is_empty() {
        tracing::warn!("ライブ設定のパッチが空のため初期パッチを補った");
        let g = initial(samples);
        live.patches.push(Patch {
            id: "p1".into(),
            name: "パッチ 1".into(),
            graph: g,
            scenes: Vec::new(),
            next_scene_id: 0,
            midi_overrides: BTreeMap::new(),
        });
    }

    let mut seen_patches = HashSet::new();
    live.patches.retain(|p| {
        let keep = seen_patches.insert(p.id.clone());
        if !keep {
            tracing::warn!("重複したパッチ id を除外した: {}", p.id);
        }
        keep
    });

    for patch in &mut live.patches {
        let saved_wav_bypass: HashMap<String, bool> = if preserve_wav_bypass {
            patch
                .graph
                .nodes
                .iter()
                .filter(|n| n.kind == INPUT && n.port == WAV)
                .map(|n| (n.id.clone(), n.bypass))
                .collect()
        } else {
            HashMap::new()
        };
        normalize(&mut patch.graph, res, samples);
        if preserve_wav_bypass {
            for n in &mut patch.graph.nodes {
                if let Some(&b) = saved_wav_bypass.get(&n.id) {
                    n.bypass = b;
                }
            }
        }
        if patch.scenes.is_empty() {
            tracing::warn!("パッチ {} のシーンが空のため初期シーンを補った", patch.id);
            patch.scenes.push(Scene {
                id: "s1".into(),
                name: "Scene 1".into(),
                color: DEFAULT_SCENE_COLOR.into(),
                nodes: scene_nodes_from_graph(&patch.graph.nodes),
            });
        }
        let mut seen_scenes = HashSet::new();
        let pid_log = patch.id.clone();
        patch.scenes.retain(|s| {
            let keep = seen_scenes.insert(s.id.clone());
            if !keep {
                tracing::warn!("パッチ {pid_log} の重複したシーン id を除外した: {}", s.id);
            }
            keep
        });

        let node_ids: HashSet<&str> = patch.graph.nodes.iter().map(|n| n.id.as_str()).collect();
        for scene in &mut patch.scenes {
            if scene.color.is_empty() {
                scene.color = DEFAULT_SCENE_COLOR.into();
            }
            scene.nodes.retain(|id, _| node_ids.contains(id.as_str()));
            for n in &patch.graph.nodes {
                let st = scene
                    .nodes
                    .entry(n.id.clone())
                    .or_insert_with(|| SceneNodeState {
                        bypass: n.bypass,
                        params: n.params.clone(),
                    });
                if let Some(specs) = res.params_of(&n.kind) {
                    let old = std::mem::take(&mut st.params);
                    for sp in specs {
                        let v = old
                            .get(sp.id)
                            .map_or(n.params.get(sp.id).copied().unwrap_or(sp.default), |v| {
                                sp.clamp(*v)
                            });
                        st.params.insert(sp.id.to_string(), v);
                    }
                }
            }
        }
        patch.next_scene_id = patch
            .next_scene_id
            .max(max_num_id(patch.scenes.iter().map(|s| s.id.as_str()), "s"));
    }

    // 曲と流れを整える
    let patch_scenes: HashMap<String, Vec<String>> = live
        .patches
        .iter()
        .map(|p| {
            (
                p.id.clone(),
                p.scenes.iter().map(|s| s.id.clone()).collect(),
            )
        })
        .collect();
    let mut seen_songs = HashSet::new();
    live.songs.retain(|s| {
        if !seen_songs.insert(s.id.clone()) {
            tracing::warn!("重複した曲 id を除外した: {}", s.id);
            return false;
        }
        if !patch_scenes.contains_key(&s.patch_id) {
            tracing::warn!(
                "存在しないパッチ {} を参照する曲 {} を除外した",
                s.patch_id,
                s.id
            );
            return false;
        }
        true
    });
    for song in &mut live.songs {
        let valid_scenes = &patch_scenes[&song.patch_id];
        let sid_log = song.id.clone();
        song.flow.retain(|sid| {
            let keep = valid_scenes.contains(sid);
            if !keep {
                tracing::warn!("曲 {sid_log} の流れから存在しないシーン {sid} を除いた");
            }
            keep
        });
        if song.flow.is_empty() {
            tracing::warn!("曲 {sid_log} の流れが空のため先頭シーンを補った");
            song.flow.push(valid_scenes[0].clone());
        }
    }

    // セットリストを整える
    if live.setlists.is_empty() {
        live.setlists.push(Setlist {
            id: "sl1".into(),
            name: "セットリスト 1".into(),
            song_ids: live.songs.iter().map(|s| s.id.clone()).collect(),
        });
    }
    let song_ids: HashSet<&str> = live.songs.iter().map(|s| s.id.as_str()).collect();
    for sl in &mut live.setlists {
        let sl_id_log = sl.id.clone();
        let mut seen_sl_songs = HashSet::new();
        sl.song_ids.retain(|id| {
            if !song_ids.contains(id.as_str()) {
                tracing::warn!("セットリスト {sl_id_log} から存在しない曲 {id} を除いた");
                return false;
            }
            if !seen_sl_songs.insert(id.clone()) {
                tracing::warn!("セットリスト {sl_id_log} の重複した曲 {id} を除いた");
                return false;
            }
            true
        });
    }

    // 位置の整合性を整える
    if !live
        .setlists
        .iter()
        .any(|s| s.id == live.position.setlist_id)
    {
        tracing::warn!(
            "現在位置のセットリスト {} が無いため先頭へ戻した",
            live.position.setlist_id
        );
        live.position.setlist_id = live.setlists[0].id.clone();
    }
    if let Some(sid) = live.position.song_id.clone() {
        if let Some(song) = live.songs.iter().find(|s| s.id == sid) {
            live.position.patch_id = song.patch_id.clone();
            if live.position.flow_index >= song.flow.len() {
                tracing::warn!(
                    "曲 {sid} の流れ位置 {} が範囲外のため 0 へ戻した",
                    live.position.flow_index
                );
                live.position.flow_index = 0;
            }
            live.position.scene_id = song.flow[live.position.flow_index].clone();
        } else {
            tracing::warn!("現在位置の曲 {sid} が無いため曲選択を解いた");
            live.position.song_id = None;
            live.position.flow_index = 0;
        }
    }
    if live.position.song_id.is_none() {
        if !patch_scenes.contains_key(&live.position.patch_id) {
            tracing::warn!(
                "現在位置のパッチ {} が無いため先頭パッチへ戻した",
                live.position.patch_id
            );
            live.position.patch_id = live.patches[0].id.clone();
        }
        let scenes = &patch_scenes[&live.position.patch_id];
        if !scenes.contains(&live.position.scene_id) {
            tracing::warn!(
                "現在位置のシーン {} がパッチ {} に無いため先頭シーンへ戻した",
                live.position.scene_id,
                live.position.patch_id
            );
            live.position.scene_id = scenes[0].clone();
        }
        live.position.flow_index = 0;
    }

    // MIDI スイッチ・上書きの整合性を整える
    let mut seen_switches = HashSet::new();
    live.midi_switches.retain(|sw| {
        let keep = seen_switches.insert(sw.id.clone());
        if !keep {
            tracing::warn!("重複した MIDI スイッチ id を除外した: {}", sw.id);
        }
        keep
    });
    for sw in &mut live.midi_switches {
        if sw.short.is_patch_specific() {
            tracing::warn!(
                "共通スイッチ {} の短押しからパッチ固有操作を除外した",
                sw.id
            );
            sw.short = MidiAction::None;
        }
        if sw.long.is_patch_specific() {
            tracing::warn!(
                "共通スイッチ {} の長押しからパッチ固有操作を除外した",
                sw.id
            );
            sw.long = MidiAction::None;
        }
    }
    let switch_ids: HashSet<String> = live.midi_switches.iter().map(|s| s.id.clone()).collect();
    for patch in &mut live.patches {
        let valid_scenes: HashSet<&str> = patch.scenes.iter().map(|s| s.id.as_str()).collect();
        let valid_nodes: HashSet<&str> = patch.graph.nodes.iter().map(|n| n.id.as_str()).collect();
        let pid_log = patch.id.clone();
        patch.midi_overrides.retain(|sw_id, ov| {
            if !switch_ids.contains(sw_id) {
                tracing::warn!("パッチ {pid_log} から存在しないスイッチ {sw_id} の上書きを除いた");
                return false;
            }
            let fix = |act: &mut Option<MidiAction>| {
                if let Some(a) = act {
                    let ok = match a {
                        MidiAction::SelectScene { scene_id } => {
                            valid_scenes.contains(scene_id.as_str())
                        }
                        MidiAction::ToggleBypass { node_id } => {
                            valid_nodes.contains(node_id.as_str())
                        }
                        _ => true,
                    };
                    if !ok {
                        tracing::warn!(
                            "パッチ {pid_log} のスイッチ {sw_id} 上書きから無効な操作を除いた"
                        );
                        *act = None;
                    }
                }
            };
            fix(&mut ov.short);
            fix(&mut ov.long);
            ov.short.is_some() || ov.long.is_some()
        });
    }

    // 採番カウンタを同期
    live.next_patch_id = live
        .next_patch_id
        .max(max_num_id(live.patches.iter().map(|p| p.id.as_str()), "p"));
    live.next_song_id = live
        .next_song_id
        .max(max_num_id(live.songs.iter().map(|s| s.id.as_str()), "song"));
    live.next_setlist_id = live.next_setlist_id.max(max_num_id(
        live.setlists.iter().map(|s| s.id.as_str()),
        "sl",
    ));
    live.next_switch_id = live.next_switch_id.max(max_num_id(
        live.midi_switches.iter().map(|s| s.id.as_str()),
        "sw",
    ));

    // アクティブパッチのグラフにアクティブシーンの状態を反映する
    let active_pid = live.position.patch_id.clone();
    let active_sid = live.position.scene_id.clone();
    if let Some(patch) = live.patches.iter_mut().find(|p| p.id == active_pid)
        && let Some(scene) = patch.scenes.iter().find(|s| s.id == active_sid).cloned()
    {
        apply_scene_to_graph(&mut patch.graph.nodes, &scene);
    }
}
