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
use super::model::{
    Cable, CableSpec, GraphFile, GraphView, INPUT, NodeDesc, NodeLink, OUTPUT, SWITCHER, Tap,
};
use super::normalize::{devices_in_use, fill_node, initial, normalize};
use super::ports::{in_port, out_port, parse_channel, port_value};
use crate::assets::wav::Sample;
use crate::nodes::{Missing, NodeDsp, Resources};
use crate::realtime::MAX_BUFFER_SIZE;
use crate::realtime::rig::{
    BROWSER_RING, Capture, Cmd, Link, MAX_NODES, NodeShared, PORT_DEFAULT, Rig, Slot,
};

struct Live {
    slot: u16,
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
        let mut file = match path {
            Some(p) if p.exists() => {
                let text = std::fs::read_to_string(p)
                    .with_context(|| format!("配線のファイルを読めない: {}", p.display()))?;
                serde_json::from_str::<GraphFile>(&text)
                    .with_context(|| format!("配線のファイルを解釈できない: {}", p.display()))?
            }
            _ => initial(&samples),
        };
        normalize(&mut file, &res, &samples);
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
            inner: Mutex::new(Inner {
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
        serde_json::to_value(GraphView {
            nodes: &g.file.nodes,
            cables: &g.file.cables,
        })
        .expect("配線は JSON にできる")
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
        devices_in_use(&g.file.nodes, None).into_iter().next()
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
            bail!("知らない製品: {kind}");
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
            bail!("置けるのは {MAX_NODES} 個まで");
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
        g.file.nodes.push(desc);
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
            .ok_or_else(|| anyhow!("知らないノード: {id}"))?;
        g.file.nodes.remove(pos);
        g.file.cables.retain(|c| c.from != id && c.to != id);
        let live = g.live.remove(id).expect("ノードがある");
        let topo = compile(&g.file.nodes, &g.file.cables, |id| {
            g.live.get(id).map(|l| l.slot)
        });
        let r = send(&mut g, Cmd::Topo(Box::new(topo)))
            .and_then(|_| send(&mut g, Cmd::Remove(live.slot)));
        g.free.push(live.slot);
        self.taps.lock().unwrap().retain(|t| t.id != id);
        drop(g);
        self.save();
        r
    }

    /// ノードを動かす。画面では並びの後ろほど手前に描くので、重ねても隠れないよう最後へ移す
    pub fn move_node(&self, id: &str, x: f64, y: f64) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let n = node_mut(&mut g, id)?;
        n.x = x;
        n.y = y;
        let nodes = &mut g.file.nodes;
        if let Some(pos) = nodes.iter().position(|n| n.id == id) {
            nodes[pos..].rotate_left(1);
        }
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
            .ok_or_else(|| anyhow!("知らないケーブル: {id}"))?;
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
                .ok_or_else(|| anyhow!("知らないケーブル: {id}"))?;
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
            .ok_or_else(|| anyhow!("{kind} に {param} は無い"))?;
        let v = specs[i].clamp(v);
        node_mut(&mut g, id)?.params.insert(param.to_string(), v);
        g.live[id].shared.set(i, v);
        self.dirty.store(true, Ordering::Relaxed);
        Ok(v)
    }

