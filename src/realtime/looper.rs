//! オーディオ ルーパー（音声スレッドで回る部分と、制御スレッドのチャンクプール管理）。
//!
//! 音声スレッド（`LooperEngine::process`）はヒープの確保・解放・ロック・I/O を一切行わない。
//! 録音領域は固定長チャンク（256 KiB = 65536 サンプル）のプールとして制御スレッドで先に
//! ゼロ埋め確保（prefault）して `rtrb` で渡し、不要になった分は `rtrb` で制御スレッドへ返して解放する。
//!
//! トラック数に決め打ちの上限は無い。各トラックは `chunk_map`（疎配列）でチャンクを指し、
//! 録音した位置のチャンクだけを使う（無音部分は未割り当てでメモリ消費ゼロ）。
//! 物理上限はメモリ枠（既定 256 MiB = 1024 チャンク）だけで決まる。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use serde::Serialize;

/// 1 チャンクのサンプル数（48kHz モノラルで約 1.365 秒、f32 で 256 KiB）
pub const CHUNK_SAMPLES: usize = 65_536;
/// 既定の総メモリ枠（256 MiB = 1024 チャンク ≒ 約 1398 秒）
pub const DEFAULT_MAX_CHUNKS: usize = 1024;
/// 音声スレッドへ事前に渡しておく予備チャンク数（16 チャンク = 4 MiB ≒ 約 21.8 秒）
pub const DEFAULT_RESERVE_CHUNKS: usize = 16;
/// 最長のループ時間（5 分）
pub const MAX_LOOP_SEC: usize = 300;
/// 1 ループに要る最大チャンク数（48kHz * 300s / 65536 を切り上げ = 220）
pub const MAX_LOOP_CHUNKS: usize = (48_000 * MAX_LOOP_SEC).div_ceil(CHUNK_SAMPLES);
/// フェード時間（秒）: 再生・停止・ミュート・録音の継ぎ目
const FADE_SEC: f64 = 0.005;
/// 音量つまみの追従時定数（秒）
const LEVEL_SMOOTH_SEC: f64 = 0.02;
/// チャンクやトラックが未割り当てであることを表す印
const NONE: u16 = u16::MAX;
/// コマンド・イベント列の長さ
const CMD_QUEUE_LEN: usize = 256;
const EVENT_QUEUE_LEN: usize = 512;

/// ルーパーのプール設定（テスト時は小さい値で上限到達を検証できる）
#[derive(Copy, Clone, Debug)]
pub struct LooperConfig {
    pub sample_rate: usize,
    pub max_chunks: usize,
    pub reserve_chunks: usize,
    pub max_loop_samples: usize,
}

impl Default for LooperConfig {
    fn default() -> Self {
        let sample_rate = 48_000;
        Self {
            sample_rate,
            max_chunks: DEFAULT_MAX_CHUNKS,
            reserve_chunks: DEFAULT_RESERVE_CHUNKS,
            max_loop_samples: sample_rate * MAX_LOOP_SEC,
        }
    }
}

/// ルーパーの再生・録音状態
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LooperPhase {
    #[default]
    Empty,
    Playing,
    Stopped,
    RecFirst,
    RecTrack,
    Overdub,
}

impl LooperPhase {
    pub fn as_u8(self) -> u8 {
        match self {
            Self::Empty => 0,
            Self::Playing => 1,
            Self::Stopped => 2,
            Self::RecFirst => 3,
            Self::RecTrack => 4,
            Self::Overdub => 5,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Playing,
            2 => Self::Stopped,
            3 => Self::RecFirst,
            4 => Self::RecTrack,
            5 => Self::Overdub,
            _ => Self::Empty,
        }
    }
}

/// トラック 1 本の表示状態
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackState {
    Playing,
    Stopped,
    Muted,
    Recording,
    Overdubbing,
}

/// 制御スレッドへ送るトラック状態
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TrackSnapshot {
    pub id: u64,
    pub number: usize,
    pub muted: bool,
    pub selected: bool,
    pub state: TrackState,
}

/// 10Hz の計測値に載せるルーパー全体のスナップショット
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LooperSnapshot {
    pub phase: LooperPhase,
    /// ループの長さ（秒）。未定なら 0
    pub loop_len: f64,
    /// 今の再生位置（秒）
    pub position: f64,
    /// 選択中のトラック番号（1 始まり）。無ければ None
    pub selected: Option<usize>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub memory_full: bool,
    pub used_bytes: usize,
    pub max_bytes: usize,
    pub tracks: Vec<TrackSnapshot>,
}

/// 制御スレッドから音声スレッドへ送る命令
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LooperCmd {
    /// 新しいトラックに録音（録音中なら終了して再生へ）
    Rec,
    /// 選択中のトラックに重ね録り（トラックが無ければ録音と同じ。重ね録り中なら終了）
    Overdub,
    /// 指定番号（1 始まり）のトラックが空なら録音、あれば重ね録り
    TrackRec(usize),
    /// 停止・頭から再生
    PlayStop,
    /// 選択中をミュート（もう一度で戻す）
    Mute,
    /// 指定番号（1 始まり）のトラックをミュート（もう一度で戻す）
    TrackMute(usize),
    /// 次のトラックを選択
    NextTrack,
    /// 前のトラックを選択
    PrevTrack,
    /// 直前の録音または重ね録り 1 回分を取り消し / やり直し
    Undo,
    /// 選択中のトラックを消す
    ClearTrack,
    /// 全部消す
    ClearAll,
    /// 短押しの Rec を 2 回踏みの Overdub へ継ぎ目なく切り替える（出だしを欠けさせない）
    RetargetRecToOverdub,
}

/// 音声スレッドから制御スレッドへ送るイベント（固定サイズ・確保なし）
#[derive(Copy, Clone, Debug)]
enum LooperEvent {
    /// トラック一覧が変化した（全クリアして送る）
    TracksBegin,
    Track {
        id: u64,
        muted: bool,
        selected: bool,
        state: TrackState,
    },
    TracksEnd,
    /// メモリ枠を使い切った
    MemoryFull,
}

/// 原子変数で共有する状態（毎ブロック更新・制御スレッドが読む）
pub struct LooperShared {
    phase: AtomicU8,
    loop_len: AtomicU64,
    play_pos: AtomicU64,
    selected_id: AtomicU64,
    can_undo: AtomicBool,
    can_redo: AtomicBool,
    memory_full: AtomicBool,
    used_chunks: AtomicU32,
    max_chunks: AtomicU32,
}

impl LooperShared {
    fn new(max_chunks: usize) -> Self {
        Self {
            phase: AtomicU8::new(LooperPhase::Empty.as_u8()),
            loop_len: AtomicU64::new(0),
            play_pos: AtomicU64::new(0),
            selected_id: AtomicU64::new(0),
            can_undo: AtomicBool::new(false),
            can_redo: AtomicBool::new(false),
            memory_full: AtomicBool::new(false),
            used_chunks: AtomicU32::new(0),
            max_chunks: AtomicU32::new(max_chunks as u32),
        }
    }

    pub fn phase(&self) -> LooperPhase {
        LooperPhase::from_u8(self.phase.load(Ordering::Relaxed))
    }

