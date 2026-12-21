//! 配線（グラフ）の管理。制御スレッドで動く。
//!
//! ノード（入力・エフェクト・出力）・ケーブル・置き場所・つまみの値を持ち、ファイルに保存する。
//! 変更は、走っている Rig へ命令（`realtime::rig::Cmd`）で渡す。仕様は docs/graph.md にある。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use vertfx_dsp::core::BASE_RATE;

use super::compile::{compile, edges, reaches};
use super::live::{Event, Library, Midi};
use super::model::{
    BROWSER, Cable, CableSpec, GraphFile, GraphView, INPUT, NodeDesc, NodeLink, OUTPUT, SWITCHER,
    Tap, WAV,
};
use super::normalize::{devices_in_use, fill_node, initial, normalize};
use super::ports::{in_port, out_port, parse_channel, port_value};
use crate::assets::wav::Sample;
use crate::nodes::{Missing, NodeDsp, Resources};
use crate::realtime::MAX_BUFFER_SIZE;
use crate::realtime::rig::{
    BROWSER_RING, Capture, Cmd, Link, MAX_NODES, NodeShared, PORT_DEFAULT, PatchSlots, Rig, Slot,
};

struct Live {
    slot: u16,
    shared: Arc<NodeShared>,
}

struct Inner {
    library: Library,
    midi: Midi,
    file: GraphFile,
    live: HashMap<String, Live>,
    free: Vec<u16>,
    link: Option<Link>,
}

pub struct GraphStore {
    demo: bool,
    saving: Mutex<Option<String>>,
    deferred: AtomicBool,
    save_failed: AtomicBool,
    inner: Mutex<Inner>,
    res: Arc<Resources>,
    samples: Arc<Vec<Arc<Sample>>>,
    /// ブラウザ出力の受け口（配る係が読む）
    taps: Mutex<Vec<Tap>>,
    path: Option<PathBuf>,
    dirty: AtomicBool,
    max_block: usize,
}

impl GraphStore {
    /// path のファイルがあれば読み込む。無ければ WAV の入力 1 つとブラウザの出力 1 つから始める。
    /// path が None なら保存しない（テスト用）
    pub fn load(
        path: Option<&Path>,
        res: Arc<Resources>,
        samples: Arc<Vec<Arc<Sample>>>,
        max_block: usize,
    ) -> Result<Self> {
        Self::load_live(path, res, samples, max_block, false)
    }

    pub fn load_live(
        path: Option<&Path>,
        res: Arc<Resources>,
        samples: Arc<Vec<Arc<Sample>>>,
        max_block: usize,
        demo: bool,
    ) -> Result<Self> {
        let mut legacy = None;
        let library = match path {
            Some(p) if p.try_exists()? => {
                let text = std::fs::read_to_string(p)
                    .with_context(|| format!("配線のファイルを読めない: {}", p.display()))?;
                let value: Value = serde_json::from_str(&text)
                    .with_context(|| format!("配線のファイルを解釈できない: {}", p.display()))?;
                if value.get("patches").is_none() {
                    legacy = Some(text);
                }
                Library::read(value, &res, &samples, demo)
                    .with_context(|| format!("配線のファイルを解釈できない: {}", p.display()))?
            }
            _ if demo => Library::demo(&res, &samples)?,
            _ => {
                let mut file = initial(&samples);
                normalize(&mut file, &res, &samples, false);
                Library::new(file)
            }
        };
        let file = library.materialize();
        let mut live = HashMap::new();
        let mut free: Vec<u16> = (0..MAX_NODES as u16).rev().collect();
        for n in &file.nodes {
            let slot = free.pop().ok_or_else(|| anyhow!("ノードが多すぎる"))?;
            live.insert(
                n.id.clone(),
                Live {
                    slot,
                    shared: Arc::new(make_shared(&res, &samples, n)),
                },
            );
        }
        Ok(Self {
            demo,
            saving: Mutex::new(legacy),
            deferred: AtomicBool::new(false),
            save_failed: AtomicBool::new(false),
            inner: Mutex::new(Inner {
                library,
                midi: Midi::default(),
                file,
                live,
                free,
                link: None,
            }),
            res,
            samples,
            taps: Mutex::new(Vec::new()),
            path: path.map(Path::to_path_buf),
            dirty: AtomicBool::new(false),
            max_block,
        })
    }

