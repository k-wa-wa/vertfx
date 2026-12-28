//! 配線（グラフ）の管理。制御スレッドで動く。
//!
//! ノード（入力・エフェクト・出力）・ケーブル・置き場所・つまみの値を持ち、ファイルに保存する。
//! 変更は、走っている Rig へ命令（`realtime::rig::Cmd`）で渡す。仕様は docs/graph.md にある。
//! ここで扱う配線は、いつも「今のパッチ」のものである。パッチ・シーン・曲の操作は `live.rs` にある。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use vertfx_dsp::core::BASE_RATE;

use super::compile::{compile, edges, reaches};
use super::library::{FootAction, Library, Nav, Patch, has_scene_power, scene_node};
use super::model::{
    BROWSER, Cable, CableSpec, GraphView, INPUT, LOOPER, NodeDesc, NodeLink, OUTPUT, SWITCHER, Tap,
    WAV,
};
use super::normalize::{devices_in_use, fill_node, fill_params, initial, normalize_library};
use super::ports::{in_port, out_port, parse_channel, port_value};
use crate::assets::nampack::{MAX_CACHE_MODELS, NamPack};
use crate::assets::wav::Sample;
use crate::nodes::{Missing, NAM_PACK_VARIANT_IDX, NodeDsp, Resources};
use crate::realtime::looper::{LooperConfig, LooperHandle, new_looper};
use crate::realtime::rig::weights::{
    LoadStats, WeightBook, WeightStatus, base_weight, nam_pack_weight_key, nam_profile_weight,
};
use crate::realtime::rig::{
    BROWSER_RING, Capture, Cmd, Link, MAX_NODES, NodeShared, PORT_DEFAULT, Rig, SLOTS, Slot,
    TUNER_RING, Topo, TunerSample, TunerSink,
};
use crate::sync::AtomicF32;

type BuiltSlot = (Box<Slot>, Option<Tap>, Option<LooperHandle>, Option<String>);

pub(super) struct Live {
    pub(super) slot: u16,
    pub(super) shared: Arc<NodeShared>,
    /// NAM パック等の初期読み込みや切替に失敗した理由（再選択での読み直しと画面表示に使う）
    pub(super) dsp_error: Option<String>,
}

pub(super) struct Inner {
    pub(super) lib: Library,
    /// 今の位置（`lib.position` の正本）と、曲を替えてきた道のり
    pub(super) nav: Nav,
    /// 今のパッチのノード
    pub(super) live: HashMap<String, Live>,
    pub(super) free: Vec<u16>,
    pub(super) link: Option<Link>,
    /// パッチを切り替えるたびに増える
    pub(super) epoch: u64,
    /// タップテンポを踏んだ時刻
    pub(super) beats: Vec<Instant>,
    /// 足すスイッチが踏まれるのを、この時刻まで待つ
    pub(super) learn_until: Option<Instant>,
    /// 今のパッチの、保存した姿。下書き（保存していない変更）があるときだけ持つ。
    /// `lib.patches` の今のパッチが下書きで、音と画面はそちらを使う
    pub(super) saved: Option<Patch>,
    /// ルーパーモードに入っているか
    pub(super) looper_mode: bool,
    /// 今のパッチのルーパー（ノードの id と制御ハンドル）
    pub(super) looper: Option<(String, LooperHandle)>,
    /// ルーパーが出力までつながって計算対象（Topo）に入っているか
    pub(super) looper_connected: bool,
    /// 短押しのルーパー操作を識別する連番
    pub(super) next_short_token: u64,
}

impl Inner {
    pub(super) fn patch(&self) -> &Patch {
        self.lib
            .patch(&self.nav.pos.patch)
            .expect("今のパッチがある")
    }

    pub(super) fn patch_mut(&mut self) -> &mut Patch {
        self.lib
            .patch_mut(&self.nav.pos.patch)
            .expect("今のパッチがある")
    }

    /// 機材の今の値を、今のシーンに書き留める
    pub(super) fn record(&mut self, id: &str) {
        let scene = self.nav.pos.scene.clone();
        let p = self.patch_mut();
        if let (Some(n), Some(s)) = (
            p.nodes.iter().find(|n| n.id == id),
            p.scenes.iter_mut().find(|s| s.id == scene),
        ) {
            s.nodes.insert(id.to_string(), scene_node(n));
        }
    }

    /// 保存した姿にも、同じ変更を入れる（入出力の選び方など、下書きにしない設定）
    pub(super) fn mirror(&mut self, id: &str, f: impl Fn(&mut NodeDesc)) {
        if let Some(n) = self.patch_mut().nodes.iter_mut().find(|n| n.id == id) {
            f(n);
        }
        if let Some(n) = self
            .saved
            .as_mut()
            .and_then(|p| p.nodes.iter_mut().find(|n| n.id == id))
        {
            f(n);
        }
    }

    /// 下書きを捨てて、今のパッチを保存した姿に戻す（音には触れない）
    pub(super) fn drop_draft(&mut self) {
        if let Some(saved) = self.saved.take() {
            *self.patch_mut() = saved;
        }
    }

    pub(super) fn topo(&self) -> Topo {
        let p = self.patch();
        compile(&p.nodes, &p.cables, |id| self.live.get(id).map(|l| l.slot))
    }

    /// 計算順 `topo` にルーパーのスロットが含まれているかを記録する
    pub(super) fn sync_looper_connected(&mut self, topo: &Topo) {
        self.looper_connected = self
            .looper
            .as_ref()
            .and_then(|(id, _)| self.live.get(id).map(|l| l.slot))
            .is_some_and(|slot| topo.steps.iter().any(|s| s.slot == slot));
    }
}

pub struct GraphStore {
    pub(super) inner: Mutex<Inner>,
    /// ノード・ケーブル・パッチ・シーン・曲を変える操作を 1 つずつ行う。
    /// 部品を作る間は `inner` を離すので、その間に別の操作で足場が変わらないようにする
    pub(super) ops: Mutex<()>,
    res: RwLock<Arc<Resources>>,
    pub(super) samples: Arc<Vec<Arc<Sample>>>,
    /// ブラウザ出力の受け口（配る係が読む）
    pub(super) taps: Mutex<Vec<Tap>>,
    /// 出力に掛ける音量ブースト（倍率）
    pub(super) boost: Arc<AtomicF32>,
    /// チューナーの開閉状態（保存しない）
    pub(super) tuner: Arc<AtomicBool>,
    /// チューナーへ渡す入力音の受け口（音声スレッドはこのロックに触れない）
    tuner_rx: Mutex<Option<rtrb::Consumer<TunerSample>>>,
    path: Option<PathBuf>,
    saving: Mutex<()>,
    dirty: AtomicBool,
    /// 直近の保存失敗メッセージ（回復すると `None` に戻る）
    save_error: Mutex<Option<String>>,
    /// `save_error` の変化を画面へ配る待ちフラグ
    save_error_changed: AtomicBool,
    /// 下書きを始めた（画面へ知らせる）
    draft_started: AtomicBool,
    /// `build_rig` で `dsp_error` が変化した（画面へ `graph` を配る）
    dsp_errors_changed: AtomicBool,
    /// バックグラウンド先読みの世代（新しいパッチ切替や `build_rig` で古い先読みを止める）
    preload_gen: Arc<AtomicU64>,
    /// 機材（NAM はファイル）ごとの実測重み（プロセス中だけ保持し、ファイルに保存しない）
    weights: Mutex<WeightBook>,
    pub(super) max_block: usize,
}

