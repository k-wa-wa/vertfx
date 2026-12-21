//! 配線ファイルの初期化と正規化（足りないつまみの補完、不正ケーブルの除去）。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use anyhow::{Result, bail};

use super::compile::{edges, reaches};
use super::library::{
    Action, COLORS, LIBRARY_VERSION, Library, Position, Scene, Setlist, scene_node,
};
use super::model::{BROWSER, Cable, GraphFile, INPUT, NodeDesc, OUTPUT, SWITCHER, WAV};
use super::ports::{in_port, out_port, parse_channel, port_value};
use crate::assets::wav::Sample;
use crate::nodes::{ParamSpec, Resources};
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
        port: "browser".into(),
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

/// つまみの値を範囲に収め、足りない分を既定値で埋める
fn fill_params(specs: &[ParamSpec], old: &BTreeMap<String, f64>) -> BTreeMap<String, f64> {
    specs
        .iter()
        .map(|s| {
            let v = old.get(s.id).map_or(s.default, |v| s.clamp(*v));
            (s.id.to_string(), v)
        })
        .collect()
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
    n.params = fill_params(specs, &old);
    match n.kind.as_str() {
        INPUT | OUTPUT => {
            if port_value(&n.kind, &n.port).is_err() {
                n.port = if n.kind == INPUT { WAV } else { "browser" }.into();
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
fn normalize(
    nodes: &mut Vec<NodeDesc>,
    cables: &mut Vec<Cable>,
    res: &Resources,
    samples: &[Arc<Sample>],
) {
    let mut seen = HashSet::new();
    nodes.retain(|n| {
        let ok = seen.insert(n.id.clone());
        if !ok {
            tracing::warn!("同じ id のノードが 2 つある。後のものを外す: {}", n.id);
        }
        ok
    });
    if nodes.len() > MAX_NODES {
        tracing::warn!("ノードが {MAX_NODES} 個を超えている。超えた分を外す");
        nodes.truncate(MAX_NODES);
    }
    for n in nodes.iter_mut() {
        fill_node(n, res, samples);
    }
    let kinds: HashMap<String, String> = nodes
        .iter()
        .map(|n| (n.id.clone(), n.kind.clone()))
        .collect();
    let mut kept: Vec<Cable> = Vec::new();
    for c in std::mem::take(cables) {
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
            }) && !reaches(&edges(nodes, &kept), (&c.to, ts), (&c.from, fs))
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
    *cables = kept;
}

/// 読み込んだ全体を整える。シーンが無いパッチには今の値のシーンを作り、位置が無効なら先頭のシーンにする
pub(super) fn normalize_library(
    lib: &mut Library,
    res: &Resources,
    samples: &[Arc<Sample>],
) -> Result<()> {
    if lib.version != LIBRARY_VERSION {
        bail!(
            "知らない版のファイルである（版 {}。読めるのは {LIBRARY_VERSION}）",
            lib.version
        );
    }
    if lib.patches.is_empty() {
        bail!("パッチが 1 つも無い");
    }
    lib.buffer_size = lib.buffer_size.map(|v| v.min(MAX_BUFFER_SIZE));
    for p in &mut lib.patches {
        normalize(&mut p.nodes, &mut p.cables, res, samples);
    }
    let max_id = max_id(lib);
    lib.next_id = lib.next_id.max(max_id);
    for i in 0..lib.patches.len() {
        if lib.patches[i].scenes.is_empty() {
            tracing::warn!(
                "シーンの無いパッチに、今の値のシーンを作る: {}",
                lib.patches[i].name
            );
            let id = lib.new_id("s");
            lib.patches[i].scenes.push(Scene {
                id,
                name: "シーン 1".into(),
                color: COLORS[0].into(),
                nodes: BTreeMap::new(),
            });
        }
        let p = &mut lib.patches[i];
        for s in &mut p.scenes {
            if !COLORS.contains(&s.color.as_str()) {
                s.color = COLORS[0].into();
            }
            let old = std::mem::take(&mut s.nodes);
            for n in &p.nodes {
                let mut v = old.get(&n.id).cloned().unwrap_or_else(|| scene_node(n));
                if let Some(specs) = res.params_of(&n.kind) {
                    v.params = fill_params(specs, &v.params);
                }
                s.nodes.insert(n.id.clone(), v);
            }
        }
        // 無い機材・シーンを指す割り当ては外す（複製のときに id を付け直せない）
        let nodes: HashSet<String> = p.nodes.iter().map(|n| n.id.clone()).collect();
        let scenes: HashSet<String> = p.scenes.iter().map(|s| s.id.clone()).collect();
        p.drop_assigns(|a| match a {
            Action::Scene { scene } => !scenes.contains(scene),
            Action::Node { node, .. } => !nodes.contains(node),
            _ => false,
        });
    }

    let known: HashSet<(String, String)> = lib
        .patches
        .iter()
        .flat_map(|p| p.scenes.iter().map(|s| (p.id.clone(), s.id.clone())))
        .collect();
    let patches: HashSet<String> = lib.patches.iter().map(|p| p.id.clone()).collect();
    lib.songs.retain_mut(|song| {
        if !patches.contains(&song.patch) {
            tracing::warn!("パッチの無い曲を外す: {}", song.name);
            return false;
        }
        let before = song.flow.len();
        song.flow
            .retain(|s| known.contains(&(song.patch.clone(), s.clone())));
        if song.flow.len() != before {
            tracing::warn!("無いシーンを流れから外す: {}", song.name);
        }
        true
    });
    if lib.setlists.is_empty() {
        let id = lib.new_id("l");
        lib.setlists.push(Setlist {
            id,
            name: "セットリスト".into(),
            songs: vec![],
        });
    }
    let songs: Vec<String> = lib.songs.iter().map(|s| s.id.clone()).collect();
    let mut seen = HashSet::new();
    let list = &mut lib.setlists[0].songs;
    list.retain(|id| songs.contains(id) && seen.insert(id.clone()));
    let missing = songs.into_iter().filter(|id| !seen.contains(id));
    list.extend(missing.collect::<Vec<_>>());

    if !lib.is_valid(&lib.position) {
        let p = &lib.patches[0];
        lib.position = Position {
            patch: p.id.clone(),
            scene: p.scenes[0].id.clone(),
            ..Position::default()
        };
    }
    let Position { patch, scene, .. } = lib.position.clone();
    lib.patch_mut(&patch)
        .expect("位置は確かめてある")
        .load_scene(&scene);
    Ok(())
}

/// 使っている id の番号の最大（新しい id が重ならないようにする）
fn max_id(lib: &Library) -> u64 {
    let patches = lib.patches.iter().flat_map(|p| {
        std::iter::once(&p.id)
            .chain(p.nodes.iter().map(|n| &n.id))
            .chain(p.cables.iter().map(|c| &c.id))
            .chain(p.scenes.iter().map(|s| &s.id))
    });
    patches
        .chain(lib.songs.iter().map(|s| &s.id))
        .chain(lib.setlists.iter().map(|l| &l.id))
        .chain(lib.switches.iter().map(|w| &w.id))
        .filter_map(|id| id.get(1..).and_then(|s| s.parse::<u64>().ok()))
        .max()
        .unwrap_or(0)
}