    pub fn loop_len_samples(&self) -> u64 {
        self.loop_len.load(Ordering::Relaxed)
    }

    pub fn play_pos_samples(&self) -> u64 {
        self.play_pos.load(Ordering::Relaxed)
    }

    pub fn memory_full(&self) -> bool {
        self.memory_full.load(Ordering::Relaxed)
    }
}

/// 制御スレッドが持つ、ルーパーへの口
pub struct LooperHandle {
    cmd_tx: rtrb::Producer<LooperCmd>,
    event_rx: rtrb::Consumer<LooperEvent>,
    chunk_free_tx: rtrb::Producer<Box<[f32]>>,
    chunk_trash_rx: rtrb::Consumer<Box<[f32]>>,
    shared: Arc<LooperShared>,
    cfg: LooperConfig,
    /// 音声スレッドが今持っている（未返却の）チャンク数
    held_chunks: usize,
    /// 最新のトラック一覧（イベントから構築）
    tracks: Vec<TrackSnapshot>,
    staging_tracks: Vec<TrackSnapshot>,
    /// メモリ上限到達を画面へ知らせたか（再度空きができたらリセットする）
    memory_full_notified: bool,
}

impl LooperHandle {
    /// コマンドを音声スレッドへ送る
    pub fn send(&mut self, cmd: LooperCmd) -> bool {
        self.maintain();
        self.cmd_tx.push(cmd).is_ok()
    }

    /// 制御スレッド側で不要なチャンクを回収し、予備チャンクを prefault 済みで補充し、イベントを読む。
    /// メモリ枠を使い切った瞬間だけ true を返す（UI へエラー通知するため）
    pub fn maintain(&mut self) -> bool {
        // 1. 返ってきた不要チャンクを回収して解放する
        while let Ok(chunk) = self.chunk_trash_rx.pop() {
            drop(chunk);
            self.held_chunks = self.held_chunks.saturating_sub(1);
        }

        // 2. 予備チャンクが足りず上限未満なら、ゼロ埋め（prefault）して補充する
        let used = self.shared.used_chunks.load(Ordering::Relaxed) as usize;
        let reserve = self.held_chunks.saturating_sub(used);
        let want = self.cfg.reserve_chunks;
        if reserve < want {
            let need = (want - reserve).min(self.cfg.max_chunks.saturating_sub(self.held_chunks));
            for _ in 0..need {
                if self.chunk_free_tx.is_full() {
                    break;
                }
                let buf = vec![0.0f32; CHUNK_SAMPLES].into_boxed_slice();
                if self.chunk_free_tx.push(buf).is_ok() {
                    self.held_chunks += 1;
                } else {
                    break;
                }
            }
        }

        // 3. イベントを回収する
        let mut newly_full = false;
        while let Ok(ev) = self.event_rx.pop() {
            match ev {
                LooperEvent::TracksBegin => {
                    self.staging_tracks.clear();
                }
                LooperEvent::Track {
                    id,
                    muted,
                    selected,
                    state,
                } => {
                    let number = self.staging_tracks.len() + 1;
                    self.staging_tracks.push(TrackSnapshot {
                        id,
                        number,
                        muted,
                        selected,
                        state,
                    });
                }
                LooperEvent::TracksEnd => {
                    std::mem::swap(&mut self.tracks, &mut self.staging_tracks);
                }
                LooperEvent::MemoryFull => {
                    if !self.memory_full_notified {
                        self.memory_full_notified = true;
                        newly_full = true;
                    }
                }
            }
        }
        if !self.shared.memory_full.load(Ordering::Relaxed) {
            self.memory_full_notified = false;
        }
        newly_full
    }

    pub fn shared(&self) -> &Arc<LooperShared> {
        &self.shared
    }

    /// 今のスナップショットを返す
    pub fn snapshot(&mut self) -> LooperSnapshot {
        self.maintain();
        let rate = self.cfg.sample_rate as f64;
        let selected = self.tracks.iter().position(|t| t.selected).map(|i| i + 1);
        let used_chunks = self.shared.used_chunks.load(Ordering::Relaxed) as usize;
        let max_chunks = self.shared.max_chunks.load(Ordering::Relaxed) as usize;
        let chunk_bytes = CHUNK_SAMPLES * std::mem::size_of::<f32>();
        LooperSnapshot {
            phase: self.shared.phase(),
            loop_len: self.shared.loop_len_samples() as f64 / rate,
            position: self.shared.play_pos_samples() as f64 / rate,
            selected,
            can_undo: self.shared.can_undo.load(Ordering::Relaxed),
            can_redo: self.shared.can_redo.load(Ordering::Relaxed),
            memory_full: self.shared.memory_full.load(Ordering::Relaxed),
            used_bytes: used_chunks * chunk_bytes,
            max_bytes: max_chunks * chunk_bytes,
            tracks: self.tracks.clone(),
        }
    }
}

struct TrackSlot {
    in_use: bool,
    id: u64,
    muted: bool,
    mute_gain: f64,
    /// このスロットがオーバーダブ差分レイヤーか（`order` には載らない）
    is_layer: bool,
    /// 録音を開始した位置（`finish_recording_now` で先頭・末尾フェードに使う）
    rec_start: usize,
    rec_written: usize,
    /// 録音した末尾のフェードアウト計算用に、直前に書いた位置
    last_written: usize,
}

impl Default for TrackSlot {
    fn default() -> Self {
        Self {
            in_use: false,
            id: 0,
            muted: false,
            mute_gain: 1.0,
            is_layer: false,
            rec_start: 0,
            rec_written: 0,
            last_written: 0,
        }
    }
}

enum UndoSlot {
    None,
    NewTrack {
        track_slot: u16,
        track_id: u64,
        undone: bool,
    },
    Overdub {
        target_slot: u16,
        target_id: u64,
        layer_slot: u16,
        undone: bool,
    },
}

enum ActiveRec {
    None,
    First {
        slot: u16,
    },
    Track {
        slot: u16,
        /// 2 回踏みの RetargetRecToOverdub で戻る先（Rec 開始前に選択されていたトラック）
        prev_selected_slot: u16,
        prev_selected_id: u64,
    },
    Overdub {
        target_slot: u16,
        target_id: u64,
        layer_slot: u16,
    },
}

/// 音声スレッドで動くルーパー本体
pub struct LooperEngine {
    cfg: LooperConfig,
    cmd_rx: rtrb::Consumer<LooperCmd>,
    event_tx: rtrb::Producer<LooperEvent>,
    chunk_free_rx: rtrb::Consumer<Box<[f32]>>,
    chunk_trash_tx: rtrb::Producer<Box<[f32]>>,
    shared: Arc<LooperShared>,

    /// 音声スレッドが借りているチャンクの実データ（添字 0..max_chunks）
    chunks: Box<[Option<Box<[f32]>>]>,
    /// 空いているチャンクの添字（まだ使っていない・回収前）
    free_chunk_slots: Vec<u16>,
    /// `chunk_trash_tx` が満杯で返せなかったチャンクの添字
    pending_trash: Vec<u16>,
    /// 使用中のチャンク数（`chunks` のうちトラック/レイヤーに割り当て中のもの）
    used_chunks: usize,

