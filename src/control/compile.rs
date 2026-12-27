//! 配線グラフから処理順（`Topo`）を組み立てる。

use std::collections::{HashMap, HashSet};

use super::model::{Cable, INPUT, NodeDesc, OUTPUT, SWITCHER};
use super::ports::{in_port, out_port};
use crate::realtime::rig::{LOOPS, Step, Topo};

/// 計算の単位（ノードと段）。スイッチャー以外の段は 0 だけ
pub(super) type Unit<'a> = (&'a str, u8);

/// 段の数（スイッチャーは 0..=LOOPS、他は 0 だけ）
fn stages(kind: &str) -> u8 {
    if kind == SWITCHER { LOOPS as u8 + 1 } else { 1 }
}

/// 単位の間の依存（前を計算してから後を計算する）。ケーブルと、スイッチャーの段の並び
pub(super) fn edges<'a>(nodes: &'a [NodeDesc], cables: &'a [Cable]) -> Vec<(Unit<'a>, Unit<'a>)> {
    let kinds: HashMap<&str, &str> = nodes
        .iter()
        .map(|n| (n.id.as_str(), n.kind.as_str()))
        .collect();
    let mut e = Vec::new();
    for c in cables {
        let (Some(fk), Some(tk)) = (kinds.get(c.from.as_str()), kinds.get(c.to.as_str())) else {
            continue;
        };
        if let (Some((fs, _)), Some(ts)) = (out_port(fk, &c.from_port), in_port(tk, &c.to_port)) {
            e.push(((c.from.as_str(), fs), (c.to.as_str(), ts)));
        }
    }
    for n in nodes {
        for st in 1..stages(&n.kind) {
            e.push(((n.id.as_str(), st - 1), (n.id.as_str(), st)));
        }
    }
    e
}

/// from から to へ依存をたどって行けるか
pub(super) fn reaches(edges: &[(Unit<'_>, Unit<'_>)], from: Unit<'_>, to: Unit<'_>) -> bool {
    let mut stack = vec![from];
    let mut seen = HashSet::new();
    while let Some(u) = stack.pop() {
        if u == to {
            return true;
        }
        if !seen.insert(u) {
            continue;
        }
        stack.extend(edges.iter().filter(|(a, _)| *a == u).map(|(_, b)| *b));
    }
    false
}

/// 計算する単位（出力ノードと、そこまでつながっている単位、それに入力ノード）を、上流から順に並べる。
/// 入力ノードは、どこにもつないでいなくてもメーターと再生位置が動くよう、いつも計算する（軽い）
pub(super) fn compile(
    nodes: &[NodeDesc],
    cables: &[Cable],
    slot: impl Fn(&str) -> Option<u16>,
) -> Topo {
    let deps = edges(nodes, cables);
    let mut need: HashSet<Unit<'_>> = HashSet::new();
    let mut stack: Vec<Unit<'_>> = nodes
        .iter()
        .filter(|n| n.kind == OUTPUT)
        .map(|n| (n.id.as_str(), 0))
        .collect();
    need.extend(stack.iter().copied());
    need.extend(
        nodes
            .iter()
            .filter(|n| n.kind == INPUT)
            .map(|n| (n.id.as_str(), 0)),
    );
    while let Some(u) = stack.pop() {
        for (a, _) in deps.iter().filter(|(_, b)| *b == u) {
            if need.insert(*a) {
                stack.push(*a);
            }
        }
    }
    let kinds: HashMap<&str, &str> = nodes
        .iter()
        .map(|n| (n.id.as_str(), n.kind.as_str()))
        .collect();
    let mut topo = Topo::empty();
    // 上流が全部並んだものから並べる（ループはつなぐときに断っている）
    let mut placed: HashSet<Unit<'_>> = HashSet::new();
    let mut left: Vec<Unit<'_>> = nodes
        .iter()
        .flat_map(|n| (0..stages(&n.kind)).map(move |st| (n.id.as_str(), st)))
        .filter(|u| need.contains(u))
        .collect();
    while !left.is_empty() {
        let before = left.len();
        left.retain(|&u| {
            let ready = deps
                .iter()
                .filter(|(a, b)| *b == u && need.contains(a))
                .all(|(a, _)| placed.contains(a));
            if ready {
                let inputs = cables
                    .iter()
                    .filter(|c| {
                        c.to == u.0
                            && kinds
                                .get(c.to.as_str())
                                .and_then(|k| in_port(k, &c.to_port))
                                == Some(u.1)
                    })
                    .filter_map(|c| {
                        let (fs, buf) = out_port(kinds.get(c.from.as_str())?, &c.from_port)?;
                        need.contains(&(c.from.as_str(), fs))
                            .then_some((slot(&c.from)?, buf))
                    })
                    .collect();
                topo.steps.push(Step {
                    slot: slot(u.0).expect("ノードは番号を持つ"),
                    stage: u.1,
                    inputs,
                });
                placed.insert(u);
            }
            !ready
        });
        if left.len() == before {
            tracing::warn!("配線にループがある。ループの中のノードは計算しない");
            break;
        }
    }
    // 入力には上流がなく、出力には下流がない。入出力を両端に寄せても依存順は変わらない。
    let mut rank = [1; crate::realtime::SLOTS];
    for n in nodes {
        if let Some(i) = slot(&n.id) {
            rank[i as usize] = match n.kind.as_str() {
                INPUT => 0,
                OUTPUT => 2,
                _ => 1,
            };
        }
    }
    topo.steps.sort_by_key(|s| rank[s.slot as usize]);
    topo
}
