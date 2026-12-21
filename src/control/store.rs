//! 配線（グラフ）とライブ構成の管理。制御スレッドで動く。
//!
//! ノード・ケーブル・置き場所・つまみの値、およびパッチ・シーン・曲・セットリスト・MIDI 設定を持ち、
//! ファイルに保存する。変更は、走っている Rig へ命令（`realtime::rig::Cmd`）で渡す。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use vertfx_dsp::core::BASE_RATE;

use super::compile::{compile, edges, reaches};
use super::model::{
    BROWSER, Cable, CableSpec, GraphFile, GraphView, INPUT, LIVE_FILE_VERSION, LiveFile, NodeDesc,
    NodeLink, OUTPUT, Patch, SWITCHER, Scene, SceneNodeState, Tap, WAV,
};
use super::normalize::{
    demo_live, devices_in_use, fill_node, from_legacy_graph, initial_live, normalize_live,
};
use super::ports::{in_port, out_port, parse_channel, port_value};
use crate::assets::wav::Sample;
use crate::nodes::{Missing, NodeDsp, Resources};
use crate::realtime::MAX_BUFFER_SIZE;
use crate::realtime::rig::{
    BROWSER_RING, Capture, Cmd, Link, MAX_NODES, NodeShared, PORT_DEFAULT, Rig, Slot, SwapPayload,
};

pub(super) struct Live {
    pub(super) slot: u16,
    pub(super) shared: Arc<NodeShared>,
}

/// 曲を替えた直後に「反対向きへ曲を戻す」ための記憶
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SongNavUndo {
    pub direction: i8,
    pub from_song_id: String,
    pub from_flow_index: usize,
    pub moved_scene_in_new_song: bool,
}

pub(super) struct Inner {
    pub(super) file: LiveFile,
    pub(super) live: HashMap<String, Live>,
    pub(super) free: Vec<u16>,
    pub(super) link: Option<Link>,
    pub(super) song_undo: Option<SongNavUndo>,
    pub(super) graph_rev: u64,
}

impl Inner {
    pub(super) fn active_patch_idx(&self) -> usize {
        self.file
            .patches
            .iter()
            .position(|p| p.id == self.file.position.patch_id)
            .unwrap_or(0)
    }

    pub(super) fn active_patch(&self) -> &Patch {
        &self.file.patches[self.active_patch_idx()]
    }

    pub(super) fn active_patch_mut(&mut self) -> &mut Patch {
        let idx = self.active_patch_idx();
        &mut self.file.patches[idx]
    }

    pub(super) fn active_scene_mut(&mut self) -> Option<&mut Scene> {
        let sid = self.file.position.scene_id.clone();
        self.active_patch_mut()
            .scenes
            .iter_mut()
            .find(|s| s.id == sid)
    }
}

pub struct GraphStore {
    pub(super) inner: Mutex<Inner>,
    pub(super) swap_lock: Mutex<()>,
    save_lock: Mutex<()>,
    pub(super) res: Arc<Resources>,
    pub(super) samples: Arc<Vec<Arc<Sample>>>,
    /// ブラウザ出力の受け口（配る係が読む）
    pub(super) taps: Mutex<Vec<Tap>>,
    pub(super) boost: Arc<AtomicBool>,
    pub(super) demo_mode: bool,
    path: Option<PathBuf>,
    dirty: AtomicBool,
    pub(super) max_block: usize,
}

impl GraphStore {
    /// path のファイルがあれば読み込む（旧 graph.json も 1 パッチ・1 シーンとして読み込む）。
    /// path が None なら保存しない（テスト用）
    pub fn load(
        path: Option<&Path>,
        res: Arc<Resources>,
        samples: Arc<Vec<Arc<Sample>>>,
        max_block: usize,
    ) -> Result<Self> {
        Self::load_with_options(path, res, samples, max_block, false)
    }