    /// トラック管理スロット（物理上限 = max_chunks）
    tracks: Box<[TrackSlot]>,
    free_track_slots: Vec<u16>,
    /// トラック × チャンク番号 → チャンク添字（疎配列）
    chunk_maps: Box<[u16]>,
    max_loop_chunks: usize,

    /// 生きているトラックの並び（録音順）
    order: Vec<u16>,
    next_track_id: u64,
    selected_id: u64,

    loop_len: usize,
    play_pos: usize,
    playing: bool,
    /// 再生・停止のフェード（0..=1）
    play_gain: f64,
    /// 停止要求中（フェードアウトが終わったら `play_pos = 0` に戻す）
    stopping: bool,

    rec: ActiveRec,
    rec_env: f64,
    undo: UndoSlot,
    /// オーバーダブレイヤーのゲイン（Undo/Redo のフェード用）
    layer_gain: f64,

    level_lin: f64,
    fade_step: f64,
    fade_len: usize,
    level_coef: f64,
    memory_full: bool,
    dirty_events: bool,
    /// 直前に書いたサンプルを巻き戻せるように覚えておくための履歴（Retarget 時の安全確保）
    pending_retarget_check: bool,
}

/// ルーパーの音声本体と制御ハンドルを作る（制御スレッドで呼ぶ）
pub fn new_looper(cfg: LooperConfig) -> (LooperEngine, LooperHandle) {
    let max_chunks = cfg.max_chunks.max(1);
    let max_loop_chunks = cfg.max_loop_samples.div_ceil(CHUNK_SAMPLES).max(1);
    let (cmd_tx, cmd_rx) = rtrb::RingBuffer::new(CMD_QUEUE_LEN);
    let (event_tx, event_rx) = rtrb::RingBuffer::new(EVENT_QUEUE_LEN);
    let queue_cap = max_chunks + 4;
    let (chunk_free_tx, chunk_free_rx) = rtrb::RingBuffer::new(queue_cap);
    let (chunk_trash_tx, chunk_trash_rx) = rtrb::RingBuffer::new(queue_cap);
    let shared = Arc::new(LooperShared::new(max_chunks));

    let chunks = (0..max_chunks)
        .map(|_| None)
        .collect::<Vec<_>>()
        .into_boxed_slice();
    let free_chunk_slots: Vec<u16> = (0..max_chunks as u16).rev().collect();
    let tracks = (0..max_chunks)
        .map(|_| TrackSlot::default())
        .collect::<Vec<_>>()
        .into_boxed_slice();
    let free_track_slots: Vec<u16> = (0..max_chunks as u16).rev().collect();
    let chunk_maps = vec![NONE; max_chunks * max_loop_chunks].into_boxed_slice();

    let fs = cfg.sample_rate as f64;
    let fade_len = (FADE_SEC * fs).round().max(1.0) as usize;
    let engine = LooperEngine {
        cfg,
        cmd_rx,
        event_tx,
        chunk_free_rx,
        chunk_trash_tx,
        shared: shared.clone(),
        chunks,
        free_chunk_slots,
        pending_trash: Vec::with_capacity(max_chunks),
        used_chunks: 0,
        tracks,
        free_track_slots,
        chunk_maps,
        max_loop_chunks,
        order: Vec::with_capacity(max_chunks),
        next_track_id: 1,
        selected_id: 0,
        loop_len: 0,
        play_pos: 0,
        playing: false,
        play_gain: 0.0,
        stopping: false,
        rec: ActiveRec::None,
        rec_env: 0.0,
        undo: UndoSlot::None,
        layer_gain: 1.0,
        level_lin: 1.0,
        fade_step: 1.0 / fade_len as f64,
        fade_len,
        level_coef: (-1.0 / (LEVEL_SMOOTH_SEC * fs)).exp(),
        memory_full: false,
        dirty_events: true,
        pending_retarget_check: false,
    };

    let mut handle = LooperHandle {
        cmd_tx,
        event_rx,
        chunk_free_tx,
        chunk_trash_rx,
        shared,
        cfg,
        held_chunks: 0,
        tracks: Vec::new(),
        staging_tracks: Vec::new(),
        memory_full_notified: false,
    };
    // 録音ボタンを押した瞬間から確保待ちゼロで録れるよう、予備チャンクを先に用意する
    handle.maintain();

    (engine, handle)
}

impl LooperEngine {
    /// 音声スレッドからブロックごとに呼ばれる。ヒープ確保・解放・ロック・I/O なし
    pub fn process(&mut self, input: &[f64], output: &mut [f64], level_lin_target: f64) {
        self.flush_trash();
        self.poll_commands();

        let n = input.len();
        for j in 0..n {
            self.level_lin =
                level_lin_target + (self.level_lin - level_lin_target) * self.level_coef;
            let dry = input[j];
            let loop_sample = self.tick_sample(dry);
            output[j] = dry + loop_sample * self.level_lin;
        }

        self.publish_shared();
        if self.dirty_events {
            self.emit_tracks();
        }
    }

    fn map_idx(&self, track_slot: u16, chunk_no: usize) -> usize {
        track_slot as usize * self.max_loop_chunks + chunk_no
    }

    /// 制御スレッドから返却予定だったチャンクを流す
    fn flush_trash(&mut self) {
        while let Some(&slot) = self.pending_trash.last() {
            if self.chunk_trash_tx.is_full() {
                break;
            }
            if let Some(buf) = self.chunks[slot as usize].take() {
                match self.chunk_trash_tx.push(buf) {
                    Ok(()) => {
                        self.pending_trash.pop();
                        self.free_chunk_slots.push(slot);
                        self.used_chunks = self.used_chunks.saturating_sub(1);
                    }
                    Err(rtrb::PushError::Full(buf)) => {
                        self.chunks[slot as usize] = Some(buf);
                        break;
                    }
                }
            } else {
                self.pending_trash.pop();
                self.free_chunk_slots.push(slot);
                self.used_chunks = self.used_chunks.saturating_sub(1);
            }
        }
    }

    /// チャンクを 1 個割り当てて添字を返す。プールが空なら None
    fn alloc_chunk(&mut self) -> Option<u16> {
        let buf = self.chunk_free_rx.pop().ok()?;
        let slot = self.free_chunk_slots.pop()?;
        self.chunks[slot as usize] = Some(buf);
        self.used_chunks += 1;
        Some(slot)
    }

    /// チャンクを制御スレッドへ返却する（満杯なら後で流す）
    fn free_chunk(&mut self, slot: u16) {
        if slot == NONE {
            return;
        }
        if !self.chunk_trash_tx.is_full()
            && let Some(buf) = self.chunks[slot as usize].take()
        {
            match self.chunk_trash_tx.push(buf) {
                Ok(()) => {
                    self.free_chunk_slots.push(slot);
                    self.used_chunks = self.used_chunks.saturating_sub(1);
                    self.memory_full = false;
                    return;
                }
                Err(rtrb::PushError::Full(buf)) => {
                    self.chunks[slot as usize] = Some(buf);
                }
            }
        }
        self.pending_trash.push(slot);
    }

