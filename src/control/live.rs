//! パッチ・シーン・セットリスト・スイッチの操作（制御スレッドで動く）。
//!
//! 同じパッチの中のシーンの切り替えは、つまみと ON / OFF の原子変数を書き換える（NAM パックの
//! モデルが変わるときはキャッシュ済みのバリアントを `Cmd::SwapDsp` で差し替える）ことで行う。
//! パッチの切り替えは、新しい部品を先に作ってから、配線の変更と同じ短い絞りで差し替える。

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::Ordering;
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use vertfx_dsp::circuits::dm2::delay_and_clock;

use super::demo;
use super::foot::Registered;
use super::library::{
    Action, COLORS, FootAction, Nav, Patch, Position, Press, Scene, Setlist, Switch, Trigger,
    default_looper_action_for_index, default_looper_assign, has_scene_power,
};
use super::model::{BROWSER, INPUT, LOOPER, NodeDesc, OUTPUT, SWITCHER, WAV};
use super::store::{GraphStore, Inner, Live, collect_other_scene_variants, make_shared, send};
use crate::nodes::NAM_PACK_VARIANT_IDX;
use crate::realtime::looper::{LooperAction, LooperCmd};
use crate::realtime::rig::weights::{LoadStats, nam_pack_weight_key, nam_profile_weight};
use crate::realtime::rig::{Cmd, Slot};

type PreparedSwap = (
    String,
    Box<dyn crate::nodes::NodeDsp>,
    usize,
    Arc<LoadStats>,
);

/// 音量ブーストの量
const BOOST_DB: f32 = 3.0;
/// タップテンポの間隔の上限（ディレイの時間の上限と同じ）
const MAX_BEAT: Duration = Duration::from_secs(2);
/// 平均を取る間隔の数
const BEATS: usize = 4;
/// 足すスイッチが踏まれるのを待つ時間
const LEARN_WAIT: Duration = Duration::from_secs(30);
/// 名前の長さの上限（文字）
const MAX_NAME: usize = 40;

/// 画面からの操作（WebSocket の `{ t: "live", op: { op: … } }`）
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum LiveOp {
    /// パッチを開く。パッチは複数のセットリストに入りうるので、セットリストは閉じる
    GotoPatch {
        patch: String,
    },
    GotoScene {
        scene: String,
    },
    /// セットリストの at 番目（0 始まり）のパッチを開く
    GotoSetlist {
        setlist: String,
        #[serde(default)]
        at: usize,
    },
    /// from があれば複製、無ければ今の入出力だけを置いた空のパッチを作る。
    /// setlist があれば、そのセットリストの最後に足す。作成中は演奏位置を変えない
    PatchAdd {
        name: String,
        #[serde(default)]
        from: Option<String>,
        #[serde(default)]
        setlist: Option<String>,
    },
    PatchRename {
        id: String,
        name: String,
    },
    /// 今のパッチの下書きを保存する。patch は画面で開いていたパッチで、今のパッチと違えば何もせずエラーにする
    PatchSave {
        patch: String,
    },
    /// セットリストで使っているパッチは、with_setlists が true のときだけ消す（セットリストからも外す）
    PatchRemove {
        id: String,
        #[serde(default)]
        with_setlists: bool,
    },
    /// 今のシーン（他のパッチなら最後のシーン）の複製を足す
    SceneAdd {
        patch: String,
    },
    SceneUpdate {
        id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        color: Option<String>,
    },
    SceneMove {
        id: String,
        to: usize,
    },
    SceneRemove {
        id: String,
    },
    /// 機材の今の設定（つまみ・ON / OFF・ループ）を、今のパッチの全部のシーンに反映する
    SceneSpread {
        node: String,
    },
    SetlistAdd {
        name: String,
    },
    SetlistRename {
        id: String,
        name: String,
    },
    SetlistRemove {
        id: String,
    },
    /// セットリストの最後にパッチを足す
    SetlistPush {
        id: String,
        patch: String,
    },
    SetlistMove {
        id: String,
        from: usize,
        to: usize,
    },
    /// セットリストの at 番目を外す（パッチそのものは残す）
    SetlistDrop {
        id: String,
        at: usize,
    },
    /// patch があればそのパッチだけの割り当て。その action を省くと「全パッチ共通」に戻す。
    /// looper が true なら「ルーパー中」の割り当てを編集する
    SwitchAssign {
        id: String,
        press: Press,
        #[serde(default)]
        action: Option<FootAction>,
        #[serde(default)]
        patch: Option<String>,
        #[serde(default)]
        looper: bool,
    },
    /// 「ルーパー中」の割り当てを初期値に戻す（patch があればそのパッチの上書きを消す）
    LooperReset {
        #[serde(default)]
        patch: Option<String>,
    },
    /// ルーパーモードに入る・抜ける
    LooperMode {
        on: bool,
    },
    /// 画面からルーパー操作を直接実行する
    LooperAction {
        action: FootAction,
    },
    SwitchRemove {
        id: String,
    },
    /// 次に踏まれた番号を、スイッチとして覚える
    Learn {
        on: bool,
    },
    /// 見本のパッチとセットリストを足す（開発者設定）。もう入っていればエラーにする
    SampleAdd,
    /// 見本のパッチとセットリストを消す。今のパッチが見本なら、自分のパッチへ移る
    SampleRemove,
    /// チューナーを開閉する（保存しない）
    Tuner {
        open: bool,
    },
}