    /// `demo_mode = true` でファイルが無いときはライブ試用向けの見本構成で始める
    pub fn load_with_options(
        path: Option<&Path>,
        res: Arc<Resources>,
        samples: Arc<Vec<Arc<Sample>>>,
        max_block: usize,
        demo_mode: bool,
    ) -> Result<Self> {
        let mut preserve_wav_bypass = false;
        let mut file = match path {
            Some(p) if p.exists() => {
                let text = std::fs::read_to_string(p)
                    .with_context(|| format!("設定ファイルを読めない: {}", p.display()))?;
                let raw: Value = serde_json::from_str(&text)
                    .with_context(|| format!("設定ファイルを解釈できない: {}", p.display()))?;
                let obj = raw
                    .as_object()
                    .ok_or_else(|| anyhow!("設定ファイルの形式が不正: {}", p.display()))?;
                if obj.contains_key("patches") || obj.contains_key("version") {
                    let lf = serde_json::from_value::<LiveFile>(raw)
                        .with_context(|| format!("ライブ設定を解釈できない: {}", p.display()))?;
                    if lf.version != LIVE_FILE_VERSION {
                        bail!(
                            "未対応の設定バージョン {}（期待値: {LIVE_FILE_VERSION}）: {}",
                            lf.version,
                            p.display()
                        );
                    }
                    lf
                } else if obj.contains_key("nodes") {
                    let legacy = serde_json::from_value::<GraphFile>(raw).with_context(|| {
                        format!("配線のファイルを解釈できない: {}", p.display())
                    })?;
                    from_legacy_graph(legacy, &res, &samples)
                } else {
                    bail!("設定ファイルに必要な項目が無い: {}", p.display());
                }
            }
            _ => {
                if demo_mode {
                    preserve_wav_bypass = true;
                    demo_live(&res, &samples)
                } else {
                    initial_live(&res, &samples)
                }
            }
        };
        normalize_live(&mut file, &res, &samples, preserve_wav_bypass);

        let mut live = HashMap::new();
        let mut free: Vec<u16> = (0..MAX_NODES as u16).rev().collect();
        let patch = file
            .patches
            .iter()
            .find(|p| p.id == file.position.patch_id)
            .unwrap_or(&file.patches[0]);
        for n in &patch.graph.nodes {
            let slot = free.pop().ok_or_else(|| anyhow!("ノードが多すぎる"))?;
            live.insert(
                n.id.clone(),
                Live {
                    slot,
                    shared: Arc::new(make_shared(&res, &samples, n)),
                },
            );
        }

        let store = Self {
            inner: Mutex::new(Inner {
                file,
                live,
                free,
                link: None,
                song_undo: None,
                graph_rev: 0,
            }),
            swap_lock: Mutex::new(()),
            save_lock: Mutex::new(()),
            res,
            samples,
            taps: Mutex::new(Vec::new()),
            boost: Arc::new(AtomicBool::new(false)),
            demo_mode,
            path: path.map(Path::to_path_buf),
            dirty: AtomicBool::new(false),
            max_block,
        };
        if demo_mode && path.is_some_and(|p| !p.exists()) {
            store.save();
        }
        Ok(store)
    }

    pub fn resources(&self) -> &Arc<Resources> {
        &self.res
    }

    pub fn samples(&self) -> &Arc<Vec<Arc<Sample>>> {
        &self.samples
    }

    pub fn demo_mode(&self) -> bool {
        self.demo_mode
    }

    pub fn boost_on(&self) -> bool {
        self.boost.load(Ordering::Relaxed)
    }

    pub fn set_boost(&self, on: bool) {
        self.boost.store(on, Ordering::Relaxed);
    }

    pub fn toggle_boost(&self) -> bool {
        let next = !self.boost.load(Ordering::Relaxed);
        self.boost.store(next, Ordering::Relaxed);
        next
    }