    /// トラックの指定位置のチャンクを取得（無ければ確保して割り当てる）
    fn ensure_chunk(&mut self, track_slot: u16, chunk_no: usize) -> Option<u16> {
        if chunk_no >= self.max_loop_chunks {
            return None;
        }
        let idx = self.map_idx(track_slot, chunk_no);
        let cur = self.chunk_maps[idx];
        if cur != NONE {
            return Some(cur);
        }
        let new_slot = self.alloc_chunk()?;
        self.chunk_maps[idx] = new_slot;
        Some(new_slot)
    }

    fn read_sample(&self, track_slot: u16, pos: usize) -> f32 {
        let cno = pos / CHUNK_SAMPLES;
        if cno >= self.max_loop_chunks {
            return 0.0;
        }
        let cslot = self.chunk_maps[self.map_idx(track_slot, cno)];
        if cslot == NONE {
            return 0.0;
        }
        let Some(buf) = self.chunks[cslot as usize].as_ref() else {
            return 0.0;
        };
        buf[pos % CHUNK_SAMPLES]
    }

    fn add_sample(&mut self, track_slot: u16, pos: usize, val: f32) -> bool {
        let cno = pos / CHUNK_SAMPLES;
        let Some(cslot) = self.ensure_chunk(track_slot, cno) else {
            return false;
        };
        let Some(buf) = self.chunks[cslot as usize].as_mut() else {
            return false;
        };
        buf[pos % CHUNK_SAMPLES] += val;
        true
    }

    fn apply_fade_in_range(&mut self, track_slot: u16, start: usize, len: usize) {
        if len == 0 {
            return;
        }
        for i in 0..len {
            let pos = start + i;
            let cno = pos / CHUNK_SAMPLES;
            if cno >= self.max_loop_chunks {
                break;
            }
            let cslot = self.chunk_maps[self.map_idx(track_slot, cno)];
            if cslot != NONE
                && let Some(buf) = self.chunks[cslot as usize].as_mut()
            {
                let g = i as f32 / len as f32;
                buf[pos % CHUNK_SAMPLES] *= g;
            }
        }
    }

    fn apply_fade_out_wrapping(
        &mut self,
        track_slot: u16,
        end_exclusive: usize,
        len: usize,
        wrap_len: usize,
    ) {
        if len == 0 || wrap_len == 0 {
            return;
        }
        for i in 0..len {
            let back = len - 1 - i;
            let pos = if end_exclusive > back {
                end_exclusive - back - 1
            } else {
                (end_exclusive + wrap_len - (back + 1) % wrap_len) % wrap_len
            };
            let cno = pos / CHUNK_SAMPLES;
            if cno >= self.max_loop_chunks {
                continue;
            }
            let cslot = self.chunk_maps[self.map_idx(track_slot, cno)];
            if cslot != NONE
                && let Some(buf) = self.chunks[cslot as usize].as_mut()
            {
                let g = (back as f32) / (len as f32);
                buf[pos % CHUNK_SAMPLES] *= g;
            }
        }
    }

    fn alloc_track_slot(&mut self, is_layer: bool) -> Option<(u16, u64)> {
        let slot = self.free_track_slots.pop()?;
        let id = if is_layer {
            0
        } else {
            let id = self.next_track_id;
            self.next_track_id += 1;
            id
        };
        self.tracks[slot as usize] = TrackSlot {
            in_use: true,
            id,
            muted: false,
            mute_gain: 1.0,
            is_layer,
            rec_start: 0,
            rec_written: 0,
            last_written: 0,
        };
        Some((slot, id))
    }

    fn free_track_slot(&mut self, slot: u16) {
        if slot == NONE || !self.tracks[slot as usize].in_use {
            return;
        }
        let base = slot as usize * self.max_loop_chunks;
        for cno in 0..self.max_loop_chunks {
            let cslot = self.chunk_maps[base + cno];
            if cslot != NONE {
                self.chunk_maps[base + cno] = NONE;
                self.free_chunk(cslot);
            }
        }
        self.tracks[slot as usize] = TrackSlot::default();
        self.free_track_slots.push(slot);
    }

    fn find_order_by_id(&self, id: u64) -> Option<usize> {
        if id == 0 {
            return None;
        }
        self.order
            .iter()
            .position(|&s| self.tracks[s as usize].id == id)
    }

    fn find_slot_by_id(&self, id: u64) -> Option<u16> {
        self.find_order_by_id(id).map(|i| self.order[i])
    }

    fn notify_memory_full(&mut self) {
        if !self.memory_full {
            self.memory_full = true;
            let _ = self.event_tx.push(LooperEvent::MemoryFull);
            self.dirty_events = true;
        }
    }

    /// 前の Undo 履歴を確定し、不要になった領域を返却 / 本体にマージする
    fn commit_undo(&mut self) {
        let prev = std::mem::replace(&mut self.undo, UndoSlot::None);
        match prev {
            UndoSlot::None => {}
            UndoSlot::NewTrack {
                track_slot, undone, ..
            } => {
                if undone {
                    self.free_track_slot(track_slot);
                    if self.order.is_empty() {
                        self.loop_len = 0;
                        self.play_pos = 0;
                        self.playing = false;
                        self.stopping = false;
                        self.selected_id = 0;
                    }
                    self.dirty_events = true;
                }
            }
            UndoSlot::Overdub {
                target_slot,
                layer_slot,
                undone,
                ..
            } => {
                if undone || !self.tracks[target_slot as usize].in_use {
                    self.free_track_slot(layer_slot);
                } else {
                    self.merge_layer_into(target_slot, layer_slot);
                }
                self.layer_gain = 1.0;
                self.dirty_events = true;
            }
        }
    }

    /// オーバーダブレイヤーの全サンプルを本体トラックへ足し込み、レイヤーを解放する
    fn merge_layer_into(&mut self, target_slot: u16, layer_slot: u16) {
        let t_base = target_slot as usize * self.max_loop_chunks;
        let l_base = layer_slot as usize * self.max_loop_chunks;
        for cno in 0..self.max_loop_chunks {
            let l_cslot = self.chunk_maps[l_base + cno];
            if l_cslot == NONE {
                continue;
            }
            self.chunk_maps[l_base + cno] = NONE;
            let t_cslot = self.chunk_maps[t_base + cno];
            if t_cslot == NONE {
                // 本体にまだ無ければチャンクごと付け替える（O(1)・コピー無し）
                self.chunk_maps[t_base + cno] = l_cslot;
            } else {
                // 既存のチャンクに足し込んでからレイヤー側チャンクを返却する
                if let (Some(mut dst), Some(src)) = (
                    self.chunks[t_cslot as usize].take(),
                    self.chunks[l_cslot as usize].as_ref(),
                ) {
                    for (d, s) in dst.iter_mut().zip(src.iter()) {
                        *d += *s;
                    }
                    self.chunks[t_cslot as usize] = Some(dst);
                }
                self.free_chunk(l_cslot);
            }
        }
        self.tracks[layer_slot as usize] = TrackSlot::default();
        self.free_track_slots.push(layer_slot);
    }