/// 短押しで行ったことの取り消し方。fresh は、その操作で下書きが始まったこと（取り消すと下書きも消す）
#[derive(Clone, Debug)]
pub enum Undo {
    /// 元の位置。別のパッチへ移って下書きを捨てたなら、その下書きも持つ（戻るときに戻す）
    Nav(Nav, Option<Box<HeldDraft>>),
    Power {
        node: String,
        bypass: bool,
        fresh: bool,
    },
    Param {
        node: String,
        param: String,
        v: f64,
        fresh: bool,
    },
    Boost(f32),
    Tap {
        beats: Vec<Instant>,
        params: Vec<(String, &'static str, f64)>,
        fresh: bool,
    },
    LooperMode(bool),
    /// 短押しのルーパー操作を取り消すためのトークン
    LooperShort {
        token: u64,
    },
    /// 短押しの「ルーパーを抜ける」を取り消すためのモードと録音終了トークン
    LooperExit {
        prev_mode: bool,
        token: Option<u64>,
    },
    /// 変更前のチューナー開閉状態
    Tuner(bool),
}

/// 別のパッチへ移るときに捨てた下書き（作業中の姿と保存した姿）
#[derive(Clone, Debug)]
pub struct HeldDraft {
    work: Patch,
    saved: Patch,
}

/// パッチを替えるときの、下書きの扱いと WAV の鳴らし方
enum How {
    /// 別のパッチへ移る。今のパッチの下書きは捨てる
    Move,
    /// 短押しで移ったのを取り消して戻る。そのとき捨てた下書きを戻す
    Restore(Box<HeldDraft>),
}

/// スイッチを覚えようとした結果
#[derive(Debug, PartialEq)]
pub enum Learned {
    /// 待っていない
    Idle,
    Added,
    /// もう登録してある
    Known(String),
}

impl GraphStore {
    pub fn live_op(&self, op: LiveOp) -> Result<()> {
        let _ops = self.ops.lock().unwrap();
        match op {
            LiveOp::GotoPatch { patch } => {
                let pos = self.inner().lib.open_patch(&patch);
                let pos = pos.ok_or_else(|| anyhow!("指定したパッチが見つかりません: {patch}"))?;
                self.go(Nav::at(pos))?;
            }
            LiveOp::GotoScene { scene } => {
                let mut nav = self.inner().nav.clone();
                if !self.inner().lib.goto_scene(&mut nav, &scene) {
                    bail!("指定したシーンが見つかりません: {scene}");
                }
                self.go(nav)?;
            }
            LiveOp::GotoSetlist { setlist, at } => {
                let pos = self.inner().lib.setlist_at(&setlist, at);
                let pos = pos.ok_or_else(|| {
                    anyhow!("セットリストか、その場所が見つかりません: {setlist} の {at}")
                })?;
                self.go(Nav::at(pos))?;
            }
            LiveOp::PatchAdd {
                name,
                from,
                setlist,
            } => {
                if let Some(l) = &setlist
                    && self.inner().lib.setlist(l).is_none()
                {
                    bail!("セットリストが見つかりません（別の端末で削除された可能性があります）");
                }
                let id = self.add_patch(&name, from.as_deref())?;
                if let Some(l) = setlist {
                    let mut g = self.inner();
                    find(&mut g.lib.setlists, |x| x.id == l, "セットリスト")?
                        .patches
                        .push(id);
                }
            }
            LiveOp::PatchRemove { id, with_setlists } => self.remove_patch(&id, with_setlists)?,
            LiveOp::SampleAdd => self.add_samples()?,
            LiveOp::SampleRemove => self.remove_samples()?,
            LiveOp::PatchSave { patch } => {
                self.check_here(&patch)?;
                return self.save_patch();
            }
            LiveOp::SceneRemove { id } => {
                let mut g = self.inner();
                // 最後のシーンは消せない（下書きを始めずにエラーにする）
                let here = g.patch();
                if here.scene(&id).is_some() && here.scenes.len() > 1 {
                    self.begin_draft(&mut g);
                }
                drop(g);
                self.remove_scene(&id)?;
            }
            LiveOp::SceneSpread { node } => {
                let mut g = self.inner();
                if !g.patch().nodes.iter().any(|n| n.id == node) {
                    bail!("対象の機材が見つかりません: {node}");
                }
                self.begin_draft(&mut g);
                g.patch_mut().spread_node(&node);
            }
            LiveOp::Learn { on } => {
                self.inner().learn_until = on.then(|| Instant::now() + LEARN_WAIT);
                return Ok(());
            }
            LiveOp::LooperMode { on } => {
                let mut g = self.inner();
                if on && !g.patch().has_looper() {
                    bail!("このパッチにはルーパーがありません");
                }
                if !on
                    && g.looper_connected
                    && let Some((_, handle)) = g.looper.as_mut()
                    && !handle.send(LooperCmd::Action(LooperAction::FinishRec))
                {
                    bail!("ルーパーの処理が混み合っているため操作を反映できません");
                }
                g.looper_mode = on;
                return Ok(());
            }
            LiveOp::LooperAction { action } => {
                let _ = self.run_action_inner(&action, None, Instant::now(), false)?;
                return Ok(());
            }
            LiveOp::Tuner { open } => {
                self.set_tuner(open);
                return Ok(());
            }
            op => {
                let mut g = self.inner();
                let fresh = edits_current(&g, &op) && g.saved.is_none();
                if fresh {
                    self.begin_draft(&mut g);
                }
                if let Err(e) = edit(&mut g, op) {
                    // 確かめて断った操作では、下書きを始めない
                    if fresh {
                        self.cancel_draft(&mut g);
                    }
                    return Err(e);
                }
            }
        }
        self.save();
        Ok(())
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    fn first_scene_of(&self, patch: &str) -> Result<Nav> {
        let pos = self.inner().lib.first_scene(patch, None);
        let pos = pos.ok_or_else(|| anyhow!("指定したパッチが見つかりません: {patch}"))?;
        Ok(Nav::at(pos))
    }

    /// 画面で開いていたパッチが、今のパッチであることを確かめる（足元で移った直後の保存などを防ぐ）
    fn check_here(&self, patch: &str) -> Result<()> {
        if self.inner().nav.pos.patch != patch {
            bail!("別のパッチに移ったため、取りやめました");
        }
        Ok(())
    }

    /// 位置を移し、音に反映する（`ops` を取ってから呼ぶ）
    fn go(&self, nav: Nav) -> Result<()> {
        self.go_with(nav, None)
    }

    /// 位置を移す。restore があれば、行き先のパッチにその下書きを戻す（短押しの取り消し）
    fn go_with(&self, nav: Nav, restore: Option<Box<HeldDraft>>) -> Result<()> {
        let dsp_errors = self.go_with_inner(nav, restore)?;
        if !dsp_errors.is_empty() {
            bail!("{}", dsp_errors.join(" / "));
        }
        Ok(())
    }

    /// 位置を移し、パッチ切替後に読み込み失敗した NAM パックがあればその理由一覧を返す
    fn go_with_inner(&self, nav: Nav, restore: Option<Box<HeldDraft>>) -> Result<Vec<String>> {
        let res = self.resources();
        let same_pending_swaps = {
            let g = self.inner();
            if !reachable(&g, &nav.pos, restore.as_deref()) {
                bail!("存在しない場所へは移れません");
            }
            if g.nav.pos.patch == nav.pos.patch {
                let mut wants = Vec::new();
                if let Some(scene) = g.patch().scene(&nav.pos.scene) {
                    for n in &g.patch().nodes {
                        if let Some(pack_id) = n.kind.strip_prefix("nampack:") {
                            // パックが一覧に無い（破損・削除済み）場合は差し替え対象から外す
                            if !res.nam_packs.iter().any(|p| p.id == pack_id) {
                                continue;
                            }
                            let live = &g.live[&n.id];
                            if live.shared.len() <= NAM_PACK_VARIANT_IDX {
                                continue;
                            }
                            let target_v = scene
                                .nodes
                                .get(&n.id)
                                .and_then(|sn| sn.params.get("variant"))
                                .copied()
                                .unwrap_or(0.0)
                                .round()
                                .max(0.0) as usize;
                            let cur_v =
                                live.shared.get(NAM_PACK_VARIANT_IDX).round().max(0.0) as usize;
                            if target_v != cur_v {
                                wants.push((n.id.clone(), pack_id.to_string(), target_v, true));
                            } else if live.dsp_error.is_some() {
                                // 番号が変わらない機材の再読み込み失敗は他の操作を止めない
                                wants.push((n.id.clone(), pack_id.to_string(), target_v, false));
                            }
                        }
                    }
                }
                Some(wants)
            } else {
                None
            }
        };
        let mut prepared_swaps = Vec::new();
        let mut swap_errors = Vec::new();
        let mut patch_dsp_errors = Vec::new();
        if let Some(wants) = same_pending_swaps {
            for (node_id, pack_id, variant, required) in wants {
                match res.create_nam_pack_with_profile(&pack_id, variant, self.max_block) {
                    Ok((dsp, profile)) => {
                        let file = res
                            .nam_pack_variant_file(&pack_id, variant)
                            .expect("読み込みに成功した NAM パックバリアントのファイル名がある");
                        let key = nam_pack_weight_key(&pack_id, file);
                        let w = nam_profile_weight(profile).weight;
                        let stats = self.stats_for(&key, w);
                        prepared_swaps.push((node_id, dsp, w, stats));
                    }
                    Err(e) => {
                        let msg = format!(
                            "シーン切替で NAM パック {pack_id} のモデルを読み込めませんでした: {e:#}"
                        );
                        tracing::warn!("{msg}");
                        if required {
                            swap_errors.push(msg);
                        }
                    }
                }
            }
            // 読み込みに失敗したら位置も音も移さず、行き先シーンの保存済み選択を守る
            if !swap_errors.is_empty() {
                bail!("{}", swap_errors.join(" / "));
            }
            let mut g = self.inner();
            self.apply_scene(&mut g, &res, &nav.pos.scene, prepared_swaps);
            g.nav = nav;
        } else {
            let how = match restore {
                Some(d) if d.work.id == nav.pos.patch => How::Restore(d),
                _ => How::Move,
            };
            patch_dsp_errors = self.switch_patch(nav, how)?;
        }
        self.mark_dirty();
        Ok(patch_dsp_errors)
    }

    /// シーンの値を、機材の一覧と走っている音に写す
    fn apply_scene(
        &self,
        g: &mut Inner,
        res: &crate::nodes::Resources,
        scene: &str,
        swaps: Vec<PreparedSwap>,
    ) {
        g.patch_mut().load_scene(scene);
        for n in &g.patch().nodes {
            let shared = &g.live[&n.id].shared;
            for (i, spec) in res.params_of(&n.kind).unwrap_or(&[]).iter().enumerate() {
                if i < shared.len()
                    && let Some(v) = n.params.get(spec.id)
                {
                    shared.set(i, *v);
                }
            }
            if has_scene_power(&n.kind) {
                shared.bypass.store(n.bypass, Ordering::Relaxed);
            }
        }
        for (node_id, dsp, base_weight, stats) in swaps {
            if let Some(live) = g.live.get_mut(&node_id) {
                let slot = live.slot;
                live.dsp_error = None;
                if let Err(e) = send(g, Cmd::SwapDsp(slot, dsp, base_weight, Some(stats))) {
                    tracing::warn!("シーン切替での DSP 差し替えに失敗: {e:#}");
                }
            }
        }
    }

    /// 別のパッチへ替える。部品を作る間は前のパッチが鳴り続ける。
    /// 今のパッチの保存していない変更は捨てる。行き先のシーンが無ければ最初のシーンにする。
    /// 行き先は写しで用意し、部品ができてから同じロックの中で差し替える（その間のメーターの読み出しや
    /// つまみの操作が、鳴っている部品と食い違う一覧を見ないように）。
    /// 他シーンの NAM パックバリアントは切替後に裏で先読みする。
    /// 返り値は切替先で読み込みに失敗した NAM パックのエラー一覧（パッチ自体は開いたままにする）
    fn switch_patch(&self, mut nav: Nav, how: How) -> Result<Vec<String>> {
        let (target, restore, nodes, epoch) = {
            let g = self.inner();
            // WAV の入力は、鳴っていれば替えた先でも鳴らす
            let playing: HashMap<String, u64> = g
                .patch()
                .nodes
                .iter()
                .filter(|n| n.kind == INPUT && n.port == WAV && !n.bypass)
                .map(|n| {
                    let wav = &g.live[&n.id].shared.wav;
                    (n.sample.clone(), wav.position.load(Ordering::Relaxed))
                })
                .collect();
            let (mut p, restore) = match how {
                How::Restore(d) => (d.work, Some(d.saved)),
                How::Move => {
                    let p = g.lib.patch(&nav.pos.patch).expect("確かめてある");
                    (p.clone(), None)
                }
            };
            if p.scene(&nav.pos.scene).is_none() {
                nav.pos.scene.clone_from(&p.scenes[0].id);
            }
            p.load_scene(&nav.pos.scene);
            let mut nodes: Vec<(NodeDesc, Option<u64>)> = Vec::new();
            for n in &mut p.nodes {
                let is_wav = n.kind == INPUT && n.port == WAV;
                if is_wav {
                    n.bypass = playing.is_empty();
                }
                let pos = playing.get(&n.sample).copied().filter(|_| is_wav);
                nodes.push((n.clone(), pos));
            }
            (p, restore, nodes, g.epoch + 1)
        };

        let mut parts: Vec<(String, Live, Box<Slot>)> = Vec::new();
        let mut taps = Vec::new();
        let mut dsp_errors = Vec::new();
        let res = self.resources();
        let preload_targets = collect_other_scene_variants(&target, &nav.pos.scene);
        let mut new_looper = None;
        for (n, wav_pos) in nodes {
            let shared = Arc::new(make_shared(&res, &self.samples, &n));
            if let Some(pos) = wav_pos {
                shared.wav.seek.store(pos as i64, Ordering::Relaxed);
                shared.wav.position.store(pos, Ordering::Relaxed);
            }
            let (slot, tap, lp, dsp_error) = self.make_slot(&n.kind, &n.id, shared.clone(), epoch);
            if let Some(err) = &dsp_error {
                dsp_errors.push(err.clone());
            }
            parts.push((
                n.id.clone(),
                Live {
                    slot: 0,
                    shared,
                    dsp_error,
                },
                slot,
            ));
            taps.extend(tap);
            if let Some(h) = lp {
                new_looper = Some((n.id, h));
            }
        }

        let mut g = self.inner();
        // 今のパッチ（nav はまだ前の位置）を保存した姿に戻してから、行き先を差し替える
        g.drop_draft();
        let slot = g.lib.patch_mut(&target.id).expect("確かめてある");
        *slot = target;
        g.saved = restore;
        let old: Vec<u16> = g.live.drain().map(|(_, l)| l.slot).collect();
        let mut installs = Vec::with_capacity(parts.len());
        for (id, mut live, slot) in parts {
            live.slot = g.free.pop().expect("新旧 2 パッチ分の場所がある");
            installs.push(Cmd::Install(live.slot, slot));
            g.live.insert(id, live);
        }
        g.nav = nav;
        g.epoch = epoch;
        g.beats.clear();
        g.looper = new_looper;
        if !g.patch().has_looper() {
            g.looper_mode = false;
        }
        let topo_val = g.topo();
        g.sync_looper_connected(&topo_val);
        let topo = Cmd::Topo(Box::new(topo_val));
        g.free.extend(&old);
        {
            let mut cur = self.taps.lock().unwrap();
            let now = Instant::now();
            cur.retain(|t| t.retired.is_none());
            cur.iter_mut().for_each(|t| t.retired = Some(now));
            cur.extend(taps);
        }
        for c in installs
            .into_iter()
            .chain([topo])
            .chain(old.into_iter().map(Cmd::Remove))
        {
            send(&mut g, c)?;
        }
        drop(g);
        self.spawn_preload_nam_variants(res, preload_targets);
        Ok(dsp_errors)
    }

    fn add_patch(&self, name: &str, from: Option<&str>) -> Result<String> {
        let name = clean_name(name)?;
        let mut g = self.inner();
        let mut p = match from {
            // 下書きのあるパッチは、保存した姿を複製する
            Some(id) if id == g.nav.pos.patch && g.saved.is_some() => {
                g.saved.clone().expect("確かめてある")
            }
            Some(id) => {
                let p = g.lib.patch(id);
                p.ok_or_else(|| anyhow!("指定したパッチが見つかりません: {id}"))?
                    .clone()
            }
            None => {
                // 入出力の選び方は、今のパッチから引き継ぐ
                let mut p = g.patch().clone();
                let mut seen = [false; 2];
                p.nodes.retain(|n| match n.kind.as_str() {
                    INPUT => !std::mem::replace(&mut seen[0], true),
                    OUTPUT => !std::mem::replace(&mut seen[1], true),
                    _ => false,
                });
                p.cables.clear();
                p.assigns.clear();
                p.scenes.truncate(1);
                p.scenes[0].name = "シーン 1".into();
                p.scenes[0].color = COLORS[0].into();
                let ids: Vec<String> = p.nodes.iter().map(|n| n.id.clone()).collect();
                p.scenes[0].nodes.retain(|id, _| ids.contains(id));
                p
            }
        };
        renumber(&mut p, |prefix| g.lib.new_id(prefix));
        p.name = name;
        // 見本から作ったものは自分のパッチにする（「見本を消す」で消さない）
        p.sample = false;
        let id = p.id.clone();
        g.lib.patches.push(p);
        Ok(id)
    }

    /// 下書きを保存する。ファイルに書けなければ下書きのまま残してエラーにする
    fn save_patch(&self) -> Result<()> {
        let saved = self.inner().saved.take();
        let Some(saved) = saved else {
            return Ok(());
        };
        if let Err(e) = self.try_save() {
            self.inner().saved = Some(saved);
            return Err(e.context("保存できませんでした"));
        }
        Ok(())
    }

    /// 見本（`demo::library` のパッチとセットリスト）を、新しい id で足す。演奏位置は変えない
    fn add_samples(&self) -> Result<()> {
        let mut g = self.inner();
        if g.lib.has_samples() {
            bail!("見本はもう入っています");
        }
        let demo = demo::library();
        let mut ids: HashMap<String, String> = HashMap::new();
        for mut p in demo.patches {
            let old = p.id.clone();
            renumber(&mut p, |prefix| g.lib.new_id(prefix));
            p.sample = true;
            ids.insert(old, p.id.clone());
            g.lib.patches.push(p);
        }
        for mut l in demo.setlists {
            l.id = g.lib.new_id("l");
            l.patches = l
                .patches
                .iter()
                .filter_map(|p| ids.get(p).cloned())
                .collect();
            l.sample = true;
            g.lib.setlists.push(l);
        }
        Ok(())
    }

    /// 見本を消す。今のパッチが見本なら自分のパッチ（無ければ空のパッチを作る）へ移り、
    /// 見本のセットリストを開いていれば閉じる。自分のセットリストからは見本のパッチを外す
    fn remove_samples(&self) -> Result<()> {
        let (here_sample, list_sample, own) = {
            let g = self.inner();
            if !g.lib.has_samples() {
                bail!("見本は入っていません");
            }
            let pos = &g.nav.pos;
            let here = g.lib.patch(&pos.patch).is_some_and(|p| p.sample);
            let list = pos.setlist.as_deref().and_then(|l| g.lib.setlist(l));
            let own = g
                .lib
                .patches
                .iter()
                .find(|p| !p.sample)
                .map(|p| p.id.clone());
            (here, list.is_some_and(|l| l.sample), own)
        };
        let mut dsp_errors = Vec::new();
        if here_sample {
            let next = match own {
                Some(id) => id,
                None => self.add_patch("パッチ 1", None)?,
            };
            dsp_errors = self.go_with_inner(self.first_scene_of(&next)?, None)?;
        } else if list_sample {
            let mut pos = self.inner().nav.pos.clone();
            pos.setlist = None;
            pos.at = 0;
            dsp_errors = self.go_with_inner(Nav::at(pos), None)?;
        }
        let mut g = self.inner();
        let samples: Vec<String> = g
            .lib
            .patches
            .iter()
            .filter(|p| p.sample)
            .map(|p| p.id.clone())
            .collect();
        g.lib.patches.retain(|p| !p.sample);
        g.lib.setlists.retain(|l| !l.sample);
        let mut pos = g.nav.pos.clone();
        for l in &mut g.lib.setlists {
            if pos.setlist.as_ref() == Some(&l.id) {
                // 外した分だけ、今の場所を前へ詰める
                pos.at -= l
                    .patches
                    .iter()
                    .take(pos.at)
                    .filter(|p| samples.contains(p))
                    .count();
            }
            l.patches.retain(|p| !samples.contains(p));
        }
        g.nav = Nav::at(pos);
        if !dsp_errors.is_empty() {
            bail!("{}", dsp_errors.join(" / "));
        }
        Ok(())
    }

    fn remove_patch(&self, id: &str, with_setlists: bool) -> Result<()> {
        let next = {
            let g = self.inner();
            let i = g.lib.patches.iter().position(|p| p.id == id);
            let i = i.ok_or_else(|| anyhow!("指定したパッチが見つかりません: {id}"))?;
            if g.lib.patches.len() == 1 {
                bail!("最後のパッチは削除できません");
            }
            let used: Vec<&str> = g
                .lib
                .setlists
                .iter()
                .filter(|l| l.patches.iter().any(|p| p == id))
                .map(|l| l.name.as_str())
                .collect();
            if !with_setlists && !used.is_empty() {
                bail!("セットリストで使っているパッチです: {}", used.join("、"));
            }
            (g.nav.pos.patch == id).then(|| {
                let near = if i == 0 { 1 } else { i - 1 };
                g.lib.patches[near].id.clone()
            })
        };
        let dsp_errors = if let Some(next) = next {
            // 消すパッチの下書きを捨てたとは知らせない。切替先でモデルが壊れていても削除自体は完了させる
            self.go_with_inner(self.first_scene_of(&next)?, None)?
        } else {
            Vec::new()
        };
        let mut g = self.inner();
        g.lib.patches.retain(|p| p.id != id);
        let mut pos = g.nav.pos.clone();
        for l in &mut g.lib.setlists {
            if pos.setlist.as_ref() == Some(&l.id) {
                // 外した分だけ、今の場所を前へ詰める
                pos.at -= l.patches.iter().take(pos.at).filter(|p| *p == id).count();
            }
            l.patches.retain(|p| p != id);
        }
        g.nav = Nav::at(pos);
        if !dsp_errors.is_empty() {
            bail!("{}", dsp_errors.join(" / "));
        }
        Ok(())
    }

    fn remove_scene(&self, id: &str) -> Result<()> {
        let (patch, move_to) = {
            let g = self.inner();
            let p = g.lib.patch_of_scene(id);
            let p = p.ok_or_else(|| anyhow!("指定したシーンが見つかりません: {id}"))?;
            if p.scenes.len() == 1 {
                bail!("最後のシーンは削除できません");
            }
            let i = p.scenes.iter().position(|s| s.id == id).expect("ある");
            let near = p.scenes[if i == 0 { 1 } else { i - 1 }].id.clone();
            let patch = p.id.clone();
            let move_to = (g.nav.pos.scene == id).then(|| {
                let mut pos = g.nav.pos.clone();
                pos.scene = near;
                Nav::at(pos)
            });
            (patch, move_to)
        };
        // 削除対象が今のシーンなら先に移り先へ切り替える。モデル読み込みに失敗しても位置が宙に浮かない
        if let Some(nav) = move_to {
            self.go(nav)?;
        }
        let mut g = self.inner();
        let p = g.lib.patch_mut(&patch).expect("ある");
        p.scenes.retain(|s| s.id != id);
        p.drop_assigns(|a| matches!(a, FootAction::Scene { scene } if scene == id));
        Ok(())
    }

    /// 短押しを実行する（ルーパー操作は取り消し可能な `BeginShort` で送る）
    pub fn run_short_action(&self, action: &FootAction, at: Instant) -> Result<Option<Undo>> {
        let _ops = self.ops.lock().unwrap();
        self.run_action_inner(action, None, at, true)
    }

    /// スイッチに割り当てた機能を行う。先に undo（短押しの結果）を取り消す。
    /// 返すものは、今行ったことの取り消し方（何も変わらなければ None）
    pub fn run_action(
        &self,
        action: &FootAction,
        undo: Option<Undo>,
        at: Instant,
    ) -> Result<Option<Undo>> {
        let _ops = self.ops.lock().unwrap();
        self.run_action_inner(action, undo, at, false)
    }

    fn run_action_inner(
        &self,
        action: &FootAction,
        undo: Option<Undo>,
        at: Instant,
        is_short: bool,
    ) -> Result<Option<Undo>> {
        // 短押しのルーパー操作（ルーパーを抜けるを含む）を別のルーパー操作へ置き換えるときは
        // 1 つの命令として送り、最初の録音の確定位置や Overdub への継ぎ目なし切替を音声スレッドで扱う
        let short_exit_mode = match &undo {
            Some(Undo::LooperExit { prev_mode, .. }) => Some(*prev_mode),
            _ => None,
        };
        let short_token = match &undo {
            Some(Undo::LooperShort { token }) => Some(*token),
            Some(Undo::LooperExit {
                token: Some(token), ..
            }) => Some(*token),
            _ => None,
        };
        if let Some(token) = short_token {
            if let Some(la) = foot_to_looper_action(action) {
                self.send_looper(LooperCmd::ReplaceShort { token, action: la })?;
                if let Some(prev_mode) = short_exit_mode {
                    self.inner().looper_mode = prev_mode;
                }
                self.mark_dirty();
                return Ok(None);
            }
            if *action == FootAction::LooperExit {
                let mut g = self.inner();
                let prev = short_exit_mode.unwrap_or(g.looper_mode);
                if g.looper_connected
                    && let Some((_, handle)) = g.looper.as_mut()
                    && !handle.send(LooperCmd::ReplaceShort {
                        token,
                        action: LooperAction::FinishRec,
                    })
                {
                    bail!("ルーパーの処理が混み合っているため操作を反映できません");
                }
                g.looper_mode = false;
                return Ok(Some(Undo::LooperExit {
                    prev_mode: prev,
                    token: None,
                }));
            }
        }

        let mut nav = self.inner().nav.clone();
        let mut back = None;
        match undo {
            // 位置は、行き先が決まってから 1 回だけ音に反映する
            Some(Undo::Nav(n, held)) if reachable(&self.inner(), &n.pos, held.as_deref()) => {
                nav = n;
                back = held;
            }
            Some(u) => self.revert(u),
            None => {}
        }
        let before = nav.clone();
        let mut done = None;
        let moved = {
            let g = self.inner();
            let lib = &g.lib;
            match action {
                FootAction::PrevScene => lib.step_scene(&mut nav, false),
                FootAction::NextScene => lib.step_scene(&mut nav, true),
                FootAction::PrevPatch => lib.step_patch(&mut nav, false),
                FootAction::NextPatch => lib.step_patch(&mut nav, true),
                FootAction::Scene { scene } => lib.goto_scene(&mut nav, scene),
                _ => false,
            }
        };
        // 別のパッチへ移ると下書きは捨てられるので、取り消して戻れるように持っておく
        let held = {
            let g = self.inner();
            g.saved
                .clone()
                .filter(|_| nav.pos.patch != g.nav.pos.patch)
                .map(|saved| {
                    Box::new(HeldDraft {
                        work: g.patch().clone(),
                        saved,
                    })
                })
        };
        if nav != self.inner().nav {
            self.go_with(nav, back)?;
        }
        if moved {
            done = Some(Undo::Nav(before, held));
        }
        if let Some(la) = foot_to_looper_action(action) {
            if is_short {
                let token = {
                    let mut g = self.inner();
                    g.next_short_token += 1;
                    g.next_short_token
                };
                self.send_looper(LooperCmd::BeginShort { token, action: la })?;
                done = Some(Undo::LooperShort { token });
            } else {
                self.send_looper(LooperCmd::Action(la))?;
            }
            self.mark_dirty();
            return Ok(done);
        }
        match action {
            FootAction::Node { node, param } => done = Some(self.toggle_node(node, param)?),
            FootAction::Boost => {
                let old = self.boost.load();
                let on = 10f32.powf(BOOST_DB / 20.0);
                self.boost.store(if old > 1.0 { 1.0 } else { on });
                done = Some(Undo::Boost(old));
            }
            FootAction::Tap => done = Some(self.tap(at)),
            FootAction::Tuner => {
                let was_open = self.tuner_open();
                self.set_tuner(!was_open);
                done = Some(Undo::Tuner(was_open));
            }
            FootAction::Looper => {
                let mut g = self.inner();
                if !g.patch().has_looper() {
                    bail!("このパッチにはルーパーがありません");
                }
                let prev = g.looper_mode;
                g.looper_mode = true;
                done = Some(Undo::LooperMode(prev));
            }
            FootAction::LooperExit => {
                let mut g = self.inner();
                let prev = g.looper_mode;
                let token = if g.looper_connected && g.looper.is_some() {
                    if is_short {
                        g.next_short_token += 1;
                        let tok = g.next_short_token;
                        let (_, handle) = g.looper.as_mut().expect("確認済み");
                        if !handle.send(LooperCmd::BeginShort {
                            token: tok,
                            action: LooperAction::FinishRec,
                        }) {
                            bail!("ルーパーの処理が混み合っているため操作を反映できません");
                        }
                        Some(tok)
                    } else {
                        let (_, handle) = g.looper.as_mut().expect("確認済み");
                        if !handle.send(LooperCmd::Action(LooperAction::FinishRec)) {
                            bail!("ルーパーの処理が混み合っているため操作を反映できません");
                        }
                        None
                    }
                } else {
                    None
                };
                g.looper_mode = false;
                done = Some(Undo::LooperExit {
                    prev_mode: prev,
                    token,
                });
            }
            _ => {}
        }
        self.mark_dirty();
        Ok(done)
    }

    fn send_looper(&self, cmd: LooperCmd) -> Result<()> {
        let mut g = self.inner();
        if g.looper.is_none() {
            bail!("このパッチにはルーパーがありません");
        }
        if !g.looper_connected {
            bail!("ルーパーが出力までつながっていないため操作できません");
        }
        let (_, handle) = g.looper.as_mut().expect("確認済み");
        if !handle.send(cmd) {
            bail!("ルーパーの処理が混み合っているため操作を反映できません");
        }
        Ok(())
    }

    fn revert(&self, undo: Undo) {
        let mut g = self.inner();
        let fresh = match undo {
            Undo::Nav(..) => false,
            Undo::Boost(v) => {
                self.boost.store(v);
                false
            }
            Undo::Tuner(open) => {
                self.set_tuner(open);
                false
            }
            Undo::Power {
                node,
                bypass,
                fresh,
            } => {
                set_power(&mut g, &node, bypass);
                fresh
            }
            Undo::Param {
                node,
                param,
                v,
                fresh,
            } => {
                self.write_param(&mut g, &node, &param, v);
                fresh
            }
            Undo::Tap {
                beats,
                params,
                fresh,
            } => {
                g.beats = beats;
                for (node, param, v) in params {
                    self.write_param(&mut g, &node, param, v);
                }
                fresh
            }
            Undo::LooperMode(prev) => {
                g.looper_mode = prev;
                false
            }
            Undo::LooperShort { token } => {
                if let Some((_, handle)) = g.looper.as_mut() {
                    handle.send(LooperCmd::RevertShort { token });
                }
                false
            }
            Undo::LooperExit { prev_mode, token } => {
                g.looper_mode = prev_mode;
                if let Some(tok) = token
                    && let Some((_, handle)) = g.looper.as_mut()
                {
                    handle.send(LooperCmd::RevertShort { token: tok });
                }
                false
            }
        };
        // 短押しで始まった下書きは、元に戻したので消す
        if fresh {
            g.saved = None;
        }
    }

    fn toggle_node(&self, id: &str, param: &str) -> Result<Undo> {
        let mut g = self.inner();
        let fresh = g.saved.is_none();
        let n = g.patch().nodes.iter().find(|n| n.id == id);
        let n = n.ok_or_else(|| anyhow!("割り当てた機材が今のパッチにありません"))?;
        if !param.is_empty() {
            if n.kind.starts_with("nampack:") && param == "variant" {
                bail!("モデルファイル（variant）はスイッチに割り当てられません");
            }
            let v = n.params.get(param).copied();
            let v = v.ok_or_else(|| anyhow!("{} にパラメータ {param} がありません", n.kind))?;
            self.write_param(&mut g, id, param, if v >= 0.5 { 0.0 } else { 1.0 });
            return Ok(Undo::Param {
                node: id.to_string(),
                param: param.to_string(),
                v,
                fresh,
            });
        }
        if n.kind == SWITCHER || n.kind == LOOPER || (n.kind == OUTPUT && n.port == BROWSER) {
            bail!("この機材は ON / OFF を切り替えられません");
        }
        let bypass = n.bypass;
        self.begin_draft(&mut g);
        set_power(&mut g, id, !bypass);
        Ok(Undo::Power {
            node: id.to_string(),
            bypass,
            fresh,
        })
    }

    /// 踏んだ間隔の平均を、今のパッチのディレイの時間にする
    fn tap(&self, at: Instant) -> Undo {
        let mut g = self.inner();
        let fresh = g.saved.is_none();
        let beats = g.beats.clone();
        if g.beats
            .last()
            .is_some_and(|last| at.saturating_duration_since(*last) > MAX_BEAT)
        {
            g.beats.clear();
        }
        g.beats.push(at);
        let extra = g.beats.len().saturating_sub(BEATS + 1);
        g.beats.drain(..extra);
        let mut params = Vec::new();
        if g.beats.len() >= 2 {
            let span = at.saturating_duration_since(g.beats[0]).as_secs_f64();
            let beat = span / (g.beats.len() - 1) as f64;
            for n in g.patch().nodes.clone() {
                let Some((param, v)) = delay_param(&n.kind, beat) else {
                    continue;
                };
                params.push((n.id.clone(), param, n.params[param]));
                self.write_param(&mut g, &n.id, param, v);
            }
        }
        Undo::Tap {
            beats,
            params,
            fresh: fresh && g.saved.is_some(),
        }
    }

    /// 今のシーンのつまみを書く（範囲に丸める）。無ければ何もしない
    fn write_param(&self, g: &mut Inner, id: &str, param: &str, v: f64) {
        let res = self.resources();
        let Some(n) = g.patch_mut().nodes.iter_mut().find(|n| n.id == id) else {
            return;
        };
        // `variant` は `Cmd::SwapDsp` が必要なため、この経路からは書き換えない
        if n.kind.starts_with("nampack:") && param == "variant" {
            tracing::warn!("write_param では nampack の variant を変更しない: {id}");
            return;
        }
        let specs = res.params_of(&n.kind).unwrap_or(&[]);
        let Some(i) = specs.iter().position(|s| s.id == param) else {
            return;
        };
        let v = res.clamp_param(&n.kind, &specs[i], v);
        self.begin_draft(g);
        let n = g
            .patch_mut()
            .nodes
            .iter_mut()
            .find(|n| n.id == id)
            .expect("ある");
        n.params.insert(param.to_string(), v);
        g.live[id].shared.set(i, v);
        g.record(id);
    }

    pub fn resolve(&self, switch: &str, press: Press) -> FootAction {
        let g = self.inner();
        g.lib
            .resolve(&g.nav.pos.patch, switch, press, g.looper_mode)
    }

    pub fn registered(&self, trigger: Trigger) -> Option<Registered> {
        let g = self.inner();
        let w = g.lib.switches.iter().find(|w| w.trigger == trigger)?;
        let double = g
            .lib
            .resolve(&g.nav.pos.patch, &w.id, Press::Double, g.looper_mode);
        Some(Registered {
            id: w.id.clone(),
            releases: w.releases,
            has_double: double != FootAction::None,
        })
    }

    pub fn set_releases(&self, switch: &str, on: bool) {
        let mut g = self.inner();
        if let Some(w) = g.lib.switches.iter_mut().find(|w| w.id == switch) {
            w.releases = on;
            self.mark_dirty();
        }
    }

    /// 踏まれた番号を、待っていればスイッチとして覚える
    pub fn learn(&self, trigger: Trigger) -> Learned {
        {
            let mut g = self.inner();
            if g.learn_until.take_if(|t| *t > Instant::now()).is_none() {
                return Learned::Idle;
            }
            if let Some(i) = g.lib.switches.iter().position(|w| w.trigger == trigger) {
                return Learned::Known(format!("{trigger} はスイッチ {} に登録済みです", i + 1));
            }
            let id = g.lib.new_id("w");
            let idx = (0..4)
                .find(|&slot| {
                    let want_short = default_looper_action_for_index(slot, Press::Short);
                    !g.lib
                        .switches
                        .iter()
                        .enumerate()
                        .any(|(j, s)| s.get_looper(j, Press::Short) == want_short)
                })
                .unwrap_or(g.lib.switches.len());
            g.lib.switches.push(Switch {
                id,
                trigger,
                short: Action::None,
                long: Action::None,
                // 離した信号が来たら true にする（PC には離した信号が無い）
                releases: false,
                double: None,
                short_ext: None,
                long_ext: None,
                // 登録し直したスイッチにも空いている番号の初期値を入れる
                looper: Some(default_looper_assign(idx)),
            });
        }
        self.save();
        Learned::Added
    }

    /// 待ち時間が過ぎていれば、スイッチを待つのをやめて true を返す
    pub fn expire_learning(&self) -> bool {
        let mut g = self.inner();
        g.learn_until.take_if(|t| *t <= Instant::now()).is_some()
    }

    /// UI へ送るパッチ・セットリスト・位置・割り当て（JSON）
    pub fn live_view(&self) -> Value {
        let g = self.inner();
        let patches: Vec<Value> = g
            .lib
            .patches
            .iter()
            .map(|p| {
                let scenes: Vec<Value> = p
                    .scenes
                    .iter()
                    .map(|s| json!({"id": s.id, "name": s.name, "color": s.color}))
                    .collect();
                let nodes: Vec<Value> = p
                    .nodes
                    .iter()
                    .filter(|n| has_scene_power(&n.kind) || n.kind == SWITCHER)
                    .map(|n| json!({"id": n.id, "kind": n.kind}))
                    .collect();
                let assigns: serde_json::Map<String, Value> = p
                    .assigns
                    .iter()
                    .map(|(k, a)| (k.clone(), a.to_view()))
                    .collect();
                json!({
                    "id": p.id, "name": p.name, "scenes": scenes,
                    "nodes": nodes, "assigns": assigns,
                })
            })
            .collect();
        let switches: Vec<Value> = g
            .lib
            .switches
            .iter()
            .enumerate()
            .map(|(i, w)| w.to_view(i))
            .collect();
        json!({
            "patches": patches,
            "setlists": g.lib.setlists,
            "switches": switches,
            "position": g.nav.pos,
            "draft": g.saved.is_some(),
            "boost": self.boost.load() > 1.0,
            "looper_mode": g.looper_mode,
            "tuner": self.tuner_open(),
            "learning": g.learn_until.is_some(),
            "samples": g.lib.has_samples(),
        })
    }
}

/// `FootAction` をルーパー本体の操作へ変換する
fn foot_to_looper_action(action: &FootAction) -> Option<LooperAction> {
    Some(match action {
        FootAction::LooperRec => LooperAction::Rec,
        FootAction::LooperOverdub => LooperAction::Overdub,
        FootAction::LooperTrackRec { track } => LooperAction::TrackRec(*track),
        FootAction::LooperPlayStop => LooperAction::PlayStop,
        FootAction::LooperMute => LooperAction::Mute,
        FootAction::LooperTrackMute { track } => LooperAction::TrackMute(*track),
        FootAction::LooperNextTrack => LooperAction::NextTrack,
        FootAction::LooperPrevTrack => LooperAction::PrevTrack,
        FootAction::LooperUndo => LooperAction::Undo,
        FootAction::LooperClearTrack => LooperAction::ClearTrack,
        FootAction::LooperClearAll => LooperAction::ClearAll,
        _ => return None,
    })
}

/// その位置へ移れるか。restore があれば、行き先のパッチは下書きの姿で確かめる（下書きにだけあるシーンがある）
fn reachable(g: &Inner, pos: &Position, restore: Option<&HeldDraft>) -> bool {
    match restore {
        Some(d) if d.work.id == pos.patch => {
            d.work.scene(&pos.scene).is_some()
                && g.lib.is_valid(&Position {
                    scene: d.saved.scenes[0].id.clone(),
                    ..pos.clone()
                })
        }
        _ => g.lib.is_valid(pos),
    }
}

/// 今のパッチの中身（シーン・パッチごとの割り当て）を変える操作か。変えるものは下書きに入る
fn edits_current(g: &Inner, op: &LiveOp) -> bool {
    let here = g.patch();
    match op {
        LiveOp::SceneAdd { patch } => *patch == here.id,
        LiveOp::SceneUpdate { id, .. } | LiveOp::SceneMove { id, .. } => here.scene(id).is_some(),
        LiveOp::SwitchAssign { patch: Some(p), .. } | LiveOp::LooperReset { patch: Some(p) } => {
            *p == here.id
        }
        _ => false,
    }
}

/// 音を変えない編集
fn edit(g: &mut Inner, op: LiveOp) -> Result<()> {
    match op {
        LiveOp::PatchRename { id, name } => {
            // 名前は下書きにせず、すぐ保存する
            let name = clean_name(&name)?;
            find(&mut g.lib.patches, |p| p.id == id, "パッチ")?
                .name
                .clone_from(&name);
            if let Some(saved) = g.saved.as_mut().filter(|p| p.id == id) {
                saved.name = name;
            }
        }
        LiveOp::SceneAdd { patch } => {
            let mut here = g.nav.pos.clone();
            let id = g.lib.new_id("s");
            let p = find(&mut g.lib.patches, |p| p.id == patch, "パッチ")?;
            let i = p.scenes.iter().position(|s| s.id == here.scene);
            let i = i.unwrap_or(p.scenes.len() - 1);
            let copy = Scene {
                id: id.clone(),
                name: format!("シーン {}", p.scenes.len() + 1),
                color: COLORS[p.scenes.len() % COLORS.len()].into(),
                nodes: p.scenes[i].nodes.clone(),
            };
            p.scenes.push(copy);
            // 今の音をそのまま複製したので、音声処理には触れず保存先だけを移す
            if here.patch == patch {
                here.scene = id;
                g.nav = Nav::at(here);
            }
        }
        LiveOp::SceneUpdate { id, name, color } => {
            let scenes = g.lib.patches.iter_mut().flat_map(|p| &mut p.scenes);
            let s = scenes.into_iter().find(|s| s.id == id);
            let s = s.ok_or_else(|| anyhow!("指定したシーンが見つかりません: {id}"))?;
            if let Some(name) = name {
                s.name = clean_name(&name)?;
            }
            if let Some(color) = color {
                if !COLORS.contains(&color.as_str()) {
                    bail!("対応していない色です: {color}");
                }
                s.color = color;
            }
        }
        LiveOp::SceneMove { id, to } => {
            let p = g.lib.patches.iter_mut().find(|p| p.scene(&id).is_some());
            let p = p.ok_or_else(|| anyhow!("指定したシーンが見つかりません: {id}"))?;
            let from = p.scenes.iter().position(|s| s.id == id).expect("ある");
            move_item(&mut p.scenes, from, to)?;
        }
        LiveOp::SetlistAdd { name } => {
            let name = clean_name(&name)?;
            let id = g.lib.new_id("l");
            g.lib.setlists.push(Setlist {
                id,
                name,
                patches: vec![],
                sample: false,
            });
        }
        LiveOp::SetlistRename { id, name } => {
            find(&mut g.lib.setlists, |l| l.id == id, "セットリスト")?.name = clean_name(&name)?;
        }
        LiveOp::SetlistRemove { id } => {
            find(&mut g.lib.setlists, |l| l.id == id, "セットリスト")?;
            g.lib.setlists.retain(|l| l.id != id);
            if g.nav.pos.setlist.as_ref() == Some(&id) {
                g.nav.pos.setlist = None;
                g.nav.pos.at = 0;
            }
            g.nav = Nav::at(g.nav.pos.clone());
        }
        LiveOp::SetlistPush { id, patch } => {
            if g.lib.patch(&patch).is_none() {
                bail!("指定したパッチが見つかりません: {patch}");
            }
            find(&mut g.lib.setlists, |l| l.id == id, "セットリスト")?
                .patches
                .push(patch);
        }
        LiveOp::SetlistMove { id, from, to } => {
            let l = find(&mut g.lib.setlists, |l| l.id == id, "セットリスト")?;
            move_item(&mut l.patches, from, to)?;
            if g.nav.pos.setlist.as_ref() == Some(&id) {
                let at = &mut g.nav.pos.at;
                // 並べ替えても、同じ項目にとどまる
                if *at == from {
                    *at = to;
                } else if from < *at && *at <= to {
                    *at -= 1;
                } else if to <= *at && *at < from {
                    *at += 1;
                }
            }
            g.nav = Nav::at(g.nav.pos.clone());
        }
        LiveOp::SetlistDrop { id, at } => {
            let l = find(&mut g.lib.setlists, |l| l.id == id, "セットリスト")?;
            if at >= l.patches.len() {
                bail!("セットリストのその場所が見つかりません: {at}");
            }
            l.patches.remove(at);
            let pos = &mut g.nav.pos;
            if pos.setlist.as_ref() == Some(&id) {
                if pos.at == at {
                    // 今の項目を外したら、パッチはそのままでセットリストを閉じる
                    pos.setlist = None;
                    pos.at = 0;
                } else if at < pos.at {
                    pos.at -= 1;
                }
            }
            g.nav = Nav::at(g.nav.pos.clone());
        }
        LiveOp::SwitchAssign {
            id,
            press,
            action,
            patch,
            looper,
        } => {
            let w = find(&mut g.lib.switches, |w| w.id == id, "スイッチ")?;
            match patch {
                None => {
                    let action = action.unwrap_or_default();
                    if action.is_patch_only() {
                        bail!("シーンと機材は、パッチごとの割り当てでだけ選べます");
                    }
                    if looper {
                        w.set_looper(press, action);
                    } else {
                        w.set_normal(press, action);
                    }
                }
                Some(patch) => {
                    let p = find(&mut g.lib.patches, |p| p.id == patch, "パッチ")?;
                    let known = match &action {
                        Some(FootAction::Scene { scene }) => p.scene(scene).is_some(),
                        Some(FootAction::Node { node, .. }) => {
                            p.nodes.iter().any(|n| n.id == *node)
                        }
                        _ => true,
                    };
                    if !known {
                        bail!("このパッチに無いものは割り当てられません");
                    }
                    let entry = p.assigns.entry(id).or_default();
                    if looper {
                        entry.set_looper(press, action);
                    } else {
                        entry.set_normal(press, action);
                    }
                    p.drop_assigns(|_| false);
                }
            }
        }
        LiveOp::LooperReset { patch } => match patch {
            None => {
                for (i, w) in g.lib.switches.iter_mut().enumerate() {
                    w.looper = Some(default_looper_assign(i));
                }
            }
            Some(patch) => {
                let p = find(&mut g.lib.patches, |p| p.id == patch, "パッチ")?;
                for a in p.assigns.values_mut() {
                    a.looper = None;
                }
                p.drop_assigns(|_| false);
            }
        },
        LiveOp::SwitchRemove { id } => {
            find(&mut g.lib.switches, |w| w.id == id, "スイッチ")?;
            // 削除前に、旧保存ファイル等で `looper` 欄が未設定のスイッチへ今の並び順の初期値を確定しておく
            for (i, w) in g.lib.switches.iter_mut().enumerate() {
                if w.looper.is_none() {
                    w.looper = Some(default_looper_assign(i));
                } else if let Some(l) = w.looper.as_mut() {
                    for p in [Press::Short, Press::Double, Press::Long] {
                        if l.get(p).is_none() {
                            *l.slot(p) = Some(default_looper_action_for_index(i, p));
                        }
                    }
                }
            }
            g.lib.switches.retain(|w| w.id != id);
            for p in g.lib.patches.iter_mut().chain(g.saved.as_mut()) {
                p.assigns.remove(&id);
            }
        }
        _ => unreachable!("live_op で扱う"),
    }
    Ok(())
}

fn set_power(g: &mut Inner, id: &str, bypass: bool) {
    let Some(n) = g.patch_mut().nodes.iter_mut().find(|n| n.id == id) else {
        return;
    };
    n.bypass = bypass;
    let in_scene = has_scene_power(&n.kind);
    g.live[id].shared.bypass.store(bypass, Ordering::Relaxed);
    if in_scene {
        g.record(id);
    }
}

/// 拍の長さ（秒）に合わせる、ディレイのつまみと値
fn delay_param(kind: &str, beat: f64) -> Option<(&'static str, f64)> {
    match kind {
        "delay" => Some(("time", beat * 1000.0)),
        "dm2" => {
            let (max, _) = delay_and_clock(0.0);
            let (min, _) = delay_and_clock(1.0);
            // 実物の上限（300ms）より長い拍は、半分ずつ細かくして収める
            let mut t = beat;
            while t > max {
                t /= 2.0;
            }
            Some(("repeat_rate", (max - t) / (max - min)))
        }
        _ => None,
    }
}

/// パッチの中の id を全部付け直す（どのパッチの id とも重ならないようにする）。
/// 知らない id を指すもの（手で直したファイルなど）は、落とさずに捨てる
fn renumber(p: &mut Patch, mut new_id: impl FnMut(&str) -> String) {
    p.id = new_id("p");
    let mut nodes: HashMap<String, String> = HashMap::new();
    for n in &mut p.nodes {
        let id = new_id("n");
        nodes.insert(std::mem::replace(&mut n.id, id.clone()), id);
    }
    p.cables
        .retain(|c| nodes.contains_key(&c.from) && nodes.contains_key(&c.to));
    for c in &mut p.cables {
        c.id = new_id("c");
        c.from.clone_from(&nodes[&c.from]);
        c.to.clone_from(&nodes[&c.to]);
    }
    let mut scenes: HashMap<String, String> = HashMap::new();
    for s in &mut p.scenes {
        let id = new_id("s");
        scenes.insert(std::mem::replace(&mut s.id, id.clone()), id);
        s.nodes = std::mem::take(&mut s.nodes)
            .into_iter()
            .filter_map(|(n, v)| Some((nodes.get(&n)?.clone(), v)))
            .collect::<BTreeMap<_, _>>();
    }
    for a in p.assigns.values_mut() {
        let remap_legacy = |slot: &mut Option<Action>| {
            let (old, map) = match slot {
                Some(Action::Scene { scene }) => (scene, &scenes),
                Some(Action::Node { node, .. }) => (node, &nodes),
                _ => return,
            };
            match map.get(old.as_str()) {
                Some(id) => old.clone_from(id),
                None => *slot = None,
            }
        };
        let remap_foot = |slot: &mut Option<FootAction>| {
            let (old, map) = match slot {
                Some(FootAction::Scene { scene }) => (scene, &scenes),
                Some(FootAction::Node { node, .. }) => (node, &nodes),
                _ => return,
            };
            match map.get(old.as_str()) {
                Some(id) => old.clone_from(id),
                None => *slot = None,
            }
        };
        remap_legacy(&mut a.short);
        remap_legacy(&mut a.long);
        remap_foot(&mut a.double);
        remap_foot(&mut a.short_ext);
        remap_foot(&mut a.long_ext);
        if let Some(l) = &mut a.looper {
            remap_foot(&mut l.short);
            remap_foot(&mut l.double);
            remap_foot(&mut l.long);
        }
    }
    p.drop_assigns(|_| false);
}

fn clean_name(name: &str) -> Result<String> {
    let name: String = name.trim().chars().take(MAX_NAME).collect();
    if name.is_empty() {
        bail!("名前を入力してください");
    }
    Ok(name)
}

fn find<'a, T>(list: &'a mut [T], f: impl Fn(&T) -> bool, what: &str) -> Result<&'a mut T> {
    list.iter_mut()
        .find(|x| f(x))
        .ok_or_else(|| anyhow!("{what}が見つかりません（別の端末で削除された可能性があります）"))
}

