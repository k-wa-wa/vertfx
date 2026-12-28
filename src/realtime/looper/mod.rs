//! オーディオ ルーパー（音声スレッドで回る部分と、制御スレッドのチャンクプール管理）。
//!
//! 音声スレッド（`LooperEngine::process`）はヒープの確保・解放・ロック・I/O を一切行わない。
//! 録音領域は固定長チャンク（256 KiB = 65536 サンプル）のプールとして制御スレッドで先に
//! 全ページへ書き込み（prefault）して `rtrb` で渡し、不要になった分は `rtrb` で制御スレッドへ返して解放する。
//!
//! トラック数に決め打ちの上限は無い。各トラックは `chunk_map`（疎配列）でチャンクを指し、
//! 録音した位置のチャンクだけを使う（無音部分は未割り当てでメモリ消費ゼロ）。
//! 物理上限はメモリ枠（既定 256 MiB = 1024 チャンク）だけで決まる。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use serde::Serialize;

mod merge;
mod recording;
mod storage;
mod undo;
mod wave;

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
/// 1 トラックあたりの粗い波形ピークの点数
pub const WAVE_BINS: usize = 96;
/// 最初の録音中に仮の 1 周とする初期長さ（秒）。いっぱいになるたびに倍にし、最長 `MAX_LOOP_SEC` まで広げる
pub const FIRST_REC_INITIAL_SEC: usize = 8;
/// 波形イベント 1 回分に載せる点数
const WAVE_CHUNK_LEN: usize = 16;
/// 全チャンクが揃ったことを表すビットマスク（`WAVE_BINS / WAVE_CHUNK_LEN = 6`）
const WAVE_FULL_MASK: u8 = (1u8 << (WAVE_BINS / WAVE_CHUNK_LEN)) - 1;
/// 1 ブロックあたりに進めるオーバーダブレイヤーの統合サンプル数
const MERGE_SAMPLES_PER_BLOCK: usize = 4096;
/// 1 ブロックあたりに進める波形再計算のサンプル数の下限・上限（ブロック長 × 4 で調整）
const WAVE_REBUILD_MIN_BUDGET: usize = 128;
const WAVE_REBUILD_MAX_BUDGET: usize = 1024;
/// フェード時間（秒）: 再生・停止・ミュート・録音の継ぎ目・消去・取り消し
const FADE_SEC: f64 = 0.005;
/// 音量つまみの追従時定数（秒）
const LEVEL_SMOOTH_SEC: f64 = 0.02;
/// チャンクやトラックが未割り当てであることを表す印
const NONE: u16 = u16::MAX;
/// コマンド・イベント列の長さ（最大 1024 トラックでも 1 回の全送信が余裕で収まる）
const CMD_QUEUE_LEN: usize = 256;
const EVENT_QUEUE_LEN: usize = 4096;

/// ゼロページ共有を避けるため、全 4 KiB ページへ実際に書き込んで物理ページを確定させる
fn alloc_prefaulted_chunk() -> Box<[f32]> {
    let mut buf = vec![0.0f32; CHUNK_SAMPLES].into_boxed_slice();
    // 4096 バイト = 1024 f32 ごとに非ゼロ値を書いて 0 に戻す（最適化で消されないよう volatile）
    const PAGE_FLOATS: usize = 4096 / std::mem::size_of::<f32>();
    for i in (0..buf.len()).step_by(PAGE_FLOATS) {
        // SAFETY: i < buf.len() で境界内かつ他から参照されない排他所有のバッファ
        unsafe {
            let p = buf.as_mut_ptr().add(i);
            std::ptr::write_volatile(p, 1.0);
            std::ptr::write_volatile(p, 0.0);
        }
    }
    if let Some(last) = buf.last_mut() {
        // SAFETY: last は有効かつ排他所有の参照
        unsafe {
            std::ptr::write_volatile(last, 1.0);
            std::ptr::write_volatile(last, 0.0);
        }
    }
    buf
}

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

/// トラックの粗い波形ピークの差分データ
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WaveUpdate {
    pub rev: u32,
    pub peaks: Vec<u8>,
}

/// 制御スレッドへ送るトラック状態
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TrackSnapshot {
    pub id: u64,
    pub number: usize,
    pub muted: bool,
    pub pending_mute: bool,
    pub selected: bool,
    pub state: TrackState,
    pub wave_rev: u32,
}

/// 10Hz の計測値に載せるルーパー全体のスナップショット
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LooperSnapshot {
    pub phase: LooperPhase,
    /// ループの長さ（秒）。未定なら 0
    pub loop_len: f64,
    /// 今の再生位置（秒）
    pub position: f64,
    /// 最初の録音中の経過（秒）。それ以外は 0
    pub rec_first_elapsed: f64,
    /// 最初の録音中の仮の 1 周の長さ（秒。8 → 16 → 32 → ... → 300）。それ以外は 0
    pub rec_first_window: f64,
    /// 次のループの頭で録音を始める待ち状態かどうか
    pub rec_pending: bool,
    /// 録音待ちのトラック番号（1 始まり）。自動割り当て時は予定の最小空き番号
    pub rec_pending_number: Option<usize>,
    /// 選択中のトラック番号（1 始まり）。無ければ None
    pub selected: Option<usize>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub memory_full: bool,
    pub used_bytes: usize,
    pub max_bytes: usize,
    pub tracks: Vec<TrackSnapshot>,
    /// 前回の取得から変わったトラックの波形だけ（普段は空で送らない）
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub wave_updates: BTreeMap<String, WaveUpdate>,
}

/// 制御スレッドから音声スレッドへ送る基本操作
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LooperAction {
    /// 新しいトラックに録音（録音中なら終了して再生へ）
    Rec,
    /// 選択中のトラックに重ね録り（トラックが無ければ録音と同じ。重ね録り中なら終了）
    Overdub,
    /// 指定番号（1 始まり）のトラックが空なら録音、あれば重ね録り（同じトラックを録音中なら終了）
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
    /// 録音・重ね録り中であれば終了して再生へ移る（そうでなければ何もしない）
    FinishRec,
}

/// 制御スレッドから音声スレッドへ送る命令
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LooperCmd {
    /// 通常の実行（画面操作・2 回踏み・長押し）
    Action(LooperAction),
    /// 短押しとしての実行（あとで `RevertShort` で完全に取り消せるよう直前状態を退避する）
    BeginShort { token: u64, action: LooperAction },
    /// 指定の短押しの結果を完全に取り消す
    RevertShort { token: u64 },
    /// 指定の短押しを別のルーパー操作へ置き換える（最初の録音の確定位置や Overdub への継ぎ目なし切替を一体で扱う）
    ReplaceShort { token: u64, action: LooperAction },
}