    /// 1 サンプル進める（再生音の合計を返す）
    fn tick_sample(&mut self, dry: f64) -> f64 {
        let fade_step = self.fade_step;

        // 1. 最初の録音中（長さ未定）
        if let ActiveRec::First { slot } = self.rec {
            self.rec_env = step_toward(self.rec_env, 1.0, fade_step);
            let sample = (dry * self.rec_env) as f32;
            let ok = self.add_sample(slot, self.play_pos, sample);
            if ok {
                let t = &mut self.tracks[slot as usize];
                t.rec_written += 1;
                t.last_written = self.play_pos + 1;
                self.play_pos += 1;
                if self.play_pos >= self.cfg.max_loop_samples {
                    self.finish_recording_now();
                }
            } else {
                self.notify_memory_full();
                if self.play_pos > 0 {
                    self.finish_recording_now();
                } else {
                    self.abort_empty_first_rec(slot);
                }
            }
            return 0.0;
        }

        // 2. ループ長が決まっていなければ無音
        if self.loop_len == 0 {
            self.play_gain = 0.0;
            return 0.0;
        }

        // 3. 再生・停止のフェード
        let play_target = if self.playing && !self.stopping {
            1.0
        } else {
            0.0
        };
        self.play_gain = step_toward(self.play_gain, play_target, fade_step);
        if self.stopping && self.play_gain <= 0.0 {
            self.stopping = false;
            self.playing = false;
            self.play_pos = 0;
        }

        // 4. 再生中の合算
        let mut sum = 0.0f64;
        if self.play_gain > 0.0 {
            let pos = self.play_pos;
            let (layer_slot, layer_target_id, layer_undone) = match self.undo {
                UndoSlot::Overdub {
                    layer_slot,
                    target_id,
                    undone,
                    ..
                } => (layer_slot, target_id, undone),
                _ => (NONE, 0, true),
            };
            let active_layer_slot = match self.rec {
                ActiveRec::Overdub { layer_slot, .. } => layer_slot,
                _ => NONE,
            };
            let active_layer_target = match self.rec {
                ActiveRec::Overdub { target_id, .. } => target_id,
                _ => 0,
            };

            if layer_slot != NONE {
                let target = if layer_undone { 0.0 } else { 1.0 };
                self.layer_gain = step_toward(self.layer_gain, target, fade_step);
            }

            for i in 0..self.order.len() {
                let slot = self.order[i];
                let t = &mut self.tracks[slot as usize];
                let m_target = if t.muted { 0.0 } else { 1.0 };
                t.mute_gain = step_toward(t.mute_gain, m_target, fade_step);
                let mg = t.mute_gain;
                let tid = t.id;
                if mg <= 0.0 {
                    continue;
                }
                let mut s = self.read_sample(slot, pos) as f64;
                if tid == layer_target_id && layer_slot != NONE && self.layer_gain > 0.0 {
                    s += self.read_sample(layer_slot, pos) as f64 * self.layer_gain;
                }
                if tid == active_layer_target && active_layer_slot != NONE {
                    s += self.read_sample(active_layer_slot, pos) as f64;
                }
                sum += s * mg;
            }
            sum *= self.play_gain;
        }

        // 5. 2 本目以降の録音 / 重ね録りの書き込み（再生後に足すことで 1 周目は二重に鳴らず、2 周目で重なる）
        match self.rec {
            ActiveRec::Track { slot, .. } => {
                self.rec_env = step_toward(self.rec_env, 1.0, fade_step);
                let sample = (dry * self.rec_env) as f32;
                let pos = self.play_pos;
                if self.add_sample(slot, pos, sample) {
                    let t = &mut self.tracks[slot as usize];
                    t.rec_written += 1;
                    t.last_written = pos + 1;
                } else {
                    self.notify_memory_full();
                    self.finish_recording_now();
                }
            }
            ActiveRec::Overdub { layer_slot, .. } => {
                self.rec_env = step_toward(self.rec_env, 1.0, fade_step);
                let sample = (dry * self.rec_env) as f32;
                let pos = self.play_pos;
                if self.add_sample(layer_slot, pos, sample) {
                    let t = &mut self.tracks[layer_slot as usize];
                    t.rec_written += 1;
                    t.last_written = pos + 1;
                } else {
                    self.notify_memory_full();
                    self.finish_recording_now();
                }
            }
            ActiveRec::None | ActiveRec::First { .. } => {}
        }

        // 6. 位置を進める
        if self.playing {
            self.play_pos += 1;
            if self.play_pos >= self.loop_len {
                self.play_pos = 0;
            }
        }

        sum
    }

    fn abort_empty_first_rec(&mut self, slot: u16) {
        self.order.retain(|&s| s != slot);
        self.free_track_slot(slot);
        self.rec = ActiveRec::None;
        self.selected_id = 0;
        self.play_pos = 0;
        self.playing = false;
        self.stopping = false;
        self.dirty_events = true;
    }

    /// 今の録音を即座に閉じて再生へ移す（継ぎ目のフェード付き）
    fn finish_recording_now(&mut self) {
        let rec = std::mem::replace(&mut self.rec, ActiveRec::None);
        match rec {
            ActiveRec::None => {}
            ActiveRec::First { slot } => {
                let len = self.play_pos;
                if len == 0 {
                    self.abort_empty_first_rec(slot);
                    return;
                }
                let f = self.fade_len.min(len / 4);
                self.apply_fade_in_range(slot, 0, f);
                self.apply_fade_out_wrapping(slot, len, f, len);
                self.loop_len = len;
                self.play_pos = 0;
                self.playing = true;
                self.stopping = false;
                self.play_gain = 1.0;
                self.undo = UndoSlot::NewTrack {
                    track_slot: slot,
                    track_id: self.tracks[slot as usize].id,
                    undone: false,
                };
                self.dirty_events = true;
            }
            ActiveRec::Track { slot, .. } => {
                let written = self.tracks[slot as usize].rec_written;
                let last = self.tracks[slot as usize].last_written;
                if written == 0 {
                    self.order.retain(|&s| s != slot);
                    self.free_track_slot(slot);
                    self.dirty_events = true;
                    return;
                }
                let f = self.fade_len.min(written / 2);
                self.apply_fade_out_wrapping(slot, last, f, self.loop_len);
                self.undo = UndoSlot::NewTrack {
                    track_slot: slot,
                    track_id: self.tracks[slot as usize].id,
                    undone: false,
                };
                self.dirty_events = true;
            }
            ActiveRec::Overdub {
                target_slot,
                target_id,
                layer_slot,
            } => {
                let written = self.tracks[layer_slot as usize].rec_written;
                let last = self.tracks[layer_slot as usize].last_written;
                if written == 0 {
                    self.free_track_slot(layer_slot);
                    self.dirty_events = true;
                    return;
                }
                let f = self.fade_len.min(written / 2);
                self.apply_fade_out_wrapping(layer_slot, last, f, self.loop_len);
                self.layer_gain = 1.0;
                self.undo = UndoSlot::Overdub {
                    target_slot,
                    target_id,
                    layer_slot,
                    undone: false,
                };
                self.dirty_events = true;
            }
        }
        self.rec_env = 0.0;
    }

    fn poll_commands(&mut self) {
        while let Ok(cmd) = self.cmd_rx.pop() {
            self.handle_cmd(cmd);
        }
    }