    /// ブラウザ出力の受け口（配る係が、ロックしたまま読む）
    pub fn taps(&self) -> MutexGuard<'_, Vec<Tap>> {
        self.taps.lock().unwrap()
    }

    /// 今の配線で Rig を作る（部品を全部作るので重い）。走っている Rig への口と、ブラウザ出力の受け口を差し替える
    pub fn build_rig(&self, capture: Option<Capture>) -> Rig {
        let _swap_guard = self.swap_lock.lock().unwrap();
        let mut g = self.inner.lock().unwrap();
        let mut slots: Vec<Option<Box<Slot>>> = (0..MAX_NODES).map(|_| None).collect();
        let mut taps = Vec::new();
        let patch = g.active_patch().clone();
        for n in &patch.graph.nodes {
            let l = &g.live[&n.id];
            let (slot, tap) = self.make_slot(&n.kind, &n.id, l.shared.clone());
            slots[l.slot as usize] = Some(slot);
            taps.extend(tap);
        }
        let topo = compile(&patch.graph.nodes, &patch.graph.cables, |id| {
            g.live.get(id).map(|l| l.slot)
        });
        let (rig, link) = Rig::new(
            slots,
            Box::new(topo),
            self.samples.clone(),
            capture,
            self.boost.clone(),
            self.max_block,
        );
        g.link = Some(link);
        *self.taps.lock().unwrap() = taps;
        rig
    }

    /// ロックの外で部品を作り、走っている Rig を約 10ms の絞りで別のパッチへ差し替える
    pub(super) fn rebuild_active_patch_rig(&self) -> Result<()> {
        let _swap_guard = self.swap_lock.lock().unwrap();
        loop {
            let (target_pid, rev, patch) = {
                let g = self.inner.lock().unwrap();
                (
                    g.file.position.patch_id.clone(),
                    g.graph_rev,
                    g.active_patch().clone(),
                )
            };

            let mut new_live = HashMap::new();
            let mut free: Vec<u16> = (0..MAX_NODES as u16).rev().collect();
            let mut slots: Vec<Option<Box<Slot>>> = (0..MAX_NODES).map(|_| None).collect();
            let mut new_taps = Vec::new();
            for n in &patch.graph.nodes {
                let slot = free.pop().ok_or_else(|| anyhow!("ノードが多すぎる"))?;
                let shared = Arc::new(make_shared(&self.res, &self.samples, n));
                let (slot_box, tap) = self.make_slot(&n.kind, &n.id, shared.clone());
                slots[slot as usize] = Some(slot_box);
                new_taps.extend(tap);
                new_live.insert(n.id.clone(), Live { slot, shared });
            }
            let topo = compile(&patch.graph.nodes, &patch.graph.cables, |id| {
                new_live.get(id).map(|l| l.slot)
            });

            let mut g = self.inner.lock().unwrap();
            if g.file.position.patch_id != target_pid || g.graph_rev != rev {
                // 部品生成中に別スレッドが配線やパッチを変えたので作り直す
                continue;
            }
            let has_link = g.link.is_some();
            if has_link {
                send(
                    &mut g,
                    Cmd::Swap(Box::new(SwapPayload {
                        slots,
                        topo: Box::new(topo),
                    })),
                )?;
            }
            g.live = new_live;
            g.free = free;
            Self::push_scene_to_shared(&mut g, &self.res);
            let mut taps_guard = self.taps.lock().unwrap();
            if has_link {
                let now = std::time::Instant::now();
                for t in taps_guard.iter_mut() {
                    if t.replaced_at.is_none() {
                        t.replaced_at = Some(now);
                    }
                }
                taps_guard.extend(new_taps);
            } else {
                *taps_guard = new_taps;
            }
            return Ok(());
        }
    }

    /// 現在のパッチ内の `live[*].shared` へ、現在のグラフ（アクティブシーン）のバイパスとつまみを反映する
    pub(super) fn push_scene_to_shared(g: &mut Inner, res: &Resources) {
        let idx = g.active_patch_idx();
        let nodes = g.file.patches[idx].graph.nodes.clone();
        for n in &nodes {
            let Some(live) = g.live.get(&n.id) else {
                continue;
            };
            if n.kind != INPUT && n.kind != OUTPUT {
                live.shared.bypass.store(n.bypass, Ordering::Relaxed);
            }
            let specs = res.params_of(&n.kind).unwrap_or(&[]);
            for (i, sp) in specs.iter().enumerate() {
                let v = n.params.get(sp.id).copied().unwrap_or(sp.default);
                live.shared.set(i, v);
            }
        }
    }

    /// ノードの部品を作る（重いこともある）。出力ならブラウザへ配る受け口も返す
    fn make_slot(&self, kind: &str, id: &str, shared: Arc<NodeShared>) -> (Box<Slot>, Option<Tap>) {
        match kind {
            INPUT => (Slot::input(shared, self.max_block), None),
            OUTPUT => {
                let (prod, cons) = rtrb::RingBuffer::new(BROWSER_RING);
                (
                    Slot::output(shared, prod, self.max_block),
                    Some(Tap {
                        id: id.to_string(),
                        ring: cons,
                        seq: 0,
                        replaced_at: None,
                    }),
                )
            }
            SWITCHER => (Slot::switcher(shared, self.max_block), None),
            _ => {
                let dsp: Box<dyn NodeDsp> = self
                    .res
                    .create(kind, self.max_block)
                    .unwrap_or_else(|| Box::new(Missing));
                (Slot::effect(dsp, shared, self.max_block), None)
            }
        }
    }

    /// UI へ送る配線（JSON）
    pub fn view(&self) -> Value {
        let g = self.inner.lock().unwrap();
        let p = g.active_patch();
        serde_json::to_value(GraphView {
            nodes: &p.graph.nodes,
            cables: &p.graph.cables,
        })
        .expect("配線は JSON にできる")
    }

    /// ノードの種類（kind）
    pub fn kind_of(&self, id: &str) -> Option<String> {
        let g = self.inner.lock().unwrap();
        g.active_patch()
            .graph
            .nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.kind.clone())
    }

    /// 入出力の箱が使っているデバイス（パッチをまたいで全体で 1 台まで）
    pub fn required_device(&self) -> Option<String> {
        let g = self.inner.lock().unwrap();
        for patch in &g.file.patches {
            if let Some(dev) = devices_in_use(&patch.graph.nodes, None).into_iter().next() {
                return Some(dev);
            }
        }
        None
    }

    /// 保存されているバッファサイズ（サンプル数）
    pub fn buffer_size(&self) -> Option<u32> {
        self.inner.lock().unwrap().file.buffer_size
    }

    /// バッファサイズを保存する（0..=MAX_BUFFER_SIZE に収める）
    pub fn set_buffer_size(&self, size: u32) -> u32 {
        let size = size.min(MAX_BUFFER_SIZE);
        self.inner.lock().unwrap().file.buffer_size = Some(size);
        self.save();
        size
    }

    /// ブラウザ出力のノードの id（置いた順）
    pub fn browser_outputs(&self) -> Vec<String> {
        let g = self.inner.lock().unwrap();
        g.active_patch()
            .graph
            .nodes
            .iter()
            .filter(|n| n.kind == OUTPUT && n.port == BROWSER)
            .map(|n| n.id.clone())
            .collect()
    }

    pub fn add_node(&self, kind: &str, x: f64, y: f64) -> Result<String> {
        self.add_node_with_link(kind, x, y, None)
    }

    /// ノードを置き、必要なら既存の端子と同時につなぐ（つなげなければ置かずにエラーにする）。
    /// 置いたノードは現在のパッチの全シーンに同じ初期値で入る
    pub fn add_node_with_link(
        &self,
        kind: &str,
        x: f64,
        y: f64,
        link: Option<&NodeLink>,
    ) -> Result<String> {
        if self.res.params_of(kind).is_none() {
            bail!("対応していない機材です: {kind}");
        }
        let mut desc = NodeDesc {
            id: String::new(),
            kind: kind.to_string(),
            x,
            y,
            bypass: false,
            params: BTreeMap::new(),
            port: String::new(),
            sample: String::new(),
            missing: false,
        };
        fill_node(&mut desc, &self.res, &self.samples);
        let shared = Arc::new(make_shared(&self.res, &self.samples, &desc));
        // 部品は重いことがあるので、ロックの外で作る
        let (slot_box, tap) = self.make_slot(kind, "", shared.clone());
        let _swap_guard = self.swap_lock.lock().unwrap();
        let mut g = self.inner.lock().unwrap();
        if g.free.is_empty() {
            bail!("機材は {MAX_NODES} 個までしか置けません");
        }
        let p = g.active_patch_mut();
        let mut next_id = p.graph.next_id + 1;
        let id = format!("n{next_id}");
        desc.id = id.clone();

        let mut cables = p.graph.cables.clone();
        let mut added_cables = false;
        if let Some(link) = link
            && (link.from.is_some() || link.to.is_some())
        {
            let mut nodes = p.graph.nodes.clone();
            nodes.push(desc.clone());
            if let Some(from) = &link.from {
                push_cable(
                    &nodes,
                    &mut cables,
                    &mut next_id,
                    &CableSpec {
                        from: from.clone(),
                        to: id.clone(),
                        from_port: link.from_port.clone(),
                        to_port: String::new(),
                    },
                )?;
                added_cables = true;
            }
            if let Some(to) = &link.to {
                push_cable(
                    &nodes,
                    &mut cables,
                    &mut next_id,
                    &CableSpec {
                        from: id.clone(),
                        to: to.clone(),
                        from_port: String::new(),
                        to_port: link.to_port.clone(),
                    },
                )?;
                added_cables = true;
            }
        }

        let slot = g.free.pop().expect("空きスロットがある");
        let init_state = SceneNodeState {
            bypass: desc.bypass,
            params: desc.params.clone(),
        };
        {
            let p = g.active_patch_mut();
            p.graph.next_id = next_id;
            p.graph.nodes.push(desc);
            p.graph.cables = cables;
            for sc in &mut p.scenes {
                sc.nodes.insert(id.clone(), init_state.clone());
            }
        }
        g.graph_rev += 1;
        g.live.insert(id.clone(), Live { slot, shared });
        let running = g.link.is_some();
        let mut r = send(&mut g, Cmd::Install(slot, slot_box));
        if r.is_ok() && running && (kind == INPUT || kind == OUTPUT || added_cables) {
            let p = g.active_patch();
            let topo = compile(&p.graph.nodes, &p.graph.cables, |nid| {
                g.live.get(nid).map(|l| l.slot)
            });
            r = send(&mut g, Cmd::Topo(Box::new(topo)));
            if let Some(mut t) = tap {
                t.id = id.clone();
                self.taps.lock().unwrap().push(t);
            }
        }
        drop(g);
        self.save();
        r.map(|_| id)
    }

    pub fn remove_node(&self, id: &str) -> Result<()> {
        let _swap_guard = self.swap_lock.lock().unwrap();
        let mut g = self.inner.lock().unwrap();
        {
            let p = g.active_patch_mut();
            let pos = p
                .graph
                .nodes
                .iter()
                .position(|n| n.id == id)
                .ok_or_else(|| anyhow!("対象の機材が見つかりません: {id}"))?;
            p.graph.nodes.remove(pos);
            p.graph.cables.retain(|c| c.from != id && c.to != id);
            for sc in &mut p.scenes {
                sc.nodes.remove(id);
            }
            p.midi_overrides.retain(|_, ov| {
                if matches!(&ov.short, Some(super::model::MidiAction::ToggleBypass { node_id }) if node_id == id) {
                    ov.short = None;
                }
                if matches!(&ov.long, Some(super::model::MidiAction::ToggleBypass { node_id }) if node_id == id) {
                    ov.long = None;
                }
                ov.short.is_some() || ov.long.is_some()
            });
        }
        g.graph_rev += 1;
        let Some(live) = g.live.remove(id) else {
            drop(g);
            self.save();
            return Ok(());
        };
        let topo = {
            let p = g.active_patch();
            compile(&p.graph.nodes, &p.graph.cables, |nid| {
                g.live.get(nid).map(|l| l.slot)
            })
        };
        let r = send(&mut g, Cmd::Topo(Box::new(topo)))
            .and_then(|_| send(&mut g, Cmd::Remove(live.slot)));
        g.free.push(live.slot);
        self.taps.lock().unwrap().retain(|t| t.id != id);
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

    /// 普通の端子どうしをつなぐ
    pub fn connect(&self, from: &str, to: &str) -> Result<String> {
        self.connect_ports(from, "", to, "")
    }

    /// 端子を選んでつなぐ（空は普通の出力・入力）
    pub fn connect_ports(
        &self,
        from: &str,
        from_port: &str,
        to: &str,
        to_port: &str,
    ) -> Result<String> {
        let _swap_guard = self.swap_lock.lock().unwrap();
        let mut g = self.inner.lock().unwrap();
        let id = {
            let p = g.active_patch_mut();
            let mut cables = p.graph.cables.clone();
            let mut next_id = p.graph.next_id;
            let id = push_cable(
                &p.graph.nodes,
                &mut cables,
                &mut next_id,
                &CableSpec {
                    from: from.to_string(),
                    to: to.to_string(),
                    from_port: from_port.to_string(),
                    to_port: to_port.to_string(),
                },
            )?;
            p.graph.cables = cables;
            p.graph.next_id = next_id;
            id
        };
        g.graph_rev += 1;
        let topo = {
            let p = g.active_patch();
            compile(&p.graph.nodes, &p.graph.cables, |nid| {
                g.live.get(nid).map(|l| l.slot)
            })
        };
        let r = send(&mut g, Cmd::Topo(Box::new(topo)));
        drop(g);
        self.save();
        r.map(|_| id)
    }

    pub fn disconnect(&self, id: &str) -> Result<()> {
        let _swap_guard = self.swap_lock.lock().unwrap();
        let mut g = self.inner.lock().unwrap();
        {
            let p = g.active_patch_mut();
            let pos = p
                .graph
                .cables
                .iter()
                .position(|c| c.id == id)
                .ok_or_else(|| anyhow!("対象のケーブルが見つかりません: {id}"))?;
            p.graph.cables.remove(pos);
        }
        g.graph_rev += 1;
        let topo = {
            let p = g.active_patch();
            compile(&p.graph.nodes, &p.graph.cables, |nid| {
                g.live.get(nid).map(|l| l.slot)
            })
        };
        let r = send(&mut g, Cmd::Topo(Box::new(topo)));
        drop(g);
        self.save();
        r
    }

    /// ケーブルを外してからつなぐのを一度に行う。どれか 1 つでも不正なら何も変えずにエラーにする
    pub fn rewire(&self, remove: &[String], add: &[CableSpec]) -> Result<Vec<String>> {
        let _swap_guard = self.swap_lock.lock().unwrap();
        let mut g = self.inner.lock().unwrap();
        let added = {
            let p = g.active_patch_mut();
            let mut cables = p.graph.cables.clone();
            let mut next_id = p.graph.next_id;
            for id in remove {
                let pos = cables
                    .iter()
                    .position(|c| &c.id == id)
                    .ok_or_else(|| anyhow!("対象のケーブルが見つかりません: {id}"))?;
                cables.remove(pos);
            }
            let mut added = Vec::with_capacity(add.len());
            for spec in add {
                added.push(push_cable(&p.graph.nodes, &mut cables, &mut next_id, spec)?);
            }
            p.graph.cables = cables;
            p.graph.next_id = next_id;
            added
        };
        g.graph_rev += 1;
        let topo = {
            let p = g.active_patch();
            compile(&p.graph.nodes, &p.graph.cables, |nid| {
                g.live.get(nid).map(|l| l.slot)
            })
        };
        let r = send(&mut g, Cmd::Topo(Box::new(topo)));
        drop(g);
        self.save();
        r.map(|_| added)
    }

    /// つまみを変える。範囲に丸めた値を返す（現在のシーンだけに反映し、ファイルへは save_if_dirty で書く）
    pub fn set_param(&self, id: &str, param: &str, v: f64) -> Result<f64> {
        let mut g = self.inner.lock().unwrap();
        let kind = node_mut(&mut g, id)?.kind.clone();
        let specs = self.res.params_of(&kind).unwrap_or(&[]);
        let i = specs
            .iter()
            .position(|s| s.id == param)
            .ok_or_else(|| anyhow!("{kind} にパラメータ {param} がありません"))?;
        let v = specs[i].clamp(v);
        node_mut(&mut g, id)?.params.insert(param.to_string(), v);
        if let Some(live) = g.live.get(id) {
            live.shared.set(i, v);
        }
        if let Some(sc) = g.active_scene_mut()
            && let Some(st) = sc.nodes.get_mut(id)
        {
            st.params.insert(param.to_string(), v);
        }
        self.dirty.store(true, Ordering::Relaxed);
        Ok(v)
    }

    /// OFF にする（on が true）・ON に戻す。現在のシーンにも反映する
    pub fn set_bypass(&self, id: &str, on: bool) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        {
            let n = node_mut(&mut g, id)?;
            if n.kind == SWITCHER {
                bail!("スイッチャーは OFF にできません（ループごとに切り替えてください）");
            }
            if n.kind == OUTPUT && n.port == BROWSER {
                bail!(
                    "ブラウザ出力は OFF にできません（聴くかどうかは端末ごとに切り替えてください）"
                );
            }
            n.bypass = on;
        }
        if let Some(live) = g.live.get(id) {
            live.shared.bypass.store(on, Ordering::Relaxed);
        }
        if let Some(sc) = g.active_scene_mut()
            && let Some(st) = sc.nodes.get_mut(id)
        {
            st.bypass = on;
        }
        drop(g);
        self.save();
        Ok(())
    }

    /// 入出力の port を変える。入力は、WAV へ替えると OFF、インターフェースへ替えると ON にする。
    /// 出力は、ブラウザへ替えると ON にする（ブラウザ出力には OFF を戻す操作が無い）
    pub fn set_port(&self, id: &str, port: &str) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let kind = node_mut(&mut g, id)?.kind.clone();
        if kind != INPUT && kind != OUTPUT {
            bail!("ポートを設定できるのは入力・出力だけです");
        }
        let v = port_value(&kind, port)?;
        if let Some((_, dev)) = parse_channel(port) {
            let active_pid = g.file.position.patch_id.clone();
            for patch in &g.file.patches {
                let except = (patch.id == active_pid).then_some(id);
                if let Some(other) = devices_in_use(&patch.graph.nodes, except)
                    .into_iter()
                    .find(|d| d != dev)
                {
                    bail!(
                        "同時に使えるインターフェースは 1 台までです（現在は {other} を使用しています）"
                    );
                }
            }
        }
        let n = node_mut(&mut g, id)?;
        let is_wav = port == WAV;
        if n.kind == INPUT && is_wav != (n.port == WAV) {
            n.bypass = is_wav;
        }
        if n.kind == OUTPUT && port == BROWSER {
            n.bypass = false;
        }
        n.port = port.to_string();
        let bypass = n.bypass;
        g.graph_rev += 1;
        if let Some(live) = g.live.get(id) {
            live.shared.bypass.store(bypass, Ordering::Relaxed);
            live.shared.port.store(v, Ordering::Relaxed);
        }
        drop(g);
        self.save();
        Ok(())
    }

    /// ON になっている WAV の入力があるか
    pub fn wav_on(&self) -> bool {
        let g = self.inner.lock().unwrap();
        g.active_patch()
            .graph
            .nodes
            .iter()
            .any(|n| n.kind == INPUT && n.port == WAV && !n.bypass)
    }

    /// WAV の入力の音源を変える
    pub fn set_sample(&self, id: &str, sample: usize) -> Result<()> {
        let name = self
            .samples
            .get(sample)
            .map(|s| s.name.clone())
            .ok_or_else(|| anyhow!("指定した音源が見つかりません: {sample}"))?;
        let mut g = self.inner.lock().unwrap();
        let n = node_mut(&mut g, id)?;
        if n.kind != INPUT {
            bail!("音源を設定できるのは入力だけです");
        }
        n.sample = name;
        g.graph_rev += 1;
        if let Some(live) = g.live.get(id) {
            let wav = &live.shared.wav;
            if wav.sample.swap(sample, Ordering::Relaxed) != sample {
                // 新しい音源は頭から流す。前の音源で動かした位置は持ち越さない
                wav.seek.store(-1, Ordering::Relaxed);
                wav.position.store(0, Ordering::Relaxed);
            }
        }
        drop(g);
        self.save();
        Ok(())
    }

    /// WAV の入力の再生位置（秒）を変える
    pub fn seek(&self, id: &str, pos: f64) -> Result<()> {
        let sh = self.input_shared(id)?;
        let pos = (pos.max(0.0) * BASE_RATE as f64) as i64;
        // 計算を休んでいる間も、動かした位置が計測値に出るようにする
        sh.wav.position.store(pos as u64, Ordering::Relaxed);
        sh.wav.seek.store(pos, Ordering::Relaxed);
        Ok(())
    }

    fn input_shared(&self, id: &str) -> Result<Arc<NodeShared>> {
        let g = self.inner.lock().unwrap();
        let p = g.active_patch();
        let n = p
            .graph
            .nodes
            .iter()
            .find(|n| n.id == id)
            .ok_or_else(|| anyhow!("対象の機材が見つかりません: {id}"))?;
        if n.kind != INPUT {
            bail!("入力機材ではありません: {id}");
        }
        g.live
            .get(id)
            .map(|l| l.shared.clone())
            .ok_or_else(|| anyhow!("パッチ切り替え中のため操作できない"))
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

    /// 入出力の計測値（ピーク・リミッター・WAV の再生位置）を読んで戻す
    pub fn take_meters(&self) -> BTreeMap<String, Value> {
        let g = self.inner.lock().unwrap();
        let p = g.active_patch();
        let rate = BASE_RATE as f64;
        let db = |v: f32| if v > 1e-6 { 20.0 * v.log10() } else { -120.0 };
        let mut out = BTreeMap::new();
        for n in &p.graph.nodes {
            let Some(live) = g.live.get(&n.id) else {
                continue;
            };
            let s = &live.shared;
            let v = match n.kind.as_str() {
                INPUT => {
                    let mut v = json!({ "peak_db": db(s.peak.take(0.0)) });
                    if n.port == WAV {
                        v["position"] = json!(s.wav.position.load(Ordering::Relaxed) as f64 / rate);
                    }
                    v
                }
                OUTPUT => json!({
                    "peak_db": db(s.peak.take(0.0)),
                    "limiter_db": db(s.limiter.take(1.0)),
                }),
                _ => continue,
            };
            out.insert(n.id.clone(), v);
        }
        out
    }

    /// つまみの変更がたまっていればファイルに書く
    pub fn save_if_dirty(&self) {
        if self.dirty.swap(false, Ordering::Relaxed) {
            self.save();
        }
    }

    pub(super) fn save(&self) {
        let Some(path) = &self.path else { return };
        let _save_guard = self.save_lock.lock().unwrap();
        let text = {
            let g = self.inner.lock().unwrap();
            serde_json::to_string_pretty(&g.file).expect("設定は JSON にできる")
        };
        if let Err(e) = write_atomic(path, &text) {
            tracing::warn!("設定を保存できない（{}）: {e}", path.display());
        }
    }
}

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    #[cfg(unix)]
    {
        let dir = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

fn make_shared(res: &Resources, samples: &[Arc<Sample>], n: &NodeDesc) -> NodeShared {
    let specs = res.params_of(&n.kind).unwrap_or(&[]);
    let values: Vec<f64> = specs
        .iter()
        .map(|s| n.params.get(s.id).copied().unwrap_or(s.default))
        .collect();
    let port = if n.kind == INPUT || n.kind == OUTPUT {
        port_value(&n.kind, &n.port).unwrap_or(PORT_DEFAULT)
    } else {
        PORT_DEFAULT
    };
    let sample = samples.iter().position(|s| s.name == n.sample).unwrap_or(0);
    NodeShared::new(&values, n.bypass, port, sample)
}

fn node_mut<'a>(g: &'a mut Inner, id: &str) -> Result<&'a mut NodeDesc> {
    g.active_patch_mut()
        .graph
        .nodes
        .iter_mut()
        .find(|n| n.id == id)
        .ok_or_else(|| anyhow!("対象の機材が見つかりません: {id}"))
}

