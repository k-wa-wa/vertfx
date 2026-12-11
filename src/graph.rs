//! 配線（グラフ）の管理。制御スレッドで動く。
//!
//! ノード・ケーブル・置き場所・つまみの値を持ち、ファイルに保存する。
//! 変更は、走っている Rig へ命令（`rig::Cmd`）で渡す。仕様は docs/graph.md にある。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::dsp::nodes::{Missing, NodeDsp, Resources};
use crate::rig::{Cmd, IN, Link, MAX_NODES, NodeShared, Rig, Slot, Topo};

pub const IN_ID: &str = "in";
pub const OUT_ID: &str = "out";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NodeDesc {
    pub id: String,
    pub kind: String,
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub bypass: bool,
    #[serde(default)]
    pub params: BTreeMap<String, f64>,
    /// 製品が見つからない（保存はしない）
    #[serde(default, skip_deserializing)]
    pub missing: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cable {
    pub id: String,
    pub from: String,
    pub to: String,
}

/// 保存する形
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GraphFile {
    pub nodes: Vec<NodeDesc>,
    pub cables: Vec<Cable>,
    #[serde(default)]
    pub next_id: u64,
    /// 入力の選択（"wav" か "device:<id>"）
    #[serde(default = "default_input")]
    pub input: String,
}

fn default_input() -> String {
    "wav".into()
}

/// UI へ送る形
#[derive(Serialize)]
pub struct GraphView<'a> {
    pub nodes: &'a [NodeDesc],
    pub cables: &'a [Cable],
}

struct Live {
    /// エフェクトの番号（入出力は None）
    slot: Option<u16>,
    shared: Arc<NodeShared>,
}

struct Inner {
    file: GraphFile,
    live: HashMap<String, Live>,
    free: Vec<u16>,
    link: Option<Link>,
}

pub struct GraphStore {
    inner: Mutex<Inner>,
    res: Arc<Resources>,
    path: Option<PathBuf>,
    dirty: AtomicBool,
    max_block: usize,
}

impl GraphStore {
    /// path のファイルがあれば読み込む。無ければ入力と出力だけの配線から始める。
    /// path が None なら保存しない（テスト用）
    pub fn load(path: Option<&Path>, res: Arc<Resources>, max_block: usize) -> Result<Self> {
        let mut file = match path {
            Some(p) if p.exists() => {
                let text = std::fs::read_to_string(p)
                    .with_context(|| format!("配線のファイルを読めない: {}", p.display()))?;
                serde_json::from_str::<GraphFile>(&text)
                    .with_context(|| format!("配線のファイルを解釈できない: {}", p.display()))?
            }
            _ => GraphFile {
                input: default_input(),
                ..Default::default()
            },
        };
        normalize(&mut file, &res);
        let mut live = HashMap::new();
        let mut free: Vec<u16> = (0..MAX_NODES as u16).rev().collect();
        for n in &file.nodes {
            let specs = res.params_of(&n.kind).unwrap_or(&[]);
            let values: Vec<f64> = specs.iter().map(|s| n.params[s.id]).collect();
            let slot = if n.id == IN_ID || n.id == OUT_ID {
                None
            } else {
                Some(free.pop().ok_or_else(|| anyhow!("ノードが多すぎる"))?)
            };
            live.insert(
                n.id.clone(),
                Live {
                    slot,
                    shared: Arc::new(NodeShared::new(&values, n.bypass)),
                },
            );
        }
        Ok(Self {
            inner: Mutex::new(Inner {
                file,
                live,
                free,
                link: None,
            }),
            res,
            path: path.map(Path::to_path_buf),
            dirty: AtomicBool::new(false),
            max_block,
        })
    }

    pub fn resources(&self) -> &Arc<Resources> {
        &self.res
    }

    /// 今の配線で Rig を作る（部品を全部作るので重い）。走っている Rig への口を差し替える
    pub fn build_rig(&self, input_ring: Option<rtrb::Consumer<f32>>) -> Rig {
        let mut g = self.inner.lock().unwrap();
        let mut slots: Vec<Option<Box<Slot>>> = (0..MAX_NODES).map(|_| None).collect();
        for n in &g.file.nodes {
            let l = &g.live[&n.id];
            if let Some(i) = l.slot {
                let dsp = self.create(&n.kind);
                slots[i as usize] = Some(Slot::new(dsp, l.shared.clone(), self.max_block));
            }
        }
        let topo = compile(&g);
        let (rig, link) = Rig::new(
            slots,
            Box::new(topo),
            g.live[IN_ID].shared.clone(),
            g.live[OUT_ID].shared.clone(),
            input_ring,
            self.max_block,
        );
        g.link = Some(link);
        rig
    }