    fn handle_cmd(&mut self, cmd: LooperCmd) {
        match cmd {
            LooperCmd::RetargetRecToOverdub => {
                self.retarget_rec_to_overdub();
                return;
            }
            LooperCmd::Rec => {
                if !matches!(self.rec, ActiveRec::None) {
                    self.finish_recording_now();
                    return;
                }
                self.start_rec_new();
                return;
            }
            LooperCmd::Overdub => {
                if matches!(self.rec, ActiveRec::Overdub { .. }) {
                    self.finish_recording_now();
                    return;
                }
                if !matches!(self.rec, ActiveRec::None) {
                    self.finish_recording_now();
                }
                self.start_overdub_selected();
                return;
            }
            LooperCmd::TrackRec(number) => {
                if !matches!(self.rec, ActiveRec::None) {
                    self.finish_recording_now();
                }
                if number >= 1 && number <= self.order.len() {
                    let slot = self.order[number - 1];
                    let id = self.tracks[slot as usize].id;
                    self.selected_id = id;
                    self.start_overdub_on(slot, id);
                } else {
                    self.start_rec_new();
                }
                return;
            }
            _ => {}
        }

        // 仕様: 録音中に別の操作をしたら、録音を終えてからその操作をする
        if !matches!(self.rec, ActiveRec::None) {
            self.finish_recording_now();
        }

        match cmd {
            LooperCmd::PlayStop => {
                if self.loop_len == 0 {
                    return;
                }
                if self.playing && !self.stopping {
                    self.stopping = true;
                } else {
                    self.stopping = false;
                    self.playing = true;
                    self.play_pos = 0;
                }
                self.dirty_events = true;
            }
            LooperCmd::Mute => {
                if let Some(slot) = self.find_slot_by_id(self.selected_id) {
                    self.tracks[slot as usize].muted = !self.tracks[slot as usize].muted;
                    self.dirty_events = true;
                }
            }
            LooperCmd::TrackMute(number) => {
                if number >= 1 && number <= self.order.len() {
                    let slot = self.order[number - 1];
                    self.tracks[slot as usize].muted = !self.tracks[slot as usize].muted;
                    self.dirty_events = true;
                }
            }
            LooperCmd::NextTrack => {
                if self.order.is_empty() {
                    return;
                }
                let next_i = match self.find_order_by_id(self.selected_id) {
                    Some(i) => (i + 1) % self.order.len(),
                    None => 0,
                };
                self.selected_id = self.tracks[self.order[next_i] as usize].id;
                self.dirty_events = true;
            }
            LooperCmd::PrevTrack => {
                if self.order.is_empty() {
                    return;
                }
                let prev_i = match self.find_order_by_id(self.selected_id) {
                    Some(i) => (i + self.order.len() - 1) % self.order.len(),
                    None => self.order.len() - 1,
                };
                self.selected_id = self.tracks[self.order[prev_i] as usize].id;
                self.dirty_events = true;
            }
            LooperCmd::Undo => {
                self.toggle_undo();
            }
            LooperCmd::ClearTrack => {
                self.clear_selected();
            }
            LooperCmd::ClearAll => {
                self.clear_all();
            }
            LooperCmd::Rec
            | LooperCmd::Overdub
            | LooperCmd::TrackRec(_)
            | LooperCmd::RetargetRecToOverdub => {
                unreachable!()
            }
        }
    }

    fn start_rec_new(&mut self) {
        self.commit_undo();
        if self.chunk_free_rx.is_empty() {
            self.notify_memory_full();
            return;
        }
        let prev_selected_id = self.selected_id;
        let prev_selected_slot = self.find_slot_by_id(prev_selected_id).unwrap_or(NONE);

        let Some((slot, id)) = self.alloc_track_slot(false) else {
            self.notify_memory_full();
            return;
        };
        if self.loop_len == 0 {
            self.order.push(slot);
            self.selected_id = id;
            self.play_pos = 0;
            self.playing = false;
            self.stopping = false;
            self.rec_env = 0.0;
            self.tracks[slot as usize].rec_start = 0;
            self.rec = ActiveRec::First { slot };
        } else {
            if !self.playing || self.stopping {
                self.playing = true;
                self.stopping = false;
                self.play_pos = 0;
            }
            self.order.push(slot);
            self.selected_id = id;
            self.rec_env = 0.0;
            self.tracks[slot as usize].rec_start = self.play_pos;
            self.rec = ActiveRec::Track {
                slot,
                prev_selected_slot,
                prev_selected_id,
            };
        }
        self.dirty_events = true;
    }

    fn start_overdub_selected(&mut self) {
        if self.order.is_empty() {
            self.start_rec_new();
            return;
        }
        let Some(slot) = self.find_slot_by_id(self.selected_id) else {
            let slot = self.order[0];
            let id = self.tracks[slot as usize].id;
            self.selected_id = id;
            self.start_overdub_on(slot, id);
            return;
        };
        let id = self.tracks[slot as usize].id;
        self.start_overdub_on(slot, id);
    }

    fn start_overdub_on(&mut self, target_slot: u16, target_id: u64) {
        self.commit_undo();
        if self.chunk_free_rx.is_empty() {
            self.notify_memory_full();
            return;
        }
        let Some((layer_slot, _)) = self.alloc_track_slot(true) else {
            self.notify_memory_full();
            return;
        };
        if !self.playing || self.stopping {
            self.playing = true;
            self.stopping = false;
            self.play_pos = 0;
        }
        self.rec_env = 0.0;
        self.layer_gain = 1.0;
        self.tracks[layer_slot as usize].rec_start = self.play_pos;
        self.rec = ActiveRec::Overdub {
            target_slot,
            target_id,
            layer_slot,
        };
        self.selected_id = target_id;
        self.dirty_events = true;
    }

    /// 短押しの Rec を 2 回踏みの Overdub へ継ぎ目なく付け替える（録音した先頭をそのまま引き継ぐ）
    fn retarget_rec_to_overdub(&mut self) {
        let _ = self.pending_retarget_check;
        match self.rec {
            ActiveRec::Track {
                slot,
                prev_selected_slot,
                prev_selected_id,
            } => {
                if prev_selected_slot == NONE || !self.tracks[prev_selected_slot as usize].in_use {
                    return;
                }
                self.order.retain(|&s| s != slot);
                self.tracks[slot as usize].is_layer = true;
                self.tracks[slot as usize].id = 0;
                self.selected_id = prev_selected_id;
                self.layer_gain = 1.0;
                self.rec = ActiveRec::Overdub {
                    target_slot: prev_selected_slot,
                    target_id: prev_selected_id,
                    layer_slot: slot,
                };
                self.dirty_events = true;
            }
            ActiveRec::First { .. } => {
                // トラックが無いときの重ね録りは最初の録音と同じ
            }
            ActiveRec::None | ActiveRec::Overdub { .. } => {
                // 既に終わっているか重ね録り中なら何もしない
            }
        }
    }