fn move_item<T>(list: &mut Vec<T>, from: usize, to: usize) -> Result<()> {
    if from >= list.len() || to >= list.len() {
        bail!("並べ替えの場所が範囲の外です");
    }
    let item = list.remove(from);
    list.insert(to, item);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::library::{Assign, SceneNode};
    use crate::control::model::Cable;

    #[test]
    fn renumber_drops_what_points_nowhere_instead_of_panicking() {
        let desc = |id: &str| NodeDesc {
            id: id.into(),
            kind: "bd2".into(),
            x: 0.0,
            y: 0.0,
            bypass: false,
            params: BTreeMap::new(),
            port: String::new(),
            sample: String::new(),
            missing: false,
        };
        let cable = |from: &str, to: &str| Cable {
            id: "c".into(),
            from: from.into(),
            to: to.into(),
            from_port: String::new(),
            to_port: String::new(),
        };
        let mut p = Patch {
            id: "p1".into(),
            name: "p".into(),
            sample: false,
            nodes: vec![desc("n1"), desc("n2")],
            cables: vec![cable("n1", "n2"), cable("n1", "n9")],
            scenes: vec![Scene {
                id: "s1".into(),
                name: "s".into(),
                color: "blue".into(),
                nodes: BTreeMap::from([
                    ("n1".into(), SceneNode::default()),
                    ("n9".into(), SceneNode::default()),
                ]),
            }],
            assigns: BTreeMap::from([
                (
                    "w1".into(),
                    Assign {
                        short: Some(Action::Scene { scene: "s9".into() }),
                        long: Some(Action::Node {
                            node: "n2".into(),
                            param: String::new(),
                        }),
                        ..Assign::default()
                    },
                ),
                (
                    "w2".into(),
                    Assign {
                        short: Some(Action::Node {
                            node: "n9".into(),
                            param: String::new(),
                        }),
                        long: None,
                        ..Assign::default()
                    },
                ),
            ]),
        };
        let mut next = 10;
        renumber(&mut p, |prefix| {
            next += 1;
            format!("{prefix}{next}")
        });
        // n1 → n12、n2 → n13、s1 → s16
        assert_eq!(p.cables.len(), 1);
        assert_eq!(
            (p.cables[0].from.as_str(), p.cables[0].to.as_str()),
            ("n12", "n13")
        );
        assert_eq!(p.scenes[0].nodes.keys().collect::<Vec<_>>(), ["n12"]);
        let w1 = Assign {
            short: None,
            long: Some(Action::Node {
                node: "n13".into(),
                param: String::new(),
            }),
            ..Assign::default()
        };
        assert_eq!(p.assigns, BTreeMap::from([("w1".to_string(), w1)]));
    }
}