/// 音声スレッドから制御スレッドへ送るイベント（固定サイズ・確保なし）
#[derive(Copy, Clone, Debug)]
enum LooperEvent {
    TracksBegin,
    Track {
        id: u64,
        number: u32,
        muted: bool,
        pending_mute: bool,
        selected: bool,
        state: TrackState,
        wave_rev: u32,
    },
    TracksEnd,
    TrackWaveChunk {
        id: u64,
        rev: u32,
        offset: u8,
        data: [u8; WAVE_CHUNK_LEN],
    },
    MemoryFull,
    MaxLengthReached,
}

/// 原子変数で共有する状態（毎ブロック更新・制御スレッドが読む）
pub struct LooperShared {
    phase: AtomicU8,
    loop_len: AtomicU64,
    play_pos: AtomicU64,
    rec_first_elapsed: AtomicU64,
    rec_first_window: AtomicU64,
    rec_pending: AtomicBool,
    rec_pending_number: AtomicU32,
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
            rec_first_elapsed: AtomicU64::new(0),
            rec_first_window: AtomicU64::new(0),
            rec_pending: AtomicBool::new(false),
            rec_pending_number: AtomicU32::new(0),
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

    pub fn rec_pending(&self) -> bool {
        self.rec_pending.load(Ordering::Relaxed)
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
    tracks: Vec<TrackSnapshot>,
    staging_tracks: Vec<TrackSnapshot>,
    waves: HashMap<u64, (u32, [u8; WAVE_BINS])>,
    staging_waves: HashMap<u64, (u32, [u8; WAVE_BINS], u8)>,
    dirty_wave_ids: HashSet<u64>,
    memory_full_notified: bool,
    /// `status_loop` が回収するまで保持するメモリ上限通知フラグ
    pending_memory_full_alert: bool,
    /// `status_loop` が回収するまで保持する最長到達通知フラグ
    pending_max_length_alert: bool,
}

impl LooperHandle {
    /// コマンドを音声スレッドへ送る（先に送信してから補充・回収する）
    pub fn send(&mut self, cmd: LooperCmd) -> bool {
        let ok = self.cmd_tx.push(cmd).is_ok();
        self.maintain();
        ok
    }

    /// 制御スレッド側で不要チャンクを回収し、予備チャンクを全ページ書き込み済みで補充し、イベントを読む
    pub fn maintain(&mut self) {
        // 1. 返ってきた不要チャンクを回収して解放する
        while let Ok(chunk) = self.chunk_trash_rx.pop() {
            drop(chunk);
            self.held_chunks = self.held_chunks.saturating_sub(1);
        }

        // 2. 予備チャンクが足りず上限未満なら、実際に全ページへ書いてから補充する
        let used = self.shared.used_chunks.load(Ordering::Relaxed) as usize;
        let reserve = self.held_chunks.saturating_sub(used);
        let want = self.cfg.reserve_chunks;
        if reserve < want {
            let need = (want - reserve).min(self.cfg.max_chunks.saturating_sub(self.held_chunks));
            for _ in 0..need {
                if self.chunk_free_tx.is_full() {
                    break;
                }
                let buf = alloc_prefaulted_chunk();
                if self.chunk_free_tx.push(buf).is_ok() {
                    self.held_chunks += 1;
                } else {
                    break;
                }
            }
        }

        // 3. イベントを回収する
        while let Ok(ev) = self.event_rx.pop() {
            match ev {
                LooperEvent::TracksBegin => {
                    self.staging_tracks.clear();
                }
                LooperEvent::Track {
                    id,
                    number,
                    muted,
                    pending_mute,
                    selected,
                    state,
                    wave_rev,
                } => {
                    self.staging_tracks.push(TrackSnapshot {
                        id,
                        number: number as usize,
                        muted,
                        pending_mute,
                        selected,
                        state,
                        wave_rev,
                    });
                }
                LooperEvent::TracksEnd => {
                    std::mem::swap(&mut self.tracks, &mut self.staging_tracks);
                    let live_ids: HashSet<u64> = self.tracks.iter().map(|t| t.id).collect();
                    self.waves.retain(|id, _| live_ids.contains(id));
                    self.staging_waves.retain(|id, _| live_ids.contains(id));
                    self.dirty_wave_ids.retain(|id| live_ids.contains(id));
                }
                LooperEvent::TrackWaveChunk {
                    id,
                    rev,
                    offset,
                    data,
                } => {
                    let start = offset as usize * WAVE_CHUNK_LEN;
                    if start + WAVE_CHUNK_LEN <= WAVE_BINS && (offset as usize) < 8 {
                        let entry =
                            self.staging_waves
                                .entry(id)
                                .or_insert((rev, [0u8; WAVE_BINS], 0));
                        if entry.0 != rev {
                            *entry = (rev, [0u8; WAVE_BINS], 0);
                        }
                        entry.1[start..start + WAVE_CHUNK_LEN].copy_from_slice(&data);
                        entry.2 |= 1u8 << offset;
                        if entry.2 == WAVE_FULL_MASK {
                            let (_, peaks, _) = self.staging_waves.remove(&id).unwrap();
                            self.waves.insert(id, (rev, peaks));
                            self.dirty_wave_ids.insert(id);
                        }
                    }
                }
                LooperEvent::MemoryFull => {
                    if !self.memory_full_notified {
                        self.memory_full_notified = true;
                        self.pending_memory_full_alert = true;
                    }
                }
                LooperEvent::MaxLengthReached => {
                    self.pending_max_length_alert = true;
                }
            }
        }
        if !self.shared.memory_full.load(Ordering::Relaxed) {
            self.memory_full_notified = false;
        }
    }

    /// メモリ枠を使い切った瞬間の通知を 1 回だけ取り出す（`status_loop` 用）
    pub fn take_memory_full_alert(&mut self) -> bool {
        self.maintain();
        std::mem::take(&mut self.pending_memory_full_alert)
    }

    /// 最長 5 分に達して録音を自動終了した通知を 1 回だけ取り出す（`status_loop` 用）
    pub fn take_max_length_alert(&mut self) -> bool {
        self.maintain();
        std::mem::take(&mut self.pending_max_length_alert)
    }

    pub fn shared(&self) -> &Arc<LooperShared> {
        &self.shared
    }

    /// 新規接続時に配る全トラックの波形マップを返す
    pub fn all_waves(&mut self) -> BTreeMap<String, WaveUpdate> {
        self.maintain();
        self.tracks
            .iter()
            .filter_map(|t| {
                self.waves.get(&t.id).map(|(rev, peaks)| {
                    (
                        t.id.to_string(),
                        WaveUpdate {
                            rev: *rev,
                            peaks: peaks.to_vec(),
                        },
                    )
                })
            })
            .collect()
    }