    fn create(&self, kind: &str) -> Box<dyn NodeDsp> {
        self.res
            .create(kind, self.max_block)
            .unwrap_or_else(|| Box::new(Missing))
    }

    /// UI へ送る配線（JSON）
    pub fn view(&self) -> serde_json::Value {
        let g = self.inner.lock().unwrap();
        serde_json::to_value(GraphView {
            nodes: &g.file.nodes,
            cables: &g.file.cables,
        })
        .expect("配線は JSON にできる")
    }

    pub fn input(&self) -> String {
        self.inner.lock().unwrap().file.input.clone()
    }

    pub fn set_input(&self, id: &str) {
        let mut g = self.inner.lock().unwrap();
        g.file.input = id.to_string();
        drop(g);
        self.save();
    }

    /// USB 入力の受け口を走っている Rig へ渡す
    pub fn send_input(&self, ring: Option<rtrb::Consumer<f32>>) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        send(&mut g, Cmd::Input(ring))
    }

    pub fn add_node(&self, kind: &str, x: f64, y: f64) -> Result<String> {
        if kind == "input" || kind == "output" {
            bail!("入力・出力は増やせない");
        }
        let specs = self
            .res
            .params_of(kind)
            .ok_or_else(|| anyhow!("知らない製品: {kind}"))?;
        // 部品は重いことがあるので、ロックの外で作る
        let dsp = self.create(kind);
        let mut g = self.inner.lock().unwrap();
        let slot = g
            .free
            .pop()
            .ok_or_else(|| anyhow!("置けるのは {MAX_NODES} 個まで"))?;
        g.file.next_id += 1;
        let id = format!("n{}", g.file.next_id);
        let params: BTreeMap<String, f64> = specs
            .iter()
            .map(|s| (s.id.to_string(), s.default))
            .collect();
        let values: Vec<f64> = specs.iter().map(|s| s.default).collect();
        let shared = Arc::new(NodeShared::new(&values, false));
        g.file.nodes.push(NodeDesc {
            id: id.clone(),
            kind: kind.to_string(),
            x,
            y,
            bypass: false,
            params,
            missing: false,
        });
        g.live.insert(
            id.clone(),
            Live {
                slot: Some(slot),
                shared: shared.clone(),
            },
        );
        let r = send(
            &mut g,
            Cmd::Install(slot, Slot::new(dsp, shared, self.max_block)),
        );
        drop(g);
        self.save();
        r.map(|_| id)
    }

    pub fn remove_node(&self, id: &str) -> Result<()> {
        if id == IN_ID || id == OUT_ID {
            bail!("入力・出力は消せない");
        }
        let mut g = self.inner.lock().unwrap();
        let pos = g
            .file
            .nodes
            .iter()
            .position(|n| n.id == id)
            .ok_or_else(|| anyhow!("知らないノード: {id}"))?;
        g.file.nodes.remove(pos);
        g.file.cables.retain(|c| c.from != id && c.to != id);
        let live = g.live.remove(id).expect("ノードがある");
        let topo = compile(&g);
        let mut r = send(&mut g, Cmd::Topo(Box::new(topo)));
        if let Some(slot) = live.slot {
            r = r.and(send(&mut g, Cmd::Remove(slot)));
            g.free.push(slot);
        }
        drop(g);
        self.save();
        r
    }

    pub fn move_node(&self, id: &str, x: f64, y: f64) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let n = node_mut(&mut g, id)?;
        n.x = x;
        n.y = y;
        drop(g);
        self.save();
        Ok(())
    }

    pub fn connect(&self, from: &str, to: &str) -> Result<String> {
        let mut g = self.inner.lock().unwrap();
        if !g.live.contains_key(from) || !g.live.contains_key(to) {
            bail!("知らないノードをつなごうとした");
        }
        if from == OUT_ID || to == IN_ID {
            bail!("出力から出す・入力へ入れることはできない");
        }
        if from == to {
            bail!("自分自身にはつなげない");
        }
        if g.file.cables.iter().any(|c| c.from == from && c.to == to) {
            bail!("もうつながっている");
        }
        if reaches(&g.file.cables, to, from) {
            bail!("ループになるのでつなげない");
        }
        g.file.next_id += 1;
        let id = format!("c{}", g.file.next_id);
        g.file.cables.push(Cable {
            id: id.clone(),
            from: from.to_string(),
            to: to.to_string(),
        });
        let topo = compile(&g);
        let r = send(&mut g, Cmd::Topo(Box::new(topo)));
        drop(g);
        self.save();
        r.map(|_| id)
    }

    pub fn disconnect(&self, id: &str) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let pos = g
            .file
            .cables
            .iter()
            .position(|c| c.id == id)
            .ok_or_else(|| anyhow!("知らないケーブル: {id}"))?;
        g.file.cables.remove(pos);
        let topo = compile(&g);
        let r = send(&mut g, Cmd::Topo(Box::new(topo)));
        drop(g);
        self.save();
        r
    }

    /// つまみを変える。範囲に丸めた値を返す（ファイルへは save_if_dirty でまとめて書く）
    pub fn set_param(&self, id: &str, param: &str, v: f64) -> Result<f64> {
        let mut g = self.inner.lock().unwrap();
        let kind = node_mut(&mut g, id)?.kind.clone();
        let specs = self.res.params_of(&kind).unwrap_or(&[]);
        let i = specs
            .iter()
            .position(|s| s.id == param)
            .ok_or_else(|| anyhow!("{kind} に {param} は無い"))?;
        let v = specs[i].clamp(v);
        node_mut(&mut g, id)?.params.insert(param.to_string(), v);
        g.live[id].shared.set(i, v);
        self.dirty.store(true, Ordering::Relaxed);
        Ok(v)
    }

    pub fn set_bypass(&self, id: &str, on: bool) -> Result<()> {
        if id == IN_ID || id == OUT_ID {
            bail!("入力・出力は OFF にできない");
        }
        let mut g = self.inner.lock().unwrap();
        node_mut(&mut g, id)?.bypass = on;
        g.live[id].shared.bypass.store(on, Ordering::Relaxed);
        drop(g);
        self.save();
        Ok(())
    }

    /// 各ノードの処理の重さ（直近の最大）を読んで 0 に戻す。0 のものは載せない
    pub fn take_loads(&self) -> BTreeMap<String, f32> {
        let mut g = self.inner.lock().unwrap();
        if let Some(l) = g.link.as_mut() {
            l.drain();
        }
        g.live
            .iter()
            .filter_map(|(id, l)| {
                let v = l.shared.load.take(0.0);
                (v > 0.0).then(|| (id.clone(), v))
            })
            .collect()
    }

    /// つまみの変更がたまっていればファイルに書く
    pub fn save_if_dirty(&self) {
        if self.dirty.swap(false, Ordering::Relaxed) {
            self.save();
        }
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let text = {
            let g = self.inner.lock().unwrap();
            serde_json::to_string_pretty(&g.file).expect("配線は JSON にできる")
        };
        let tmp = path.with_extension("json.tmp");
        if let Err(e) = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path)) {
            tracing::warn!("配線を保存できない（{}）: {e}", path.display());
        }
    }
}