    fn toggle_undo(&mut self) {
        match &mut self.undo {
            UndoSlot::None => {}
            UndoSlot::NewTrack {
                track_slot,
                track_id,
                undone,
            } => {
                let slot = *track_slot;
                let id = *track_id;
                if !*undone {
                    *undone = true;
                    self.order.retain(|&s| s != slot);
                    if self.selected_id == id {
                        self.selected_id =
                            self.order.last().map_or(0, |&s| self.tracks[s as usize].id);
                    }
                    if self.order.is_empty() {
                        // Redo で戻せるよう loop_len は保持しつつ再生だけ止める
                        self.playing = false;
                        self.stopping = false;
                        self.play_gain = 0.0;
                    }
                } else {
                    *undone = false;
                    self.order.push(slot);
                    self.selected_id = id;
                    if self.order.len() == 1 && self.loop_len > 0 {
                        self.playing = true;
                        self.stopping = false;
                    }
                }
                self.dirty_events = true;
            }
            UndoSlot::Overdub { undone, .. } => {
                *undone = !*undone;
                self.dirty_events = true;
            }
        }
    }

    fn clear_selected(&mut self) {
        let Some(pos) = self.find_order_by_id(self.selected_id) else {
            return;
        };
        let slot = self.order.remove(pos);
        let id = self.tracks[slot as usize].id;

        // 消すトラックに紐づく Undo 履歴を掃除する
        let clear_undo = match &self.undo {
            UndoSlot::NewTrack { track_id, .. } => *track_id == id,
            UndoSlot::Overdub { target_id, .. } => *target_id == id,
            UndoSlot::None => false,
        };
        if clear_undo {
            let u = std::mem::replace(&mut self.undo, UndoSlot::None);
            if let UndoSlot::Overdub { layer_slot, .. } = u {
                self.free_track_slot(layer_slot);
            }
        }

        self.free_track_slot(slot);
        if self.order.is_empty() {
            // ほかに Undo で隠れたトラックも無ければ長さを未定に戻す
            let has_hidden = matches!(self.undo, UndoSlot::NewTrack { undone: true, .. });
            if !has_hidden {
                self.loop_len = 0;
                self.play_pos = 0;
            }
            self.playing = false;
            self.stopping = false;
            self.selected_id = 0;
        } else {
            let next_pos = pos.min(self.order.len() - 1);
            self.selected_id = self.tracks[self.order[next_pos] as usize].id;
        }
        self.dirty_events = true;
    }

    fn clear_all(&mut self) {
        self.rec = ActiveRec::None;
        let u = std::mem::replace(&mut self.undo, UndoSlot::None);
        match u {
            UndoSlot::NewTrack {
                track_slot, undone, ..
            } if undone => {
                self.free_track_slot(track_slot);
            }
            UndoSlot::Overdub { layer_slot, .. } => {
                self.free_track_slot(layer_slot);
            }
            _ => {}
        }
        while let Some(s) = self.order.pop() {
            self.free_track_slot(s);
        }
        self.loop_len = 0;
        self.play_pos = 0;
        self.playing = false;
        self.stopping = false;
        self.play_gain = 0.0;
        self.rec_env = 0.0;
        self.layer_gain = 1.0;
        self.selected_id = 0;
        self.memory_full = false;
        self.dirty_events = true;
    }

    fn current_phase(&self) -> LooperPhase {
        match self.rec {
            ActiveRec::First { .. } => LooperPhase::RecFirst,
            ActiveRec::Track { .. } => LooperPhase::RecTrack,
            ActiveRec::Overdub { .. } => LooperPhase::Overdub,
            ActiveRec::None => {
                if self.loop_len == 0 && self.order.is_empty() {
                    LooperPhase::Empty
                } else if self.playing && !self.stopping {
                    LooperPhase::Playing
                } else {
                    LooperPhase::Stopped
                }
            }
        }
    }

    fn publish_shared(&self) {
        self.shared
            .phase
            .store(self.current_phase().as_u8(), Ordering::Relaxed);
        self.shared
            .loop_len
            .store(self.loop_len as u64, Ordering::Relaxed);
        self.shared
            .play_pos
            .store(self.play_pos as u64, Ordering::Relaxed);
        self.shared
            .selected_id
            .store(self.selected_id, Ordering::Relaxed);
        let (can_undo, can_redo) = match &self.undo {
            UndoSlot::None => (false, false),
            UndoSlot::NewTrack { undone, .. } | UndoSlot::Overdub { undone, .. } => {
                (!*undone, *undone)
            }
        };
        self.shared.can_undo.store(can_undo, Ordering::Relaxed);
        self.shared.can_redo.store(can_redo, Ordering::Relaxed);
        self.shared
            .memory_full
            .store(self.memory_full, Ordering::Relaxed);
        self.shared
            .used_chunks
            .store(self.used_chunks as u32, Ordering::Relaxed);
    }

    fn emit_tracks(&mut self) {
        // イベント列に十分な空きが無ければ次のブロックに回す
        if self.event_tx.slots() < self.order.len() + 2 {
            return;
        }
        let _ = self.event_tx.push(LooperEvent::TracksBegin);
        let rec_track_id = match self.rec {
            ActiveRec::First { slot } | ActiveRec::Track { slot, .. } => {
                Some(self.tracks[slot as usize].id)
            }
            _ => None,
        };
        let overdub_target_id = match self.rec {
            ActiveRec::Overdub { target_id, .. } => Some(target_id),
            _ => None,
        };
        let is_playing = self.playing && !self.stopping;
        for &slot in &self.order {
            let t = &self.tracks[slot as usize];
            let state = if rec_track_id == Some(t.id) {
                TrackState::Recording
            } else if overdub_target_id == Some(t.id) {
                TrackState::Overdubbing
            } else if t.muted {
                TrackState::Muted
            } else if is_playing {
                TrackState::Playing
            } else {
                TrackState::Stopped
            };
            let _ = self.event_tx.push(LooperEvent::Track {
                id: t.id,
                muted: t.muted,
                selected: t.id == self.selected_id,
                state,
            });
        }
        let _ = self.event_tx.push(LooperEvent::TracksEnd);
        self.dirty_events = false;
    }
}

