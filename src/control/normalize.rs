//! 配線ファイルの初期化と正規化（足りないつまみの補完、不正ケーブルの除去）。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use super::compile::{edges, reaches};
use super::model::{BROWSER, Cable, GraphFile, INPUT, NodeDesc, OUTPUT, SWITCHER, WAV};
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
pub(super) fn normalize(
    file: &mut GraphFile,
    res: &Resources,
    samples: &[Arc<Sample>],
    demo: bool,
) {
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
        // 見本の再読み込みだけ、保存時に再生中だった WAV を ON に戻す。
        let playing = demo && n.kind == INPUT && n.port == WAV && !n.bypass;
        fill_node(n, res, samples);
        if playing {
            n.bypass = false;
        }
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