fn node_mut<'a>(g: &'a mut Inner, id: &str) -> Result<&'a mut NodeDesc> {
    g.file
        .nodes
        .iter_mut()
        .find(|n| n.id == id)
        .ok_or_else(|| anyhow!("知らないノード: {id}"))
}

/// 走っている Rig があれば命令を送る（無ければ、次に Rig を作るときに今の配線で作る）
fn send(g: &mut Inner, c: Cmd) -> Result<()> {
    let Some(link) = g.link.as_mut() else {
        return Ok(());
    };
    link.drain();
    link.cmd
        .push(c)
        .map_err(|_| anyhow!("音声スレッドが命令を受け取れない（詰まっている）"))
}

/// from から to へケーブルをたどって行けるか
fn reaches(cables: &[Cable], from: &str, to: &str) -> bool {
    let mut stack = vec![from];
    let mut seen = HashSet::new();
    while let Some(n) = stack.pop() {
        if n == to {
            return true;
        }
        if !seen.insert(n) {
            continue;
        }
        stack.extend(cables.iter().filter(|c| c.from == n).map(|c| c.to.as_str()));
    }
    false
}

/// 出力ノードまでつながっているノードを、上流から順に並べる
fn compile(g: &Inner) -> Topo {
    let cables = &g.file.cables;
    // 出力から上流へたどって、要るノードを集める
    let mut need: HashSet<&str> = HashSet::new();
    let mut stack = vec![OUT_ID];
    while let Some(n) = stack.pop() {
        for c in cables.iter().filter(|c| c.to == n) {
            if c.from != IN_ID && need.insert(c.from.as_str()) {
                stack.push(c.from.as_str());
            }
        }
    }
    let src = |id: &str| -> Option<u16> {
        if id == IN_ID {
            Some(IN)
        } else {
            g.live.get(id).and_then(|l| l.slot)
        }
    };
    let mut topo = Topo::empty();
    // 上流が全部並んだものから並べる（ループはつなぐときに断っている）
    let mut placed: HashSet<&str> = HashSet::new();
    let mut left: Vec<&str> = g
        .file
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .filter(|id| need.contains(id))
        .collect();
    while !left.is_empty() {
        let before = left.len();
        left.retain(|&id| {
            let ready = cables
                .iter()
                .filter(|c| c.to == id && c.from != IN_ID)
                .all(|c| placed.contains(c.from.as_str()));
            if ready {
                let slot = src(id).expect("エフェクトは番号を持つ");
                topo.order.push(slot);
                topo.inputs[slot as usize] = cables
                    .iter()
                    .filter(|c| c.to == id)
                    .filter_map(|c| src(&c.from))
                    .collect();
                placed.insert(id);
            }
            !ready
        });
        if left.len() == before {
            tracing::warn!("配線にループがある。ループの中のノードは計算しない");
            break;
        }
    }
    topo.out_inputs = cables
        .iter()
        .filter(|c| c.to == OUT_ID)
        .filter_map(|c| src(&c.from))
        .collect();
    topo
}