/// ケーブルの接続を検証して写しへ追加する
fn push_cable(
    nodes: &[NodeDesc],
    cables: &mut Vec<Cable>,
    next_id: &mut u64,
    spec: &CableSpec,
) -> Result<String> {
    let kind = |id: &str| nodes.iter().find(|n| n.id == id).map(|n| n.kind.as_str());
    let (Some(fk), Some(tk)) = (kind(&spec.from), kind(&spec.to)) else {
        bail!("接続先の機材が見つかりません");
    };
    if fk == OUTPUT || tk == INPUT {
        bail!("出力から出す接続や、入力へ入れる接続はできません");
    }
    let (Some((fs, _)), Some(ts)) = (out_port(fk, &spec.from_port), in_port(tk, &spec.to_port))
    else {
        bail!(
            "存在しない端子です: {}.{} → {}.{}",
            spec.from,
            spec.from_port,
            spec.to,
            spec.to_port
        );
    };
    if spec.from == spec.to && fk != SWITCHER {
        bail!("自分自身には接続できません");
    }
    if cables.iter().any(|c| {
        c.from == spec.from
            && c.to == spec.to
            && c.from_port == spec.from_port
            && c.to_port == spec.to_port
    }) {
        bail!("すでに接続されています");
    }
    if reaches(&edges(nodes, cables), (&spec.to, ts), (&spec.from, fs)) {
        bail!("ループになるため接続できません");
    }
    *next_id += 1;
    let id = format!("c{}", *next_id);
    cables.push(Cable {
        id: id.clone(),
        from: spec.from.clone(),
        to: spec.to.clone(),
        from_port: spec.from_port.clone(),
        to_port: spec.to_port.clone(),
    });
    Ok(id)
}

/// 走っている Rig があれば命令を送る（無ければ、次に Rig を作るときに今の配線で作る）
fn send(g: &mut Inner, c: Cmd) -> Result<()> {
    let Some(link) = g.link.as_mut() else {
        return Ok(());
    };
    link.drain();
    link.cmd
        .push(c)
        .map_err(|_| anyhow!("音声処理が混み合っているため操作を反映できません"))
}