fn step_toward(cur: f64, target: f64, step: f64) -> f64 {
    if cur < target {
        (cur + step).min(target)
    } else {
        (cur - step).max(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_cfg(max_chunks: usize) -> LooperConfig {
        LooperConfig {
            sample_rate: 48_000,
            max_chunks,
            reserve_chunks: max_chunks.min(8),
            max_loop_samples: 48_000 * 300,
        }
    }

    fn run(eng: &mut LooperEngine, input: &[f64]) -> Vec<f64> {
        let mut out = vec![0.0; input.len()];
        eng.process(input, &mut out, 1.0);
        out
    }

    #[test]
    fn first_rec_sets_common_length_and_plays_seamlessly() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        assert!(h.send(LooperCmd::Rec));
        let input = vec![0.5; 2000];
        let out_rec = run(&mut eng, &input);
        // 録音中は dry が素通しされる
        assert!(out_rec.iter().all(|&v| (v - 0.5).abs() < 1e-6));

        assert!(h.send(LooperCmd::Rec));
        let out_play = run(&mut eng, &vec![0.0; 2000]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::Playing);
        assert_eq!(eng.loop_len, 2000);
        assert_eq!(snap.tracks.len(), 1);
        assert!(snap.tracks[0].selected);
        // 再生音が出ていること（フェード後の真ん中）
        assert!(
            (out_play[1000] - 0.5).abs() < 1e-3,
            "got {}",
            out_play[1000]
        );
    }

    #[test]
    fn second_track_starts_immediately_without_waiting_and_leaves_unrecorded_silent() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.2; 4000]);
        h.send(LooperCmd::Rec);
        // 頭から 1000 サンプル再生して位置を 1000 にする
        run(&mut eng, &vec![0.0; 1000]);

        // 頭を待たずに 2 本目の録音開始（1000..2000 にだけ 0.3 を録る）
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.3; 1000]);
        h.send(LooperCmd::Rec);
        let snap = h.snapshot();
        assert_eq!(snap.tracks.len(), 2);
        assert_eq!(snap.selected, Some(2));

        // 1 本目をミュートし、頭から再生する
        h.send(LooperCmd::TrackMute(1));
        run(&mut eng, &vec![0.0; 1000]); // pos: 2000..3000 -> 無音区間
        h.send(LooperCmd::PlayStop); // 停止
        run(&mut eng, &vec![0.0; 512]);
        h.send(LooperCmd::PlayStop); // 頭から再生
        let head = run(&mut eng, &vec![0.0; 900]); // 0..900: 未録音なので無音
        let mid = run(&mut eng, &vec![0.0; 1000]); // 900..1900: 1000..1900 に 0.3
        assert!(
            head[500].abs() < 1e-3,
            "録っていない区間が鳴った: {}",
            head[500]
        );
        assert!(
            (mid[600] - 0.3).abs() < 1e-2,
            "2本目が鳴らない: {}",
            mid[600]
        );
    }

    #[test]
    fn overdub_undo_restores_original_audio_and_redo_brings_it_back() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.2; 3000]);
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.0; 500]);

        // 選択中トラック（1 本目）へ重ね録り（0.4 を足す）
        h.send(LooperCmd::Overdub);
        run(&mut eng, &vec![0.4; 2000]);
        h.send(LooperCmd::Overdub);
        // 1 周回して確認（0.2 + 0.4 = 0.6）
        let before_undo = run(&mut eng, &vec![0.0; 3000]);
        let peak = before_undo.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!(
            (peak - 0.6).abs() < 0.05,
            "重ね録りが足されていない: {peak}"
        );

        // Undo で重ねる前の音（0.2）に戻る
        h.send(LooperCmd::Undo);
        run(&mut eng, &vec![0.0; 500]); // フェード完了待ち
        let after_undo = run(&mut eng, &vec![0.0; 3000]);
        let max_undo = after_undo.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!(
            (max_undo - 0.2).abs() < 0.02,
            "Undo で元に戻っていない: {max_undo}"
        );

        // Redo で再び 0.6 に戻る
        h.send(LooperCmd::Undo);
        run(&mut eng, &vec![0.0; 500]);
        let after_redo = run(&mut eng, &vec![0.0; 3000]);
        let max_redo = after_redo.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!(
            (max_redo - 0.6).abs() < 0.05,
            "Redo で戻っていない: {max_redo}"
        );
    }

    #[test]
    fn retarget_rec_to_overdub_keeps_opening_audio_and_track_count() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.2; 4000]);
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.0; 500]);

        // 1 回目の踏み下げ（短押し Rec）で 500 サンプル録り始める
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.35; 500]);
        // 2 回踏みが確定したので RetargetRecToOverdub
        h.send(LooperCmd::RetargetRecToOverdub);
        run(&mut eng, &vec![0.35; 1000]);
        h.send(LooperCmd::Overdub);
        let snap = h.snapshot();
        assert_eq!(snap.tracks.len(), 1, "トラックが増えてしまった");
        assert_eq!(snap.selected, Some(1));
        // 1000..1500（先頭付近から）に 0.2 + 0.35 が入っていること
        h.send(LooperCmd::PlayStop);
        run(&mut eng, &vec![0.0; 512]);
        h.send(LooperCmd::PlayStop);
        let out = run(&mut eng, &vec![0.0; 1200]);
        assert!(
            (out[800] - 0.55).abs() < 0.05,
            "出だしが欠けた: {}",
            out[800]
        );
    }

    #[test]
    fn clearing_all_tracks_resets_loop_length_and_track_selection() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.3; 2000]);
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.0; 100]);
        h.send(LooperCmd::ClearTrack);
        run(&mut eng, &vec![0.0; 100]);
        let snap = h.snapshot();
        assert_eq!(snap.tracks.len(), 0);
        assert_eq!(snap.phase, LooperPhase::Empty);
        assert_eq!(eng.loop_len, 0);
        assert_eq!(snap.selected, None);
    }

    #[test]
    fn recording_finishes_before_applying_another_action() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.3; 1500]);
        // 録音中に PlayStop → 録音を終えて長さを確定してから停止する
        h.send(LooperCmd::PlayStop);
        run(&mut eng, &vec![0.0; 512]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::Stopped);
        assert_eq!(eng.loop_len, 1500);
        assert_eq!(snap.tracks.len(), 1);
    }

    #[test]
    fn memory_limit_finishes_recording_without_stopping_playback() {
        let (mut eng, mut h) = new_looper(test_cfg(2));
        h.send(LooperCmd::Rec);
        // 2 チャンク分（131072 サンプル）を超えて録る
        let chunk = vec![0.25; 48_000];
        run(&mut eng, &chunk);
        run(&mut eng, &chunk);
        run(&mut eng, &chunk);
        let snap = h.snapshot();
        assert!(snap.memory_full, "メモリ上限のフラグが立たなかった");
        assert_eq!(snap.phase, LooperPhase::Playing, "上限到達で再生が止まった");
        assert_eq!(eng.loop_len, 2 * CHUNK_SAMPLES);
    }

    #[test]
    fn max_loop_length_finalizes_automatically() {
        let cfg = LooperConfig {
            sample_rate: 48_000,
            max_chunks: 4,
            reserve_chunks: 4,
            max_loop_samples: 2000,
        };
        let (mut eng, mut h) = new_looper(cfg);
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.3; 3000]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::Playing);
        assert_eq!(eng.loop_len, 2000);
    }

    #[test]
    fn clear_track_with_existing_tracks_keeps_loop_length() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.2; 2000]);
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.0; 100]);
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.4; 500]);
        h.send(LooperCmd::Rec);
        h.send(LooperCmd::ClearTrack); // 2本目を消す
        run(&mut eng, &vec![0.0; 100]);
        let snap = h.snapshot();
        assert_eq!(snap.tracks.len(), 1);
        assert_eq!(eng.loop_len, 2000);
        assert_eq!(snap.selected, Some(1));
    }

    #[test]
    fn track_rec_and_mute_by_number() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        h.send(LooperCmd::TrackRec(1)); // 空なので新規録音
        run(&mut eng, &vec![0.2; 2000]);
        h.send(LooperCmd::Rec);
        run(&mut eng, &vec![0.0; 100]);
        // 1 番は既存なので重ね録りになる
        h.send(LooperCmd::TrackRec(1));
        run(&mut eng, &vec![0.3; 500]);
        h.send(LooperCmd::Overdub);
        let snap = h.snapshot();
        assert_eq!(snap.tracks.len(), 1);
        // 1 番をミュート
        h.send(LooperCmd::TrackMute(1));
        run(&mut eng, &vec![0.0; 512]);
        let snap = h.snapshot();
        assert!(snap.tracks[0].muted);
        assert_eq!(snap.tracks[0].state, TrackState::Muted);
    }
}