impl GraphStore {
    /// `path`（`library.json`）があれば読み込む。無ければ WAV の入力 1 つとブラウザの出力 1 つから始める。
    /// 壊れている・読めない・知らない版のときはエラーにする。
    /// `path` が `None` なら保存しない（テスト用）
    pub fn load(
        path: Option<&Path>,
        res: Arc<Resources>,
        samples: Arc<Vec<Arc<Sample>>>,
        max_block: usize,
    ) -> Result<Self> {
        let first = Library::from_graph(initial(&samples));
        Self::load_or(path, res, samples, max_block, first)
    }

    /// 保存したファイルが無いとき、`first` から始める
    pub fn load_or(
        path: Option<&Path>,
        res: Arc<Resources>,
        samples: Arc<Vec<Arc<Sample>>>,
        max_block: usize,
        first: Library,
    ) -> Result<Self> {
        let mut lib = match path {
            Some(p) => match std::fs::read_to_string(p) {
                Ok(text) => serde_json::from_str::<Library>(&text)
                    .with_context(|| format!("ファイルを解釈できない: {}", p.display()))?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => first,
                Err(e) => {
                    return Err(e).with_context(|| format!("ファイルを読めない: {}", p.display()));
                }
            },
            None => first,
        };
        // 下書きは、保存したときに開いていたパッチのものだけを使う
        let mut saved = None;
        if let Some(draft) = lib.draft.take()
            && draft.id == lib.position.patch
            && let Some(p) = lib.patches.iter_mut().find(|p| p.id == draft.id)
        {
            saved = Some(std::mem::replace(p, draft));
        }
        let context = || {
            let p = path.unwrap_or(Path::new("（保存先なし）"));
            format!("ファイルを使えない: {}", p.display())
        };
        normalize_library(&mut lib, &res, &samples).with_context(context)?;
        let saved = match saved {
            Some(p) => {
                // 保存した姿も、同じように整える（位置は下書きのシーンを指すので、仮の全体で整える）
                let mut tmp = lib.clone();
                let id = p.id.clone();
                *tmp.patches.iter_mut().find(|x| x.id == id).expect("ある") = p;
                normalize_library(&mut tmp, &res, &samples).with_context(context)?;
                lib.next_id = lib.next_id.max(tmp.next_id);
                tmp.patches.into_iter().find(|x| x.id == id)
            }
            None => None,
        };
        // 位置を直してほかのパッチを開いたなら、下書きのパッチからは移ったので下書きを捨てる
        let saved = match saved {
            Some(p) if p.id != lib.position.patch => {
                tracing::warn!("下書きのパッチを開けないので、下書きを捨てる: {}", p.name);
                let id = p.id.clone();
                *lib.patch_mut(&id).expect("ある") = p;
                None
            }
            saved => saved,
        };
        let nav = Nav::at(lib.position.clone());
        let mut inner = Inner {
            lib,
            nav,
            live: HashMap::new(),
            free: (0..SLOTS as u16).rev().collect(),
            link: None,
            epoch: 0,
            beats: Vec::new(),
            learn_until: None,
            saved,
            looper_mode: false,
            looper: None,
            looper_connected: false,
            next_short_token: 0,
        };
        for n in inner.patch().nodes.clone() {
            let slot = inner
                .free
                .pop()
                .ok_or_else(|| anyhow!("ノードが多すぎる"))?;
            let shared = Arc::new(make_shared(&res, &samples, &n));
            inner.live.insert(
                n.id,
                Live {
                    slot,
                    shared,
                    dsp_error: None,
                },
            );
        }
        Ok(Self {
            inner: Mutex::new(inner),
            ops: Mutex::new(()),
            res: RwLock::new(res),
            samples,
            taps: Mutex::new(Vec::new()),
            boost: Arc::new(AtomicF32::new(1.0)),
            tuner: Arc::new(AtomicBool::new(false)),
            tuner_rx: Mutex::new(None),
            path: path.map(Path::to_path_buf),
            saving: Mutex::new(()),
            dirty: AtomicBool::new(false),
            save_error: Mutex::new(None),
            save_error_changed: AtomicBool::new(false),
            draft_started: AtomicBool::new(false),
            dsp_errors_changed: AtomicBool::new(false),
            preload_gen: Arc::new(AtomicU64::new(0)),
            weights: Mutex::new(WeightBook::default()),
            max_block,
        })
    }

    pub fn resources(&self) -> Arc<Resources> {
        self.res.read().unwrap().clone()
    }