    /// 今のスナップショットを返す（波形は前回から変わったトラックだけ載せる）
    pub fn snapshot(&mut self) -> LooperSnapshot {
        self.maintain();
        let rate = self.cfg.sample_rate as f64;
        let selected = self.tracks.iter().find(|t| t.selected).map(|t| t.number);
        let used_chunks = self.shared.used_chunks.load(Ordering::Relaxed) as usize;
        let max_chunks = self.shared.max_chunks.load(Ordering::Relaxed) as usize;
        let chunk_bytes = CHUNK_SAMPLES * std::mem::size_of::<f32>();
        let rec_pending = self.shared.rec_pending.load(Ordering::Relaxed);
        let rec_pending_num_raw = self.shared.rec_pending_number.load(Ordering::Relaxed) as usize;
        let mut wave_updates = BTreeMap::new();
        for id in self.dirty_wave_ids.drain() {
            if let Some((rev, peaks)) = self.waves.get(&id) {
                wave_updates.insert(
                    id.to_string(),
                    WaveUpdate {
                        rev: *rev,
                        peaks: peaks.to_vec(),
                    },
                );
            }
        }
        LooperSnapshot {
            phase: self.shared.phase(),
            loop_len: self.shared.loop_len_samples() as f64 / rate,
            position: self.shared.play_pos_samples() as f64 / rate,
            rec_first_elapsed: self.shared.rec_first_elapsed.load(Ordering::Relaxed) as f64 / rate,
            rec_first_window: self.shared.rec_first_window.load(Ordering::Relaxed) as f64 / rate,
            rec_pending,
            rec_pending_number: (rec_pending && rec_pending_num_raw > 0)
                .then_some(rec_pending_num_raw),
            selected,
            can_undo: self.shared.can_undo.load(Ordering::Relaxed),
            can_redo: self.shared.can_redo.load(Ordering::Relaxed),
            memory_full: self.shared.memory_full.load(Ordering::Relaxed),
            used_bytes: used_chunks * chunk_bytes,
            max_bytes: max_chunks * chunk_bytes,
            tracks: self.tracks.clone(),
            wave_updates,
        }
    }
}

struct TrackSlot {
    in_use: bool,
    id: u64,
    /// トラック番号（1 始まり。オーバーダブレイヤーは 0）
    number: usize,
    muted: bool,
    /// 次のループの頭で `muted` を反転する待ち状態
    pending_mute: bool,
    mute_gain: f64,
    /// 取り消し / 消去のフェード（0..=1）
    vis_gain: f64,
    is_layer: bool,
    rec_written: usize,
    last_written: usize,
    /// 粗い波形ピーク（0..=255）
    wave: [u8; WAVE_BINS],
    wave_rev: u32,
    wave_dirty: bool,
    wave_force_emit: bool,
}

impl Default for TrackSlot {
    fn default() -> Self {
        Self {
            in_use: false,
            id: 0,
            number: 0,
            muted: false,
            pending_mute: false,
            mute_gain: 1.0,
            vis_gain: 1.0,
            is_layer: false,
            rec_written: 0,
            last_written: 0,
            wave: [0; WAVE_BINS],
            wave_rev: 0,
            wave_dirty: false,
            wave_force_emit: false,
        }
    }
}

/// 次のループ頭で開始する録音待ち
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct PendingRec {
    /// 指定トラック番号（`None` なら開始時に最小の空き番号を使う）
    number: Option<usize>,
}

/// 再生音から粗い波形を再計算するブロック分割ジョブ
struct WaveRebuildJob {
    slot: u16,
    id: u64,
    pos: usize,
    acc: [u8; WAVE_BINS],
}

#[derive(Copy, Clone, Debug)]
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

#[derive(Copy, Clone, Debug)]
enum ActiveRec {
    None,
    First {
        slot: u16,
    },
    Track {
        slot: u16,
        prev_selected_slot: u16,
        prev_selected_id: u64,
        /// 1 周（`loop_len` サンプル）録ったら自動的に終えて再生へ移る
        auto_finish: bool,
        remaining: usize,
    },
    Overdub {
        target_slot: u16,
        target_id: u64,
        layer_slot: u16,
    },
}

/// オーバーダブレイヤーを本体へブロック分割で足し込むジョブ
struct MergeJob {
    target_slot: u16,
    target_id: u64,
    layer_slot: u16,
    next_chunk: usize,
    next_offset: usize,
    /// Undo 戻し直後のフェードイン倍率（1.0 に達するまで統合を待つ）
    gain: f64,
}

/// 最初の録音を終えた直後に `target_len` サンプルの入力（ポストロール）を録り、
/// 先頭と滑らかにクロスフェードして継ぎ目の穴と段差を無くす
struct FirstTailCapture {
    slot: u16,
    id: u64,
    len: usize,
    target_len: usize,
    written: usize,
}

/// フェードアウト後に解放するスロット
struct FadingFree {
    slot: u16,
    /// 現在のフェード倍率（1.0 -> 0.0）
    gain: f64,
    /// 消去時点の再生位置（全消去で `playing = false` になってもフェードし切る）
    pos: usize,
    /// 消去時点のループ長
    len: usize,
    /// 消去時点の `play_gain`
    play_gain: f64,
    /// 統合途中のレイヤーなら、まだ本体へ足し込んでいない開始位置 `(chunk, offset)`
    unmerged_from: Option<(usize, usize)>,
}

/// `finish_recording_now` の結果を短押し取り消し用に退避する
#[derive(Copy, Clone, Debug)]
struct RecFinishSnapshot {
    prev_rec: ActiveRec,
    prev_undo: UndoSlot,
    prev_loop_len: usize,
    prev_play_pos: usize,
    prev_playing: bool,
    prev_stopping: bool,
    /// 最初の録音の継ぎ目処理（ポストロール捕捉）を予約したか
    has_first_seam_capture: bool,
    /// Track/Overdub 終了で差し引いたフェード分を戻すサンプル数
    applied_delta_fade: usize,
}

/// 直前の短押しを取り消すための情報（1 スロットのみ保持）
struct PendingShort {
    token: u64,
    /// `BeginShort` から経過したサンプル数（再生位置の補正に使う）
    elapsed: usize,
    /// 実行前に録音中で自動終了させた場合、その復元情報
    finished_rec: Option<RecFinishSnapshot>,
    kind: PendingShortKind,
}

enum PendingShortKind {
    Noop,
    RecWaitSet {
        prev_pending_rec: Option<PendingRec>,
        prev_play_pos: usize,
        prev_playing: bool,
        prev_stopping: bool,
    },
    RecWaitClear {
        prev_pending_rec: PendingRec,
    },
    RecStart {
        slot: u16,
        prev_selected_id: u64,
        prev_loop_len: usize,
        prev_play_pos: usize,
        prev_playing: bool,
        prev_stopping: bool,
        prev_undo: UndoSlot,
        prev_pending_rec: Option<PendingRec>,
    },
    OverdubStart {
        layer_slot: u16,
        prev_selected_id: u64,
        prev_playing: bool,
        prev_play_pos: usize,
        prev_stopping: bool,
        prev_undo: UndoSlot,
        prev_pending_rec: Option<PendingRec>,
    },
    MuteToggle {
        slot: u16,
        was_pending: bool,
        /// 短押し中にループの頭をまたいだか（取り消し時に待ち状態ではなく実状態を戻すため）
        crossed_boundary: bool,
    },
    SelectChange {
        prev_selected_id: u64,
    },
    PlayStopToggle {
        prev_playing: bool,
        prev_stopping: bool,
        prev_play_pos: usize,
        prev_pending_rec: Option<PendingRec>,
        has_saved_mutes: bool,
    },
    UndoToggle {
        prev_undo: UndoSlot,
        prev_selected_id: u64,
        prev_playing: bool,
        prev_stopping: bool,
        prev_play_pos: usize,
        prev_pending_rec: Option<PendingRec>,
    },
    ClearTrackSoft {
        slot: u16,
        prev_selected_id: u64,
        prev_loop_len: usize,
        prev_play_pos: usize,
        prev_playing: bool,
        prev_stopping: bool,
        prev_pending_rec: Option<PendingRec>,
        prev_pending_mute: bool,
        /// 消去対象トラックに紐づいて退避された履歴だけを持つ（別トラックの履歴は触らない）
        cleared_undo: Option<UndoSlot>,
        /// 短押し中のフェードアウト状態（確定時の即解放・取り消し時のフェード復帰に使う）
        soft_pos: usize,
        soft_len: usize,
        soft_play_gain: f64,
        soft_fade: f64,
    },
    ClearAllSoft {
        prev_selected_id: u64,
        prev_loop_len: usize,
        prev_play_pos: usize,
        prev_playing: bool,
        prev_stopping: bool,
        prev_undo: UndoSlot,
        prev_pending_rec: Option<PendingRec>,
        /// 短押し中のフェードアウト状態
        soft_pos: usize,
        soft_len: usize,
        soft_play_gain: f64,
        soft_fade: f64,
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

    chunks: Box<[Option<Box<[f32]>>]>,
    free_chunk_slots: Vec<u16>,
    pending_trash: Vec<u16>,
    /// 解放したチャンクを制御スレッドの回収待ちにせず即再利用するためのローカル予備枠（事前確保）
    local_free: Vec<Box<[f32]>>,
    used_chunks: usize,

    tracks: Box<[TrackSlot]>,
    free_track_slots: Vec<u16>,
    chunk_maps: Box<[u16]>,
    max_loop_chunks: usize,

    order: Vec<u16>,
    /// `ClearAllSoft` 中に退避する元の並び（事前確保）
    saved_order: Vec<u16>,
    next_track_id: u64,
    selected_id: u64,

    loop_len: usize,
    play_pos: usize,
    playing: bool,
    play_gain: f64,
    stopping: bool,

    rec: ActiveRec,
    /// 最初の録音中の仮の 1 周の長さ（サンプル数。それ以外は 0）
    rec_first_win_samples: usize,
    /// 次のループ頭で始める録音待ち
    pending_rec: Option<PendingRec>,
    /// 短押し取り消しで `pending_mute` を戻すための退避領域（事前確保）
    saved_pending_mutes: Vec<u16>,
    rec_env: f64,
    undo: UndoSlot,
    layer_gain: f64,
    /// 録音中の重ね録り層の再生倍率（Undo 取り消しからの再開時に 0 からフェードインする）
    active_layer_gain: f64,
    /// ミュート中のトラックへ `short=Rec → Overdub` 切替した際、既に鳴っていた録音を 5ms で絞る倍率
    active_layer_fade_out: f64,

    /// 分割マージ待ちのオーバーダブレイヤー（事前確保）
    pending_merges: Vec<MergeJob>,
    /// 波形ピークの再計算ジョブ（事前確保）
    wave_rebuilds: Vec<WaveRebuildJob>,
    /// 録音中の波形を約 10Hz で送るためのカウンタ
    wave_emit_countdown: usize,
    /// 消去フェードアウト後に解放するスロット（事前確保）
    fading_frees: Vec<FadingFree>,
    /// 最初の録音の終了を取り消した際に、鳴っていた再生音をフェードアウトする（slot, pos, len, gain）
    first_fade_out: Option<(u16, usize, usize, f64)>,
    /// `first_fade_out` 完了後に継ぎ目を加工前へ戻す予約（フェード中の波形飛び防止）
    pending_first_seam_restore: Option<(u16, u64, usize)>,
    /// 最初の録音直後のポストロール捕捉
    first_tail_capture: Option<FirstTailCapture>,
    /// 常に直近 `fade_len` サンプルの入力を覚えておくリングバッファ（プリロール用）
    pre_roll: Box<[f32]>,
    pre_roll_head: usize,
    /// 最初の録音開始時点に退避したプリロール
    first_pre_roll: Box<[f32]>,
    /// 最初の録音終了後に捕捉したポストロールと元の先頭サンプル
    first_post_roll: Box<[f32]>,
    first_orig_head: Box<[f32]>,
    /// 短押しで録音を終えた直後の入力を保持し、取り消し時に途切れなく復元する（最大 1 秒）
    rec_gap_buf: Box<[f32]>,
    rec_gap_active: bool,
    rec_gap_written: usize,
    rec_gap_overflow: bool,
    /// `rec_gap_buf` があふれた場合の最初の録音再開時のフェードイン残りサンプル数
    first_fade_in_rem: usize,
    /// 短押しの取り消し用（1 回分）
    pending_short: Option<PendingShort>,

    /// 直近 `fade_len` サンプルに今回書き足した差分（1 周超えで前の周を削らずに絞る）
    recent_deltas: Box<[(usize, f32)]>,
    recent_head: usize,
    recent_count: usize,
    /// `First` の継ぎ目処理を `RevertShort` で元に戻すための退避
    saved_first_slot: u16,
    saved_first_id: u64,
    saved_first_head: Box<[f32]>,
    saved_first_head_len: usize,
    saved_first_tail: Box<[f32]>,
    saved_first_tail_len: usize,
    /// `First` の終了直前の波形と仮ウィンドウ長（`RevertShort` で復元するため退避）
    saved_first_wave: [u8; WAVE_BINS],
    saved_first_wave_slot: u16,
    saved_first_wave_id: u64,
    saved_first_wave_win: usize,
    /// `RevertShort` で差し戻す直近フェードの係数記録
    last_delta_fade: Box<[(usize, f32)]>,

    level_lin: f64,
    fade_step: f64,
    fade_len: usize,
    level_coef: f64,
    memory_full: bool,
    dirty_events: bool,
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
        local_free: Vec::with_capacity(cfg.reserve_chunks.max(1)),
        used_chunks: 0,
        tracks,
        free_track_slots,
        chunk_maps,
        max_loop_chunks,
        order: Vec::with_capacity(max_chunks),
        saved_order: Vec::with_capacity(max_chunks),
        next_track_id: 1,
        selected_id: 0,
        loop_len: 0,
        play_pos: 0,
        playing: false,
        play_gain: 0.0,
        stopping: false,
        rec: ActiveRec::None,
        rec_first_win_samples: 0,
        pending_rec: None,
        saved_pending_mutes: Vec::with_capacity(max_chunks),
        rec_env: 0.0,
        undo: UndoSlot::None,
        layer_gain: 1.0,
        active_layer_gain: 1.0,
        active_layer_fade_out: 0.0,
        pending_merges: Vec::with_capacity(max_chunks),
        wave_rebuilds: Vec::with_capacity(max_chunks),
        wave_emit_countdown: cfg.sample_rate / 10,
        fading_frees: Vec::with_capacity(max_chunks),
        first_fade_out: None,
        pending_first_seam_restore: None,
        first_tail_capture: None,
        pre_roll: vec![0.0f32; fade_len].into_boxed_slice(),
        pre_roll_head: 0,
        first_pre_roll: vec![0.0f32; fade_len].into_boxed_slice(),
        first_post_roll: vec![0.0f32; fade_len].into_boxed_slice(),
        first_orig_head: vec![0.0f32; fade_len].into_boxed_slice(),
        rec_gap_buf: vec![0.0f32; cfg.sample_rate.max(1)].into_boxed_slice(),
        rec_gap_active: false,
        rec_gap_written: 0,
        rec_gap_overflow: false,
        first_fade_in_rem: 0,
        pending_short: None,
        recent_deltas: vec![(0usize, 0.0f32); fade_len].into_boxed_slice(),
        recent_head: 0,
        recent_count: 0,
        saved_first_slot: NONE,
        saved_first_id: 0,
        saved_first_head: vec![0.0f32; fade_len].into_boxed_slice(),
        saved_first_head_len: 0,
        saved_first_tail: vec![0.0f32; fade_len].into_boxed_slice(),
        saved_first_tail_len: 0,
        saved_first_wave: [0; WAVE_BINS],
        saved_first_wave_slot: NONE,
        saved_first_wave_id: 0,
        saved_first_wave_win: 0,
        last_delta_fade: vec![(0usize, 0.0f32); fade_len].into_boxed_slice(),
        level_lin: 1.0,
        fade_step: 1.0 / fade_len as f64,
        fade_len,
        level_coef: (-1.0 / (LEVEL_SMOOTH_SEC * fs)).exp(),
        memory_full: false,
        dirty_events: true,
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
        waves: HashMap::new(),
        staging_waves: HashMap::new(),
        dirty_wave_ids: HashSet::new(),
        memory_full_notified: false,
        pending_memory_full_alert: false,
        pending_max_length_alert: false,
    };
    handle.maintain();