    pub fn resources(&self) -> &Arc<Resources> {
        &self.res
    }

    pub fn samples(&self) -> &Arc<Vec<Arc<Sample>>> {
        &self.samples
    }

    /// ブラウザ出力の受け口（配る係が、ロックしたまま読む）
    pub fn taps(&self) -> MutexGuard<'_, Vec<Tap>> {
        self.taps.lock().unwrap()
    }

    /// 今の配線で Rig を作る（部品を全部作るので重い）。走っている Rig への口と、ブラウザ出力の受け口を差し替える
    pub fn build_rig(&self, capture: Option<Capture>) -> Rig {
        let mut g = self.inner.lock().unwrap();
        let mut slots: Vec<Option<Box<Slot>>> = (0..MAX_NODES).map(|_| None).collect();
        let mut taps = Vec::new();
        for n in &g.file.nodes {
            let l = &g.live[&n.id];
            let (slot, tap) = self.make_slot(&n.kind, &n.id, l.shared.clone());
            slots[l.slot as usize] = Some(slot);
            taps.extend(tap);
        }
        let topo = compile(&g.file.nodes, &g.file.cables, |id| {
            g.live.get(id).map(|l| l.slot)
        });
        let (rig, link) = Rig::new(
            slots,
            Box::new(topo),
            self.samples.clone(),
            capture,
            self.max_block,
        );
        g.link = Some(link);
        *self.taps.lock().unwrap() = taps;
        rig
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
                        retiring: false,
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
        let mut view = serde_json::to_value(GraphView {
            nodes: &g.file.nodes,
            cables: &g.file.cables,
        })
        .expect("配線は JSON にできる");
        view["live"] = g.library.view(&g.midi, self.demo);
        view["live"]["save_failed"] = json!(self.save_failed.load(Ordering::Acquire));
        view
    }

    pub(crate) fn matches_target(&self, patch: u64, scene: u64) -> bool {
        let pos = self.inner.lock().unwrap().library.position;
        pos.patch == patch && pos.scene == scene
    }

    pub fn demo(&self) -> bool {
        self.demo
    }

    /// 演奏操作を検証してから反映する。同じパッチでは音声側の部品を作り直さない。
    pub fn perform(&self, event: Event) -> Result<bool> {
        self.perform_at(event, std::time::Instant::now())
    }

    pub(crate) fn perform_at(&self, event: Event, now: std::time::Instant) -> Result<bool> {
        let mut g = self.inner.lock().unwrap();
        if matches!(event, Event::Tick) && !g.midi.due(now) {
            return Ok(false);
        }
        if let Event::Devices(ref devices) = event
            && g.midi.same_devices(devices)
        {
            return Ok(false);
        }
        let persist = !matches!(event, Event::Devices(_) | Event::Learn(..));
        capture(&mut g);
        let mut library = g.library.clone();
        let mut midi = g.midi.clone();
        // 成立した押下は、以後の検証や音声命令の送信が失敗しても繰り返さない。
        g.midi.consume_failed(&event, now);
        if !library.update(&mut midi, event, now, &self.samples, &self.res)? {
            g.midi = midi;
            return Ok(false);
        }
        let file = library.materialize();
        if library.position.patch != g.library.position.patch {
            let mut slots: Vec<_> = (0..MAX_NODES).map(|_| None).collect();
            let mut free: Vec<_> = (0..MAX_NODES as u16).rev().collect();
            let mut live = HashMap::new();
            let mut taps = vec![];
            let mut ports = vec![];
            for n in &file.nodes {
                let slot = free
                    .pop()
                    .ok_or_else(|| anyhow!("機材の数が上限の {MAX_NODES} 個を超えています"))?;
                let shared = Arc::new(make_shared(&self.res, &self.samples, n));
                shared.boost.store(library.boost, Ordering::Relaxed);
                if g.link.is_some() {
                    let (boxed, tap) = self.make_slot(&n.kind, &n.id, shared.clone());
                    slots[slot as usize] = Some(boxed);
                    let carry = g.file.nodes.iter().any(|old| {
                        old.id == n.id
                            && old.kind == n.kind
                            && (n.kind == OUTPUT
                                || (n.kind == INPUT
                                    && old.port == WAV
                                    && n.port == WAV
                                    && old.sample == n.sample))
                    });
                    if carry {
                        ports.push((g.live[&n.id].slot, slot));
                    } else {
                        taps.extend(tap);
                    }
                }
                live.insert(n.id.clone(), Live { slot, shared });
            }
            let topo = compile(&file.nodes, &file.cables, |id| live.get(id).map(|l| l.slot));
            send(
                &mut g,
                Cmd::Patch(PatchSlots { slots, ports }, Box::new(topo)),
            )?;
            g.live = live;
            g.free = free;
            let mut active = self.taps.lock().unwrap();
            for tap in active.iter_mut() {
                if !file
                    .nodes
                    .iter()
                    .any(|n| n.kind == OUTPUT && n.id == tap.id)
                {
                    tap.retiring = true;
                }
            }
            active.extend(taps);
        } else {
            for n in &file.nodes {
                let shared = &g.live[&n.id].shared;
                for (i, s) in self
                    .res
                    .params_of(&n.kind)
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                {
                    shared.set(i, n.params[s.id]);
                }
                shared.bypass.store(n.bypass, Ordering::Relaxed);
                shared.boost.store(library.boost, Ordering::Relaxed);
            }
        }
        g.file = file;
        g.library = library;
        g.midi = midi;
        drop(g);
        if persist {
            self.save();
        }
        Ok(true)
    }

    /// ノードの種類（kind）
    pub fn kind_of(&self, id: &str) -> Option<String> {
        let g = self.inner.lock().unwrap();
        g.file
            .nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.kind.clone())
    }

    /// 入出力の箱が使っているデバイス（同時に使えるのは 1 台なので、多くても 1 つ）
    pub fn required_device(&self) -> Option<String> {
        let g = self.inner.lock().unwrap();
        devices_in_use(&g.file.nodes, None)
            .into_iter()
            .next()
            .or_else(|| other_device(&g))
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
        g.file
            .nodes
            .iter()
            .filter(|n| n.kind == OUTPUT && n.port == "browser")
            .map(|n| n.id.clone())
            .collect()
    }

    pub fn add_node(&self, kind: &str, x: f64, y: f64) -> Result<String> {
        self.add_node_with_link(kind, x, y, None)
    }

    /// ノードを置き、必要なら既存の端子と同時につなぐ（つなげなければ置かずにエラーにする）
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
        let mut g = self.inner.lock().unwrap();
        if g.free.is_empty() {
            bail!("機材は {MAX_NODES} 個までしか置けません");
        }
        let mut next_id = g.file.next_id + 1;
        let id = format!("n{next_id}");
        desc.id = id.clone();

        let mut cables = g.file.cables.clone();
        let mut added_cables = false;
        if let Some(link) = link
            && (link.from.is_some() || link.to.is_some())
        {
            let mut nodes = g.file.nodes.clone();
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
        g.file.next_id = next_id;
        shared.boost.store(g.library.boost, Ordering::Relaxed);
        g.file.nodes.push(desc);
        capture(&mut g);
        g.file.cables = cables;
        g.live.insert(id.clone(), Live { slot, shared });
        let running = g.link.is_some();
        let mut r = send(&mut g, Cmd::Install(slot, slot_box));
        if r.is_ok() && running && (kind == INPUT || kind == OUTPUT || added_cables) {
            // 入出力は、つないでいなくても計算する順番に載る（エフェクトは、つなぐまで載らない）
            let topo = compile(&g.file.nodes, &g.file.cables, |id| {
                g.live.get(id).map(|l| l.slot)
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
        let mut g = self.inner.lock().unwrap();
        let pos = g
            .file
            .nodes
            .iter()
            .position(|n| n.id == id)
            .ok_or_else(|| anyhow!("対象の機材が見つかりません: {id}"))?;
        g.file.nodes.remove(pos);
        let Inner { library, midi, .. } = &mut *g;
        library.remove_target(id, midi);
        capture(&mut g);
        g.file.cables.retain(|c| c.from != id && c.to != id);
        let live = g.live.remove(id).expect("ノードがある");
        let topo = compile(&g.file.nodes, &g.file.cables, |id| {
            g.live.get(id).map(|l| l.slot)
        });
        let r = send(&mut g, Cmd::Topo(Box::new(topo)))
            .and_then(|_| send(&mut g, Cmd::Remove(live.slot)));
        g.free.push(live.slot);
        self.taps
            .lock()
            .unwrap()
            .retain(|t| t.retiring || t.id != id);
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
        let mut g = self.inner.lock().unwrap();
        let mut cables = g.file.cables.clone();
        let mut next_id = g.file.next_id;
        let id = push_cable(
            &g.file.nodes,
            &mut cables,
            &mut next_id,
            &CableSpec {
                from: from.to_string(),
                to: to.to_string(),
                from_port: from_port.to_string(),
                to_port: to_port.to_string(),
            },
        )?;
        g.file.cables = cables;
        g.file.next_id = next_id;
        let topo = compile(&g.file.nodes, &g.file.cables, |id| {
            g.live.get(id).map(|l| l.slot)
        });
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
            .ok_or_else(|| anyhow!("対象のケーブルが見つかりません: {id}"))?;
        g.file.cables.remove(pos);
        let topo = compile(&g.file.nodes, &g.file.cables, |id| {
            g.live.get(id).map(|l| l.slot)
        });
        let r = send(&mut g, Cmd::Topo(Box::new(topo)));
        drop(g);
        self.save();
        r
    }

    /// ケーブルを外してからつなぐのを一度に行う。どれか 1 つでも不正なら何も変えずにエラーにする
    pub fn rewire(&self, remove: &[String], add: &[CableSpec]) -> Result<Vec<String>> {
        let mut g = self.inner.lock().unwrap();
        let mut cables = g.file.cables.clone();
        let mut next_id = g.file.next_id;
        for id in remove {
            let pos = cables
                .iter()
                .position(|c| &c.id == id)
                .ok_or_else(|| anyhow!("対象のケーブルが見つかりません: {id}"))?;
            cables.remove(pos);
        }
        let mut added = Vec::with_capacity(add.len());
        for spec in add {
            added.push(push_cable(&g.file.nodes, &mut cables, &mut next_id, spec)?);
        }
        g.file.cables = cables;
        g.file.next_id = next_id;
        let topo = compile(&g.file.nodes, &g.file.cables, |id| {
            g.live.get(id).map(|l| l.slot)
        });
        let r = send(&mut g, Cmd::Topo(Box::new(topo)));
        drop(g);
        self.save();
        r.map(|_| added)
    }

    /// つまみを変える。範囲に丸めた値を返す（ファイルへは save_if_dirty でまとめて書く）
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
        g.live[id].shared.set(i, v);
        self.dirty.store(true, Ordering::Relaxed);
        Ok(v)
    }

    /// OFF にする（on が true）・ON に戻す。エフェクトは素通し、入出力は無音になる
    pub fn set_bypass(&self, id: &str, on: bool) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let n = node_mut(&mut g, id)?;
        if n.kind == SWITCHER {
            bail!("スイッチャーは OFF にできません（ループごとに切り替えてください）");
        }
        if n.kind == OUTPUT && n.port == BROWSER {
            bail!("ブラウザ出力は OFF にできません（聴くかどうかは端末ごとに切り替えてください）");
        }
        n.bypass = on;
        g.live[id].shared.bypass.store(on, Ordering::Relaxed);
        drop(g);
        self.save();
        Ok(())
    }

    /// 入出力の port を変える。入力は、WAV へ替えると OFF、インターフェースへ替えると ON にする。
    /// 出力は、ブラウザへ替えると ON にする（ブラウザ出力には OFF を戻す操作が無い）
    pub fn set_port(&self, id: &str, port: &str) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let n = node_mut(&mut g, id)?;
        if n.kind != INPUT && n.kind != OUTPUT {
            bail!("ポートを設定できるのは入力・出力だけです");
        }
        let v = port_value(&n.kind, port)?;
        if let Some((_, dev)) = parse_channel(port)
            && let Some(other) = devices_in_use(&g.file.nodes, Some(id))
                .into_iter()
                .chain(other_device(&g))
                .find(|d| d != dev)
        {
            bail!("同時に使えるインターフェースは 1 台までです（現在は {other} を使用しています）");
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
        let shared = &g.live[id].shared;
        shared.bypass.store(bypass, Ordering::Relaxed);
        shared.port.store(v, Ordering::Relaxed);
        drop(g);
        self.save();
        Ok(())
    }

    /// ON になっている WAV の入力があるか
    pub fn wav_on(&self) -> bool {
        let g = self.inner.lock().unwrap();
        g.file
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
        let wav = &g.live[id].shared.wav;
        if wav.sample.swap(sample, Ordering::Relaxed) != sample {
            // 新しい音源は頭から流す。前の音源で動かした位置は持ち越さない
            wav.seek.store(-1, Ordering::Relaxed);
            wav.position.store(0, Ordering::Relaxed);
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
        let n = g
            .file
            .nodes
            .iter()
            .find(|n| n.id == id)
            .ok_or_else(|| anyhow!("対象の機材が見つかりません: {id}"))?;
        if n.kind != INPUT {
            bail!("入力機材ではありません: {id}");
        }
        Ok(g.live[id].shared.clone())
    }

    pub(crate) fn drain(&self) {
        if let Some(link) = &mut self.inner.lock().unwrap().link {
            link.drain();
        }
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
        let rate = BASE_RATE as f64;
        let db = |v: f32| if v > 1e-6 { 20.0 * v.log10() } else { -120.0 };
        let mut out = BTreeMap::new();
        for n in &g.file.nodes {
            let s = &g.live[&n.id].shared;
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

    /// サーバーでは受信・演奏操作とファイルの同期を別のスレッドに分ける。
    pub(crate) fn defer_saves(&self) {
        self.deferred.store(true, Ordering::Release);
    }

    fn save(&self) {
        self.dirty.store(true, Ordering::Release);
        if !self.deferred.load(Ordering::Acquire) {
            self.save_if_dirty();
        }
    }

    pub(crate) fn retry_save(&self) {
        self.save();
    }

    /// 未保存の変更をまとめる。失敗時は次の編集か明示的な再保存まで失敗表示を保つ。
    pub fn save_if_dirty(&self) -> bool {
        let Some(path) = &self.path else { return false };
        let mut legacy = self.saving.lock().unwrap();
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return false;
        }
        let snapshot = {
            let mut g = self.inner.lock().unwrap();
            capture(&mut g);
            g.library.clone()
        };
        let result = (|| -> Result<()> {
            if let Some(old) = legacy.as_ref() {
                backup(path, old)?;
                *legacy = None;
            }
            write_atomic(path, &serde_json::to_string_pretty(&snapshot)?)?;
            Ok(())
        })();
        if let Err(e) = &result {
            tracing::warn!("配線を保存できない（{}）: {e:#}", path.display());
        }
        let failed = result.is_err();
        self.save_failed.swap(failed, Ordering::AcqRel) != failed || failed
    }
}

fn capture(g: &mut Inner) {
    g.library.capture(&g.file);
}

fn backup(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    for i in 0.. {
        let mut name = path.as_os_str().to_owned();
        name.push(".legacy");
        if i > 0 {
            name.push(format!(".{i}"));
        }
        match std::fs::File::create_new(&name) {
            Ok(mut file) => {
                file.write_all(text.as_bytes())?;
                file.sync_all()?;
                return sync_parent(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!()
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
    sync_parent(path)
}

fn sync_parent(path: &Path) -> std::io::Result<()> {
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

fn other_device(g: &Inner) -> Option<String> {
    g.library
        .patches
        .iter()
        .filter(|p| p.id != g.library.position.patch)
        .find_map(|p| devices_in_use(&p.graph.nodes, None).into_iter().next())
}

fn node_mut<'a>(g: &'a mut Inner, id: &str) -> Result<&'a mut NodeDesc> {
    g.file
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_writes_atomically_and_reloads() {
        let dir = std::env::temp_dir().join(format!("vertfx-store-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("graph.json");

        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
        });
        let samples = Arc::new(vec![Arc::new(Sample {
            name: "s".into(),
            path: PathBuf::from("s"),
            frames: vec![0.0; 128],
            source_rate: 48000,
            source_channels: 1,
        })]);

        let store = GraphStore::load(Some(&path), res.clone(), samples.clone(), 512).unwrap();
        store.set_buffer_size(256);
        assert!(path.exists());
        assert!(!path.with_extension("json.tmp").exists());

        let reloaded = GraphStore::load(Some(&path), res, samples, 512).unwrap();
        assert_eq!(reloaded.buffer_size(), Some(256));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