    /// 実行中にアップロードされた NAM パックをカタログと部品生成へ追加する。
    /// 同じ `kind` の欠落ノード（起動時にパックが無く `missing` だったもの等）が保存済みパッチや
    /// 今のパッチにあれば、値・`missing`・`shared`・音声部品も合わせて作り直す
    pub fn add_nam_pack(&self, pack: NamPack) {
        let _ops = self.ops.lock().unwrap();
        let kind = pack.kind();
        let res = {
            let mut w = self.res.write().unwrap();
            let mut next = (**w).clone();
            if let Some(pos) = next.nam_packs.iter().position(|p| p.id == pack.id) {
                next.nam_packs[pos] = Arc::new(pack);
            } else {
                next.nam_packs.push(Arc::new(pack));
            }
            let next = Arc::new(next);
            *w = next.clone();
            next
        };

        let specs = res.params_of(&kind).unwrap_or(&[]);
        let repair_nodes = {
            let mut g = self.inner.lock().unwrap();
            let repair_patch = |p: &mut Patch| {
                let mut matched_ids = Vec::new();
                for n in &mut p.nodes {
                    if n.kind == kind {
                        n.missing = false;
                        fill_node(n, &res, &self.samples);
                        matched_ids.push(n.id.clone());
                    }
                }
                for id in &matched_ids {
                    for s in &mut p.scenes {
                        if let Some(sn) = s.nodes.get_mut(id) {
                            let old = std::mem::take(&mut sn.params);
                            sn.params = fill_params(&kind, specs, &old, &res);
                        }
                    }
                }
            };
            let Inner { lib, saved, .. } = &mut *g;
            for p in lib.patches.iter_mut().chain(saved.iter_mut()) {
                repair_patch(p);
            }
            g.patch()
                .nodes
                .iter()
                .filter(|n| n.kind == kind)
                .map(|n| (n.id.clone(), n.clone()))
                .collect::<Vec<_>>()
        };
        if repair_nodes.is_empty() {
            return;
        }

        let mut rebuilt = Vec::with_capacity(repair_nodes.len());
        for (id, desc) in repair_nodes {
            let shared = Arc::new(make_shared(&res, &self.samples, &desc));
            let (slot_box, _tap, _looper, dsp_error) =
                self.make_slot(&desc.kind, &id, shared.clone(), 0);
            rebuilt.push((id, shared, slot_box, dsp_error));
        }

        let mut g = self.inner.lock().unwrap();
        let mut installs = Vec::with_capacity(rebuilt.len());
        let mut old_slots = Vec::with_capacity(rebuilt.len());
        for (id, shared, slot_box, dsp_error) in rebuilt {
            let Some(live) = g.live.get(&id) else {
                continue;
            };
            let old_slot = live.slot;
            let new_slot = g.free.pop().expect("新旧の空きスロットがある");
            if let Some(live) = g.live.get_mut(&id) {
                live.slot = new_slot;
                live.shared = shared;
                live.dsp_error = dsp_error;
            }
            installs.push(Cmd::Install(new_slot, slot_box));
            old_slots.push(old_slot);
        }
        if installs.is_empty() {
            return;
        }
        let topo = Cmd::Topo(Box::new(g.topo()));
        g.free.extend(&old_slots);
        for c in installs
            .into_iter()
            .chain([topo])
            .chain(old_slots.into_iter().map(Cmd::Remove))
        {
            if let Err(e) = send(&mut g, c) {
                tracing::warn!("NAM パック再追加後の部品差し替えに失敗: {e:#}");
            }
        }
    }

    pub fn samples(&self) -> &Arc<Vec<Arc<Sample>>> {
        &self.samples
    }

    /// チューナーが開いているか
    pub fn tuner_open(&self) -> bool {
        self.tuner.load(Ordering::Relaxed)
    }

    /// チューナーを開閉する（保存しない）
    pub fn set_tuner(&self, open: bool) {
        self.tuner.store(open, Ordering::Relaxed);
    }

    /// チューナー用の入力音をリングバッファから取り出し、`dst` の末尾へ追記する
    pub fn take_tuner_samples(&self, dst: &mut Vec<TunerSample>) -> usize {
        let mut rx = self.tuner_rx.lock().unwrap();
        let Some(ring) = rx.as_mut() else {
            return 0;
        };
        let avail = ring.slots();
        if avail == 0 {
            return 0;
        }
        let Ok(chunk) = ring.read_chunk(avail) else {
            return 0;
        };
        let (a, b) = chunk.as_slices();
        dst.extend_from_slice(a);
        dst.extend_from_slice(b);
        let n = a.len() + b.len();
        chunk.commit_all();
        n
    }