    (engine, handle)
}

impl LooperEngine {
    /// 音声スレッドからブロックごとに呼ばれる。ヒープ確保・解放・ロック・I/O なし
    pub fn process(&mut self, input: &[f64], output: &mut [f64], level_lin_target: f64) {
        self.flush_trash();
        self.poll_commands();
        self.step_merges(MERGE_SAMPLES_PER_BLOCK);
        let n = input.len();
        let wave_budget = (n * 4).clamp(WAVE_REBUILD_MIN_BUDGET, WAVE_REBUILD_MAX_BUDGET);
        self.step_wave_rebuilds(wave_budget);
        for j in 0..n {
            self.level_lin =
                level_lin_target + (self.level_lin - level_lin_target) * self.level_coef;
            let dry = input[j];
            let loop_sample = self.tick_sample(dry);
            output[j] = dry + loop_sample * self.level_lin;
        }
        let emit_interval = (self.cfg.sample_rate / 10).max(1);
        let periodic_wave = if self.wave_emit_countdown <= n {
            self.wave_emit_countdown = emit_interval;
            true
        } else {
            self.wave_emit_countdown -= n;
            false
        };

        self.publish_shared();
        self.emit_waves(periodic_wave);
        if self.dirty_events {
            self.emit_tracks();
        }
    }