    pub fn set_bypass(&self, id: &str, on: bool) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let n = node_mut(&mut g, id)?;
        if n.kind == INPUT || n.kind == OUTPUT || n.kind == SWITCHER {
            bail!(
                "入力・出力・スイッチャーは OFF にできない（スイッチャーはループごとに切り替える）"
            );
        }
        n.bypass = on;
        g.live[id].shared.bypass.store(on, Ordering::Relaxed);
        drop(g);
        self.save();
        Ok(())
    }

    pub fn set_port(&self, id: &str, port: &str) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let n = node_mut(&mut g, id)?;
        if n.kind != INPUT && n.kind != OUTPUT {
            bail!("port を持つのは入力・出力だけ");
        }
        let v = port_value(&n.kind, port)?;
        if let Some((_, dev)) = parse_channel(port)
            && let Some(other) = devices_in_use(&g.file.nodes, Some(id))
                .into_iter()
                .find(|d| d != dev)
        {
            bail!("同時に使えるインターフェースは 1 台である（今は {other} を使っている）");
        }
        let n = node_mut(&mut g, id)?;
        n.port = port.to_string();
        g.live[id].shared.port.store(v, Ordering::Relaxed);
        drop(g);
        self.save();
        Ok(())
    }

    /// WAV の入力の音源を変える（ループ区間は全体に戻す）
    pub fn set_sample(&self, id: &str, sample: usize) -> Result<()> {
        let name = self
            .samples
            .get(sample)
            .map(|s| s.name.clone())
            .ok_or_else(|| anyhow!("知らない音源: {sample}"))?;
        let mut g = self.inner.lock().unwrap();
        let n = node_mut(&mut g, id)?;
        if n.kind != INPUT {
            bail!("音源を持つのは入力だけ");
        }
        n.sample = name;
        let w = &g.live[id].shared.wav;
        w.loop_start.store(0, Ordering::Relaxed);
        w.loop_end.store(0, Ordering::Relaxed);
        w.sample.store(sample, Ordering::Relaxed);
        drop(g);
        self.save();
        Ok(())
    }

    /// WAV の入力を再生・停止する。id が None なら WAV の入力すべて
    pub fn play(&self, id: Option<&str>, playing: bool) -> Result<()> {
        let g = self.inner.lock().unwrap();
        let mut found = false;
        for n in g.file.nodes.iter().filter(|n| n.kind == INPUT) {
            if id.is_none_or(|i| i == n.id) {
                g.live[&n.id]
                    .shared
                    .wav
                    .playing
                    .store(playing, Ordering::Relaxed);
                found = true;
            }
        }
        if let Some(i) = id
            && !found
        {
            bail!("入力ではない: {i}");
        }
        Ok(())
    }

    /// ループ区間（秒）。end が 0 なら最後まで
    pub fn set_loop(&self, id: &str, start: f64, end: f64) -> Result<()> {
        let rate = BASE_RATE as f64;
        let s = (start.max(0.0) * rate) as u64;
        let e = (end.max(0.0) * rate) as u64;
        if e != 0 && e <= s {
            bail!("ループの終わりが始まりより前にある");
        }
        let sh = self.input_shared(id)?;
        sh.wav.loop_start.store(s, Ordering::Relaxed);
        sh.wav.loop_end.store(e, Ordering::Relaxed);
        Ok(())
    }

    pub fn seek(&self, id: &str, pos: f64) -> Result<()> {
        let sh = self.input_shared(id)?;
        sh.wav
            .seek
            .store((pos.max(0.0) * BASE_RATE as f64) as i64, Ordering::Relaxed);
        Ok(())
    }

    fn input_shared(&self, id: &str) -> Result<Arc<NodeShared>> {
        let g = self.inner.lock().unwrap();
        let n = g
            .file
            .nodes
            .iter()
            .find(|n| n.id == id)
            .ok_or_else(|| anyhow!("知らないノード: {id}"))?;
        if n.kind != INPUT {
            bail!("入力ではない: {id}");
        }
        Ok(g.live[id].shared.clone())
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

    /// 入出力の計測値（ピーク・リミッター・WAV の再生の状態）を読んで戻す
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
                    if n.port == "wav" {
                        let w = &s.wav;
                        let len = self
                            .samples
                            .get(w.sample.load(Ordering::Relaxed))
                            .map_or(0, |x| x.frames.len());
                        let (ls, le) = w.loop_range(len);
                        v["playing"] = json!(w.playing.load(Ordering::Relaxed));
                        v["position"] = json!(w.position.load(Ordering::Relaxed) as f64 / rate);
                        v["loop_start"] = json!(ls as f64 / rate);
                        v["loop_end"] = json!(le as f64 / rate);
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

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let text = {
            let g = self.inner.lock().unwrap();
            serde_json::to_string_pretty(&g.file).expect("配線は JSON にできる")
        };
        if let Err(e) = write_atomic(path, &text) {
            tracing::warn!("配線を保存できない（{}）: {e}", path.display());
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
    g.file
        .nodes
        .iter_mut()
        .find(|n| n.id == id)
        .ok_or_else(|| anyhow!("知らないノード: {id}"))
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
        bail!("知らないノードをつなごうとした");
    };
    if fk == OUTPUT || tk == INPUT {
        bail!("出力ノードから出す・入力ノードへ入れることはできない");
    }
    let (Some((fs, _)), Some(ts)) = (out_port(fk, &spec.from_port), in_port(tk, &spec.to_port))
    else {
        bail!(
            "無い端子: {}.{} → {}.{}",
            spec.from,
            spec.from_port,
            spec.to,
            spec.to_port
        );
    };
    if spec.from == spec.to && fk != SWITCHER {
        bail!("自分自身にはつなげない");
    }
    if cables.iter().any(|c| {
        c.from == spec.from
            && c.to == spec.to
            && c.from_port == spec.from_port
            && c.to_port == spec.to_port
    }) {
        bail!("もうつながっている");
    }
    if reaches(&edges(nodes, cables), (&spec.to, ts), (&spec.from, fs)) {
        bail!("ループになるのでつなげない");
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
        .map_err(|_| anyhow!("音声スレッドが命令を受け取れない（詰まっている）"))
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