    /// ブラウザ出力の受け口（配る係が、ロックしたまま読む）
    pub fn taps(&self) -> MutexGuard<'_, Vec<Tap>> {
        self.taps.lock().unwrap()
    }

    /// 今の配線で Rig を作る（部品を全部作るので重い）。走っている Rig への口と、ブラウザ出力の受け口を差し替える。
    /// 構築中は `ops` を保持して、切替・追加・`variant` 変更が古いスロットと混ざるのを防ぐ。
    /// 現在のシーンのモデルだけ同期で読み込み、他シーンのバリアントは起動後に裏で先読みする
    pub fn build_rig(&self, capture: Option<Capture>) -> Rig {
        let _ops = self.ops.lock().unwrap();
        let res = self.resources();
        let (nodes_snapshot, epoch, preload_targets) = {
            let g = self.inner.lock().unwrap();
            let nodes: Vec<(String, String, u16, Arc<NodeShared>)> = g
                .patch()
                .nodes
                .iter()
                .map(|n| {
                    let l = &g.live[&n.id];
                    (n.id.clone(), n.kind.clone(), l.slot, l.shared.clone())
                })
                .collect();
            let preload = collect_other_scene_variants(g.patch(), &g.nav.pos.scene);
            (nodes, g.epoch, preload)
        };
        let mut slots: Vec<Option<Box<Slot>>> = (0..SLOTS).map(|_| None).collect();
        let mut taps = Vec::new();
        let mut looper = None;
        let mut dsp_errors: HashMap<String, String> = HashMap::new();
        for (id, kind, slot_idx, shared) in nodes_snapshot {
            let (slot, tap, lp, dsp_error) = self.make_slot(&kind, &id, shared, epoch);
            if let Some(err) = dsp_error {
                dsp_errors.insert(id.clone(), err);
            }
            slots[slot_idx as usize] = Some(slot);
            taps.extend(tap);
            if let Some(h) = lp {
                looper = Some((id, h));
            }
        }
        let mut g = self.inner.lock().unwrap();
        let mut errors_changed = false;
        for (id, live) in &mut g.live {
            let next_err = dsp_errors.remove(id);
            if live.dsp_error != next_err {
                errors_changed = true;
            }
            live.dsp_error = next_err;
        }
        let topo = g.topo();
        g.looper = looper;
        g.sync_looper_connected(&topo);
        let (tuner_tx, tuner_rx) = rtrb::RingBuffer::new(TUNER_RING);
        let (rig, link) = Rig::new(
            slots,
            Box::new(topo),
            self.samples.clone(),
            capture,
            self.boost.clone(),
            TunerSink {
                open: self.tuner.clone(),
                tx: tuner_tx,
            },
            self.max_block,
        );
        g.link = Some(link);
        *self.taps.lock().unwrap() = taps;
        *self.tuner_rx.lock().unwrap() = Some(tuner_rx);
        drop(g);
        if errors_changed {
            self.dsp_errors_changed.store(true, Ordering::Release);
        }
        self.spawn_preload_nam_variants(res, preload_targets);
        rig
    }

    pub(super) fn spawn_preload_nam_variants(
        &self,
        res: Arc<Resources>,
        targets: Vec<(String, usize)>,
    ) {
        let my_gen = self.preload_gen.fetch_add(1, Ordering::Relaxed) + 1;
        if targets.is_empty() {
            return;
        }
        let preload_gen = self.preload_gen.clone();
        let max_block = self.max_block;
        let _ = std::thread::Builder::new()
            .name("nam-preload".into())
            .spawn(move || {
                preload_nam_variants(&res, &targets, max_block, &preload_gen, my_gen);
            });
    }

    pub(crate) fn stats_for(&self, key: &str, base_weight: usize) -> Arc<LoadStats> {
        self.weights.lock().unwrap().stats_for(key, base_weight)
    }

    /// 音声スレッドが記録した負荷ヒストグラムを吸い上げ、閾値以上の機材の重みを更新する。
    pub fn poll_weights(&self) {
        self.weights.lock().unwrap().poll();
    }

    /// 現在のバッファサイズ（フレーム数）を重み帳へ伝える。変わったら全実測値をリセットする。
    pub fn set_weight_block_size(&self, block: usize) {
        self.weights.lock().unwrap().set_block_size(block);
    }

    /// 指定キー（固定機材は `kind`、単体 NAM は `nam:<name>`、NAM パックは `nampack:<id>:<file>`）の
    /// 現在の重み状態（テスト・調査用）。
    pub fn weight_status(&self, key: &str) -> Option<WeightStatus> {
        self.weights.lock().unwrap().status(key)
    }

    /// ノードの部品を作る（重いこともある）。出力ならブラウザへ配る受け口、ルーパーなら制御ハンドルも返す
    /// NAM パックの読み込み失敗時にはエラー理由も返す。
    pub(super) fn make_slot(
        &self,
        kind: &str,
        id: &str,
        shared: Arc<NodeShared>,
        epoch: u64,
    ) -> BuiltSlot {
        match kind {
            INPUT => (Slot::input(shared, self.max_block), None, None, None),
            OUTPUT => {
                let (prod, cons) = rtrb::RingBuffer::new(BROWSER_RING);
                (
                    Slot::output(shared, prod, self.max_block),
                    Some(Tap {
                        id: id.to_string(),
                        ring: cons,
                        seq: 0,
                        epoch,
                        retired: None,
                    }),
                    None,
                    None,
                )
            }
            SWITCHER => (Slot::switcher(shared, self.max_block), None, None, None),
            LOOPER => {
                let (engine, handle) = new_looper(LooperConfig::default());
                (
                    Slot::looper(engine, shared, self.max_block),
                    None,
                    Some(handle),
                    None,
                )
            }
            _ => {
                let res = self.resources();
                let mut dsp_error = None;
                let (dsp, weight_info): (Box<dyn NodeDsp>, Option<(String, usize)>) = if let Some(
                    pack_id,
                ) =
                    kind.strip_prefix("nampack:")
                {
                    // パック自体が読めず一覧に無い場合は `make_shared` の値が空になるため、
                    // `Missing` へ落として panic を防ぐ（missing 警告は正規化側で付ける）
                    if !res.nam_packs.iter().any(|p| p.id == pack_id)
                        || shared.len() <= NAM_PACK_VARIANT_IDX
                    {
                        (Box::new(Missing), None)
                    } else {
                        let variant = shared.get(NAM_PACK_VARIANT_IDX).round().max(0.0) as usize;
                        match res.create_nam_pack_with_profile(pack_id, variant, self.max_block) {
                            Ok((dsp, profile)) => {
                                let file = res.nam_pack_variant_file(pack_id, variant).expect(
                                    "読み込みに成功した NAM パックバリアントのファイル名がある",
                                );
                                let key = nam_pack_weight_key(pack_id, file);
                                let w = nam_profile_weight(profile).weight;
                                (dsp, Some((key, w)))
                            }
                            Err(e) => {
                                let msg = format!(
                                    "NAM パック「{pack_id}」のモデル（{} 番目）を読み込めませんでした: {e:#}",
                                    variant + 1
                                );
                                tracing::warn!("{msg}");
                                dsp_error = Some(msg);
                                (Box::new(Missing), None)
                            }
                        }
                    }
                } else {
                    match res.create(kind, self.max_block) {
                        Some(dsp) => {
                            let info = if let Some(name) = kind.strip_prefix("nam:") {
                                let model = res
                                    .nam_model(name)
                                    .expect("create が成功した単体 NAM が一覧にある");
                                Some((kind.to_string(), nam_profile_weight(model.profile()).weight))
                            } else {
                                let w = base_weight(kind).unwrap_or_else(|| {
                                        panic!("重み表に無い機材: {kind}（src/realtime/rig/weights.rs に追加する）")
                                    });
                                Some((kind.to_string(), w))
                            };
                            (dsp, info)
                        }
                        None => (Box::new(Missing), None),
                    }
                };
                let (w, stats) = match weight_info {
                    Some((key, w)) => (w, Some(self.stats_for(&key, w))),
                    // 読み込み失敗・欠落ノードは Missing（無音）なので、実測統計を汚さない
                    None => (1, None),
                };
                (
                    Slot::effect(dsp, shared, self.max_block, w, stats),
                    None,
                    None,
                    dsp_error,
                )
            }
        }
    }

    /// UI へ送る配線（JSON）。実行時の NAM パック読み込み失敗理由（`dsp_error`）は永続化せずここで添える
    pub fn view(&self) -> Value {
        let g = self.inner.lock().unwrap();
        let mut v = serde_json::to_value(GraphView {
            nodes: &g.patch().nodes,
            cables: &g.patch().cables,
        })
        .expect("配線は JSON にできる");
        if let Some(nodes) = v["nodes"].as_array_mut() {
            for node in nodes {
                if let Some(id) = node["id"].as_str()
                    && let Some(err) = g.live.get(id).and_then(|l| l.dsp_error.as_deref())
                {
                    node["dsp_error"] = json!(err);
                }
            }
        }
        v
    }

    /// 指定ノードの現在パラメータ値（配信ロック取得後の最新値確認に使う）
    pub fn param_value(&self, id: &str, param: &str) -> Option<f64> {
        let g = self.inner.lock().unwrap();
        g.patch()
            .nodes
            .iter()
            .find(|n| n.id == id)
            .and_then(|n| n.params.get(param).copied())
    }

    /// 指定ノードに実行時 `dsp_error` が付いているか
    pub fn has_dsp_error(&self, id: &str) -> bool {
        let g = self.inner.lock().unwrap();
        g.live.get(id).is_some_and(|l| l.dsp_error.is_some())
    }

    /// `build_rig` で `dsp_error` が変化してから、まだ画面へ知らせていなければ true
    pub fn take_dsp_errors_changed(&self) -> bool {
        self.dsp_errors_changed.swap(false, Ordering::AcqRel)
    }

    /// ノードの種類（kind）
    pub fn kind_of(&self, id: &str) -> Option<String> {
        let g = self.inner.lock().unwrap();
        g.patch()
            .nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.kind.clone())
    }

    /// 入出力の箱が使っているデバイス（同時に使えるのは 1 台なので、多くても 1 つ）。
    /// パッチを替えても開き直さずに済むよう、全部のパッチから探す
    pub fn required_device(&self) -> Option<String> {
        let g = self.inner.lock().unwrap();
        std::iter::once(g.patch())
            .chain(&g.lib.patches)
            .find_map(|p| devices_in_use(&p.nodes, None).into_iter().next())
    }

    /// ブラウザ出力のノードの id（置いた順）
    pub fn browser_outputs(&self) -> Vec<String> {
        let g = self.inner.lock().unwrap();
        g.patch()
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
        let res = self.resources();
        if res.params_of(kind).is_none() {
            bail!("対応していない機材です: {kind}");
        }
        if kind == LOOPER && self.inner.lock().unwrap().patch().has_looper() {
            bail!("ルーパーは 1 つのパッチに 1 台まで置けます");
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
        fill_node(&mut desc, &res, &self.samples);
        let shared = Arc::new(make_shared(&res, &self.samples, &desc));
        let _ops = self.ops.lock().unwrap();
        if kind == LOOPER && self.inner.lock().unwrap().patch().has_looper() {
            bail!("ルーパーは 1 つのパッチに 1 台まで置けます");
        }
        // 部品は重いことがあるので、ロックの外で作る
        let (slot_box, tap, looper_handle, dsp_error) = self.make_slot(kind, "", shared.clone(), 0);
        if let Some(err) = dsp_error {
            // 追加時に壊れたモデルを無音のまま置かせない
            bail!("{err}");
        }
        let mut g = self.inner.lock().unwrap();
        if g.patch().nodes.len() >= MAX_NODES {
            bail!("機材は {MAX_NODES} 個までしか置けません");
        }
        let mut next_id = g.lib.next_id + 1;
        let id = format!("n{next_id}");
        desc.id = id.clone();

        let mut cables = g.patch().cables.clone();
        let mut added_cables = false;
        if let Some(link) = link
            && (link.from.is_some() || link.to.is_some())
        {
            let mut nodes = g.patch().nodes.clone();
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
        self.begin_draft(&mut g);
        g.lib.next_id = next_id;
        let p = g.patch_mut();
        p.nodes.push(desc);
        p.cables = cables;
        // どのシーンにも、同じ初期値で入れる
        p.spread_node(&id);
        g.live.insert(
            id.clone(),
            Live {
                slot,
                shared,
                dsp_error: None,
            },
        );
        if let Some(h) = looper_handle {
            g.looper = Some((id.clone(), h));
        }
        let running = g.link.is_some();
        let mut r = send(&mut g, Cmd::Install(slot, slot_box));
        if r.is_ok() && running && (kind == INPUT || kind == OUTPUT || added_cables) {
            // 入出力は、つないでいなくても計算する順番に載る（エフェクトは、つなぐまで載らない）
            let topo = g.topo();
            g.sync_looper_connected(&topo);
            r = send(&mut g, Cmd::Topo(Box::new(topo)));
            if let Some(mut t) = tap {
                t.id = id.clone();
                t.epoch = g.epoch;
                self.taps.lock().unwrap().push(t);
            }
        }
        drop(g);
        self.save();
        r.map(|_| id)
    }

    pub fn remove_node(&self, id: &str) -> Result<()> {
        let _ops = self.ops.lock().unwrap();
        let mut g = self.inner.lock().unwrap();
        let pos = g
            .patch()
            .nodes
            .iter()
            .position(|n| n.id == id)
            .ok_or_else(|| anyhow!("対象の機材が見つかりません: {id}"))?;
        self.begin_draft(&mut g);
        let p = g.patch_mut();
        p.nodes.remove(pos);
        p.cables.retain(|c| c.from != id && c.to != id);
        for s in &mut p.scenes {
            s.nodes.remove(id);
        }
        p.drop_assigns(|a| matches!(a, FootAction::Node { node, .. } if node == id));
        if g.looper.as_ref().is_some_and(|(lid, _)| lid == id) {
            g.looper = None;
            g.looper_mode = false;
            g.looper_connected = false;
        }
        let live = g.live.remove(id).expect("ノードがある");
        let topo = g.topo();
        g.sync_looper_connected(&topo);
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
        node_mut(&mut g, id)?;
        self.begin_draft(&mut g);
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
        let _ops = self.ops.lock().unwrap();
        let mut g = self.inner.lock().unwrap();
        let mut cables = g.patch().cables.clone();
        let mut next_id = g.lib.next_id;
        let id = push_cable(
            &g.patch().nodes,
            &mut cables,
            &mut next_id,
            &CableSpec {
                from: from.to_string(),
                to: to.to_string(),
                from_port: from_port.to_string(),
                to_port: to_port.to_string(),
            },
        )?;
        self.begin_draft(&mut g);
        g.patch_mut().cables = cables;
        g.lib.next_id = next_id;
        let topo = g.topo();
        g.sync_looper_connected(&topo);
        let r = send(&mut g, Cmd::Topo(Box::new(topo)));
        drop(g);
        self.save();
        r.map(|_| id)
    }

    pub fn disconnect(&self, id: &str) -> Result<()> {
        let _ops = self.ops.lock().unwrap();
        let mut g = self.inner.lock().unwrap();
        let pos = g
            .patch()
            .cables
            .iter()
            .position(|c| c.id == id)
            .ok_or_else(|| anyhow!("対象のケーブルが見つかりません: {id}"))?;
        self.begin_draft(&mut g);
        g.patch_mut().cables.remove(pos);
        let topo = g.topo();
        g.sync_looper_connected(&topo);
        let r = send(&mut g, Cmd::Topo(Box::new(topo)));
        drop(g);
        self.save();
        r
    }

    /// ケーブルを外してからつなぐのを一度に行う。どれか 1 つでも不正なら何も変えずにエラーにする
    pub fn rewire(&self, remove: &[String], add: &[CableSpec]) -> Result<Vec<String>> {
        let _ops = self.ops.lock().unwrap();
        let mut g = self.inner.lock().unwrap();
        let mut cables = g.patch().cables.clone();
        let mut next_id = g.lib.next_id;
        for id in remove {
            let pos = cables
                .iter()
                .position(|c| &c.id == id)
                .ok_or_else(|| anyhow!("対象のケーブルが見つかりません: {id}"))?;
            cables.remove(pos);
        }
        let mut added = Vec::with_capacity(add.len());
        for spec in add {
            added.push(push_cable(
                &g.patch().nodes,
                &mut cables,
                &mut next_id,
                spec,
            )?);
        }
        self.begin_draft(&mut g);
        g.patch_mut().cables = cables;
        g.lib.next_id = next_id;
        let topo = g.topo();
        g.sync_looper_connected(&topo);
        let r = send(&mut g, Cmd::Topo(Box::new(topo)));
        drop(g);
        self.save();
        r.map(|_| added)
    }

    /// 今のシーンのつまみを変える。範囲に丸めた値を返す（ファイルへは save_if_dirty でまとめて書く）。
    /// NAM パックの `variant` 変更時はモデルを読み込んで音声スレッドへ差し替え、即座に保存する
    pub fn set_param(&self, id: &str, param: &str, v: f64) -> Result<f64> {
        let res = self.resources();
        let (kind, i, v, is_variant_change) = {
            let g = self.inner.lock().unwrap();
            let n = g
                .patch()
                .nodes
                .iter()
                .find(|n| n.id == id)
                .ok_or_else(|| anyhow!("対象の機材が見つかりません: {id}"))?;
            let specs = res.params_of(&n.kind).unwrap_or(&[]);
            let i = specs
                .iter()
                .position(|s| s.id == param)
                .ok_or_else(|| anyhow!("{} にパラメータ {param} がありません", n.kind))?;
            let v = res.clamp_param(&n.kind, &specs[i], v);
            let is_variant = n.kind.starts_with("nampack:") && param == "variant";
            (n.kind.clone(), i, v, is_variant)
        };
        if is_variant_change {
            let _ops = self.ops.lock().unwrap();
            let (cur_v, failed_dsp) = {
                let g = self.inner.lock().unwrap();
                let Some(live) = g.live.get(id) else {
                    bail!("対象の機材が見つかりません: {id}");
                };
                if live.shared.len() <= i {
                    bail!("対象の機材を再読み込み中です。もう一度お試しください");
                }
                (live.shared.get(i).round(), live.dsp_error.is_some())
            };
            if (cur_v - v).abs() < 0.5 && !failed_dsp {
                return Ok(v);
            }
            let pack_id = kind.strip_prefix("nampack:").expect("確認済み");
            let variant = v as usize;
            let (dsp, profile) =
                res.create_nam_pack_with_profile(pack_id, variant, self.max_block)?;
            let file = res
                .nam_pack_variant_file(pack_id, variant)
                .expect("読み込みに成功した NAM パックバリアントのファイル名がある");
            let key = nam_pack_weight_key(pack_id, file);
            let w = nam_profile_weight(profile).weight;
            let stats = self.stats_for(&key, w);
            let mut g = self.inner.lock().unwrap();
            if node_mut(&mut g, id)?.kind != kind {
                bail!("対象の機材が変わったため切り替えられませんでした");
            }
            self.begin_draft(&mut g);
            node_mut(&mut g, id)?.params.insert(param.to_string(), v);
            let live = g.live.get_mut(id).expect("ある");
            let slot = live.slot;
            live.dsp_error = None;
            live.shared.set(i, v);
            g.record(id);
            let r = send(&mut g, Cmd::SwapDsp(slot, dsp, w, Some(stats)));
            drop(g);
            self.save();
            return r.map(|()| v);
        }
        let mut g = self.inner.lock().unwrap();
        let n = node_mut(&mut g, id)?;
        if n.kind != kind {
            bail!("対象の機材が変わったため変更できませんでした");
        }
        if g.live[id].shared.len() <= i {
            bail!("対象の機材を再読み込み中です。もう一度お試しください");
        }
        self.begin_draft(&mut g);
        node_mut(&mut g, id)?.params.insert(param.to_string(), v);
        g.live[id].shared.set(i, v);
        g.record(id);
        self.dirty.store(true, Ordering::Relaxed);
        Ok(v)
    }

    /// OFF にする（on が true）・ON に戻す。エフェクトは素通し、入出力は無音になる。
    /// エフェクトの ON / OFF は今のシーンに保存する
    pub fn set_bypass(&self, id: &str, on: bool) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let n = node_mut(&mut g, id)?;
        if n.kind == SWITCHER {
            bail!("スイッチャーは OFF にできません（ループごとに切り替えてください）");
        }
        if n.kind == LOOPER {
            bail!("ルーパーは OFF にできません（音量つまみで調整してください）");
        }
        if n.kind == OUTPUT && n.port == BROWSER {
            bail!("ブラウザ出力は OFF にできません（聴くかどうかは端末ごとに切り替えてください）");
        }
        // エフェクトの ON / OFF は下書きに入る。入出力の ON / OFF（WAV の再生など）は下書きにしない
        if has_scene_power(&n.kind) {
            self.begin_draft(&mut g);
            node_mut(&mut g, id)?.bypass = on;
            g.record(id);
        } else {
            g.mirror(id, |n| n.bypass = on);
        }
        g.live[id].shared.bypass.store(on, Ordering::Relaxed);
        drop(g);
        self.save();
        Ok(())
    }

    /// 入出力の port を変える。入力は、WAV へ替えると OFF、インターフェースへ替えると ON にする。
    /// 出力は、ブラウザへ替えると ON にする（ブラウザ出力には OFF を戻す操作が無い）。
    /// どのデバイスを使うかは全体の設定なので、他のパッチが別のデバイスを使っていれば、そろえて替える
    pub fn set_port(&self, id: &str, port: &str) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let n = node_mut(&mut g, id)?;
        if n.kind != INPUT && n.kind != OUTPUT {
            bail!("ポートを設定できるのは入力・出力だけです");
        }
        let v = port_value(&n.kind, port)?;
        if let Some((_, dev)) = parse_channel(port)
            && let Some(other) = devices_in_use(&g.patch().nodes, Some(id))
                .into_iter()
                .find(|d| d != dev)
        {
            bail!("同時に使えるインターフェースは 1 台までです（現在は {other} を使用しています）");
        }
        // どのデバイス・チャンネルを使うかは、下書きにせず保存した姿にも入れる
        let n = node_mut(&mut g, id)?;
        let is_wav = port == WAV;
        let mut bypass = n.bypass;
        if n.kind == INPUT && is_wav != (n.port == WAV) {
            bypass = is_wav;
        }
        if n.kind == OUTPUT && port == BROWSER {
            bypass = false;
        }
        g.mirror(id, |n| {
            n.bypass = bypass;
            n.port = port.to_string();
        });
        let shared = &g.live[id].shared;
        shared.bypass.store(bypass, Ordering::Relaxed);
        shared.port.store(v, Ordering::Relaxed);
        if let Some((_, dev)) = parse_channel(port) {
            let here = g.nav.pos.patch.clone();
            let Inner { lib, saved, .. } = &mut *g;
            let others = lib.patches.iter_mut().filter(|p| p.id != here).chain(saved);
            for n in others.flat_map(|p| &mut p.nodes) {
                if let Some((ch, d)) = parse_channel(&n.port)
                    && d != dev
                {
                    n.port = format!("ch:{ch}@{dev}");
                }
            }
        }
        drop(g);
        self.save();
        Ok(())
    }

    /// ON になっている WAV の入力があるか
    pub fn wav_on(&self) -> bool {
        let g = self.inner.lock().unwrap();
        g.patch()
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
        if node_mut(&mut g, id)?.kind != INPUT {
            bail!("音源を設定できるのは入力だけです");
        }
        g.mirror(id, |n| n.sample.clone_from(&name));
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
            .patch()
            .nodes
            .iter()
            .find(|n| n.id == id)
            .ok_or_else(|| anyhow!("対象の機材が見つかりません: {id}"))?;
        if n.kind != INPUT {
            bail!("入力機材ではありません: {id}");
        }
        Ok(g.live[id].shared.clone())
    }

    /// 各ノードの処理の重さ（直近の最大）を読んで 0 に戻す。0 のものは載せない。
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

    /// 入出力の計測値（ピーク・リミッター・WAV の再生位置）とルーパーの状態を読んで戻す
    pub fn take_meters(&self) -> BTreeMap<String, Value> {
        let mut g = self.inner.lock().unwrap();
        let rate = BASE_RATE as f64;
        let db = |v: f32| if v > 1e-6 { 20.0 * v.log10() } else { -120.0 };
        let mut out = BTreeMap::new();
        for n in &g.patch().nodes {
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
        if let Some((id, handle)) = g.looper.as_mut() {
            let snap = handle.snapshot();
            out.insert(id.clone(), json!({ "looper": snap }));
        }
        out
    }

    /// 新規接続・遅延復帰時に送るルーパー全トラックの波形（無ければ None）
    pub fn looper_waves(&self) -> Option<(String, BTreeMap<String, crate::realtime::WaveUpdate>)> {
        let mut g = self.inner.lock().unwrap();
        let (id, handle) = g.looper.as_mut()?;
        let waves = handle.all_waves();
        (!waves.is_empty()).then(|| (id.clone(), waves))
    }

    /// ルーパーのチャンク補充・回収を進め、メモリ満杯・最長 5 分到達の通知を 1 回ずつ返す
    pub fn maintain_looper(&self) -> (bool, bool) {
        let mut g = self.inner.lock().unwrap();
        g.looper.as_mut().map_or((false, false), |(_, h)| {
            (h.take_memory_full_alert(), h.take_max_length_alert())
        })
    }

    /// つまみの変更がたまっていればファイルに書く
    pub fn save_if_dirty(&self) {
        if self.dirty.swap(false, Ordering::Relaxed) {
            self.save();
        }
    }

    /// 今のパッチの下書きを始める（変える前に呼ぶ）。始めたことは `take_draft_started` で知らせる
    pub(super) fn begin_draft(&self, g: &mut Inner) {
        if g.saved.is_none() {
            g.saved = Some(g.patch().clone());
            self.draft_started.store(true, Ordering::Relaxed);
        }
    }

    /// 今始めた下書きを、変える前の姿に戻して取り消す（確かめて断った操作のあと）
    pub(super) fn cancel_draft(&self, g: &mut Inner) {
        g.drop_draft();
        self.draft_started.store(false, Ordering::Relaxed);
    }

    /// 下書きを始めてから、まだ画面へ知らせていなければ true
    pub fn take_draft_started(&self) -> bool {
        self.draft_started.swap(false, Ordering::Relaxed)
    }

    /// 後で `save_if_dirty` にまとめて書かせる
    pub(super) fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// 現在の保存失敗メッセージ（正常時は `None`）
    pub fn save_error(&self) -> Option<String> {
        self.save_error.lock().unwrap().clone()
    }

    /// 保存失敗状態が変化していれば `Some(新しい値)`（回復時は `Some(None)`）を 1 回だけ返す
    pub fn take_save_error_changed(&self) -> Option<Option<String>> {
        if self.save_error_changed.swap(false, Ordering::AcqRel) {
            Some(self.save_error.lock().unwrap().clone())
        } else {
            None
        }
    }

    pub(super) fn save(&self) {
        let _ = self.try_save();
    }

    /// ファイルに書く。書けなければ `dirty` を戻し、変化時のみログと通知フラグを立ててエラーを返す
    pub(super) fn try_save(&self) -> Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let _saving = self.saving.lock().unwrap();
        let text = {
            let mut g = self.inner.lock().unwrap();
            g.lib.position = g.nav.pos.clone();
            // ファイルには保存した姿を置き、下書きは別の欄に置く
            let saved = g.saved.take();
            if let Some(s) = saved {
                let work = std::mem::replace(g.patch_mut(), s);
                g.lib.draft = Some(work);
            }
            let text = serde_json::to_string_pretty(&g.lib).expect("配線は JSON にできる");
            if let Some(work) = g.lib.draft.take() {
                let s = std::mem::replace(g.patch_mut(), work);
                g.saved = Some(s);
            }
            text
        };
        let res = crate::storage::write_atomic(path, text.as_bytes())
            .with_context(|| format!("配線を保存できませんでした（{}）", path.display()));
        match &res {
            Ok(()) => {
                let mut err = self.save_error.lock().unwrap();
                if err.is_some() {
                    *err = None;
                    self.save_error_changed.store(true, Ordering::Release);
                    tracing::info!("配線の保存が復旧した: {}", path.display());
                }
            }
            Err(e) => {
                // 次の周期（save_if_dirty）で再試行する
                self.dirty.store(true, Ordering::Relaxed);
                let msg = format!("{e:#}");
                let mut err = self.save_error.lock().unwrap();
                if err.as_deref() != Some(&msg) {
                    *err = Some(msg.clone());
                    self.save_error_changed.store(true, Ordering::Release);
                    tracing::warn!("{msg}");
                }
            }
        }
        res
    }
}