    /// 1 サンプル進める（再生音の合計を返す）
    fn tick_sample(&mut self, dry: f64) -> f64 {
        let fade_step = self.fade_step;

        // プリロール用のリングバッファを常に更新する（最初の録音を始めた直前 `fade_len` サンプル）
        if !self.pre_roll.is_empty() {
            self.pre_roll[self.pre_roll_head] = dry as f32;
            self.pre_roll_head += 1;
            if self.pre_roll_head >= self.pre_roll.len() {
                self.pre_roll_head = 0;
            }
        }

        // 消去フェードアウト中のスロットと、最初の録音取り消し直後の残響を進める
        let mut fading_sum = 0.0f64;

        // 短押しで録音を終えた直後の入力を控える（取り消し時の途切れ・段差・長さずれ防止）
        if self.rec_gap_active {
            if self.rec_gap_written < self.rec_gap_buf.len() {
                self.rec_gap_buf[self.rec_gap_written] = dry as f32;
                self.rec_gap_written += 1;
            } else {
                self.rec_gap_overflow = true;
            }
        }

        // 短押し中の経過カウントと、ソフト消去（ClearTrack / ClearAll）のフェードアウト
        if let Some(mut p) = self.pending_short.take() {
            p.elapsed += 1;
            match &mut p.kind {
                PendingShortKind::ClearTrackSoft {
                    slot,
                    cleared_undo,
                    soft_pos,
                    soft_len,
                    soft_play_gain,
                    soft_fade,
                    ..
                } => {
                    let s = *slot;
                    let len = *soft_len;
                    let pg = *soft_play_gain;
                    let pos = *soft_pos;
                    let prev_fade = *soft_fade;
                    if prev_fade > 0.0 && len > 0 && pg > 0.0 {
                        let next_g = step_toward(prev_fade, 0.0, fade_step);
                        *soft_fade = next_g;
                        *soft_pos = if pos + 1 >= len { 0 } else { pos + 1 };
                        if next_g > 0.0 && self.tracks[s as usize].in_use {
                            let mg = self.tracks[s as usize].mute_gain;
                            if mg > 0.0 {
                                let cno = pos / CHUNK_SAMPLES;
                                let off = pos % CHUNK_SAMPLES;
                                let tid = self.tracks[s as usize].id;
                                let mut sample =
                                    self.read_track_with_unmerged(s, tid, pos, cno, off);
                                if let Some(UndoSlot::Overdub {
                                    layer_slot,
                                    undone: false,
                                    ..
                                }) = *cleared_undo
                                    && self.layer_gain > 0.0
                                {
                                    sample += self.read_sample_at(layer_slot, cno, off) as f64
                                        * self.layer_gain;
                                }
                                fading_sum += sample * next_g * mg * pg;
                            }
                        }
                    }
                }
                PendingShortKind::ClearAllSoft {
                    prev_undo,
                    soft_pos,
                    soft_len,
                    soft_play_gain,
                    soft_fade,
                    ..
                } => {
                    let len = *soft_len;
                    let pg = *soft_play_gain;
                    let pos = *soft_pos;
                    let prev_fade = *soft_fade;
                    if prev_fade > 0.0 && len > 0 && pg > 0.0 {
                        let next_g = step_toward(prev_fade, 0.0, fade_step);
                        *soft_fade = next_g;
                        *soft_pos = if pos + 1 >= len { 0 } else { pos + 1 };
                        if next_g > 0.0 {
                            let cno = pos / CHUNK_SAMPLES;
                            let off = pos % CHUNK_SAMPLES;
                            let (ov_target, ov_layer) = match *prev_undo {
                                UndoSlot::Overdub {
                                    target_id,
                                    layer_slot,
                                    undone: false,
                                    ..
                                } if self.layer_gain > 0.0 => (target_id, layer_slot),
                                _ => (0, NONE),
                            };
                            for i in 0..self.saved_order.len() {
                                let s = self.saved_order[i];
                                let mg = self.tracks[s as usize].mute_gain;
                                if mg > 0.0 {
                                    let tid = self.tracks[s as usize].id;
                                    let mut sample =
                                        self.read_track_with_unmerged(s, tid, pos, cno, off);
                                    if tid == ov_target && ov_layer != NONE {
                                        sample += self.read_sample_at(ov_layer, cno, off) as f64
                                            * self.layer_gain;
                                    }
                                    fading_sum += sample * next_g * mg * pg;
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            self.pending_short = Some(p);
        }

        if let Some((slot, pos, len, gain)) = self.first_fade_out {
            let next_gain = step_toward(gain, 0.0, fade_step);
            if next_gain <= 0.0 || len == 0 || !self.tracks[slot as usize].in_use {
                self.first_fade_out = None;
                if let Some((rs, rid, rlen)) = self.pending_first_seam_restore
                    && rs == slot
                {
                    self.pending_first_seam_restore = None;
                    self.restore_first_seam(rs, rid, rlen);
                }
            } else {
                fading_sum += self.read_sample(slot, pos) as f64 * next_gain;
                let next_pos = if pos + 1 >= len { 0 } else { pos + 1 };
                self.first_fade_out = Some((slot, next_pos, len, next_gain));
            }
        }
        let mut fi = 0;
        while fi < self.fading_frees.len() {
            let slot = self.fading_frees[fi].slot;
            let len = self.fading_frees[fi].len;
            let pos = self.fading_frees[fi].pos;
            let pg = self.fading_frees[fi].play_gain;
            let unmerged_from = self.fading_frees[fi].unmerged_from;
            let g = step_toward(self.fading_frees[fi].gain, 0.0, fade_step);
            self.fading_frees[fi].gain = g;
            if g <= 0.0 || len == 0 || pg <= 0.0 || !self.tracks[slot as usize].in_use {
                self.fading_frees.remove(fi);
                self.free_track_slot(slot);
                continue;
            }
            let cno = pos / CHUNK_SAMPLES;
            let off = pos % CHUNK_SAMPLES;
            let active = match unmerged_from {
                None => true,
                Some((mc, mo)) => cno > mc || (cno == mc && off >= mo),
            };
            if active {
                fading_sum += self.read_sample_at(slot, cno, off) as f64 * g * pg;
            }
            self.fading_frees[fi].pos = if pos + 1 >= len { 0 } else { pos + 1 };
            fi += 1;
        }

        // 1. 最初の録音中（長さ未定。先頭の穴を防ぐため減衰せず素の入力をそのまま録る）
        if let ActiveRec::First { slot } = self.rec {
            let sample = if self.first_fade_in_rem > 0 {
                self.rec_env = step_toward(self.rec_env, 1.0, fade_step);
                self.first_fade_in_rem -= 1;
                (dry * self.rec_env) as f32
            } else {
                dry as f32
            };
            let ok = self.add_sample(slot, self.play_pos, sample);
            if ok {
                let rec_pos = self.play_pos;
                let t = &mut self.tracks[slot as usize];
                t.rec_written += 1;
                t.last_written = rec_pos + 1;
                self.update_first_wave_bin(slot, rec_pos, sample.abs() as f64);
                self.play_pos += 1;
                if self.play_pos >= self.cfg.max_loop_samples {
                    self.commit_pending_short();
                    let _ = self.event_tx.push(LooperEvent::MaxLengthReached);
                    self.finish_recording_now();
                }
            } else {
                self.notify_memory_full();
                if self.play_pos > 0 {
                    self.commit_pending_short();
                    self.finish_recording_now();
                } else {
                    self.abort_empty_first_rec(slot);
                }
            }
            return fading_sum;
        }

        // 2. ループ長が決まっていない、または生きているトラックが 0 本（Undo 中を含む）
        if self.loop_len == 0 || self.order.is_empty() {
            self.play_gain = step_toward(self.play_gain, 0.0, fade_step);
            // Undo / ClearTrack でトラックが 0 本になっても、最初の録音直後のポストロール捕捉は実時間どおり完了させる
            self.step_first_tail_capture(dry);
            if self.play_gain > 0.0 && self.loop_len > 0 {
                // Undo された唯一のトラックのフェードアウト残響を流す（mute_gain で絞る）。
                // 分岐 4 と同じ音量式（vis_gain * mute_gain * play_gain）に揃え、位置も進めて取り消し時の段差を防ぐ。
                if let UndoSlot::NewTrack {
                    track_slot,
                    undone: true,
                    ..
                } = self.undo
                {
                    let t = &self.tracks[track_slot as usize];
                    let vg = t.vis_gain * t.mute_gain * self.play_gain;
                    let sample = if vg > 0.0 {
                        self.read_sample(track_slot, self.play_pos) as f64 * vg
                    } else {
                        0.0
                    };
                    self.play_pos += 1;
                    if self.play_pos >= self.loop_len {
                        self.play_pos = 0;
                    }
                    return fading_sum + sample;
                }
            } else if let UndoSlot::NewTrack {
                track_slot,
                undone: true,
                ..
            } = self.undo
            {
                // play_gain が 0 に落ち切った時点で vis_gain も 0 にし、後の自動終了・確定時に再発音させない
                self.tracks[track_slot as usize].vis_gain = 0.0;
            }
            return fading_sum;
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

        // 4. 再生中の合算（`fading_sum` には `self.play_gain` を掛けない）
        let mut sum = 0.0f64;
        if self.play_gain > 0.0 {
            let pos = self.play_pos;
            let cno = pos / CHUNK_SAMPLES;
            let off = pos % CHUNK_SAMPLES;
            let has_merges = !self.pending_merges.is_empty();
            if has_merges {
                for job in &mut self.pending_merges {
                    if job.gain < 1.0 {
                        job.gain = step_toward(job.gain, 1.0, fade_step);
                    }
                }
            }
            let (layer_slot, layer_target_id, layer_undone) = self.active_undo_layer();
            let (active_layer_slot, active_layer_target) = match self.rec {
                ActiveRec::Overdub {
                    layer_slot,
                    target_id,
                    ..
                } => (layer_slot, target_id),
                _ => (NONE, 0),
            };

            if layer_slot != NONE {
                let target = if layer_undone { 0.0 } else { 1.0 };
                self.layer_gain = step_toward(self.layer_gain, target, fade_step);
            }
            if active_layer_slot != NONE {
                self.active_layer_gain = step_toward(self.active_layer_gain, 1.0, fade_step);
            }

            for i in 0..self.order.len() {
                let slot = self.order[i];
                let t = &mut self.tracks[slot as usize];
                let m_target = if t.muted { 0.0 } else { 1.0 };
                t.mute_gain = step_toward(t.mute_gain, m_target, fade_step);
                t.vis_gain = step_toward(t.vis_gain, 1.0, fade_step);
                let g = t.mute_gain * t.vis_gain;
                let tid = t.id;
                if tid == active_layer_target
                    && active_layer_slot != NONE
                    && self.active_layer_gain > 0.0
                    && self.active_layer_fade_out > 0.0
                {
                    let g_bypass = (1.0 - g).max(0.0) * self.active_layer_fade_out;
                    if g_bypass > 0.0 {
                        sum += self.read_sample_at(active_layer_slot, cno, off) as f64
                            * self.active_layer_gain
                            * g_bypass;
                    }
                    self.active_layer_fade_out =
                        step_toward(self.active_layer_fade_out, 0.0, fade_step);
                }
                if g <= 0.0 {
                    continue;
                }
                let mut s = self.read_sample_at(slot, cno, off) as f64;
                // マージ待ちの未統合部分だけを足す（二重加算防止）
                if has_merges {
                    for job in &self.pending_merges {
                        if job.target_id == tid && self.is_unmerged(job, pos) {
                            s += self.read_sample_at(job.layer_slot, cno, off) as f64 * job.gain;
                        }
                    }
                }
                if tid == layer_target_id && layer_slot != NONE && self.layer_gain > 0.0 {
                    s += self.read_sample_at(layer_slot, cno, off) as f64 * self.layer_gain;
                }
                if tid == active_layer_target
                    && active_layer_slot != NONE
                    && self.active_layer_gain > 0.0
                {
                    s += self.read_sample_at(active_layer_slot, cno, off) as f64
                        * self.active_layer_gain;
                }
                sum += s * g;
            }
            // Undo で隠した NewTrack のフェードアウト尾を足す（mute_gain で絞る）
            if let UndoSlot::NewTrack {
                track_slot,
                undone: true,
                ..
            } = self.undo
            {
                let t = &mut self.tracks[track_slot as usize];
                t.vis_gain = step_toward(t.vis_gain, 0.0, fade_step);
                let vg = t.vis_gain * t.mute_gain;
                if vg > 0.0 {
                    sum += self.read_sample_at(track_slot, cno, off) as f64 * vg;
                }
            }
            sum *= self.play_gain;
        }
        sum += fading_sum;

        // 最初の録音終了直後のポストロール捕捉（再生位置がまだ先頭 `f` サンプル内）
        self.step_first_tail_capture(dry);

        // 5. 2 本目以降の録音 / 重ね録りの書き込み（再生後に足すことで 1 周目は二重にならず、2 周目で重なる）
        let mut auto_finished = false;
        match self.rec {
            ActiveRec::Track {
                slot,
                auto_finish,
                remaining,
                ..
            } => {
                self.rec_env = step_toward(self.rec_env, 1.0, fade_step);
                let sample = (dry * self.rec_env) as f32;
                let pos = self.play_pos;
                if self.add_sample(slot, pos, sample) {
                    self.record_delta(pos, sample);
                    let t = &mut self.tracks[slot as usize];
                    t.rec_written += 1;
                    t.last_written = pos + 1;
                    self.update_wave_bin(slot, pos, sample.abs() as f64);
                    if auto_finish {
                        let next_rem = remaining.saturating_sub(1);
                        if next_rem == 0 {
                            auto_finished = true;
                        } else if let ActiveRec::Track { remaining, .. } = &mut self.rec {
                            *remaining = next_rem;
                        }
                    }
                } else {
                    self.commit_pending_short();
                    self.notify_memory_full();
                    self.finish_recording_now();
                }
            }
            ActiveRec::Overdub {
                target_slot,
                layer_slot,
                ..
            } => {
                self.rec_env = step_toward(self.rec_env, 1.0, fade_step);
                let sample = (dry * self.rec_env) as f32;
                let pos = self.play_pos;
                if self.add_sample(layer_slot, pos, sample) {
                    self.record_delta(pos, sample);
                    let t = &mut self.tracks[layer_slot as usize];
                    t.rec_written += 1;
                    t.last_written = pos + 1;
                    let base = self.read_sample(target_slot, pos) as f64;
                    let ov = self.read_sample(layer_slot, pos) as f64;
                    self.update_wave_bin(target_slot, pos, (base + ov).abs());
                } else {
                    self.commit_pending_short();
                    self.notify_memory_full();
                    self.finish_recording_now();
                }
            }
            ActiveRec::None | ActiveRec::First { .. } => {}
        }

        // 6. 位置を進める（1 周で自動終了する録音と、次の頭での待ち切替をサンプル単位で揃える）
        let mut wrapped = false;
        if self.playing {
            self.play_pos += 1;
            if self.play_pos >= self.loop_len {
                self.play_pos = 0;
                wrapped = true;
            }
        }
        if auto_finished {
            // ミュート・選択変更の短押しは録音終了と衝突しないので、頭をまたいだ後の取り消しに備えて保持する
            let keep_short = matches!(
                self.pending_short.as_ref().map(|p| &p.kind),
                Some(PendingShortKind::MuteToggle { .. } | PendingShortKind::SelectChange { .. })
            );
            if !keep_short {
                self.commit_pending_short();
            }
            self.finish_recording_now();
        }
        if wrapped {
            self.on_loop_boundary();
        }

        sum
    }

    fn poll_commands(&mut self) {
        while let Ok(cmd) = self.cmd_rx.pop() {
            match cmd {
                LooperCmd::Action(action) => {
                    self.commit_pending_short();
                    let _ = self.exec_action(action, None);
                }
                LooperCmd::BeginShort { token, action } => {
                    self.commit_pending_short();
                    if let Some((kind, finished_rec)) = self.exec_action(action, Some(token)) {
                        self.pending_short = Some(PendingShort {
                            token,
                            elapsed: 0,
                            finished_rec,
                            kind,
                        });
                    }
                }
                LooperCmd::RevertShort { token } => {
                    self.revert_short(token);
                }
                LooperCmd::ReplaceShort { token, action } => {
                    self.replace_short(token, action);
                }
            }
        }
    }

    fn current_phase(&self) -> LooperPhase {
        match self.rec {
            ActiveRec::First { .. } => LooperPhase::RecFirst,
            ActiveRec::Track { .. } => LooperPhase::RecTrack,
            ActiveRec::Overdub { .. } => LooperPhase::Overdub,
            ActiveRec::None => {
                if self.order.is_empty() {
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
        let phase = self.current_phase();
        self.shared.phase.store(phase.as_u8(), Ordering::Relaxed);
        // 全トラックが無い（唯一の録音を取り消した直後を含む）ときは長さも 0 として公開する
        let public_len = if self.order.is_empty() {
            0
        } else {
            self.loop_len as u64
        };
        let public_pos = if public_len == 0 {
            0
        } else {
            self.play_pos as u64
        };
        let (rec_first_elapsed, rec_first_window) = if matches!(self.rec, ActiveRec::First { .. }) {
            (self.play_pos as u64, self.rec_first_win_samples as u64)
        } else {
            (0, 0)
        };
        self.shared.loop_len.store(public_len, Ordering::Relaxed);
        self.shared.play_pos.store(public_pos, Ordering::Relaxed);
        self.shared
            .rec_first_elapsed
            .store(rec_first_elapsed, Ordering::Relaxed);
        self.shared
            .rec_first_window
            .store(rec_first_window, Ordering::Relaxed);
        let pending_num = self.pending_rec_number().unwrap_or(0) as u32;
        self.shared
            .rec_pending
            .store(self.pending_rec.is_some(), Ordering::Relaxed);
        self.shared
            .rec_pending_number
            .store(pending_num, Ordering::Relaxed);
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
                number: t.number as u32,
                muted: t.muted,
                pending_mute: t.pending_mute,
                selected: t.id == self.selected_id,
                state,
                wave_rev: t.wave_rev,
            });
        }
        let _ = self.event_tx.push(LooperEvent::TracksEnd);
        self.dirty_events = false;
    }

    /// 変わったトラックの粗い波形ピークだけを送る（録音中は周期的、確定時は即時）
    fn emit_waves(&mut self, periodic: bool) {
        let chunks = WAVE_BINS / WAVE_CHUNK_LEN;
        let tail_slot = self.first_tail_capture.as_ref().map(|c| c.slot);
        for i in 0..self.order.len() {
            let slot = self.order[i];
            let pending_final_wave =
                tail_slot == Some(slot) || self.wave_rebuilds.iter().any(|j| j.slot == slot);
            let should_send = {
                let t = &self.tracks[slot as usize];
                t.wave_dirty && (t.wave_force_emit || (periodic && !pending_final_wave))
            };
            if !should_send {
                continue;
            }
            if self.event_tx.slots() < chunks {
                break;
            }
            let (id, rev, wave) = {
                let t = &mut self.tracks[slot as usize];
                t.wave_rev = t.wave_rev.wrapping_add(1).max(1);
                t.wave_dirty = false;
                t.wave_force_emit = false;
                (t.id, t.wave_rev, t.wave)
            };
            self.dirty_events = true;
            for c in 0..chunks {
                let start = c * WAVE_CHUNK_LEN;
                let mut data = [0u8; WAVE_CHUNK_LEN];
                data.copy_from_slice(&wave[start..start + WAVE_CHUNK_LEN]);
                let _ = self.event_tx.push(LooperEvent::TrackWaveChunk {
                    id,
                    rev,
                    offset: c as u8,
                    data,
                });
            }
        }
    }
}

fn step_toward(cur: f64, target: f64, step: f64) -> f64 {
    if cur < target {
        (cur + step).min(target)
    } else {
        (cur - step).max(target)
    }
}

/// `prev_play_pos` から `elapsed` サンプル進んだ位置をループ長で折り返す
fn advance_pos(prev_play_pos: usize, elapsed: usize, loop_len: usize) -> usize {
    (prev_play_pos + (elapsed % loop_len)) % loop_len
}

/// 最初の録音中の初期ウィンドウ長（サンプル数）
fn first_rec_initial_samples(sample_rate: usize, max_loop_samples: usize) -> usize {
    sample_rate
        .saturating_mul(FIRST_REC_INITIAL_SEC)
        .max(1)
        .min(max_loop_samples.max(1))
}

/// 最初の録音中の経過サンプル数に対応する仮ウィンドウ長（8s → 16s → ... → 最長）
fn first_rec_window_for(elapsed: usize, sample_rate: usize, max_loop_samples: usize) -> usize {
    let cap = max_loop_samples.max(1);
    let mut win = first_rec_initial_samples(sample_rate, cap);
    while elapsed >= win && win < cap {
        win = win.saturating_mul(2).min(cap);
    }
    win
}


#[cfg(test)]
mod tests;
#[cfg(test)]
mod matrix_tests;