/// 読み込んだ配線を整える: 入出力を必ず置く、つまみの値を範囲に収めて足りない分を既定値で埋める、
/// 知らないノードへのケーブル・ループを外す
fn normalize(file: &mut GraphFile, res: &Resources) {
    if !file.nodes.iter().any(|n| n.id == IN_ID) {
        file.nodes.insert(0, io_node(IN_ID, "input", 40.0, 240.0));
    }
    if !file.nodes.iter().any(|n| n.id == OUT_ID) {
        file.nodes.push(io_node(OUT_ID, "output", 900.0, 240.0));
    }
    let mut seen = HashSet::new();
    file.nodes.retain(|n| {
        let ok = seen.insert(n.id.clone());
        if !ok {
            tracing::warn!("同じ id のノードが 2 つある。後のものを外す: {}", n.id);
        }
        ok
    });
    for n in &mut file.nodes {
        if n.id == IN_ID {
            n.kind = "input".into();
        } else if n.id == OUT_ID {
            n.kind = "output".into();
        }
        let specs = match res.params_of(&n.kind) {
            Some(s) => s,
            None => {
                tracing::warn!(
                    "製品が見つからないノードがある（{} の {}）。無音を出す",
                    n.id,
                    n.kind
                );
                n.missing = true;
                &[]
            }
        };
        let old = std::mem::take(&mut n.params);
        for s in specs {
            let v = old.get(s.id).map_or(s.default, |v| s.clamp(*v));
            n.params.insert(s.id.to_string(), v);
        }
        if n.missing {
            // 製品が戻ってきたときのために値は残す
            n.params = old;
        }
    }
    let ids: HashSet<String> = file.nodes.iter().map(|n| n.id.clone()).collect();
    let mut kept: Vec<Cable> = Vec::new();
    for c in std::mem::take(&mut file.cables) {
        let ok = ids.contains(&c.from)
            && ids.contains(&c.to)
            && c.from != OUT_ID
            && c.to != IN_ID
            && c.from != c.to
            && !kept.iter().any(|k| k.from == c.from && k.to == c.to)
            && !reaches(&kept, &c.to, &c.from);
        if ok {
            kept.push(c);
        } else {
            tracing::warn!("使えないケーブルを外す: {} → {}", c.from, c.to);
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

fn io_node(id: &str, kind: &str, x: f64, y: f64) -> NodeDesc {
    NodeDesc {
        id: id.into(),
        kind: kind.into(),
        x,
        y,
        bypass: false,
        params: BTreeMap::new(),
        missing: false,
    }
}