pub(super) fn make_shared(res: &Resources, samples: &[Arc<Sample>], n: &NodeDesc) -> NodeShared {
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
    g.patch_mut()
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

/// 現在のシーン以外が参照する NAM パックの `(pack_id, variant)` を重複なく集める。
/// 現在のシーンで既に使われているものと、パックごとのキャッシュ上限を超える分は省く
pub(super) fn collect_other_scene_variants(
    patch: &Patch,
    current_scene: &str,
) -> Vec<(String, usize)> {
    let mut current_keys: HashMap<String, Vec<usize>> = HashMap::new();
    let mut per_pack_count: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for n in &patch.nodes {
        let Some(pack_id) = n.kind.strip_prefix("nampack:") else {
            continue;
        };
        if let Some(s) = patch.scene(current_scene) {
            let v = s
                .nodes
                .get(&n.id)
                .and_then(|sn| sn.params.get("variant"))
                .copied()
                .unwrap_or(0.0)
                .round()
                .max(0.0) as usize;
            let entry = current_keys.entry(pack_id.to_string()).or_default();
            if !entry.contains(&v) {
                entry.push(v);
                *per_pack_count.entry(pack_id.to_string()).or_insert(0) += 1;
            }
        }
    }
    for n in &patch.nodes {
        let Some(pack_id) = n.kind.strip_prefix("nampack:") else {
            continue;
        };
        for s in &patch.scenes {
            if s.id == current_scene {
                continue;
            }
            let v = s
                .nodes
                .get(&n.id)
                .and_then(|sn| sn.params.get("variant"))
                .copied()
                .unwrap_or(0.0)
                .round()
                .max(0.0) as usize;
            if current_keys
                .get(pack_id)
                .is_some_and(|list| list.contains(&v))
            {
                continue;
            }
            let key = (pack_id.to_string(), v);
            if out.contains(&key) {
                continue;
            }
            let count = per_pack_count.entry(pack_id.to_string()).or_insert(0);
            if *count >= MAX_CACHE_MODELS {
                continue;
            }
            *count += 1;
            out.push(key);
        }
    }
    out
}

/// シーン切替で待ちが発生しないよう、ロックの外（専用スレッド）で NAM パックのバリアントを先読みする。
/// 新しい切替が走って世代番号が変わっていたら途中でやめる
pub(super) fn preload_nam_variants(
    res: &Resources,
    targets: &[(String, usize)],
    max_block: usize,
    preload_gen: &AtomicU64,
    my_gen: u64,
) {
    for (pack_id, variant) in targets {
        if preload_gen.load(Ordering::Relaxed) != my_gen {
            return;
        }
        if let Some(pack) = res.nam_packs.iter().find(|p| p.id == *pack_id)
            && let Err(e) = pack.load_variant(*variant, max_block)
        {
            tracing::warn!("NAM パック {pack_id} のバリアント {variant} の先読みに失敗: {e:#}");
        }
    }
}

/// 走っている Rig があれば命令を送る（無ければ、次に Rig を作るときに今の配線で作る）
pub(super) fn send(g: &mut Inner, c: Cmd) -> Result<()> {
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

    fn test_resources() -> (Arc<Resources>, Arc<Vec<Arc<Sample>>>) {
        let res = Arc::new(Resources {
            nams: vec![],
            irs: vec![],
            nam_packs: vec![],
        });
        let samples = Arc::new(vec![Arc::new(Sample {
            name: "s".into(),
            path: PathBuf::from("s"),
            frames: vec![0.0; 128],
            source_rate: 48000,
            source_channels: 1,
        })]);
        (res, samples)
    }

    #[test]
    fn save_writes_atomically_and_reloads() {
        let dir = std::env::temp_dir().join(format!("vertfx-store-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = crate::storage::library_path(&dir);
        let (res, samples) = test_resources();

        let store = GraphStore::load(Some(&path), res.clone(), samples.clone(), 512).unwrap();
        store.add_node("ts808", 100.0, 200.0).unwrap();
        assert!(path.exists());
        assert!(
            std::fs::read_dir(&dir)
                .unwrap()
                .filter_map(Result::ok)
                .all(|e| !e.file_name().to_string_lossy().ends_with(".tmp"))
        );

        let reloaded = GraphStore::load(Some(&path), res, samples, 512).unwrap();
        assert_eq!(reloaded.view()["nodes"].as_array().unwrap().len(), 3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_library_fails_load() {
        let dir = std::env::temp_dir().join(format!("vertfx-store-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = crate::storage::library_path(&dir);
        std::fs::write(&path, "{broken json").unwrap();
        let (res, samples) = test_resources();

        assert!(GraphStore::load(Some(&path), res, samples, 512).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn autosave_failure_notifies_once_retries_and_clears_on_recovery() {
        let dir = std::env::temp_dir().join(format!("vertfx-store-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = crate::storage::library_path(&dir);
        let (res, samples) = test_resources();

        let store = GraphStore::load(Some(&path), res.clone(), samples.clone(), 512).unwrap();
        // library.json の場所にディレクトリを置いて rename を失敗させる
        std::fs::create_dir_all(&path).unwrap();

        store.mark_dirty();
        store.save_if_dirty();

        // 1 回目の失敗で通知フラグが立つ
        let err1 = store.take_save_error_changed().expect("失敗通知が出るべき");
        assert!(err1.is_some());
        assert!(store.save_error().is_some());
        // dirty が戻っているので再試行される
        assert!(store.dirty.load(Ordering::Relaxed));

        // 2 回目の同じ失敗では通知を繰り返さない
        store.save_if_dirty();
        assert!(store.take_save_error_changed().is_none());
        assert!(store.dirty.load(Ordering::Relaxed));

        // 障害を取り除くと次の save_if_dirty で自動再試行して成功し、エラーが消える
        std::fs::remove_dir(&path).unwrap();
        store.save_if_dirty();
        assert!(!store.dirty.load(Ordering::Relaxed));
        assert_eq!(store.take_save_error_changed(), Some(None));
        assert!(store.save_error().is_none());
        assert!(path.is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn weight_override_above_base_survives_patch_and_size_round_trip() {
        use crate::control::LiveOp;
        use crate::realtime::rig::weights::{CONFIRM_WINDOWS, MIN_SAMPLES};

        let (res, samples) = test_resources();
        let store = GraphStore::load(None, res, samples, 512).unwrap();
        store.set_weight_block_size(32);
        let stats = store.stats_for("delay", 2);

        // 表（2）を超える 50% を CONFIRM_WINDOWS 区間記録すると実際に上書きされる
        for _ in 0..CONFIRM_WINDOWS {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.50, 32, 0.2);
            }
            store.poll_weights();
        }
        let st = store.weight_status("delay").unwrap();
        assert!(st.overridden);
        assert_eq!(st.effective, 50);

        // 別パッチへ切り替えても覚えた値（50）が引き継がれる
        store
            .live_op(LiveOp::PatchAdd {
                name: "P2".into(),
                from: None,
                setlist: None,
            })
            .unwrap();
        let patch2 = store.live_view()["patches"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "P2")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        store.live_op(LiveOp::GotoPatch { patch: patch2 }).unwrap();
        assert_eq!(store.stats_for("delay", 2).weight(), 50);

        // 別サイズ（64）や時計用（480）・機器なし（0）を挟んで 32 に戻っても維持される
        store.set_weight_block_size(64);
        assert!(!store.weight_status("delay").unwrap().overridden);
        store.set_weight_block_size(480);
        store.set_weight_block_size(0);
        store.set_weight_block_size(32);
        let back = store.weight_status("delay").unwrap();
        assert!(back.overridden);
        assert_eq!(back.effective, 50);
    }
}
