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

    fn map_idx(&self, track_slot: u16, chunk_no: usize) -> usize {
        track_slot as usize * self.max_loop_chunks + chunk_no
    }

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

    fn has_free_chunk(&self) -> bool {
        !self.chunk_free_rx.is_empty() || !self.local_free.is_empty()
    }

    fn alloc_chunk(&mut self) -> Option<u16> {
        let slot = self.free_chunk_slots.pop()?;
        let buf = if let Ok(buf) = self.chunk_free_rx.pop() {
            buf
        } else if let Some(mut buf) = self.local_free.pop() {
            buf.fill(0.0);
            buf
        } else {
            self.free_chunk_slots.push(slot);
            return None;
        };
        self.chunks[slot as usize] = Some(buf);
        self.used_chunks += 1;
        Some(slot)
    }

    fn free_chunk(&mut self, slot: u16) {
        if slot == NONE {
            return;
        }
        if let Some(buf) = self.chunks[slot as usize].take() {
            // 予備枠内なら制御スレッドの回収待ちにせず手元へ戻す（メモリ満杯→全消去直後の録音を通す）
            if self.local_free.len() < self.local_free.capacity() {
                self.local_free.push(buf);
                self.free_chunk_slots.push(slot);
                self.used_chunks = self.used_chunks.saturating_sub(1);
                self.memory_full = false;
                return;
            }
            if !self.chunk_trash_tx.is_full() {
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
            } else {
                self.chunks[slot as usize] = Some(buf);
            }
        }
        self.pending_trash.push(slot);
    }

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

    #[inline]
    fn read_sample_at(&self, track_slot: u16, cno: usize, off: usize) -> f32 {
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
        buf[off]
    }

    fn read_sample(&self, track_slot: u16, pos: usize) -> f32 {
        self.read_sample_at(track_slot, pos / CHUNK_SAMPLES, pos % CHUNK_SAMPLES)
    }

    fn write_sample(&mut self, track_slot: u16, pos: usize, val: f32) -> bool {
        let cno = pos / CHUNK_SAMPLES;
        let Some(cslot) = self.ensure_chunk(track_slot, cno) else {
            return false;
        };
        let Some(buf) = self.chunks[cslot as usize].as_mut() else {
            return false;
        };
        buf[pos % CHUNK_SAMPLES] = val;
        true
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

    fn record_delta(&mut self, pos: usize, val: f32) {
        let cap = self.recent_deltas.len();
        if cap == 0 {
            return;
        }
        self.recent_deltas[self.recent_head] = (pos, val);
        self.recent_head = (self.recent_head + 1) % cap;
        if self.recent_count < cap {
            self.recent_count += 1;
        }
    }

    fn clear_deltas(&mut self) {
        self.recent_head = 0;
        self.recent_count = 0;
    }

    /// 今回書き足した直近の差分だけを `1 -> 0` で絞り、前の周の音は一切削らない
    fn fade_out_recent_deltas(&mut self, track_slot: u16, written: usize) -> usize {
        let cap = self.recent_deltas.len();
        let f = self.recent_count.min(written / 2).min(cap);
        if f == 0 {
            return 0;
        }
        for i in 0..f {
            let back = f - 1 - i;
            let idx = (self.recent_head + cap - 1 - back) % cap;
            let (pos, delta) = self.recent_deltas[idx];
            // i = 0 はまだ 1.0 倍（引く量 0）、i = f - 1 で 0.0 倍（引く量 delta）
            let sub = delta * (i as f32 / f as f32);
            self.last_delta_fade[i] = (pos, sub);
            let _ = self.add_sample(track_slot, pos, -sub);
        }
        f
    }

    fn restore_delta_fade(&mut self, track_slot: u16, f: usize) {
        for i in 0..f {
            let (pos, sub) = self.last_delta_fade[i];
            let _ = self.add_sample(track_slot, pos, sub);
        }
    }

    fn snapshot_pre_roll(&mut self) {
        let cap = self.pre_roll.len();
        for i in 0..cap {
            self.first_pre_roll[i] = self.pre_roll[(self.pre_roll_head + i) % cap];
        }
    }

    /// 最初の録音の継ぎ目を仕上げる。
    /// 1. 録音終了直後の入力（ポストロール）が続いていれば、先頭 `f` サンプルとクロスフェードして
    ///    音の穴・段差・直流の偏りを無くす。
    /// 2. ポストロールが無音で録音前の入力（プリロール）があれば、末尾 `f` サンプルと混ぜる。
    /// 3. どちらも無音の場合（孤立した音や無音区切りの入力）は、先頭を削らずに短い対称ランプで
    ///    大きな段差だけを滑らかにつなぐ。
    fn finalize_first_seam(&mut self, cap: &FirstTailCapture) {
        let FirstTailCapture {
            slot,
            id,
            len,
            target_len: f,
            ..
        } = *cap;
        if f == 0
            || f > len
            || !self.tracks[slot as usize].in_use
            || self.tracks[slot as usize].id != id
        {
            return;
        }
        let mut head_energy = 0.0f64;
        let mut post_energy = 0.0f64;
        let mut pre_energy = 0.0f64;
        let pre_cap = self.first_pre_roll.len();
        for i in 0..f {
            let h = self.first_orig_head[i] as f64;
            let p = self.first_post_roll[i] as f64;
            head_energy += h * h;
            post_energy += p * p;
            if i < pre_cap {
                let pr = self.first_pre_roll[pre_cap - f + i] as f64;
                pre_energy += pr * pr;
            }
        }

        self.saved_first_slot = slot;
        self.saved_first_id = id;
        self.saved_first_head_len = 0;
        self.saved_first_tail_len = 0;

        if post_energy > head_energy * 0.01 && post_energy > 1e-10 {
            let denom = (f + 1) as f32;
            for i in 0..f {
                let orig = self.first_orig_head[i];
                let post = self.first_post_roll[i];
                self.saved_first_head[i] = orig;
                let w = (i + 1) as f32 / denom;
                let mixed = (1.0 - w) * post + w * orig;
                let _ = self.write_sample(slot, i, mixed);
            }
            self.saved_first_head_len = f;
        } else if pre_cap >= f && pre_energy > head_energy * 0.01 && pre_energy > 1e-10 {
            let denom = (f + 1) as f32;
            for i in 0..f {
                let pos = len - f + i;
                let orig = self.read_sample(slot, pos);
                let pre = self.first_pre_roll[pre_cap - f + i];
                self.saved_first_tail[i] = orig;
                let w = (i + 1) as f32 / denom;
                let mixed = (1.0 - w) * orig + w * pre;
                let _ = self.write_sample(slot, pos, mixed);
            }
            self.saved_first_tail_len = f;
        } else {
            let head = self.first_orig_head[0];
            let tail_end = self.read_sample(slot, len - 1);
            if (head - tail_end).abs() > 1e-6 {
                let m = (f / 5).clamp(1, 48).min(len / 4);
                let mid = 0.5 * (head + tail_end);
                let tail_delta = mid - tail_end;
                let head_delta = mid - head;
                let denom = m as f32;
                for i in 0..m {
                    let tpos = len - m + i;
                    let orig_t = self.read_sample(slot, tpos);
                    self.saved_first_tail[i] = orig_t;
                    let gt = (i + 1) as f32 / denom;
                    let _ = self.write_sample(slot, tpos, orig_t + tail_delta * gt);

                    let orig_h = self.first_orig_head[i];
                    self.saved_first_head[i] = orig_h;
                    let gh = (m - i) as f32 / denom;
                    let _ = self.write_sample(slot, i, orig_h + head_delta * gh);
                }
                self.saved_first_tail_len = m;
                self.saved_first_head_len = m;
            }
        }
        self.schedule_wave_rebuild(slot);
    }

    fn restore_first_seam(&mut self, slot: u16, id: u64, len: usize) {
        if self.saved_first_slot != slot || self.saved_first_id != id {
            return;
        }
        let hl = self.saved_first_head_len;
        if hl > 0 && hl <= len {
            for i in 0..hl {
                let orig = self.saved_first_head[i];
                let _ = self.write_sample(slot, i, orig);
            }
        }
        let tl = self.saved_first_tail_len;
        if tl > 0 && tl <= len {
            for i in 0..tl {
                let pos = len - tl + i;
                let orig = self.saved_first_tail[i];
                let _ = self.write_sample(slot, pos, orig);
            }
        }
        self.saved_first_head_len = 0;
        self.saved_first_tail_len = 0;
        self.saved_first_slot = NONE;
        self.saved_first_id = 0;
    }

    /// まだ使われていない最小のトラック番号（1 始まり）を返す
    fn next_free_track_number(&self) -> usize {
        // `self.order` は `number` の昇順に並んでいる
        let mut expected = 1usize;
        for &slot in &self.order {
            let num = self.tracks[slot as usize].number;
            if num == expected {
                expected += 1;
            } else if num > expected {
                break;
            }
        }
        expected
    }

    /// `self.order` を `number` の昇順を保って挿入する
    fn insert_order_sorted(&mut self, slot: u16) {
        let num = self.tracks[slot as usize].number;
        let at = self
            .order
            .iter()
            .position(|&s| self.tracks[s as usize].number > num)
            .unwrap_or(self.order.len());
        self.order.insert(at, slot);
    }

    fn alloc_track_slot(&mut self, is_layer: bool, number: usize) -> Option<(u16, u64)> {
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
            number: if is_layer { 0 } else { number },
            muted: false,
            pending_mute: false,
            mute_gain: 1.0,
            vis_gain: 1.0,
            is_layer,
            rec_written: 0,
            last_written: 0,
            wave: [0; WAVE_BINS],
            wave_rev: 0,
            wave_dirty: false,
            wave_force_emit: false,
        };
        Some((slot, id))
    }

    fn free_track_slot(&mut self, slot: u16) {
        if slot == NONE || !self.tracks[slot as usize].in_use {
            return;
        }
        if let Some((fs, _, _, _)) = self.first_fade_out
            && fs == slot
        {
            self.first_fade_out = None;
        }
        if let Some((rs, _, _)) = self.pending_first_seam_restore
            && rs == slot
        {
            self.pending_first_seam_restore = None;
        }
        if let Some(cap) = self.first_tail_capture.as_ref()
            && cap.slot == slot
        {
            self.first_tail_capture = None;
        }
        self.wave_rebuilds.retain(|j| j.slot != slot);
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

    #[inline]
    fn read_track_with_unmerged(
        &self,
        slot: u16,
        tid: u64,
        pos: usize,
        cno: usize,
        off: usize,
    ) -> f64 {
        let mut s = self.read_sample_at(slot, cno, off) as f64;
        if !self.pending_merges.is_empty() {
            for job in &self.pending_merges {
                if job.target_id == tid && self.is_unmerged(job, pos) {
                    s += self.read_sample_at(job.layer_slot, cno, off) as f64 * job.gain;
                }
            }
        }
        s
    }

    fn clear_rec_gap(&mut self) {
        self.rec_gap_active = false;
        self.rec_gap_written = 0;
        self.rec_gap_overflow = false;
    }

    /// 消去フェードアウト後に解放する予約（現在の再生位置・ループ長・音量を独立に持つ）。
    /// 未統合の `pending_merges` 層も同じ音量・位置で一緒にフェードする
    fn schedule_fade_free_at(
        &mut self,
        slot: u16,
        gain: f64,
        pos: usize,
        len: usize,
        play_gain: f64,
    ) {
        if slot == NONE || !self.tracks[slot as usize].in_use {
            return;
        }
        let tid = self.tracks[slot as usize].id;
        let g = gain.clamp(0.0, 1.0);
        // このトラックに紐づく未統合レイヤーも同時にフェード（または即解放）する
        if tid != 0 && !self.pending_merges.is_empty() {
            let mut i = 0;
            while i < self.pending_merges.len() {
                if self.pending_merges[i].target_id == tid {
                    let job = self.pending_merges.remove(i);
                    let layer_slot = job.layer_slot;
                    let lg = g * job.gain.clamp(0.0, 1.0);
                    if lg <= 0.0 || play_gain <= 0.0 || len == 0 {
                        self.free_track_slot(layer_slot);
                    } else if !self.fading_frees.iter().any(|f| f.slot == layer_slot) {
                        self.fading_frees.push(FadingFree {
                            slot: layer_slot,
                            gain: lg,
                            pos: pos % len,
                            len,
                            play_gain,
                            unmerged_from: Some((job.next_chunk, job.next_offset)),
                        });
                    }
                } else {
                    i += 1;
                }
            }
        }
        // `first_fade_out` で鳴っている途中のスロットなら、切らずに fading_frees へ引き継ぐ
        if let Some((fs, fpos, flen, fgain)) = self.first_fade_out
            && fs == slot
        {
            self.first_fade_out = None;
            if fgain > 0.0 && flen > 0 && !self.fading_frees.iter().any(|f| f.slot == slot) {
                self.fading_frees.push(FadingFree {
                    slot,
                    gain: fgain,
                    pos: fpos % flen,
                    len: flen,
                    play_gain: 1.0,
                    unmerged_from: None,
                });
                return;
            }
        }
        if g <= 0.0 || play_gain <= 0.0 || len == 0 {
            self.free_track_slot(slot);
            return;
        }
        if self.fading_frees.iter().any(|f| f.slot == slot) {
            return;
        }
        self.fading_frees.push(FadingFree {
            slot,
            gain: g,
            pos: pos % len,
            len,
            play_gain,
            unmerged_from: None,
        });
    }

    /// 消去フェードアウト後に解放する予約（すでに再生中なら 5ms 掛けて絞る）
    fn schedule_fade_free(&mut self, slot: u16) {
        if slot == NONE || !self.tracks[slot as usize].in_use {
            return;
        }
        if let Some((fs, fpos, flen, fgain)) = self.first_fade_out
            && fs == slot
        {
            self.first_fade_out = None;
            if fgain > 0.0 && flen > 0 && !self.fading_frees.iter().any(|f| f.slot == slot) {
                self.fading_frees.push(FadingFree {
                    slot,
                    gain: fgain,
                    pos: fpos % flen,
                    len: flen,
                    play_gain: 1.0,
                    unmerged_from: None,
                });
                return;
            }
        }
        if !self.playing || self.play_gain <= 0.0 || self.loop_len == 0 {
            self.free_track_slot(slot);
            return;
        }
        let t = &self.tracks[slot as usize];
        let gain = t.vis_gain.min(1.0) * t.mute_gain.min(1.0);
        self.schedule_fade_free_at(slot, gain, self.play_pos, self.loop_len, self.play_gain);
    }

    /// 消去・確定される `UndoSlot` について、対象が実際に鳴っていればフェードアウト後に解放し、
    /// 無音なら即解放する。オーバーダブレイヤーは `undone` ではなく実際の `layer_gain` で判断する
    /// （短押しやり直し直後の置換で鳴っている層が切れるのを防ぐため）。
    fn fade_or_free_undo_slot(
        &mut self,
        slot: UndoSlot,
        track_gain_override: Option<f64>,
        pos: usize,
        len: usize,
        play_gain: f64,
    ) {
        match slot {
            UndoSlot::None | UndoSlot::NewTrack { undone: false, .. } => {}
            UndoSlot::NewTrack {
                track_slot,
                undone: true,
                ..
            } => {
                let t = &self.tracks[track_slot as usize];
                let base = track_gain_override.unwrap_or_else(|| t.vis_gain.min(1.0));
                let gain = base * t.mute_gain.min(1.0);
                self.schedule_fade_free_at(track_slot, gain, pos, len, play_gain);
            }
            UndoSlot::Overdub {
                target_slot,
                layer_slot,
                ..
            } => {
                if !self.tracks[target_slot as usize].in_use {
                    self.free_track_slot(layer_slot);
                    return;
                }
                let t = &self.tracks[target_slot as usize];
                let base = track_gain_override.unwrap_or_else(|| t.vis_gain.min(1.0));
                let gain = self.layer_gain.clamp(0.0, 1.0) * base * t.mute_gain.min(1.0);
                self.schedule_fade_free_at(layer_slot, gain, pos, len, play_gain);
            }
        }
    }

    /// 唯一のトラックを Undo した残響がまだ鳴っていれば、`first_fade_out` に移して切らずに 5ms で絞る
    fn fade_out_undone_only_track(&mut self, prev_undo: &UndoSlot) {
        if !self.order.is_empty() || self.play_gain <= 0.0 || self.loop_len == 0 {
            return;
        }
        if let UndoSlot::NewTrack {
            track_slot,
            undone: true,
            ..
        } = *prev_undo
        {
            let t = &self.tracks[track_slot as usize];
            let eff_gain = self.play_gain * t.mute_gain * t.vis_gain;
            if eff_gain > 0.0 && t.in_use {
                self.first_fade_out = Some((track_slot, self.play_pos, self.loop_len, eff_gain));
            }
        }
    }

    /// 短押し取り消し時、退避中の `Undone` 唯一トラックが `first_fade_out` で鳴っていれば位置と音量を引き継ぐ
    fn restore_undone_only_fade(&mut self, prev_undo: &UndoSlot) {
        if !self.order.is_empty() {
            return;
        }
        if let UndoSlot::NewTrack {
            track_slot,
            undone: true,
            ..
        } = *prev_undo
            && let Some((fs, fpos, _, fgain)) = self.first_fade_out
            && fs == track_slot
        {
            self.first_fade_out = None;
            let t = &mut self.tracks[track_slot as usize];
            let m = t.mute_gain;
            t.vis_gain = 1.0;
            self.play_pos = fpos;
            self.play_gain = if m > 0.0 { (fgain / m).min(1.0) } else { 0.0 };
        }
    }

    fn cancel_fade_free(&mut self, slot: u16) {
        self.fading_frees.retain(|f| f.slot != slot);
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

    fn find_slot_by_number(&self, number: usize) -> Option<u16> {
        if number == 0 {
            return None;
        }
        self.order
            .iter()
            .copied()
            .find(|&s| self.tracks[s as usize].number == number)
    }

    fn notify_memory_full(&mut self) {
        if !self.memory_full {
            self.memory_full = true;
            let _ = self.event_tx.push(LooperEvent::MemoryFull);
            self.dirty_events = true;
        }
    }

    /// 前の短押しが確定したので、退避していたソフト削除を本解放する
    fn commit_pending_short(&mut self) {
        let Some(p) = self.pending_short.take() else {
            return;
        };
        if let Some(rf) = p.finished_rec {
            self.commit_undo_slot(rf.prev_undo);
        }
        self.clear_rec_gap();
        match p.kind {
            PendingShortKind::Noop => {}
            PendingShortKind::RecStart { prev_undo, .. }
            | PendingShortKind::OverdubStart { prev_undo, .. } => {
                self.commit_undo_slot(prev_undo);
            }
            PendingShortKind::ClearTrackSoft {
                slot,
                cleared_undo,
                soft_pos,
                soft_len,
                soft_play_gain,
                soft_fade,
                ..
            } => {
                if let Some(u @ UndoSlot::Overdub { .. }) = cleared_undo {
                    self.fade_or_free_undo_slot(
                        u,
                        Some(soft_fade),
                        soft_pos,
                        soft_len,
                        soft_play_gain,
                    );
                }
                let t_mute = self.tracks[slot as usize].mute_gain;
                self.schedule_fade_free_at(
                    slot,
                    soft_fade * t_mute,
                    soft_pos,
                    soft_len,
                    soft_play_gain,
                );
            }
            PendingShortKind::ClearAllSoft {
                prev_undo,
                soft_pos,
                soft_len,
                soft_play_gain,
                soft_fade,
                ..
            } => {
                match prev_undo {
                    UndoSlot::NewTrack { undone: true, .. } => {
                        // `first_fade_out` 中なら引き継ぎ、そうでなければ即解放する
                        self.fade_or_free_undo_slot(
                            prev_undo,
                            Some(0.0),
                            soft_pos,
                            soft_len,
                            soft_play_gain,
                        );
                    }
                    UndoSlot::Overdub { .. } => {
                        self.fade_or_free_undo_slot(
                            prev_undo,
                            Some(soft_fade),
                            soft_pos,
                            soft_len,
                            soft_play_gain,
                        );
                    }
                    _ => {}
                }
                while let Some(s) = self.saved_order.pop() {
                    let t_mute = self.tracks[s as usize].mute_gain;
                    self.schedule_fade_free_at(
                        s,
                        soft_fade * t_mute,
                        soft_pos,
                        soft_len,
                        soft_play_gain,
                    );
                }
            }
            _ => {}
        }
    }

    /// 前の Undo 履歴を確定し、不要領域の解放または分割マージへ回す
    fn commit_undo(&mut self) {
        let prev = std::mem::replace(&mut self.undo, UndoSlot::None);
        self.commit_undo_slot(prev);
    }

    fn commit_undo_slot(&mut self, prev: UndoSlot) {
        match prev {
            UndoSlot::None => {}
            UndoSlot::NewTrack { undone, .. } => {
                if undone {
                    self.fade_or_free_undo_slot(
                        prev,
                        None,
                        self.play_pos,
                        self.loop_len,
                        self.play_gain,
                    );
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
                target_id,
                layer_slot,
                undone,
            } => {
                if undone || !self.tracks[target_slot as usize].in_use {
                    self.fade_or_free_undo_slot(
                        prev,
                        None,
                        self.play_pos,
                        self.loop_len,
                        self.play_gain,
                    );
                } else {
                    self.enqueue_merge(target_slot, target_id, layer_slot);
                }
                self.layer_gain = 1.0;
                self.dirty_events = true;
            }
        }
    }

    /// オーバーダブレイヤーを 1 ブロックあたり一定量ずつマージするジョブを登録
    fn enqueue_merge(&mut self, target_slot: u16, target_id: u64, layer_slot: u16) {
        let gain = if !self.playing || self.play_gain <= 0.0 || self.loop_len == 0 {
            1.0
        } else {
            self.layer_gain.clamp(0.0, 1.0)
        };
        self.pending_merges.push(MergeJob {
            target_slot,
            target_id,
            layer_slot,
            next_chunk: 0,
            next_offset: 0,
            gain,
        });
    }

    /// `pending_merges` を最大 `budget` サンプル分だけ進める
    fn step_merges(&mut self, mut budget: usize) {
        let mut i = 0;
        while i < self.pending_merges.len() && budget > 0 {
            let target_slot = self.pending_merges[i].target_slot;
            let target_id = self.pending_merges[i].target_id;
            let layer_slot = self.pending_merges[i].layer_slot;
            if !self.tracks[target_slot as usize].in_use
                || self.tracks[target_slot as usize].id != target_id
            {
                self.free_track_slot(layer_slot);
                self.pending_merges.remove(i);
                continue;
            }
            if self.pending_merges[i].gain < 1.0 {
                if !self.playing || self.play_gain <= 0.0 || self.loop_len == 0 {
                    self.pending_merges[i].gain = 1.0;
                } else {
                    // Undo 戻し直後のフェードインが終わるまで統合を待つ
                    i += 1;
                    continue;
                }
            }
            let t_base = target_slot as usize * self.max_loop_chunks;
            let l_base = layer_slot as usize * self.max_loop_chunks;
            let mut finished = false;
            loop {
                let cno = self.pending_merges[i].next_chunk;
                if cno >= self.max_loop_chunks {
                    finished = true;
                    break;
                }
                let l_cslot = self.chunk_maps[l_base + cno];
                if l_cslot == NONE {
                    self.pending_merges[i].next_chunk += 1;
                    self.pending_merges[i].next_offset = 0;
                    continue;
                }
                let t_cslot = self.chunk_maps[t_base + cno];
                if t_cslot == NONE {
                    // 本体にまだ無ければ O(1) でチャンクごと付け替える（コピー無し）
                    self.chunk_maps[l_base + cno] = NONE;
                    self.chunk_maps[t_base + cno] = l_cslot;
                    self.pending_merges[i].next_chunk += 1;
                    self.pending_merges[i].next_offset = 0;
                    continue;
                }
                if budget == 0 {
                    break;
                }
                let start = self.pending_merges[i].next_offset;
                let take = (CHUNK_SAMPLES - start).min(budget);
                let end = start + take;
                if let (Some(mut dst), Some(src)) = (
                    self.chunks[t_cslot as usize].take(),
                    self.chunks[l_cslot as usize].as_ref(),
                ) {
                    for (d, s) in dst[start..end].iter_mut().zip(&src[start..end]) {
                        *d += *s;
                    }
                    self.chunks[t_cslot as usize] = Some(dst);
                }
                budget -= take;
                if end >= CHUNK_SAMPLES {
                    self.chunk_maps[l_base + cno] = NONE;
                    self.free_chunk(l_cslot);
                    self.pending_merges[i].next_chunk += 1;
                    self.pending_merges[i].next_offset = 0;
                } else {
                    self.pending_merges[i].next_offset = end;
                    break;
                }
            }
            if finished {
                self.tracks[layer_slot as usize] = TrackSlot::default();
                self.free_track_slots.push(layer_slot);
                self.pending_merges.remove(i);
            } else {
                i += 1;
            }
        }
    }

    /// `pending_rec` で使う予定のトラック番号（1 始まり）を返す
    fn pending_rec_number(&self) -> Option<usize> {
        let p = self.pending_rec?;
        Some(p.number.unwrap_or_else(|| self.next_free_track_number()))
    }

    /// 録音・再生中の波形 1 サンプルをトラックの粗いピーク配列へ反映する
    #[inline]
    fn update_wave_bin(&mut self, slot: u16, pos: usize, abs_val: f64) {
        if self.loop_len == 0 || !self.tracks[slot as usize].in_use {
            return;
        }
        let bin = (pos * WAVE_BINS / self.loop_len).min(WAVE_BINS - 1);
        let q = (abs_val.clamp(0.0, 1.0) * 255.0).round() as u8;
        let t = &mut self.tracks[slot as usize];
        if q > t.wave[bin] {
            t.wave[bin] = q;
            t.wave_dirty = true;
        }
    }

    /// 最初の録音中の波形 1 サンプルを仮ウィンドウ長（8s → 16s → ... → 最長）で記録する
    #[inline]
    fn update_first_wave_bin(&mut self, slot: u16, pos: usize, abs_val: f64) {
        if !self.tracks[slot as usize].in_use || self.cfg.max_loop_samples == 0 {
            return;
        }
        if self.rec_first_win_samples == 0 {
            self.rec_first_win_samples =
                first_rec_initial_samples(self.cfg.sample_rate, self.cfg.max_loop_samples);
        }
        let old_win = self.rec_first_win_samples;
        if pos >= old_win && old_win < self.cfg.max_loop_samples {
            let new_win =
                first_rec_window_for(pos, self.cfg.sample_rate, self.cfg.max_loop_samples);
            self.rescale_first_wave(slot, old_win, new_win);
            self.rec_first_win_samples = new_win;
        }
        let win = self.rec_first_win_samples;
        let bin = (pos.saturating_mul(WAVE_BINS) / win).min(WAVE_BINS - 1);
        let q = (abs_val.clamp(0.0, 1.0) * 255.0).round() as u8;
        let t = &mut self.tracks[slot as usize];
        if q > t.wave[bin] {
            t.wave[bin] = q;
            t.wave_dirty = true;
        }
    }

    /// 最初の録音中に仮ウィンドウが広がったとき、既存ピーク配列を新比率へ max 集約して縮小する
    fn rescale_first_wave(&mut self, slot: u16, old_win: usize, new_win: usize) {
        if old_win == 0 || new_win <= old_win {
            return;
        }
        let old = self.tracks[slot as usize].wave;
        let mut next = [0u8; WAVE_BINS];
        for (i, &v) in old.iter().enumerate() {
            if v == 0 {
                continue;
            }
            let b0 = ((i as u128 * old_win as u128) / new_win as u128) as usize;
            let b1_num = (i + 1) as u128 * old_win as u128;
            let b1 = (b1_num.saturating_sub(1) / new_win as u128) as usize;
            for dst in &mut next[b0.min(WAVE_BINS - 1)..=b1.min(WAVE_BINS - 1)] {
                if v > *dst {
                    *dst = v;
                }
            }
        }
        let t = &mut self.tracks[slot as usize];
        t.wave = next;
        t.wave_dirty = true;
        t.wave_force_emit = true;
        self.dirty_events = true;
    }

    /// 最初の録音終了時に、仮ウィンドウ基準の 96 点波形を実際のループ長 1 周へ即座に引き伸ばして送る
    fn stretch_first_wave_to_loop(&mut self, slot: u16, old_win: usize, loop_len: usize) {
        if old_win == 0 || loop_len == 0 || !self.tracks[slot as usize].in_use {
            return;
        }
        let old = self.tracks[slot as usize].wave;
        let mut next = [0u8; WAVE_BINS];
        let bins = WAVE_BINS as u128;
        let len_u = loop_len as u128;
        let win_u = old_win as u128;
        for (j, dst) in next.iter_mut().enumerate() {
            let t0 = (j as u128 * len_u) / bins;
            let t1 = ((j + 1) as u128 * len_u).saturating_sub(1) / bins;
            let b0 = ((t0 * bins) / win_u).min(bins - 1) as usize;
            let b1 = ((t1 * bins) / win_u).min(bins - 1) as usize;
            let mut peak = 0u8;
            for &v in &old[b0..=b1] {
                if v > peak {
                    peak = v;
                }
            }
            *dst = peak;
        }
        let t = &mut self.tracks[slot as usize];
        t.wave = next;
        t.wave_dirty = true;
        t.wave_force_emit = true;
        self.dirty_events = true;
    }

    /// トラックの粗い波形ピークを実音からブロック分割で再計算する予約を入れる
    fn schedule_wave_rebuild(&mut self, slot: u16) {
        if slot == NONE || !self.tracks[slot as usize].in_use || self.tracks[slot as usize].is_layer
        {
            return;
        }
        let id = self.tracks[slot as usize].id;
        if self.loop_len == 0 {
            let t = &mut self.tracks[slot as usize];
            t.wave = [0; WAVE_BINS];
            t.wave_dirty = true;
            t.wave_force_emit = true;
            self.dirty_events = true;
            return;
        }
        if let Some(job) = self.wave_rebuilds.iter_mut().find(|j| j.slot == slot) {
            job.id = id;
            job.pos = 0;
            job.acc = [0; WAVE_BINS];
        } else if self.wave_rebuilds.len() < self.wave_rebuilds.capacity() {
            self.wave_rebuilds.push(WaveRebuildJob {
                slot,
                id,
                pos: 0,
                acc: [0; WAVE_BINS],
            });
        }
    }

    /// 保持している波形を次のブロックでそのまま再送させる（Redo・短押し復帰用）
    fn mark_wave_resend(&mut self, slot: u16) {
        if slot == NONE || !self.tracks[slot as usize].in_use || self.tracks[slot as usize].is_layer
        {
            return;
        }
        let t = &mut self.tracks[slot as usize];
        t.wave_dirty = true;
        t.wave_force_emit = true;
        self.dirty_events = true;
    }

    /// `wave_rebuilds` を最大 `budget` サンプル分だけ進める
    fn step_wave_rebuilds(&mut self, mut budget: usize) {
        let loop_len = self.loop_len;
        if loop_len == 0 {
            self.wave_rebuilds.clear();
            return;
        }
        let (undo_layer_slot, undo_layer_target, undo_layer_undone) = self.active_undo_layer();
        let (active_layer_slot, active_layer_target) = match self.rec {
            ActiveRec::Overdub {
                layer_slot,
                target_id,
                ..
            } => (layer_slot, target_id),
            _ => (NONE, 0),
        };
        let mut i = 0;
        while i < self.wave_rebuilds.len() && budget > 0 {
            let slot = self.wave_rebuilds[i].slot;
            let id = self.wave_rebuilds[i].id;
            if !self.tracks[slot as usize].in_use || self.tracks[slot as usize].id != id {
                self.wave_rebuilds.swap_remove(i);
                continue;
            }
            let start = self.wave_rebuilds[i].pos;
            let end = (start + budget).min(loop_len);
            let mut acc = self.wave_rebuilds[i].acc;
            let has_undo_layer =
                id == undo_layer_target && undo_layer_slot != NONE && !undo_layer_undone;
            let has_active_layer = id == active_layer_target && active_layer_slot != NONE;
            let has_merge = self.pending_merges.iter().any(|j| j.target_id == id);

            if !has_undo_layer && !has_active_layer && !has_merge {
                // 通常経路: ビン境界とチャンク境界ごとにスライスを直接走査し、除算と分岐を排除する
                let base = slot as usize * self.max_loop_chunks;
                let mut pos = start;
                while pos < end {
                    let bin = (pos * WAVE_BINS / loop_len).min(WAVE_BINS - 1);
                    let bin_end = if bin + 1 >= WAVE_BINS {
                        end
                    } else {
                        ((bin + 1) * loop_len).div_ceil(WAVE_BINS).min(end)
                    };
                    let mut peak = acc[bin] as f32 / 255.0;
                    while pos < bin_end {
                        let cno = pos / CHUNK_SAMPLES;
                        let off = pos % CHUNK_SAMPLES;
                        let seg_end = ((cno + 1) * CHUNK_SAMPLES).min(bin_end);
                        let seg_len = seg_end - pos;
                        let cslot = self.chunk_maps[base + cno];
                        if cslot != NONE
                            && let Some(buf) = self.chunks[cslot as usize].as_deref()
                        {
                            for &v in &buf[off..off + seg_len] {
                                let a = v.abs();
                                if a > peak {
                                    peak = a;
                                }
                            }
                        }
                        pos = seg_end;
                    }
                    let q = (peak.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    if q > acc[bin] {
                        acc[bin] = q;
                    }
                }
            } else {
                let mut pos = start;
                while pos < end {
                    let bin = (pos * WAVE_BINS / loop_len).min(WAVE_BINS - 1);
                    let bin_end = if bin + 1 >= WAVE_BINS {
                        end
                    } else {
                        ((bin + 1) * loop_len).div_ceil(WAVE_BINS).min(end)
                    };
                    let mut peak = acc[bin] as f64 / 255.0;
                    while pos < bin_end {
                        let cno = pos / CHUNK_SAMPLES;
                        let off = pos % CHUNK_SAMPLES;
                        let mut s = self.read_track_with_unmerged(slot, id, pos, cno, off);
                        if has_undo_layer {
                            s += self.read_sample_at(undo_layer_slot, cno, off) as f64;
                        }
                        if has_active_layer {
                            s += self.read_sample_at(active_layer_slot, cno, off) as f64;
                        }
                        let a = s.abs();
                        if a > peak {
                            peak = a;
                        }
                        pos += 1;
                    }
                    let q = (peak.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    if q > acc[bin] {
                        acc[bin] = q;
                    }
                }
            }
            budget -= end - start;
            if end >= loop_len {
                let t = &mut self.tracks[slot as usize];
                t.wave = acc;
                t.wave_dirty = true;
                t.wave_force_emit = true;
                self.dirty_events = true;
                self.wave_rebuilds.swap_remove(i);
            } else {
                let job = &mut self.wave_rebuilds[i];
                job.pos = end;
                job.acc = acc;
                i += 1;
            }
        }
    }

    /// 次のループの頭で、待ち中のミュート切替と新トラック録音を同時に発火させる
    fn on_loop_boundary(&mut self) {
        if self.loop_len == 0 || self.order.is_empty() {
            self.pending_rec = None;
            return;
        }
        // 1. ミュート / 再生の待ちを適用する
        let mut any_mute_changed = false;
        for i in 0..self.order.len() {
            let slot = self.order[i];
            if self.tracks[slot as usize].pending_mute {
                self.tracks[slot as usize].pending_mute = false;
                self.tracks[slot as usize].muted = !self.tracks[slot as usize].muted;
                any_mute_changed = true;
            }
        }
        // 判定待ちの短押しミュートが頭をまたいだら、取り消し時の戻し方を切り替える
        if let Some(p) = self.pending_short.as_mut()
            && let PendingShortKind::MuteToggle {
                was_pending,
                crossed_boundary,
                ..
            } = &mut p.kind
            && *was_pending
        {
            *crossed_boundary = true;
        }
        if any_mute_changed {
            self.dirty_events = true;
        }

        // 2. 新トラックの録音待ちを発火させる
        let Some(pr) = self.pending_rec.take() else {
            return;
        };
        if !matches!(self.rec, ActiveRec::None) {
            return;
        }
        if let Some(num) = pr.number
            && self.find_slot_by_number(num).is_some()
        {
            self.dirty_events = true;
            return;
        }
        let promote_short = matches!(
            self.pending_short.as_ref().map(|p| &p.kind),
            Some(PendingShortKind::RecWaitSet { .. })
        );
        // 録音待ちと両立する短押し（ミュート）は、頭での録音開始で勝手に確定させない。
        // 選択変更は新トラック開始時に選択が新トラックへ移るため、ここで確定して取り消しが選択を奪わないようにする
        let keep_short = promote_short
            || matches!(
                self.pending_short.as_ref().map(|p| &p.kind),
                Some(PendingShortKind::MuteToggle { .. })
            );
        let wait_meta = if promote_short {
            match self.pending_short.as_ref().map(|p| &p.kind) {
                Some(PendingShortKind::RecWaitSet {
                    prev_pending_rec,
                    prev_play_pos,
                    prev_playing,
                    prev_stopping,
                }) => Some((
                    *prev_pending_rec,
                    *prev_play_pos,
                    *prev_playing,
                    *prev_stopping,
                )),
                _ => None,
            }
        } else {
            if !keep_short {
                self.commit_pending_short();
            }
            None
        };
        if let Some(mut kind) = self.start_rec_new_now(promote_short, pr.number, true)
            && promote_short
            && let Some(p) = self.pending_short.as_mut()
        {
            if let (
                PendingShortKind::RecStart {
                    prev_pending_rec,
                    prev_play_pos,
                    prev_playing,
                    prev_stopping,
                    ..
                },
                Some((wpr, wpos, wplaying, wstopping)),
            ) = (&mut kind, wait_meta)
            {
                *prev_pending_rec = wpr;
                *prev_play_pos = wpos;
                *prev_playing = wplaying;
                *prev_stopping = wstopping;
            }
            p.kind = kind;
            // `p.elapsed` は `finished_rec` からの経過時間でもあるのでリセットしない
        }
        self.dirty_events = true;
    }

    /// `pos` が指定 `MergeJob` でまだ統合されていない側か（二重加算を避ける）
    fn is_unmerged(&self, job: &MergeJob, pos: usize) -> bool {
        let cno = pos / CHUNK_SAMPLES;
        let off = pos % CHUNK_SAMPLES;
        cno > job.next_chunk || (cno == job.next_chunk && off >= job.next_offset)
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

    /// 最初の録音終了直後のポストロール捕捉を 1 サンプル進める
    fn step_first_tail_capture(&mut self, dry: f64) {
        if let Some(mut cap) = self.first_tail_capture.take() {
            let w = cap.written;
            self.first_orig_head[w] = self.read_sample(cap.slot, w);
            self.first_post_roll[w] = dry as f32;
            cap.written += 1;
            if cap.written >= cap.target_len {
                self.finalize_first_seam(&cap);
            } else {
                self.first_tail_capture = Some(cap);
            }
        }
    }

    /// 隙間入力の書き戻し途中で録音が自動終了した際、残りの退避入力をポストロールに使う
    fn feed_first_tail_from_rec_gap(&mut self, start: usize, end: usize) {
        for j in start..end {
            if self.first_tail_capture.is_none() {
                break;
            }
            let post = self.rec_gap_buf[j] as f64;
            self.step_first_tail_capture(post);
        }
    }

    fn abort_empty_first_rec(&mut self, slot: u16) {
        self.order.retain(|&s| s != slot);
        self.free_track_slot(slot);
        self.rec = ActiveRec::None;
        self.rec_first_win_samples = 0;
        self.saved_first_wave_slot = NONE;
        self.saved_first_wave_id = 0;
        self.saved_first_wave_win = 0;
        self.selected_id = 0;
        self.play_pos = 0;
        self.playing = false;
        self.stopping = false;
        self.clear_rec_gap();
        self.first_fade_in_rem = 0;
        self.clear_deltas();
        self.dirty_events = true;
    }

    /// 今の録音を閉じて再生へ移す（戻り値: `(aborted_empty, Firstの継ぎ目処理あり, Track/Overdubの差分フェード長)`）
    fn finish_recording_now(&mut self) -> (bool, bool, usize) {
        let rec = std::mem::replace(&mut self.rec, ActiveRec::None);
        self.first_fade_in_rem = 0;
        let mut res = (false, false, 0);
        match rec {
            ActiveRec::None => {}
            ActiveRec::First { slot } => {
                let prev_win = if self.rec_first_win_samples > 0 {
                    self.rec_first_win_samples
                } else {
                    first_rec_window_for(
                        self.play_pos,
                        self.cfg.sample_rate,
                        self.cfg.max_loop_samples,
                    )
                };
                self.rec_first_win_samples = 0;
                let len = self.play_pos;
                if len == 0 {
                    self.abort_empty_first_rec(slot);
                    return (true, false, 0);
                }
                let f = self.fade_len.min(len / 4);
                let id = self.tracks[slot as usize].id;
                // 短押し取り消しで仮ウィンドウ基準の波形を戻せるよう退避してから 1 周へ引き伸ばす
                self.saved_first_wave = self.tracks[slot as usize].wave;
                self.saved_first_wave_slot = slot;
                self.saved_first_wave_id = id;
                self.saved_first_wave_win = prev_win;
                self.stretch_first_wave_to_loop(slot, prev_win, len);
                if let Some((rs, rid, rlen)) = self.pending_first_seam_restore.take() {
                    self.restore_first_seam(rs, rid, rlen);
                }
                self.saved_first_head_len = 0;
                self.saved_first_tail_len = 0;
                self.saved_first_slot = NONE;
                self.saved_first_id = 0;
                if f > 0 {
                    self.first_tail_capture = Some(FirstTailCapture {
                        slot,
                        id,
                        len,
                        target_len: f,
                        written: 0,
                    });
                    res.1 = true;
                } else {
                    self.schedule_wave_rebuild(slot);
                }
                self.loop_len = len;
                self.play_pos = 0;
                self.playing = true;
                self.stopping = false;
                // 最初の再生開始時もフェードインして跳びを抑える
                self.play_gain = 0.0;
                self.tracks[slot as usize].vis_gain = 1.0;
                self.undo = UndoSlot::NewTrack {
                    track_slot: slot,
                    track_id: id,
                    undone: false,
                };
                self.dirty_events = true;
            }
            ActiveRec::Track {
                slot,
                prev_selected_id,
                ..
            } => {
                let written = self.tracks[slot as usize].rec_written;
                if written == 0 {
                    let id = self.tracks[slot as usize].id;
                    self.order.retain(|&s| s != slot);
                    self.free_track_slot(slot);
                    if self.selected_id == id {
                        self.selected_id = prev_selected_id;
                    }
                    self.dirty_events = true;
                    self.clear_deltas();
                    return (true, false, 0);
                }
                let f = self.fade_out_recent_deltas(slot, written);
                res.2 = f;
                self.schedule_wave_rebuild(slot);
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
                if written == 0 {
                    self.free_track_slot(layer_slot);
                    self.schedule_wave_rebuild(target_slot);
                    self.dirty_events = true;
                    self.clear_deltas();
                    return (true, false, 0);
                }
                let f = self.fade_out_recent_deltas(layer_slot, written);
                res.2 = f;
                // Undo 取り消し直後の active_layer_gain（0.0 やフェードイン途中）を引き継ぎ、急に 1.0 で鳴らさない
                self.layer_gain = self.active_layer_gain.clamp(0.0, 1.0);
                self.active_layer_fade_out = 0.0;
                self.undo = UndoSlot::Overdub {
                    target_slot,
                    target_id,
                    layer_slot,
                    undone: false,
                };
                self.schedule_wave_rebuild(target_slot);
                self.dirty_events = true;
            }
        }
        self.rec_env = 0.0;
        res
    }

    fn finish_recording_snapshot(&mut self, is_short: bool) -> Option<RecFinishSnapshot> {
        let prev_rec = self.rec;
        let prev_undo = self.undo;
        let prev_loop_len = self.loop_len;
        let prev_play_pos = self.play_pos;
        let prev_playing = self.playing;
        let prev_stopping = self.stopping;
        let (aborted_empty, has_first_seam_capture, applied_delta_fade) =
            self.finish_recording_now();
        if aborted_empty || !is_short || matches!(prev_rec, ActiveRec::None) {
            return None;
        }
        self.rec_gap_active = true;
        self.rec_gap_written = 0;
        self.rec_gap_overflow = false;
        Some(RecFinishSnapshot {
            prev_rec,
            prev_undo,
            prev_loop_len,
            prev_play_pos,
            prev_playing,
            prev_stopping,
            has_first_seam_capture,
            applied_delta_fade,
        })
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

    /// 再生時に足すべきオーバーダブレイヤー（短押しで退避中の `prev_undo` も含む）
    fn active_undo_layer(&self) -> (u16, u64, bool) {
        if let UndoSlot::Overdub {
            layer_slot,
            target_id,
            undone,
            ..
        } = self.undo
        {
            return (layer_slot, target_id, undone);
        }
        if let Some(p) = &self.pending_short {
            match p.kind {
                PendingShortKind::RecStart { prev_undo, .. }
                | PendingShortKind::OverdubStart { prev_undo, .. } => {
                    if let UndoSlot::Overdub {
                        layer_slot,
                        target_id,
                        undone,
                        ..
                    } = prev_undo
                    {
                        return (layer_slot, target_id, undone);
                    }
                }
                _ => {}
            }
        }
        (NONE, 0, true)
    }

    fn active_rec_track_number(&self) -> Option<usize> {
        let id = match self.rec {
            ActiveRec::First { slot } | ActiveRec::Track { slot, .. } => {
                self.tracks[slot as usize].id
            }
            ActiveRec::Overdub { target_id, .. } => target_id,
            ActiveRec::None => return None,
        };
        let slot = self.find_slot_by_id(id)?;
        Some(self.tracks[slot as usize].number)
    }

    /// 操作を実行し、短押しなら取り消し用の `(PendingShortKind, 録音終了スナップショット)` を返す
    fn exec_action(
        &mut self,
        action: LooperAction,
        short_token: Option<u64>,
    ) -> Option<(PendingShortKind, Option<RecFinishSnapshot>)> {
        let is_short = short_token.is_some();
        match action {
            LooperAction::FinishRec => {
                // ルーパーを抜けるとき:
                // - 録音待ち・ミュート待ちは続ける
                // - 自動終了（1 周）の録音はそのまま 1 周録って終える
                // - 最初の録音と重ね録りは従来どおり抜けるときに終える
                if matches!(
                    self.rec,
                    ActiveRec::First { .. } | ActiveRec::Overdub { .. }
                ) {
                    return self
                        .finish_recording_snapshot(is_short)
                        .map(|rf| (PendingShortKind::Noop, Some(rf)));
                }
                return None;
            }
            LooperAction::Rec => {
                if !matches!(self.rec, ActiveRec::None) {
                    return self
                        .finish_recording_snapshot(is_short)
                        .map(|rf| (PendingShortKind::Noop, Some(rf)));
                }
                if let Some(prev_pr) = self.pending_rec.take() {
                    self.dirty_events = true;
                    return is_short.then_some((
                        PendingShortKind::RecWaitClear {
                            prev_pending_rec: prev_pr,
                        },
                        None,
                    ));
                }
                return self.start_rec_new(is_short, None, None).map(|k| (k, None));
            }
            LooperAction::Overdub => {
                let prev_pending_rec = self.pending_rec.take();
                if matches!(self.rec, ActiveRec::Overdub { .. }) {
                    return self
                        .finish_recording_snapshot(is_short)
                        .map(|rf| (PendingShortKind::Noop, Some(rf)));
                }
                let finished = if !matches!(self.rec, ActiveRec::None) {
                    self.finish_recording_snapshot(is_short)
                } else {
                    None
                };
                if prev_pending_rec.is_some() {
                    self.dirty_events = true;
                }
                return match (
                    self.start_overdub_selected(is_short, prev_pending_rec),
                    finished,
                ) {
                    (Some(k), f) => Some((k, f)),
                    (None, Some(f)) => Some((PendingShortKind::Noop, Some(f))),
                    (None, None) => None,
                };
            }
            LooperAction::TrackRec(number) => {
                if number == 0 {
                    return None;
                }
                if matches!(self.rec, ActiveRec::None)
                    && self.pending_rec
                        == Some(PendingRec {
                            number: Some(number),
                        })
                {
                    let prev_pr = self.pending_rec.take().unwrap();
                    self.dirty_events = true;
                    return is_short.then_some((
                        PendingShortKind::RecWaitClear {
                            prev_pending_rec: prev_pr,
                        },
                        None,
                    ));
                }
                let prev_pending_rec = self.pending_rec.take();
                let finished = if !matches!(self.rec, ActiveRec::None) {
                    if self.active_rec_track_number() == Some(number) {
                        return self
                            .finish_recording_snapshot(is_short)
                            .map(|rf| (PendingShortKind::Noop, Some(rf)));
                    }
                    self.finish_recording_snapshot(is_short)
                } else {
                    None
                };
                let kind = if let Some(slot) = self.find_slot_by_number(number) {
                    let id = self.tracks[slot as usize].id;
                    let prev_sel = self.selected_id;
                    self.selected_id = id;
                    let k = self.start_overdub_on(slot, id, is_short, prev_pending_rec);
                    k.map(|mut kind| {
                        if let PendingShortKind::OverdubStart {
                            prev_selected_id, ..
                        } = &mut kind
                        {
                            *prev_selected_id = prev_sel;
                        }
                        kind
                    })
                } else {
                    if prev_pending_rec.is_some() {
                        self.dirty_events = true;
                    }
                    self.start_rec_new(is_short, Some(number), prev_pending_rec)
                };
                return match (kind, finished) {
                    (Some(k), f) => Some((k, f)),
                    (None, Some(f)) => Some((PendingShortKind::Noop, Some(f))),
                    (None, None) => None,
                };
            }
            // 2 本目以降の録音中・重ね録り中は録音を切らず、ミュート待ち・選択変更を両立させる
            // （最初の録音中はループ長未定のため、従来どおり録音を確定してから処理する）
            LooperAction::Mute if !matches!(self.rec, ActiveRec::First { .. }) => {
                return self
                    .find_slot_by_id(self.selected_id)
                    .and_then(|slot| self.toggle_mute_slot(slot, is_short))
                    .map(|k| (k, None));
            }
            LooperAction::TrackMute(number) if !matches!(self.rec, ActiveRec::First { .. }) => {
                return self
                    .find_slot_by_number(number)
                    .and_then(|slot| self.toggle_mute_slot(slot, is_short))
                    .map(|k| (k, None));
            }
            LooperAction::NextTrack if !matches!(self.rec, ActiveRec::First { .. }) => {
                return self.move_selection(true, is_short).map(|k| (k, None));
            }
            LooperAction::PrevTrack if !matches!(self.rec, ActiveRec::First { .. }) => {
                return self.move_selection(false, is_short).map(|k| (k, None));
            }
            _ => {}
        }

        // 仕様: 録音中に別の操作をしたら、録音を終えてからその操作をする
        let finished = if !matches!(self.rec, ActiveRec::None) {
            self.finish_recording_snapshot(is_short)
        } else {
            None
        };

        let kind = match action {
            LooperAction::PlayStop => {
                if self.loop_len == 0 || self.order.is_empty() {
                    None
                } else {
                    let prev_playing = self.playing;
                    let prev_stopping = self.stopping;
                    let prev_play_pos = self.play_pos;
                    let prev_pending_rec = self.pending_rec.take();
                    let mut has_saved_mutes = false;
                    if is_short {
                        self.saved_pending_mutes.clear();
                    }
                    for i in 0..self.order.len() {
                        let s = self.order[i];
                        if self.tracks[s as usize].pending_mute {
                            if is_short {
                                self.saved_pending_mutes.push(s);
                                has_saved_mutes = true;
                            }
                            self.tracks[s as usize].pending_mute = false;
                        }
                    }
                    // 取り消し中の新トラックに残った pending_mute も停止時に解除する
                    if let UndoSlot::NewTrack {
                        track_slot,
                        undone: true,
                        ..
                    } = self.undo
                        && self.tracks[track_slot as usize].pending_mute
                    {
                        if is_short {
                            self.saved_pending_mutes.push(track_slot);
                            has_saved_mutes = true;
                        }
                        self.tracks[track_slot as usize].pending_mute = false;
                    }
                    if self.playing && !self.stopping {
                        self.stopping = true;
                    } else {
                        self.stopping = false;
                        self.playing = true;
                        // 停止フェード中（まだ音が鳴っている）は頭へ飛ばさず今の位置から滑らかに戻す
                        if self.play_gain <= 0.0 {
                            self.play_pos = 0;
                        }
                    }
                    self.dirty_events = true;
                    is_short.then_some(PendingShortKind::PlayStopToggle {
                        prev_playing,
                        prev_stopping,
                        prev_play_pos,
                        prev_pending_rec,
                        has_saved_mutes,
                    })
                }
            }
            LooperAction::Mute => self
                .find_slot_by_id(self.selected_id)
                .and_then(|slot| self.toggle_mute_slot(slot, is_short)),
            LooperAction::TrackMute(number) => self
                .find_slot_by_number(number)
                .and_then(|slot| self.toggle_mute_slot(slot, is_short)),
            LooperAction::NextTrack => self.move_selection(true, is_short),
            LooperAction::PrevTrack => self.move_selection(false, is_short),
            LooperAction::Undo => self.toggle_undo(is_short),
            LooperAction::ClearTrack => self.clear_selected(is_short),
            LooperAction::ClearAll => self.clear_all(is_short),
            LooperAction::FinishRec
            | LooperAction::Rec
            | LooperAction::Overdub
            | LooperAction::TrackRec(_) => unreachable!(),
        };

        match (kind, finished) {
            (Some(k), f) => Some((k, f)),
            (None, Some(f)) => Some((PendingShortKind::Noop, Some(f))),
            (None, None) => None,
        }
    }

    /// 対象スロットのミュートを切り替える（再生中は次の頭での待ちにし、録音待ち・録音・重ね録りを切らない）
    fn toggle_mute_slot(&mut self, slot: u16, is_short: bool) -> Option<PendingShortKind> {
        let was_pending = self.playing && !self.stopping;
        if was_pending {
            self.tracks[slot as usize].pending_mute = !self.tracks[slot as usize].pending_mute;
        } else {
            self.tracks[slot as usize].pending_mute = false;
            self.tracks[slot as usize].muted = !self.tracks[slot as usize].muted;
        }
        self.dirty_events = true;
        is_short.then_some(PendingShortKind::MuteToggle {
            slot,
            was_pending,
            crossed_boundary: false,
        })
    }

    /// 選択トラックを前後へ動かす（録音待ち・録音・重ね録りを切らない）
    fn move_selection(&mut self, forward: bool, is_short: bool) -> Option<PendingShortKind> {
        if self.order.is_empty() {
            return None;
        }
        let prev_selected_id = self.selected_id;
        let len = self.order.len();
        let next_i = if forward {
            match self.find_order_by_id(self.selected_id) {
                Some(i) => (i + 1) % len,
                None => 0,
            }
        } else {
            match self.find_order_by_id(self.selected_id) {
                Some(i) => (i + len - 1) % len,
                None => len - 1,
            }
        };
        self.selected_id = self.tracks[self.order[next_i] as usize].id;
        self.dirty_events = true;
        is_short.then_some(PendingShortKind::SelectChange { prev_selected_id })
    }

    /// 最初の録音の書き戻し途中で上限（最長またはメモリ満杯）に達したときの共通終了処理
    fn finalize_first_overflow(&mut self, next_idx: usize, written: usize, max_len: bool) {
        if max_len {
            let _ = self.event_tx.push(LooperEvent::MaxLengthReached);
        } else {
            self.notify_memory_full();
        }
        self.finish_recording_now();
        // 書き戻しきれなかった入力をそのままポストロールへ流し、継ぎ目の段差を防ぐ
        self.feed_first_tail_from_rec_gap(next_idx, written);
        // 残りの入力時間だけ再生位置を進め、直後の段差と拍の遅れを防ぐ
        if self.loop_len > 0 {
            self.play_pos = (written - next_idx) % self.loop_len;
        }
    }

    fn restore_rec_finish(&mut self, rf: RecFinishSnapshot, elapsed: usize) {
        let RecFinishSnapshot {
            prev_rec,
            prev_undo,
            prev_loop_len,
            prev_play_pos,
            prev_playing,
            prev_stopping,
            has_first_seam_capture,
            applied_delta_fade,
        } = rf;
        let overflow = self.rec_gap_overflow;
        let written = self.rec_gap_written;
        self.clear_rec_gap();
        match prev_rec {
            ActiveRec::First { slot } => {
                self.first_tail_capture = None;
                let t = &self.tracks[slot as usize];
                let eff_gain = self.play_gain * t.mute_gain * t.vis_gain;
                let fading = eff_gain > 0.0 && self.loop_len > 0 && t.in_use;
                if fading {
                    // すでに再生が始まっていれば、その音を 5ms で絞って消す
                    self.first_fade_out = Some((slot, self.play_pos, self.loop_len, eff_gain));
                }
                if has_first_seam_capture {
                    let id = self.tracks[slot as usize].id;
                    if fading {
                        // フェード中に継ぎ目を加工前へ戻すと段差が出るため、絞り切ってから戻す
                        self.pending_first_seam_restore = Some((slot, id, self.loop_len));
                    } else {
                        self.restore_first_seam(slot, id, self.loop_len);
                    }
                }
                self.loop_len = prev_loop_len;
                self.play_pos = prev_play_pos;
                self.playing = prev_playing;
                self.stopping = prev_stopping;
                self.play_gain = 0.0;
                self.rec_env = 0.0;
                self.rec = prev_rec;
                let id = self.tracks[slot as usize].id;
                // 終了後に走り始めた 1 周再計算を取り消し、退避していた仮ウィンドウ基準の波形を戻す
                self.wave_rebuilds
                    .retain(|j| !(j.slot == slot && j.id == id));
                if self.saved_first_wave_slot == slot && self.saved_first_wave_id == id {
                    let restored_win = if self.saved_first_wave_win > 0 {
                        self.saved_first_wave_win
                    } else {
                        first_rec_window_for(
                            self.play_pos,
                            self.cfg.sample_rate,
                            self.cfg.max_loop_samples,
                        )
                    };
                    self.rec_first_win_samples = restored_win;
                    let t = &mut self.tracks[slot as usize];
                    t.wave = self.saved_first_wave;
                    t.wave_dirty = true;
                    t.wave_force_emit = true;
                    self.dirty_events = true;
                } else {
                    self.rec_first_win_samples = first_rec_window_for(
                        self.play_pos,
                        self.cfg.sample_rate,
                        self.cfg.max_loop_samples,
                    );
                }
                self.saved_first_wave_slot = NONE;
                self.saved_first_wave_id = 0;
                self.saved_first_wave_win = 0;
                self.undo = prev_undo;
                // 隙間中の入力を書き戻し、途切れ・段差・長さずれを防ぐ
                if overflow {
                    self.first_fade_in_rem = self.fade_len;
                } else {
                    for i in 0..written {
                        if self.play_pos >= self.cfg.max_loop_samples {
                            self.finalize_first_overflow(i, written, true);
                            return;
                        }
                        let sample = self.rec_gap_buf[i];
                        if self.write_sample(slot, self.play_pos, sample) {
                            let rec_pos = self.play_pos;
                            let t = &mut self.tracks[slot as usize];
                            t.rec_written += 1;
                            t.last_written = rec_pos + 1;
                            self.update_first_wave_bin(slot, rec_pos, sample.abs() as f64);
                            self.play_pos += 1;
                            if self.play_pos >= self.cfg.max_loop_samples {
                                self.finalize_first_overflow(i + 1, written, true);
                                return;
                            }
                        } else {
                            self.finalize_first_overflow(i, written, false);
                            return;
                        }
                    }
                }
            }
            ActiveRec::Track {
                slot,
                auto_finish,
                remaining,
                ..
            } => {
                self.rec = prev_rec;
                self.undo = prev_undo;
                let auto_limit = auto_finish.then_some(remaining);
                self.restore_track_or_overdub_gap(
                    slot,
                    prev_play_pos,
                    applied_delta_fade,
                    overflow,
                    written,
                    elapsed,
                    auto_limit,
                );
                self.restore_playback_after_revert(
                    prev_playing,
                    prev_stopping,
                    prev_play_pos,
                    elapsed,
                );
            }
            ActiveRec::Overdub { layer_slot, .. } => {
                self.rec = prev_rec;
                self.undo = prev_undo;
                self.active_layer_gain = self.layer_gain.clamp(0.0, 1.0);
                self.restore_track_or_overdub_gap(
                    layer_slot,
                    prev_play_pos,
                    applied_delta_fade,
                    overflow,
                    written,
                    elapsed,
                    None,
                );
                self.restore_playback_after_revert(
                    prev_playing,
                    prev_stopping,
                    prev_play_pos,
                    elapsed,
                );
            }
            ActiveRec::None => {}
        }
    }

    /// 2 本目以降の録音・重ね録りの隙間中の入力を退避バッファから書き戻す
    #[allow(clippy::too_many_arguments)]
    fn restore_track_or_overdub_gap(
        &mut self,
        slot: u16,
        prev_play_pos: usize,
        applied_delta_fade: usize,
        overflow: bool,
        written: usize,
        elapsed: usize,
        auto_limit: Option<usize>,
    ) {
        if overflow || self.loop_len == 0 {
            // あふれたときは末尾フェードアウトを残し、同じ差分の二重引きを防ぐため捨てる
            self.clear_deltas();
            self.rec_env = 0.0;
            if let Some(lim) = auto_limit {
                if written >= lim {
                    self.finish_recording_now();
                } else if let ActiveRec::Track { remaining, .. } = &mut self.rec {
                    *remaining = lim - written;
                }
            }
            return;
        }
        let finish_at = auto_limit.is_some_and(|lim| written >= lim);
        let write_len = auto_limit.map_or(written, |lim| written.min(lim));
        let loop_len = self.loop_len;
        let f = self.fade_len.min(loop_len / 2).max(1);
        let cur_pos = advance_pos(prev_play_pos, elapsed, loop_len);
        let rel_cur = (cur_pos + loop_len - prev_play_pos) % loop_len;
        // 書き戻し範囲が現在の再生位置 `cur_pos` の前後 `f` サンプルに掛かる場合
        // （自動終了で `write_len < elapsed` になった場合を含む）、段差を残さないよう滑らかに絞る
        let wraps_near_play_pos =
            write_len + f > loop_len || rel_cur < write_len + f || rel_cur + f > loop_len;
        if wraps_near_play_pos {
            self.clear_deltas();
            for i in 0..write_len {
                let pos = advance_pos(prev_play_pos, i, loop_len);
                let dist_before = (cur_pos + loop_len - pos - 1) % loop_len;
                let dist_after = (pos + loop_len - cur_pos) % loop_len;
                let g_pos = (dist_before as f64 / f as f64)
                    .min(dist_after as f64 / f as f64)
                    .min(1.0);
                let g_head = ((i + 1) as f64 / f as f64).min(1.0);
                let sample = (self.rec_gap_buf[i] as f64 * g_pos * g_head) as f32;
                if self.add_sample(slot, pos, sample) {
                    self.record_delta(pos, sample);
                    let t = &mut self.tracks[slot as usize];
                    t.rec_written += 1;
                    t.last_written = pos + 1;
                } else {
                    self.notify_memory_full();
                    self.finish_recording_now();
                    return;
                }
            }
            self.rec_env = 0.0;
            if finish_at {
                self.finish_recording_now();
            } else if let Some(lim) = auto_limit
                && let ActiveRec::Track { remaining, .. } = &mut self.rec
            {
                *remaining = lim - write_len;
            }
            return;
        }
        if applied_delta_fade > 0 {
            self.restore_delta_fade(slot, applied_delta_fade);
        }
        self.rec_env = 1.0;
        for i in 0..write_len {
            let pos = advance_pos(prev_play_pos, i, loop_len);
            let sample = self.rec_gap_buf[i];
            if self.add_sample(slot, pos, sample) {
                self.record_delta(pos, sample);
                let t = &mut self.tracks[slot as usize];
                t.rec_written += 1;
                t.last_written = pos + 1;
            } else {
                self.notify_memory_full();
                self.finish_recording_now();
                return;
            }
        }
        if finish_at {
            self.finish_recording_now();
        } else if let Some(lim) = auto_limit
            && let ActiveRec::Track { remaining, .. } = &mut self.rec
        {
            *remaining = lim - write_len;
        }
    }

    fn start_rec_new(
        &mut self,
        is_short: bool,
        explicit_number: Option<usize>,
        saved_prev_pending_rec: Option<PendingRec>,
    ) -> Option<PendingShortKind> {
        let is_first = self.loop_len == 0 || self.order.is_empty();
        // 2 本目以降かつ再生中: 次のループの頭で録り始め、ちょうど 1 周で自動的に終わる
        if !is_first && self.playing && !self.stopping {
            if !self.has_free_chunk() {
                if is_short {
                    self.pending_rec = saved_prev_pending_rec;
                }
                self.notify_memory_full();
                return None;
            }
            let replaced = self.pending_rec.replace(PendingRec {
                number: explicit_number,
            });
            let prev_pending_rec = saved_prev_pending_rec.or(replaced);
            self.dirty_events = true;
            return is_short.then_some(PendingShortKind::RecWaitSet {
                prev_pending_rec,
                prev_play_pos: self.play_pos,
                prev_playing: self.playing,
                prev_stopping: self.stopping,
            });
        }
        self.start_rec_new_now(is_short, explicit_number, !is_first)
    }

    fn start_rec_new_now(
        &mut self,
        is_short: bool,
        explicit_number: Option<usize>,
        auto_finish: bool,
    ) -> Option<PendingShortKind> {
        let prev_undo = if is_short {
            std::mem::replace(&mut self.undo, UndoSlot::None)
        } else {
            self.commit_undo();
            UndoSlot::None
        };
        if !self.has_free_chunk() {
            if is_short {
                self.undo = prev_undo;
            }
            self.notify_memory_full();
            return None;
        }
        let prev_selected_id = self.selected_id;
        let prev_selected_slot = self.find_slot_by_id(prev_selected_id).unwrap_or(NONE);
        let prev_loop_len = self.loop_len;
        let prev_play_pos = self.play_pos;
        let prev_playing = self.playing;
        let prev_stopping = self.stopping;
        let prev_pending_rec = self.pending_rec.take();

        let number = explicit_number.unwrap_or_else(|| self.next_free_track_number());
        let Some((slot, id)) = self.alloc_track_slot(false, number) else {
            if is_short {
                self.undo = prev_undo;
                self.pending_rec = prev_pending_rec;
            }
            self.notify_memory_full();
            return None;
        };
        self.clear_deltas();
        // 直前の唯一の録音が Undo されていた場合、新しい録音は最初の録音として開始する
        if self.loop_len == 0 || self.order.is_empty() {
            if is_short {
                self.fade_out_undone_only_track(&prev_undo);
            }
            self.snapshot_pre_roll();
            self.loop_len = 0;
            self.insert_order_sorted(slot);
            self.selected_id = id;
            self.play_pos = 0;
            self.playing = false;
            self.stopping = false;
            self.play_gain = 0.0;
            self.rec_env = 0.0;
            self.rec_first_win_samples =
                first_rec_initial_samples(self.cfg.sample_rate, self.cfg.max_loop_samples);
            self.rec = ActiveRec::First { slot };
        } else {
            if !self.playing || self.stopping {
                self.playing = true;
                self.stopping = false;
                // 停止フェード中（まだ音が鳴っている）は頭へ飛ばさず今の位置から滑らかに戻す
                if self.play_gain <= 0.0 {
                    self.play_pos = 0;
                }
            }
            self.insert_order_sorted(slot);
            self.selected_id = id;
            self.rec_env = 0.0;
            self.rec = ActiveRec::Track {
                slot,
                prev_selected_slot,
                prev_selected_id,
                auto_finish,
                remaining: self.loop_len,
            };
        }
        self.dirty_events = true;
        is_short.then_some(PendingShortKind::RecStart {
            slot,
            prev_selected_id,
            prev_loop_len,
            prev_play_pos,
            prev_playing,
            prev_stopping,
            prev_undo,
            prev_pending_rec,
        })
    }

    fn start_overdub_selected(
        &mut self,
        is_short: bool,
        prev_pending_rec: Option<PendingRec>,
    ) -> Option<PendingShortKind> {
        if self.order.is_empty() {
            return self.start_rec_new_now(is_short, None, false);
        }
        let Some(slot) = self.find_slot_by_id(self.selected_id) else {
            let slot = self.order[0];
            let id = self.tracks[slot as usize].id;
            self.selected_id = id;
            return self.start_overdub_on(slot, id, is_short, prev_pending_rec);
        };
        let id = self.tracks[slot as usize].id;
        self.start_overdub_on(slot, id, is_short, prev_pending_rec)
    }

    fn start_overdub_on(
        &mut self,
        target_slot: u16,
        target_id: u64,
        is_short: bool,
        prev_pending_rec: Option<PendingRec>,
    ) -> Option<PendingShortKind> {
        let prev_undo = if is_short {
            std::mem::replace(&mut self.undo, UndoSlot::None)
        } else {
            self.commit_undo();
            UndoSlot::None
        };
        if !self.has_free_chunk() {
            if is_short {
                self.undo = prev_undo;
                self.pending_rec = prev_pending_rec;
            }
            self.notify_memory_full();
            return None;
        }
        let Some((layer_slot, _)) = self.alloc_track_slot(true, 0) else {
            if is_short {
                self.undo = prev_undo;
                self.pending_rec = prev_pending_rec;
            }
            self.notify_memory_full();
            return None;
        };
        let prev_selected_id = self.selected_id;
        let prev_playing = self.playing;
        let prev_play_pos = self.play_pos;
        let prev_stopping = self.stopping;

        if !self.playing || self.stopping {
            self.playing = true;
            self.stopping = false;
            // 停止フェード中（まだ音が鳴っている）は頭へ飛ばさず今の位置から滑らかに戻す
            if self.play_gain <= 0.0 {
                self.play_pos = 0;
            }
        }
        self.clear_deltas();
        self.rec_env = 0.0;
        // prev_undo に取り消し済みの重ね録りがある間は layer_gain を 1.0 に戻さない（無音維持）
        if !matches!(prev_undo, UndoSlot::Overdub { .. }) {
            self.layer_gain = 1.0;
        }
        self.active_layer_gain = 1.0;
        self.active_layer_fade_out = 0.0;
        self.rec = ActiveRec::Overdub {
            target_slot,
            target_id,
            layer_slot,
        };
        self.selected_id = target_id;
        self.dirty_events = true;
        is_short.then_some(PendingShortKind::OverdubStart {
            layer_slot,
            prev_selected_id,
            prev_playing,
            prev_play_pos,
            prev_stopping,
            prev_undo,
            prev_pending_rec,
        })
    }

    /// 取り消し後の再生状態と位置を復元する（フェード無しで音量を切らない）
    fn restore_playback_after_revert(
        &mut self,
        prev_playing: bool,
        prev_stopping: bool,
        prev_play_pos: usize,
        elapsed: usize,
    ) {
        if prev_playing && !prev_stopping {
            if self.loop_len > 0 {
                self.play_pos = advance_pos(prev_play_pos, elapsed, self.loop_len);
            }
            self.playing = true;
            self.stopping = false;
        } else if self.play_gain > 0.0 && self.loop_len > 0 {
            if !self.order.is_empty() {
                // 鳴っている音を波形の途中で切らず、位置を進めたまま 5ms で絞って停止する
                self.playing = true;
                self.stopping = true;
            } else {
                // 唯一のトラックを Undo した残響の途中なので、位置を戻さず絞り切る
                self.playing = prev_playing;
                self.stopping = prev_stopping;
            }
        } else {
            self.play_pos = prev_play_pos;
            self.playing = prev_playing;
            self.stopping = prev_stopping;
        }
    }

    /// 短押しを元に戻す
    fn revert_short(&mut self, token: u64) {
        let Some(p) = self.pending_short.take() else {
            return;
        };
        if p.token != token {
            self.pending_short = Some(p);
            return;
        }
        self.revert_short_inner(&p, false);
    }

    /// 短押しの内部巻き戻し。`keep_first_finish` が true のとき、最初の録音終了は確定したままにする
    fn revert_short_inner(&mut self, p: &PendingShort, keep_first_finish: bool) {
        let elapsed = p.elapsed;
        let finished_rec = p.finished_rec;
        match p.kind {
            PendingShortKind::Noop => {}
            PendingShortKind::RecWaitSet {
                prev_pending_rec, ..
            } => {
                self.pending_rec = prev_pending_rec;
            }
            PendingShortKind::RecWaitClear { prev_pending_rec } => {
                if self.loop_len > 0 && !self.order.is_empty() && self.playing && !self.stopping {
                    self.pending_rec = Some(prev_pending_rec);
                }
            }
            PendingShortKind::RecStart {
                slot,
                prev_selected_id,
                prev_loop_len,
                prev_play_pos,
                prev_playing,
                prev_stopping,
                prev_undo,
                prev_pending_rec,
            } => {
                let wraps = self.loop_len > 0
                    && self.tracks[slot as usize].rec_written + self.fade_len > self.loop_len;
                self.rec = ActiveRec::None;
                self.order.retain(|&s| s != slot);
                if wraps && self.playing && self.play_gain > 0.0 {
                    // 1 周を超えて鳴り始めている場合はフェードアウトしてから解放する
                    self.schedule_fade_free(slot);
                } else {
                    self.free_track_slot(slot);
                }
                self.selected_id = prev_selected_id;
                self.loop_len = prev_loop_len;
                self.pending_rec = prev_pending_rec;
                self.restore_undone_only_fade(&prev_undo);
                self.restore_playback_after_revert(
                    prev_playing,
                    prev_stopping,
                    prev_play_pos,
                    elapsed,
                );
                self.undo = prev_undo;
                self.rec_env = 0.0;
                self.clear_deltas();
            }
            PendingShortKind::OverdubStart {
                layer_slot,
                prev_selected_id,
                prev_playing,
                prev_play_pos,
                prev_stopping,
                prev_undo,
                prev_pending_rec,
            } => {
                let target_slot = match self.rec {
                    ActiveRec::Overdub { target_slot, .. } => Some(target_slot),
                    _ => None,
                };
                let t_gain = match target_slot {
                    Some(ts) if self.tracks[ts as usize].in_use => {
                        let t = &self.tracks[ts as usize];
                        self.active_layer_gain.min(1.0) * t.vis_gain.min(1.0) * t.mute_gain.min(1.0)
                    }
                    _ => 0.0,
                };
                let wraps = self.loop_len > 0
                    && self.tracks[layer_slot as usize].rec_written + self.fade_len > self.loop_len;
                self.rec = ActiveRec::None;
                self.active_layer_fade_out = 0.0;
                if wraps && t_gain > 0.0 && self.playing && self.play_gain > 0.0 {
                    self.schedule_fade_free_at(
                        layer_slot,
                        t_gain,
                        self.play_pos,
                        self.loop_len,
                        self.play_gain,
                    );
                } else {
                    self.free_track_slot(layer_slot);
                }
                if let Some(ts) = target_slot {
                    self.schedule_wave_rebuild(ts);
                }
                self.selected_id = prev_selected_id;
                self.pending_rec = prev_pending_rec;
                self.restore_playback_after_revert(
                    prev_playing,
                    prev_stopping,
                    prev_play_pos,
                    elapsed,
                );
                self.undo = prev_undo;
                self.rec_env = 0.0;
                self.clear_deltas();
            }
            PendingShortKind::MuteToggle {
                slot,
                was_pending,
                crossed_boundary,
            } => {
                if self.tracks[slot as usize].in_use {
                    if was_pending && !crossed_boundary {
                        self.tracks[slot as usize].pending_mute =
                            !self.tracks[slot as usize].pending_mute;
                    } else {
                        self.tracks[slot as usize].pending_mute = false;
                        self.tracks[slot as usize].muted = !self.tracks[slot as usize].muted;
                    }
                }
            }
            PendingShortKind::SelectChange { prev_selected_id } => {
                self.selected_id = prev_selected_id;
            }
            PendingShortKind::PlayStopToggle {
                prev_playing,
                prev_stopping,
                prev_play_pos,
                prev_pending_rec,
                has_saved_mutes,
            } => {
                self.restore_playback_after_revert(
                    prev_playing,
                    prev_stopping,
                    prev_play_pos,
                    elapsed,
                );
                self.pending_rec = prev_pending_rec;
                if has_saved_mutes {
                    for i in 0..self.saved_pending_mutes.len() {
                        let s = self.saved_pending_mutes[i];
                        if self.tracks[s as usize].in_use {
                            self.tracks[s as usize].pending_mute = true;
                        }
                    }
                    self.saved_pending_mutes.clear();
                }
            }
            PendingShortKind::UndoToggle {
                prev_undo,
                prev_selected_id,
                prev_playing,
                prev_stopping,
                prev_play_pos,
                prev_pending_rec,
            } => {
                // Undo / Redo の状態を元に戻す（undone: true のトラックを order に戻さない）
                match prev_undo {
                    UndoSlot::NewTrack {
                        track_slot, undone, ..
                    } => {
                        self.order.retain(|&s| s != track_slot);
                        if !undone {
                            self.insert_order_sorted(track_slot);
                            self.mark_wave_resend(track_slot);
                        }
                    }
                    UndoSlot::Overdub { target_slot, .. } => {
                        self.schedule_wave_rebuild(target_slot);
                    }
                    UndoSlot::None => {}
                }
                self.undo = prev_undo;
                self.selected_id = prev_selected_id;
                self.pending_rec = prev_pending_rec;
                self.restore_playback_after_revert(
                    prev_playing,
                    prev_stopping,
                    prev_play_pos,
                    elapsed,
                );
            }
            PendingShortKind::ClearTrackSoft {
                slot,
                prev_selected_id,
                prev_loop_len,
                prev_play_pos,
                prev_playing,
                prev_stopping,
                prev_pending_rec,
                prev_pending_mute,
                cleared_undo,
                soft_play_gain,
                soft_fade,
                ..
            } => {
                let was_empty = self.order.is_empty();
                self.cancel_fade_free(slot);
                self.insert_order_sorted(slot);
                self.mark_wave_resend(slot);
                self.tracks[slot as usize].pending_mute = prev_pending_mute;
                // 短押し中にフェードしていた音量から滑らかに戻す
                self.tracks[slot as usize].vis_gain = soft_fade.clamp(0.0, 1.0);
                if was_empty && soft_play_gain > 0.0 && prev_loop_len > 0 {
                    self.play_gain = soft_play_gain;
                }
                self.selected_id = prev_selected_id;
                self.loop_len = prev_loop_len;
                self.pending_rec = prev_pending_rec;
                self.restore_playback_after_revert(
                    prev_playing,
                    prev_stopping,
                    prev_play_pos,
                    elapsed,
                );
                if let Some(u) = cleared_undo {
                    self.undo = u;
                }
            }
            PendingShortKind::ClearAllSoft {
                prev_selected_id,
                prev_loop_len,
                prev_play_pos,
                prev_playing,
                prev_stopping,
                prev_undo,
                prev_pending_rec,
                soft_play_gain,
                soft_fade,
                ..
            } => {
                std::mem::swap(&mut self.order, &mut self.saved_order);
                self.saved_order.clear();
                let vg = soft_fade.clamp(0.0, 1.0);
                for i in 0..self.order.len() {
                    let s = self.order[i];
                    self.cancel_fade_free(s);
                    self.tracks[s as usize].vis_gain = vg;
                    self.mark_wave_resend(s);
                }
                for i in 0..self.saved_pending_mutes.len() {
                    let s = self.saved_pending_mutes[i];
                    if self.tracks[s as usize].in_use {
                        self.tracks[s as usize].pending_mute = true;
                    }
                }
                self.saved_pending_mutes.clear();
                if soft_play_gain > 0.0 && prev_loop_len > 0 && !self.order.is_empty() {
                    self.play_gain = soft_play_gain;
                }
                self.selected_id = prev_selected_id;
                self.loop_len = prev_loop_len;
                self.pending_rec = prev_pending_rec;
                self.restore_undone_only_fade(&prev_undo);
                self.restore_playback_after_revert(
                    prev_playing,
                    prev_stopping,
                    prev_play_pos,
                    elapsed,
                );
                self.undo = prev_undo;
            }
        }
        if let Some(rf) = finished_rec {
            if keep_first_finish && matches!(rf.prev_rec, ActiveRec::First { .. }) {
                // 最初の録音を終える短押しの後に録音終了系の操作が続いたので、
                // 1 回目に踏んだ位置で確定したままにする
                self.clear_rec_gap();
                self.commit_undo_slot(rf.prev_undo);
            } else {
                self.restore_rec_finish(rf, elapsed);
            }
        }
        self.dirty_events = true;
    }

    /// 短押しのルーパー操作を別のルーパー操作へ置き換える。
    /// - `short=Rec` + `follow=Overdub` は録音した先頭をそのまま引き継いで重ね録りへ切り替える
    /// - 最初の録音を終えた短押しの後にルーパー操作が続いた場合は、1 回目に踏んだ位置で長さを確定する
    /// - それ以外は短押しを巻き戻してから通常の操作を実行する
    fn replace_short(&mut self, token: u64, action: LooperAction) {
        let Some(p) = self.pending_short.take() else {
            let _ = self.exec_action(action, None);
            return;
        };
        if p.token != token {
            // 別ボタンの未確定短押しが残っていたら、先に確定してから実行する
            self.pending_short = Some(p);
            self.commit_pending_short();
            let _ = self.exec_action(action, None);
            return;
        }
        if action == LooperAction::Overdub {
            match (&p.kind, p.finished_rec, self.rec) {
                (PendingShortKind::RecWaitSet { .. }, None, ActiveRec::None) => {
                    // 短押し = 録音（待ち）の後に 2 回踏み = 重ね録りが来たら、待ちを取り消してすぐ重ね録りを始める
                    self.pending_rec = None;
                    let _ = self.exec_action(LooperAction::Overdub, None);
                    self.dirty_events = true;
                    return;
                }
                (
                    PendingShortKind::RecStart { prev_undo, .. },
                    None,
                    ActiveRec::Track {
                        slot,
                        prev_selected_slot,
                        prev_selected_id,
                        ..
                    },
                ) if prev_selected_slot != NONE
                    && self.tracks[prev_selected_slot as usize].in_use =>
                {
                    let prev_undo = *prev_undo;
                    self.clear_rec_gap();
                    self.commit_undo_slot(prev_undo);
                    self.order.retain(|&s| s != slot);
                    self.tracks[slot as usize].is_layer = true;
                    self.tracks[slot as usize].id = 0;
                    self.tracks[slot as usize].number = 0;
                    self.selected_id = prev_selected_id;
                    self.active_layer_gain = 1.0;
                    let prev_t = &self.tracks[prev_selected_slot as usize];
                    let target_gain = prev_t.mute_gain.min(1.0) * prev_t.vis_gain.min(1.0);
                    let src_t = &self.tracks[slot as usize];
                    let wraps =
                        self.loop_len > 0 && src_t.rec_written + self.fade_len > self.loop_len;
                    self.active_layer_fade_out =
                        if wraps && self.playing && self.play_gain > 0.0 && target_gain < 1.0 {
                            src_t.vis_gain.min(1.0) * src_t.mute_gain.min(1.0)
                        } else {
                            0.0
                        };
                    self.rec = ActiveRec::Overdub {
                        target_slot: prev_selected_slot,
                        target_id: prev_selected_id,
                        layer_slot: slot,
                    };
                    self.dirty_events = true;
                    return;
                }
                (PendingShortKind::RecStart { prev_undo, .. }, _, ActiveRec::First { .. }) => {
                    // トラックが無いときの重ね録りは最初の録音と同じ
                    self.clear_rec_gap();
                    self.commit_undo_slot(*prev_undo);
                    return;
                }
                (
                    PendingShortKind::Noop,
                    Some(RecFinishSnapshot {
                        prev_rec: ActiveRec::First { .. },
                        prev_undo,
                        ..
                    }),
                    _,
                ) => {
                    // 最初の録音を終えて既に再生している場合、位置を 0 に戻さずそのまま重ね録りを始める
                    self.clear_rec_gap();
                    self.commit_undo_slot(prev_undo);
                    let _ = self.exec_action(LooperAction::Overdub, None);
                    return;
                }
                _ => {}
            }
        }
        let keep_first_finish = matches!(
            p.finished_rec,
            Some(RecFinishSnapshot {
                prev_rec: ActiveRec::First { .. },
                ..
            })
        );
        // 最初の録音終了を 1 回目の位置で既に確定した場合、続く「録音」や同じ番号の録音で
        // 2 本目の録音や重ね録りへ進まず、そのまま再生へ移った状態を保つ
        let already_finished_first = keep_first_finish
            && match (action, p.finished_rec) {
                (LooperAction::Rec | LooperAction::FinishRec, _) => true,
                (
                    LooperAction::TrackRec(num),
                    Some(RecFinishSnapshot {
                        prev_rec: ActiveRec::First { slot },
                        ..
                    }),
                ) => self.tracks[slot as usize].in_use && self.tracks[slot as usize].number == num,
                _ => false,
            };
        self.revert_short_inner(&p, keep_first_finish);
        if !already_finished_first {
            let _ = self.exec_action(action, None);
        }
    }

    fn toggle_undo(&mut self, is_short: bool) -> Option<PendingShortKind> {
        let prev_undo = self.undo;
        let prev_selected_id = self.selected_id;
        let prev_playing = self.playing;
        let prev_stopping = self.stopping;
        let prev_play_pos = self.play_pos;
        let prev_pending_rec = self.pending_rec.take();
        match &mut self.undo {
            UndoSlot::None => {
                if prev_pending_rec.is_some() {
                    self.dirty_events = true;
                    return is_short.then_some(PendingShortKind::UndoToggle {
                        prev_undo,
                        prev_selected_id,
                        prev_playing,
                        prev_stopping,
                        prev_play_pos,
                        prev_pending_rec,
                    });
                }
                return None;
            }
            UndoSlot::NewTrack {
                track_slot,
                track_id,
                undone,
            } => {
                let slot = *track_slot;
                let id = *track_id;
                if !*undone {
                    *undone = true;
                    if self.play_gain <= 0.0 {
                        // 停止中（無音）に取り消した場合は即座に 0 にして、後の録音開始や置換で突然鳴らないようにする
                        self.tracks[slot as usize].vis_gain = 0.0;
                    }
                    self.order.retain(|&s| s != slot);
                    if self.selected_id == id {
                        self.selected_id =
                            self.order.last().map_or(0, |&s| self.tracks[s as usize].id);
                    }
                    if self.order.is_empty() {
                        self.playing = false;
                        self.stopping = false;
                    }
                } else {
                    *undone = false;
                    // トラックの本数によらず今の vis_gain から滑らかに 1.0 へ戻す（残響中なら切らず、無音ならフェードインする）
                    self.insert_order_sorted(slot);
                    if !self.playing || self.stopping {
                        self.tracks[slot as usize].pending_mute = false;
                    }
                    self.mark_wave_resend(slot);
                    self.selected_id = id;
                    if self.order.len() == 1 && self.loop_len > 0 {
                        self.playing = true;
                        self.stopping = false;
                    }
                }
                self.dirty_events = true;
            }
            UndoSlot::Overdub {
                target_slot,
                undone,
                ..
            } => {
                *undone = !*undone;
                let ts = *target_slot;
                self.schedule_wave_rebuild(ts);
                self.dirty_events = true;
            }
        }
        is_short.then_some(PendingShortKind::UndoToggle {
            prev_undo,
            prev_selected_id,
            prev_playing,
            prev_stopping,
            prev_play_pos,
            prev_pending_rec,
        })
    }

    fn clear_selected(&mut self, is_short: bool) -> Option<PendingShortKind> {
        let prev_pending_rec = self.pending_rec.take();
        let Some(pos) = self.find_order_by_id(self.selected_id) else {
            if prev_pending_rec.is_some() {
                self.dirty_events = true;
            }
            return None;
        };
        let prev_selected_id = self.selected_id;
        let prev_loop_len = self.loop_len;
        let prev_play_pos = self.play_pos;
        let prev_playing = self.playing;
        let prev_stopping = self.stopping;
        let soft_play_gain = if self.playing { self.play_gain } else { 0.0 };

        let slot = self.order.remove(pos);
        let id = self.tracks[slot as usize].id;
        let prev_pending_mute = self.tracks[slot as usize].pending_mute;
        self.tracks[slot as usize].pending_mute = false;

        let clear_undo = match &self.undo {
            UndoSlot::NewTrack { track_id, .. } => *track_id == id,
            UndoSlot::Overdub { target_id, .. } => *target_id == id,
            UndoSlot::None => false,
        };
        let cleared_undo = if clear_undo {
            let u = std::mem::replace(&mut self.undo, UndoSlot::None);
            if !is_short && matches!(u, UndoSlot::Overdub { .. }) {
                self.fade_or_free_undo_slot(u, None, self.play_pos, self.loop_len, self.play_gain);
            }
            Some(u)
        } else {
            None
        };

        let soft_fade = self.tracks[slot as usize].vis_gain.clamp(0.0, 1.0);
        if !is_short {
            self.schedule_fade_free(slot);
        }
        if self.order.is_empty() {
            let has_hidden = matches!(self.undo, UndoSlot::NewTrack { undone: true, .. });
            if !has_hidden && !is_short {
                self.loop_len = 0;
                self.play_pos = 0;
                self.play_gain = 0.0;
            }
            self.playing = false;
            self.stopping = false;
            self.selected_id = 0;
        } else {
            let next_pos = pos.min(self.order.len() - 1);
            self.selected_id = self.tracks[self.order[next_pos] as usize].id;
        }
        self.dirty_events = true;
        is_short.then_some(PendingShortKind::ClearTrackSoft {
            slot,
            prev_selected_id,
            prev_loop_len,
            prev_play_pos,
            prev_playing,
            prev_stopping,
            prev_pending_rec,
            prev_pending_mute,
            cleared_undo,
            soft_pos: prev_play_pos,
            soft_len: prev_loop_len,
            soft_play_gain,
            soft_fade,
        })
    }

    fn clear_all(&mut self, is_short: bool) -> Option<PendingShortKind> {
        let prev_selected_id = self.selected_id;
        let prev_loop_len = self.loop_len;
        let prev_play_pos = self.play_pos;
        let prev_playing = self.playing;
        let prev_stopping = self.stopping;
        let prev_undo = self.undo;
        let prev_pending_rec = self.pending_rec.take();
        let soft_play_gain = if self.playing { self.play_gain } else { 0.0 };

        if is_short {
            self.saved_pending_mutes.clear();
        }
        for i in 0..self.order.len() {
            let s = self.order[i];
            if self.tracks[s as usize].pending_mute {
                if is_short {
                    self.saved_pending_mutes.push(s);
                }
                self.tracks[s as usize].pending_mute = false;
            }
        }
        self.rec = ActiveRec::None;
        self.rec_first_win_samples = 0;
        self.saved_first_wave_slot = NONE;
        self.saved_first_wave_id = 0;
        self.saved_first_wave_win = 0;
        let u = std::mem::replace(&mut self.undo, UndoSlot::None);
        if is_short {
            self.fade_out_undone_only_track(&u);
            self.saved_order.clear();
            std::mem::swap(&mut self.order, &mut self.saved_order);
        } else {
            self.first_tail_capture = None;
            self.fade_or_free_undo_slot(u, None, self.play_pos, self.loop_len, self.play_gain);
            while let Some(s) = self.order.pop() {
                self.schedule_fade_free(s);
            }
        }
        self.loop_len = 0;
        self.play_pos = 0;
        self.playing = false;
        self.stopping = false;
        self.play_gain = 0.0;
        self.rec_env = 0.0;
        self.first_fade_in_rem = 0;
        if !is_short {
            self.layer_gain = 1.0;
            self.clear_rec_gap();
        }
        self.selected_id = 0;
        self.memory_full = false;
        self.wave_rebuilds.clear();
        self.clear_deltas();
        self.dirty_events = true;
        is_short.then_some(PendingShortKind::ClearAllSoft {
            prev_selected_id,
            prev_loop_len,
            prev_play_pos,
            prev_playing,
            prev_stopping,
            prev_undo,
            prev_pending_rec,
            soft_pos: prev_play_pos,
            soft_len: prev_loop_len,
            soft_play_gain,
            soft_fade: if soft_play_gain > 0.0 && prev_loop_len > 0 {
                1.0
            } else {
                0.0
            },
        })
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

    fn send_act(h: &mut LooperHandle, action: LooperAction) {
        assert!(h.send(LooperCmd::Action(action)));
    }

    fn max_step(samples: &[f64]) -> f64 {
        samples
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f64, f64::max)
    }

    #[test]
    fn first_rec_sets_common_length_and_plays_seamlessly_without_gap() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        let out_rec = run(&mut eng, &vec![0.5; 2000]);
        assert!(out_rec.iter().all(|&v| (v - 0.5).abs() < 1e-6));

        send_act(&mut h, LooperAction::Rec);
        let out_play = run(&mut eng, &vec![0.0; 2000]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::Playing);
        assert_eq!(eng.loop_len, 2000);
        assert_eq!(snap.tracks.len(), 1);
        assert!(snap.tracks[0].selected);
        assert!(
            (out_play[1000] - 0.5).abs() < 1e-3,
            "got {}",
            out_play[1000]
        );
        // 伸ばした音の継ぎ目（末尾）に大きな段差が無いこと
        assert!(max_step(&out_play[1000..]) < 0.05);
    }

    #[test]
    fn second_track_waits_for_head_and_auto_finishes_after_one_loop() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; 4000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 1000]); // play_pos = 1000

        // 再生中の 2 本目録音は待ちになり、まだトラックは増えない
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &[0.9; 1]);
        let snap = h.snapshot();
        assert_eq!(snap.tracks.len(), 1);
        assert!(snap.rec_pending);
        assert_eq!(snap.rec_pending_number, Some(2));

        // 頭まで残り 2998 サンプルの間はまだ録音が始まっていない
        run(&mut eng, &vec![0.9; 2998]);
        assert_eq!(h.snapshot().phase, LooperPhase::Playing);
        // あと 1 サンプルで頭に達し、次のサンプルから録音開始
        run(&mut eng, &[0.9; 1]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::RecTrack);
        assert!(!snap.rec_pending);
        assert_eq!(snap.tracks.len(), 2);
        assert_eq!(snap.selected, Some(2));

        // ちょうど 1 周（4000 サンプル）で自動的に終了して再生へ移る
        run(&mut eng, &vec![0.3; 3999]);
        assert_eq!(h.snapshot().phase, LooperPhase::RecTrack);
        run(&mut eng, &[0.3; 1]);
        assert_eq!(h.snapshot().phase, LooperPhase::Playing);

        // T1 を停止して頭から T2 だけを確認すると、0.3 が入っている（待ち中の 0.9 は入っていない）
        send_act(&mut h, LooperAction::PlayStop);
        run(&mut eng, &vec![0.0; 512]);
        send_act(&mut h, LooperAction::TrackMute(1));
        send_act(&mut h, LooperAction::PlayStop);
        let out = run(&mut eng, &vec![0.0; 4000]);
        assert!(
            (out[2000] - 0.3).abs() < 1e-2,
            "2本目が鳴らない: {}",
            out[2000]
        );
        assert!(
            out[2000].abs() < 0.5,
            "待ち中の入力が混入した: {}",
            out[2000]
        );
    }

    #[test]
    fn second_track_manual_finish_before_one_loop_leaves_rest_silent() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; 4000]);
        send_act(&mut h, LooperAction::Rec);
        send_act(&mut h, LooperAction::Rec); // 頭(0)で開始する待ち
        run(&mut eng, &vec![0.0; 4000]); // 1 周回して頭で開始
        assert_eq!(h.snapshot().phase, LooperPhase::RecTrack);
        run(&mut eng, &vec![0.3; 1500]);
        send_act(&mut h, LooperAction::Rec); // 途中で終了
        run(&mut eng, &[0.0; 1]);
        assert_eq!(h.snapshot().phase, LooperPhase::Playing);

        send_act(&mut h, LooperAction::PlayStop);
        run(&mut eng, &vec![0.0; 512]);
        send_act(&mut h, LooperAction::TrackMute(1));
        send_act(&mut h, LooperAction::PlayStop);
        let out = run(&mut eng, &vec![0.0; 4000]);
        assert!(
            (out[750] - 0.3).abs() < 1e-2,
            "前半が鳴らない: {}",
            out[750]
        );
        assert!(out[2500].abs() < 1e-3, "残りが無音でない: {}", out[2500]);
    }

    #[test]
    fn overdub_undo_restores_original_audio_and_redo_brings_it_back() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; 3000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 500]);

        send_act(&mut h, LooperAction::Overdub);
        run(&mut eng, &vec![0.4; 2000]);
        send_act(&mut h, LooperAction::Overdub);
        let before_undo = run(&mut eng, &vec![0.0; 3000]);
        let peak = before_undo.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!(
            (peak - 0.6).abs() < 0.05,
            "重ね録りが足されていない: {peak}"
        );

        send_act(&mut h, LooperAction::Undo);
        run(&mut eng, &vec![0.0; 500]);
        let after_undo = run(&mut eng, &vec![0.0; 3000]);
        let max_undo = after_undo.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!(
            (max_undo - 0.2).abs() < 0.02,
            "Undo で元に戻っていない: {max_undo}"
        );

        send_act(&mut h, LooperAction::Undo);
        run(&mut eng, &vec![0.0; 500]);
        let after_redo = run(&mut eng, &vec![0.0; 3000]);
        let max_redo = after_redo.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!(
            (max_redo - 0.6).abs() < 0.05,
            "Redo で戻っていない: {max_redo}"
        );
    }

    #[test]
    fn overdub_wrapping_past_one_loop_has_no_step_noise_at_end() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; 3000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 500]);

        // 1 周を超えて重ね録り（0.1 を足す）
        send_act(&mut h, LooperAction::Overdub);
        run(&mut eng, &vec![0.1; 4200]);
        send_act(&mut h, LooperAction::Overdub);

        // 次の周の 1 周分を確かめる
        let loop_out = run(&mut eng, &vec![0.0; 3000]);
        // 全区間で大きな段差が無いこと
        assert!(
            max_step(&loop_out) < 0.05,
            "段差が大きすぎる: {}",
            max_step(&loop_out)
        );
        // オーバーダブ終了位置の前後（先頭・末尾の継ぎ目を含む全区間）で前の周の 0.3 が削られていないこと
        let mut min_val = f64::INFINITY;
        for &v in &loop_out {
            min_val = min_val.min(v);
        }
        assert!(
            min_val > 0.28,
            "継ぎ目または途中で前の周の音が削られた: min={min_val}"
        );
    }

    #[test]
    fn short_rec_then_long_undo_undoes_the_previous_recording() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        // 1 本目・2 本目を録音（2 本目は次の頭で開始して 1 周で自動終了）
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; 2000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 200]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; 4000]);
        assert_eq!(h.snapshot().tracks.len(), 2);
        assert_eq!(h.snapshot().phase, LooperPhase::Playing);

        // ボタン 1 長押し相当: 短押し Rec（待ち）を始めてから長押し Undo に置換
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::Rec,
        });
        run(&mut eng, &vec![0.4; 500]);
        h.send(LooperCmd::RevertShort { token: 1 });
        send_act(&mut h, LooperAction::Undo);
        run(&mut eng, &vec![0.0; 100]);
        assert_eq!(
            h.snapshot().tracks.len(),
            1,
            "直前の録音が取り消されなかった"
        );

        // もう一度ボタン 1 長押しでやり直し
        h.send(LooperCmd::BeginShort {
            token: 2,
            action: LooperAction::Rec,
        });
        run(&mut eng, &vec![0.4; 500]);
        h.send(LooperCmd::RevertShort { token: 2 });
        send_act(&mut h, LooperAction::Undo);
        run(&mut eng, &vec![0.0; 100]);
        assert_eq!(h.snapshot().tracks.len(), 2, "やり直しで戻らなかった");
    }

    #[test]
    fn short_rec_finish_then_double_stop_keeps_recording() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        // RC-1 式: 短押し Rec で録音開始
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::Rec,
        });
        run(&mut eng, &vec![0.3; 2000]);
        // 1 回目の踏みで短押し Rec（録音終了）、続けて 2 回踏みの PlayStop
        h.send(LooperCmd::BeginShort {
            token: 2,
            action: LooperAction::Rec,
        });
        run(&mut eng, &vec![0.0; 100]);
        h.send(LooperCmd::RevertShort { token: 2 });
        send_act(&mut h, LooperAction::PlayStop);
        run(&mut eng, &vec![0.0; 512]);
        let snap = h.snapshot();
        assert_eq!(snap.tracks.len(), 1, "録音が消えてしまった");
        assert_eq!(snap.phase, LooperPhase::Stopped, "停止していない");
    }

    #[test]
    fn short_rec_finish_then_double_overdub_starts_overdubbing() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::Rec,
        });
        run(&mut eng, &vec![0.3; 2000]);
        // 録音中にボタン 1 を 2 回踏み（短押し Rec で終了 → RetargetShortToOverdub）
        h.send(LooperCmd::BeginShort {
            token: 2,
            action: LooperAction::Rec,
        });
        run(&mut eng, &vec![0.0; 100]);
        h.send(LooperCmd::ReplaceShort {
            token: 2,
            action: LooperAction::Overdub,
        });
        run(&mut eng, &vec![0.0; 100]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::Overdub);
        assert_eq!(snap.tracks.len(), 1);
    }

    #[test]
    fn short_next_track_reverted_by_long_exit_keeps_selection() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; 2000]);
        send_act(&mut h, LooperAction::Rec);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; 4000]); // 頭で開始して 1 周で自動終了
        send_act(&mut h, LooperAction::PrevTrack); // T1 を選択
        run(&mut eng, &vec![0.0; 50]);
        assert_eq!(h.snapshot().selected, Some(1));

        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::NextTrack,
        });
        run(&mut eng, &vec![0.0; 50]);
        assert_eq!(h.snapshot().selected, Some(2));
        h.send(LooperCmd::RevertShort { token: 1 });
        run(&mut eng, &vec![0.0; 50]);
        assert_eq!(h.snapshot().selected, Some(1));
    }

    #[test]
    fn retarget_rec_to_overdub_cancels_wait_and_starts_overdub_immediately() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; 4000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 500]);

        // 再生中: 短押し Rec（待ち）→ 2 回踏み Overdub は待ちを取り消してすぐ重ね録り
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::Rec,
        });
        run(&mut eng, &vec![0.35; 500]);
        assert!(h.snapshot().rec_pending);
        h.send(LooperCmd::ReplaceShort {
            token: 1,
            action: LooperAction::Overdub,
        });
        run(&mut eng, &[0.35; 1]);
        let snap = h.snapshot();
        assert!(!snap.rec_pending);
        assert_eq!(snap.phase, LooperPhase::Overdub);
        assert_eq!(snap.tracks.len(), 1, "トラックが増えてしまった");
        run(&mut eng, &vec![0.35; 999]);
        send_act(&mut h, LooperAction::Overdub);
        let snap = h.snapshot();
        assert_eq!(snap.tracks.len(), 1);
        assert_eq!(snap.selected, Some(1));
        send_act(&mut h, LooperAction::PlayStop);
        run(&mut eng, &vec![0.0; 512]);
        send_act(&mut h, LooperAction::PlayStop);
        let out = run(&mut eng, &vec![0.0; 2200]);
        assert!(
            (out[1500] - 0.55).abs() < 0.05,
            "重ね録りが乗っていない: {}",
            out[1500]
        );
    }

    #[test]
    fn track_rec_finishes_when_pressed_again_on_same_track() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::TrackRec(1));
        run(&mut eng, &vec![0.2; 2000]);
        send_act(&mut h, LooperAction::TrackRec(1));
        run(&mut eng, &vec![0.0; 100]);
        assert_eq!(h.snapshot().phase, LooperPhase::Playing);

        send_act(&mut h, LooperAction::TrackRec(1));
        run(&mut eng, &vec![0.1; 500]);
        assert_eq!(h.snapshot().phase, LooperPhase::Overdub);
        send_act(&mut h, LooperAction::TrackRec(1));
        run(&mut eng, &vec![0.0; 100]);
        assert_eq!(h.snapshot().phase, LooperPhase::Playing);
        assert_eq!(h.snapshot().tracks.len(), 1);

        // 再生中のミュートは待ちになり、次のループの頭で切り替わる
        send_act(&mut h, LooperAction::TrackMute(1));
        run(&mut eng, &vec![0.0; 100]);
        let snap = h.snapshot();
        assert!(!snap.tracks[0].muted);
        assert!(snap.tracks[0].pending_mute);
        run(&mut eng, &vec![0.0; 2000]);
        let snap = h.snapshot();
        assert!(snap.tracks[0].muted);
        assert!(!snap.tracks[0].pending_mute);
        assert_eq!(snap.tracks[0].state, TrackState::Muted);
    }

    #[test]
    fn undoing_the_only_track_resets_public_length_and_blocks_play() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; 2000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 100]);

        send_act(&mut h, LooperAction::Undo);
        run(&mut eng, &vec![0.0; 100]);
        let snap = h.snapshot();
        assert_eq!(snap.tracks.len(), 0);
        assert_eq!(snap.phase, LooperPhase::Empty);
        assert_eq!(snap.loop_len, 0.0);

        send_act(&mut h, LooperAction::PlayStop);
        run(&mut eng, &vec![0.0; 100]);
        assert_eq!(h.snapshot().phase, LooperPhase::Empty);
    }

    #[test]
    fn clear_and_undo_fade_without_hard_steps() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; 4000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 500]);

        send_act(&mut h, LooperAction::ClearAll);
        let out = run(&mut eng, &vec![0.0; 512]);
        assert!(
            max_step(&out) < 0.05,
            "全消去で段差が出た: {}",
            max_step(&out)
        );
    }

    #[test]
    fn clearing_all_tracks_resets_loop_length_and_track_selection() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; 2000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 100]);
        send_act(&mut h, LooperAction::ClearTrack);
        run(&mut eng, &vec![0.0; 512]);
        let snap = h.snapshot();
        assert_eq!(snap.tracks.len(), 0);
        assert_eq!(snap.phase, LooperPhase::Empty);
        assert_eq!(eng.loop_len, 0);
        assert_eq!(snap.selected, None);
    }

    #[test]
    fn memory_limit_finishes_recording_and_keeps_alert_across_snapshot() {
        let (mut eng, mut h) = new_looper(test_cfg(2));
        send_act(&mut h, LooperAction::Rec);
        let chunk = vec![0.25; 48_000];
        run(&mut eng, &chunk);
        run(&mut eng, &chunk);
        run(&mut eng, &chunk);
        // snapshot() を先に呼んでも take_memory_full_alert() の通知は消えない
        let snap = h.snapshot();
        assert!(snap.memory_full);
        assert_eq!(snap.phase, LooperPhase::Playing);
        assert_eq!(eng.loop_len, 2 * CHUNK_SAMPLES);
        assert!(h.take_memory_full_alert());
        assert!(!h.take_memory_full_alert());
    }

    #[test]
    fn recording_finishes_before_applying_another_action() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; 1500]);
        send_act(&mut h, LooperAction::PlayStop);
        run(&mut eng, &vec![0.0; 512]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::Stopped);
        assert_eq!(eng.loop_len, 1500);
        assert_eq!(snap.tracks.len(), 1);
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
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; 3000]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::Playing);
        assert_eq!(eng.loop_len, 2000);
    }

    #[test]
    fn merge_layer_runs_incrementally_across_blocks() {
        let (mut eng, mut h) = new_looper(test_cfg(32));
        // 2 チャンク（131072 サンプル）のループを作る
        send_act(&mut h, LooperAction::Rec);
        for _ in 0..3 {
            run(&mut eng, &vec![0.2; 45_000]);
            h.maintain();
        }
        send_act(&mut h, LooperAction::Rec);
        send_act(&mut h, LooperAction::Overdub);
        for _ in 0..3 {
            run(&mut eng, &vec![0.1; 45_000]);
            h.maintain();
        }
        send_act(&mut h, LooperAction::Overdub);
        // 停止してすぐ録音を開始すると分割マージが積まれる（1 ブロック内で全部は終わらない）
        send_act(&mut h, LooperAction::PlayStop);
        run(&mut eng, &vec![0.0; 512]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 512]);
        assert!(!eng.pending_merges.is_empty(), "分割マージが使われていない");
        for _ in 0..100 {
            run(&mut eng, &vec![0.0; 512]);
        }
        assert!(eng.pending_merges.is_empty(), "分割マージが完了しなかった");
    }

    #[test]
    fn over_510_tracks_still_updates_snapshot() {
        let cfg = LooperConfig {
            sample_rate: 48_000,
            max_chunks: 600,
            reserve_chunks: 16,
            max_loop_samples: 48_000,
        };
        let (mut eng, mut h) = new_looper(cfg);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.1; 256]);
        send_act(&mut h, LooperAction::Rec);
        for _ in 0..519 {
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.1; 512]); // 頭で始まって 1 周（256 サンプル）で自動終了
            h.maintain();
        }
        let snap = h.snapshot();
        assert_eq!(snap.tracks.len(), 520);
    }

    #[test]
    fn first_loop_sine_seam_and_start_have_no_hard_step() {
        for freq in [110.0f64, 220.0, 330.0, 440.0] {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            let len = 48_000usize; // 1 秒
            let input: Vec<f64> = (0..len)
                .map(|i| 0.3 * (std::f64::consts::TAU * freq * i as f64 / 48_000.0).sin())
                .collect();
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &input);
            send_act(&mut h, LooperAction::Rec);

            // 最初の再生開始〜2 周目の頭まで確認
            let out = run(&mut eng, &vec![0.0; len + 1024]);
            let start_jump = out[0].abs();
            let seam_jump = (out[len] - out[len - 1]).abs();
            let step = max_step(&out);
            assert!(start_jump < 0.03, "{freq}Hz start_jump={start_jump}");
            assert!(seam_jump < 0.03, "{freq}Hz seam_jump={seam_jump}");
            assert!(step < 0.04, "{freq}Hz max_step={step}");
        }
    }

    #[test]
    fn reverting_short_press_does_not_rewind_play_pos() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; 48_000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 10_000]);
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::Rec,
        });
        run(&mut eng, &vec![0.1; 24_000]);
        let before_revert = eng.play_pos;
        h.send(LooperCmd::RevertShort { token: 1 });
        run(&mut eng, &[0.0; 1]);
        assert!(
            eng.play_pos >= before_revert,
            "再生位置が巻き戻った: before={before_revert} after={}",
            eng.play_pos
        );
    }

    #[test]
    fn overdub_stays_audible_during_short_new_track_recording() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; 4000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 500]);
        send_act(&mut h, LooperAction::Overdub);
        run(&mut eng, &vec![0.4; 4000]);
        send_act(&mut h, LooperAction::Overdub);
        run(&mut eng, &vec![0.0; 500]);

        // 既定ボタン 1 短押し（Rec 開始）中も、直前の重ね録り（0.2 + 0.4 = 0.6）が鳴っている
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::Rec,
        });
        let during = run(&mut eng, &vec![0.0; 3000]);
        let peak = during[500..2500].iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!(
            (peak - 0.6).abs() < 0.05,
            "録音中に重ね録りが消えた: {peak}"
        );
    }

    #[test]
    fn track_rec_assigns_explicit_number_and_finishes_on_second_press() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        // 空の状態で番号 2 に録音すると T2 ができ、2 回目で終了する
        send_act(&mut h, LooperAction::TrackRec(2));
        run(&mut eng, &vec![0.2; 1000]);
        assert_eq!(h.snapshot().tracks.len(), 1);
        assert_eq!(h.snapshot().tracks[0].number, 2);
        assert_eq!(h.snapshot().selected, Some(2));
        send_act(&mut h, LooperAction::TrackRec(2));
        run(&mut eng, &vec![0.0; 100]);
        assert_eq!(h.snapshot().phase, LooperPhase::Playing);
        assert_eq!(h.snapshot().tracks.len(), 1);
        assert_eq!(h.snapshot().tracks[0].number, 2);

        // 続けて番号 1 に録音すると、再生中なので待ちになり、頭で空の T1 への新規録音になる
        send_act(&mut h, LooperAction::TrackRec(1));
        run(&mut eng, &[0.0; 1]);
        let wait_snap = h.snapshot();
        assert!(wait_snap.rec_pending);
        assert_eq!(wait_snap.rec_pending_number, Some(1));
        run(&mut eng, &vec![0.15; 999]); // 頭をまたいで録音開始
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::RecTrack);
        assert_eq!(snap.tracks.len(), 2);
        assert_eq!(snap.selected, Some(1));
        assert_eq!(
            snap.tracks.iter().map(|t| t.number).collect::<Vec<_>>(),
            vec![1, 2]
        );
        send_act(&mut h, LooperAction::TrackRec(1));
        run(&mut eng, &vec![0.0; 100]);

        // 既に存在する T2 への TrackRec(2) は即座に重ね録りになる
        send_act(&mut h, LooperAction::TrackRec(2));
        run(&mut eng, &vec![0.1; 300]);
        assert_eq!(h.snapshot().phase, LooperPhase::Overdub);
        assert_eq!(h.snapshot().selected, Some(2));
        assert_eq!(h.snapshot().tracks.len(), 2);
        send_act(&mut h, LooperAction::TrackRec(2));
        run(&mut eng, &vec![0.0; 100]);

        // 番号 9（本数+1 超）でも待ち→頭で T9 として作成・1 周で自動終了でき、再踏みは T9 への重ね録りになる
        send_act(&mut h, LooperAction::TrackRec(9));
        run(&mut eng, &vec![0.2; 2500]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::Playing);
        assert_eq!(snap.tracks.len(), 3);
        assert_eq!(
            snap.tracks.iter().map(|t| t.number).collect::<Vec<_>>(),
            vec![1, 2, 9]
        );
        send_act(&mut h, LooperAction::TrackRec(9));
        run(&mut eng, &vec![0.05; 200]);
        assert_eq!(h.snapshot().phase, LooperPhase::Overdub);
        assert_eq!(h.snapshot().tracks.len(), 3);
    }

    #[test]
    fn retarget_to_overdub_starts_recording_even_when_short_press_was_noop() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::Mute,
        });
        run(&mut eng, &vec![0.0; 100]);
        h.send(LooperCmd::ReplaceShort {
            token: 1,
            action: LooperAction::Overdub,
        });
        run(&mut eng, &vec![0.3; 1000]);
        assert_eq!(h.snapshot().phase, LooperPhase::RecFirst);
    }

    #[test]
    fn short_clear_track_preserves_other_tracks_overdub_and_free_slots() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        // T1 録音・T2 録音
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; 4000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 100]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.1; 8000]); // 頭で T2 開始→自動終了
        // T1 を選択して重ね録り（0.4）
        send_act(&mut h, LooperAction::PrevTrack);
        send_act(&mut h, LooperAction::Overdub);
        run(&mut eng, &vec![0.4; 4000]);
        send_act(&mut h, LooperAction::Overdub);
        // T2 を選択して短押し ClearTrack → 次の操作で確定
        send_act(&mut h, LooperAction::NextTrack);
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::ClearTrack,
        });
        run(&mut eng, &vec![0.0; 100]);
        send_act(&mut h, LooperAction::NextTrack); // commit_pending_short
        run(&mut eng, &vec![0.0; 500]);
        // T1 の重ね録り（0.2 + 0.4 = 0.6）が残っていること
        let out = run(&mut eng, &vec![0.0; 4000]);
        let peak = out.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!(
            (peak - 0.6).abs() < 0.05,
            "別トラックの重ね録りが消えた: {peak}"
        );
        // free_track_slots に重複が無いこと
        let mut uniq = eng.free_track_slots.clone();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(
            uniq.len(),
            eng.free_track_slots.len(),
            "トラック枠が二重解放された"
        );
    }

    #[test]
    fn reverting_play_stop_clear_and_undo_advances_play_pos_by_elapsed() {
        for (action, name) in [
            (LooperAction::PlayStop, "PlayStop"),
            (LooperAction::ClearAll, "ClearAll"),
            (LooperAction::ClearTrack, "ClearTrack"),
            (LooperAction::Undo, "Undo"),
        ] {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            // 2 秒（96000 サンプル）のループを作る
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.3; 96_000]);
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.0; 38_400]);
            assert_eq!(eng.play_pos, 38_400, "{name}: 開始位置が想定と違う");

            h.send(LooperCmd::BeginShort { token: 1, action });
            run(&mut eng, &vec![0.0; 12_000]);
            h.send(LooperCmd::RevertShort { token: 1 });
            run(&mut eng, &[0.0; 1]);
            assert_eq!(
                eng.play_pos, 50_401,
                "{name}: 取り消し後に再生位置が経過分進んでいない"
            );
        }

        // ループ長をまたぐ折り返しも確認
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; 48_000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 38_400]);
        h.send(LooperCmd::BeginShort {
            token: 2,
            action: LooperAction::PlayStop,
        });
        run(&mut eng, &vec![0.0; 12_000]);
        h.send(LooperCmd::RevertShort { token: 2 });
        run(&mut eng, &[0.0; 1]);
        assert_eq!(eng.play_pos, 2_401);
    }

    #[test]
    fn reverting_first_rec_or_stopped_rec_fades_without_hard_step() {
        let cases = [
            ("rc1_first_finish_play_stop", false, LooperAction::PlayStop),
            (
                "default_b1_long_undo_after_first",
                false,
                LooperAction::Undo,
            ),
            (
                "default_b1_long_undo_while_stopped",
                true,
                LooperAction::Undo,
            ),
        ];
        // DC 0.3 と正弦波（ピーク付近の 12054 サンプルで取り消し）の両方を確かめる
        let dc: Vec<f64> = vec![0.3; 48_000];
        let sine: Vec<f64> = (0..48_000)
            .map(|i| 0.3 * (std::f64::consts::TAU * 220.0 * i as f64 / 48_000.0).sin())
            .collect();
        for (wave_name, input) in [("dc", &dc), ("sine", &sine)] {
            for (name, stop_first, second_action) in cases {
                let (mut eng, mut h) = new_looper(test_cfg(16));
                send_act(&mut h, LooperAction::Rec);
                run(&mut eng, input);
                if stop_first {
                    send_act(&mut h, LooperAction::Rec);
                    run(&mut eng, &vec![0.0; 500]);
                    send_act(&mut h, LooperAction::PlayStop);
                    run(&mut eng, &vec![0.0; 1_000]);
                }

                h.send(LooperCmd::BeginShort {
                    token: 1,
                    action: LooperAction::Rec,
                });
                let before = run(&mut eng, &vec![0.0; 12_054]);
                let prev = *before.last().unwrap();
                assert!(
                    prev.abs() > 0.2,
                    "{wave_name}/{name}: 取り消し直前の振幅が小さすぎる: {prev}"
                );

                h.send(LooperCmd::RevertShort { token: 1 });
                h.send(LooperCmd::Action(second_action));
                let mut after = Vec::with_capacity(2_001);
                after.push(prev);
                after.extend(run(&mut eng, &vec![0.0; 2_000]));

                let step = max_step(&after);
                assert!(
                    step < 0.05,
                    "{wave_name}/{name}: 大きな段差が出た: step={step}"
                );
                assert!(
                    after.last().unwrap().abs() < 1e-4,
                    "{wave_name}/{name}: フェード後に音が残っている: {}",
                    after.last().unwrap()
                );
            }
        }
    }

    #[test]
    fn first_loop_seam_has_no_hole_no_step_and_no_dc_bias() {
        // 1. 直流 0.3（録音後に無音に切り替えても、継続していても、毎周の頭に穴が無い）
        for post_val in [0.0f64, 0.3f64] {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            let len = 48_000usize;
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.3; len]);
            send_act(&mut h, LooperAction::Rec);
            // 1 周目 + 2 周目の頭（dry を引いたループ音だけを見る）
            let out = run(&mut eng, &vec![post_val; len + 1024]);
            let wrap_head: Vec<f64> = out[len..len + 240].iter().map(|v| v - post_val).collect();
            let min_head = wrap_head.iter().copied().fold(f64::INFINITY, f64::min);
            assert!(
                min_head > 0.29,
                "post={post_val}: 先頭 5ms に音の穴が残った: min={min_head}"
            );
            let seam_step = ((out[len] - post_val) - (out[len - 1] - post_val)).abs();
            assert!(seam_step < 0.01, "post={post_val}: seam_step={seam_step}");
        }

        // 2. 正弦波（継続入力・非整数周期含む）で頭 2.5ms の RMS 維持・段差・直流偏りを確認
        for (freq, post_continue) in [(220.0f64, false), (223.7f64, true), (330.0f64, false)] {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            let len = 48_000usize;
            let wave = |i: usize| 0.3 * (std::f64::consts::TAU * freq * i as f64 / 48_000.0).sin();
            let rec_in: Vec<f64> = (0..len).map(wave).collect();
            let play_in: Vec<f64> = if post_continue {
                (len..len + len + 1024).map(wave).collect()
            } else {
                vec![0.0; len + 1024]
            };
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &rec_in);
            send_act(&mut h, LooperAction::Rec);
            let raw = run(&mut eng, &play_in);
            let loop_only: Vec<f64> = raw.iter().zip(play_in.iter()).map(|(o, d)| o - d).collect();

            let rms = |xs: &[f64]| (xs.iter().map(|v| v * v).sum::<f64>() / xs.len() as f64).sqrt();
            let head_rms = rms(&loop_only[len..len + 120]);
            let mid_rms = rms(&loop_only[len / 2..len / 2 + 480]);
            assert!(
                head_rms > mid_rms * 0.7,
                "{freq}Hz cont={post_continue}: 頭の音が痩せている head={head_rms} mid={mid_rms}"
            );
            let tail_mean = loop_only[len - 240..len].iter().sum::<f64>() / 240.0;
            assert!(
                tail_mean.abs() < 0.05,
                "{freq}Hz cont={post_continue}: 末尾に直流偏りがある mean={tail_mean}"
            );
            let seam_step = (loop_only[len] - loop_only[len - 1]).abs();
            assert!(
                seam_step < 0.04,
                "{freq}Hz cont={post_continue}: 継ぎ目の段差 seam_step={seam_step}"
            );
        }
    }

    #[test]
    fn clear_all_and_last_clear_track_fade_without_hard_step() {
        for (name, action, is_short) in [
            ("clear_all", LooperAction::ClearAll, false),
            ("clear_last_track", LooperAction::ClearTrack, false),
            ("short_clear_all", LooperAction::ClearAll, true),
            ("short_clear_last_track", LooperAction::ClearTrack, true),
        ] {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.3; 4000]);
            send_act(&mut h, LooperAction::Rec);
            let before = run(&mut eng, &vec![0.0; 500]);
            let prev = *before.last().unwrap();
            assert!((prev - 0.3).abs() < 1e-3, "{name}: prev={prev}");

            if is_short {
                h.send(LooperCmd::BeginShort { token: 1, action });
            } else {
                send_act(&mut h, action);
            }
            let mut out = Vec::with_capacity(513);
            out.push(prev);
            out.extend(run(&mut eng, &vec![0.0; 512]));
            let step = max_step(&out);
            assert!(step < 0.02, "{name}: 段差が大きすぎる step={step}");
            assert!(
                out.last().unwrap().abs() < 1e-4,
                "{name}: フェード後に音が残っている: {}",
                out.last().unwrap()
            );
        }
    }

    #[test]
    fn undone_overdub_stays_silent_on_next_overdub_start_and_commit() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; 4000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 500]);

        send_act(&mut h, LooperAction::Overdub);
        run(&mut eng, &vec![0.4; 4000]);
        send_act(&mut h, LooperAction::Overdub);
        send_act(&mut h, LooperAction::Undo);
        run(&mut eng, &vec![0.0; 500]); // 完全フェードアウト

        // 次の重ね録り開始〜確定のどちらでも取り消し済みの 0.4 が鳴らない
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::Overdub,
        });
        let during_start = run(&mut eng, &vec![0.0; 1000]);
        let peak_start = during_start.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!(
            peak_start < 0.32,
            "重ね録り開始で取り消し済みの音が鳴った: {peak_start}"
        );

        send_act(&mut h, LooperAction::Overdub); // commit + finish
        let during_commit = run(&mut eng, &vec![0.0; 1000]);
        let peak_commit = during_commit.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!(
            peak_commit < 0.32,
            "重ね録り確定で取り消し済みの音が鳴った: {peak_commit}"
        );
    }

    #[test]
    fn reverting_second_track_rec_finish_fades_in_without_hard_step() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; 48_000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 500]);

        // 2 本目の録音を開始し、短押しで一度終えてから、ブースト等の別操作で取り消す
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.4; 5_000]);
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::Rec,
        });
        run(&mut eng, &vec![0.4; 10_000]);
        h.send(LooperCmd::RevertShort { token: 1 });
        // 再開直後に 0.4 の入力が続いていても rec_env=0 からフェードインして段差が出ない
        run(&mut eng, &vec![0.4; 500]);
        send_act(&mut h, LooperAction::Rec);
        send_act(&mut h, LooperAction::TrackMute(1));
        run(&mut eng, &vec![0.0; 500]);

        // T2 だけを 1 周再生して段差を測る
        let out = run(&mut eng, &vec![0.0; 48_000]);
        let step = max_step(&out);
        assert!(step < 0.05, "2本目再開位置に段差が出た: step={step}");
    }

    #[test]
    fn retarget_token_mismatch_commits_previous_short_before_overdubbing() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; 4000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 500]);

        // ボタン A で録音開始、ボタン B で全部消す、ボタン A の 2 回踏み、ボタン B の長押し取り消し
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::Rec,
        });
        run(&mut eng, &vec![0.2; 300]);
        h.send(LooperCmd::BeginShort {
            token: 2,
            action: LooperAction::ClearAll,
        });
        run(&mut eng, &vec![0.0; 500]);
        h.send(LooperCmd::ReplaceShort {
            token: 1,
            action: LooperAction::Overdub,
        });
        run(&mut eng, &vec![0.1; 300]);
        h.send(LooperCmd::RevertShort { token: 2 });
        run(&mut eng, &vec![0.0; 100]);

        // B の ClearAll は確定済みなので、消したはずのトラックは戻らず新規 1 本の録音になる
        let snap = h.snapshot();
        assert_eq!(snap.tracks.len(), 1);
        assert_eq!(snap.phase, LooperPhase::RecFirst);
    }

    #[test]
    fn memory_full_short_clear_all_allows_immediate_next_rec() {
        let (mut eng, mut h) = new_looper(test_cfg(2));
        send_act(&mut h, LooperAction::Rec);
        let block = vec![0.25; 48_000];
        run(&mut eng, &block);
        run(&mut eng, &block);
        run(&mut eng, &block);
        assert!(h.snapshot().memory_full);

        // 短押し ClearAll → フェード完了後、次の Rec が 1 回目で開始できる
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::ClearAll,
        });
        run(&mut eng, &vec![0.0; 1000]);
        h.maintain();
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; 500]);
        assert_eq!(h.snapshot().phase, LooperPhase::RecFirst);
    }

    #[test]
    fn max_loop_length_emits_alert() {
        let cfg = LooperConfig {
            sample_rate: 48_000,
            max_chunks: 4,
            reserve_chunks: 4,
            max_loop_samples: 2000,
        };
        let (mut eng, mut h) = new_looper(cfg);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; 3000]);
        assert!(h.take_max_length_alert());
        assert!(!h.take_max_length_alert());
    }

    #[test]
    #[ignore = "処理時間の計測用（cargo test --release --lib bench_looper -- --ignored --nocapture）"]
    fn bench_looper() {
        use std::time::Instant;
        let sample_rate = 48_000;
        let loop_len = 24_000; // 0.5 秒（1 チャンク内）で 500 本まで詰めて測る
        for track_count in [10usize, 100, 130, 500] {
            let cfg = LooperConfig {
                sample_rate,
                max_chunks: track_count + 16,
                reserve_chunks: 16,
                max_loop_samples: sample_rate * 300,
            };
            let (mut eng, mut h) = new_looper(cfg);
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.01; loop_len]);
            send_act(&mut h, LooperAction::Rec);
            for _ in 1..track_count {
                send_act(&mut h, LooperAction::Rec);
                run(&mut eng, &vec![0.01; 256]);
                send_act(&mut h, LooperAction::Rec);
                h.maintain();
            }
            for block in [32usize, 64, 480] {
                let iters = 48_000 / block;
                let input = vec![0.0f64; block];
                let mut out = vec![0.0f64; block];
                let t0 = Instant::now();
                for _ in 0..iters {
                    eng.process(&input, &mut out, 1.0);
                }
                let elapsed = t0.elapsed();
                let pct = elapsed.as_secs_f64() * 100.0; // 1 秒分の音声なので % と一致
                println!(
                    "looper tracks={track_count:3} block={block:3}: {:.2} ms/s ({pct:.2}% RT)",
                    elapsed.as_secs_f64() * 1000.0
                );
            }
        }
        // 波形再計算中（60 秒ループ・32 フレーム）の負荷を測る
        let sample_rate = 48_000;
        let cfg = LooperConfig {
            sample_rate,
            max_chunks: 128,
            reserve_chunks: 16,
            max_loop_samples: sample_rate * 300,
        };
        let (mut eng, mut h) = new_looper(cfg);
        send_act(&mut h, LooperAction::Rec);
        for _ in 0..60 {
            run(&mut eng, &vec![0.25; sample_rate]);
            h.maintain();
        }
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 512]);
        let input = [0.0f64; 32];
        let mut out = [0.0f64; 32];
        let t0 = Instant::now();
        let blocks = 500;
        for _ in 0..blocks {
            eng.process(&input, &mut out, 1.0);
        }
        let elapsed = t0.elapsed();
        let per_block_us = elapsed.as_secs_f64() * 1e6 / blocks as f64;
        println!("looper wave_rebuild(60s) block=32: {per_block_us:.2} us/block");
    }

    #[test]
    fn double_tap_finish_on_track_overdub_and_rc1_never_double_subtracts_tail_fade() {
        for (name, start_action, second_action) in [
            ("track_double_overdub", LooperAction::Rec, None),
            ("overdub_double_overdub", LooperAction::Overdub, None),
            (
                "track_rc1_stop",
                LooperAction::Rec,
                Some(LooperAction::PlayStop),
            ),
        ] {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            // 1 本目（無音）を録って長さ 48000 を決める
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.0; 48_000]);
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.0; 500]);

            send_act(&mut h, start_action);
            run(&mut eng, &vec![0.4; 5_000]);
            h.send(LooperCmd::BeginShort {
                token: 1,
                action: start_action,
            });
            // 隙間中も入力を途切れさせず連続して渡し、復元の二重引き・段差だけを見る
            run(&mut eng, &vec![0.4; 5_000]);
            match second_action {
                None => {
                    h.send(LooperCmd::ReplaceShort {
                        token: 1,
                        action: LooperAction::Overdub,
                    });
                    run(&mut eng, &vec![0.0; 100]);
                    send_act(&mut h, LooperAction::Overdub);
                }
                Some(act) => {
                    h.send(LooperCmd::RevertShort { token: 1 });
                    send_act(&mut h, act);
                    run(&mut eng, &vec![0.0; 1_000]);
                    send_act(&mut h, LooperAction::PlayStop);
                }
            }
            let out = run(&mut eng, &vec![0.0; 48_000]);
            let min_val = out.iter().copied().fold(f64::INFINITY, f64::min);
            let step = max_step(&out);
            assert!(
                min_val > -0.05,
                "{name}: 末尾フェードの二重引きで反転した: min={min_val}"
            );
            assert!(step < 0.05, "{name}: 大きな段差が残った: step={step}");
        }
    }

    #[test]
    fn reverting_first_rec_finish_keeps_continuous_seam_and_length() {
        let wave = |i: usize| 0.3 * (std::f64::consts::TAU * 220.0 * i as f64 / 48_000.0).sin();

        // 1. RC-1 式（短押し終了 → 2 回踏み停止）で次周の継ぎ目まで滑らか
        {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            let rec_in: Vec<f64> = (0..96_000).map(wave).collect();
            let gap_in: Vec<f64> = (96_000..108_054).map(wave).collect();
            let post_in: Vec<f64> = (108_054..109_000).map(wave).collect();
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &rec_in);
            h.send(LooperCmd::BeginShort {
                token: 1,
                action: LooperAction::Rec,
            });
            run(&mut eng, &gap_in);
            h.send(LooperCmd::RevertShort { token: 1 });
            send_act(&mut h, LooperAction::PlayStop);
            run(&mut eng, &post_in);
            // 再生し直して全周 + 次周の継ぎ目を確認
            send_act(&mut h, LooperAction::PlayStop);
            run(&mut eng, &[0.0; 1]);
            let loop_len = eng.loop_len;
            let out = run(&mut eng, &vec![0.0; loop_len + 1024]);
            let step = max_step(&out);
            assert!(step < 0.05, "rc1 first revert seam step={step}");
        }

        // 2. ブースト長押し等で最初の録音を続ける場合: 長さ 120000 が保たれ再開位置にも段差が無い
        {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            let rec_in: Vec<f64> = (0..96_000).map(wave).collect();
            let gap_in: Vec<f64> = (96_000..108_000).map(wave).collect();
            let cont_in: Vec<f64> = (108_000..120_000).map(wave).collect();
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &rec_in);
            h.send(LooperCmd::BeginShort {
                token: 1,
                action: LooperAction::Rec,
            });
            run(&mut eng, &gap_in);
            h.send(LooperCmd::RevertShort { token: 1 });
            run(&mut eng, &cont_in);
            send_act(&mut h, LooperAction::Rec);
            let out = run(&mut eng, &vec![0.0; 120_000 + 1024]);
            assert_eq!(eng.loop_len, 120_000, "最初の録音の長さが短くなった");
            let step = max_step(&out);
            assert!(step < 0.05, "continuing first revert seam step={step}");
        }
    }

    #[test]
    fn clearing_after_overdub_or_during_merge_fades_without_hard_step() {
        for (name, action, is_short, force_merge) in [
            (
                "short_clear_all_overdub",
                LooperAction::ClearAll,
                true,
                false,
            ),
            (
                "short_clear_track_overdub",
                LooperAction::ClearTrack,
                true,
                false,
            ),
            (
                "clear_all_during_merge",
                LooperAction::ClearAll,
                false,
                true,
            ),
            (
                "clear_track_during_merge",
                LooperAction::ClearTrack,
                false,
                true,
            ),
        ] {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.1; 48_000]);
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.0; 500]);
            send_act(&mut h, LooperAction::Overdub);
            run(&mut eng, &vec![0.3; 48_000]);
            send_act(&mut h, LooperAction::Overdub);
            if force_merge {
                // 停止してすぐ録音を開始すると pending_merges を積む（48000 サンプルなので 1 ブロックでは完了しない）
                send_act(&mut h, LooperAction::PlayStop);
                run(&mut eng, &vec![0.0; 512]);
                send_act(&mut h, LooperAction::Rec);
                run(&mut eng, &vec![0.0; 512]);
                assert!(!eng.pending_merges.is_empty());
                if action == LooperAction::ClearTrack {
                    // 録音で選択された空の T2 ではなく、統合待ちの T1 を選んで消す
                    send_act(&mut h, LooperAction::PrevTrack);
                }
            }
            let before = run(&mut eng, &vec![0.0; 500]);
            let prev = *before.last().unwrap();
            assert!(prev > 0.3, "{name}: prev={prev}");

            if is_short {
                h.send(LooperCmd::BeginShort { token: 1, action });
            } else {
                send_act(&mut h, action);
            }
            let mut out = Vec::with_capacity(513);
            out.push(prev);
            out.extend(run(&mut eng, &vec![0.0; 512]));
            let step = max_step(&out);
            assert!(step < 0.02, "{name}: 段差が大きすぎる step={step}");
            assert!(
                out.last().unwrap().abs() < 1e-4,
                "{name}: フェード後に音が残っている: {}",
                out.last().unwrap()
            );
        }
    }

    #[test]
    fn undoing_muted_track_stays_silent() {
        for two_tracks in [false, true] {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            if two_tracks {
                send_act(&mut h, LooperAction::Rec);
                run(&mut eng, &vec![0.0; 4_000]);
                send_act(&mut h, LooperAction::Rec);
                run(&mut eng, &vec![0.0; 500]);
            }
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.3; 4_000]);
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.0; 500]);
            send_act(&mut h, LooperAction::Mute);
            run(&mut eng, &vec![0.0; 4_500]); // ループ頭をまたいでミュート適用＋フェード完了

            send_act(&mut h, LooperAction::Undo);
            let out = run(&mut eng, &vec![0.0; 512]);
            let peak = out.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            assert!(
                peak < 1e-6,
                "two_tracks={two_tracks}: ミュート中トラックの Undo で音が鳴った: {peak}"
            );
        }
    }

    #[test]
    fn reverting_non_rec_action_during_recording_resumes_recording() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; 4_000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 500]);

        // 2 本目録音中（次の頭から開始）に「次のトラック」を短押ししても録音は切れず、取り消しで選択だけ戻る
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 4_000]); // 頭をまたいで RecTrack 開始
        run(&mut eng, &vec![0.3; 500]);
        assert_eq!(h.snapshot().phase, LooperPhase::RecTrack);
        assert_eq!(h.snapshot().selected, Some(2));
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::NextTrack,
        });
        run(&mut eng, &vec![0.0; 100]);
        assert_eq!(h.snapshot().phase, LooperPhase::RecTrack);
        assert_eq!(h.snapshot().selected, Some(1));
        h.send(LooperCmd::RevertShort { token: 1 });
        run(&mut eng, &vec![0.0; 100]);
        assert_eq!(h.snapshot().phase, LooperPhase::RecTrack);
        assert_eq!(h.snapshot().selected, Some(2));

        // 停止を短押しした場合は録音が一旦終わり、取り消しで録音状態に戻る
        h.send(LooperCmd::BeginShort {
            token: 2,
            action: LooperAction::PlayStop,
        });
        run(&mut eng, &vec![0.0; 100]);
        assert_eq!(h.snapshot().phase, LooperPhase::Stopped);
        h.send(LooperCmd::RevertShort { token: 2 });
        run(&mut eng, &vec![0.0; 100]);
        assert_eq!(h.snapshot().phase, LooperPhase::RecTrack);
    }

    #[test]
    fn same_block_rec_start_and_short_finish_does_not_resurrect_freed_slot() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; 2_000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 200]);

        // 同一ブロックに開始と短押し終了を入れる（written == 0 で解放される）
        h.send(LooperCmd::Action(LooperAction::Rec));
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::Rec,
        });
        h.send(LooperCmd::RevertShort { token: 1 });
        run(&mut eng, &vec![0.3; 256]);
        assert_eq!(h.snapshot().phase, LooperPhase::Playing);
        assert_eq!(h.snapshot().tracks.len(), 1);
    }

    #[test]
    fn reverting_first_rec_finish_before_other_actions_fades_without_hard_step() {
        for (name, next_action) in [
            ("rec", LooperAction::Rec),
            ("mute", LooperAction::Mute),
            ("next_track", LooperAction::NextTrack),
            ("clear_all", LooperAction::ClearAll),
            ("clear_track", LooperAction::ClearTrack),
        ] {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.3; 48_000]);
            h.send(LooperCmd::BeginShort {
                token: 1,
                action: LooperAction::Rec,
            });
            let before = run(&mut eng, &vec![0.0; 12_000]);
            let prev = *before.last().unwrap();
            assert!((prev - 0.3).abs() < 1e-3, "{name}: prev={prev}");

            h.send(LooperCmd::RevertShort { token: 1 });
            h.send(LooperCmd::Action(next_action));
            let mut out = Vec::with_capacity(513);
            out.push(prev);
            out.extend(run(&mut eng, &vec![0.0; 512]));
            let step = max_step(&out);
            assert!(
                step < 0.02,
                "{name}: 最初の録音終了の取り消し直後に段差が出た: step={step}"
            );
        }
    }

    #[test]
    fn reverting_short_actions_during_recording_never_pops_muted_or_undone_layers() {
        // 1. 最初の録音後に短押し Mute（待ち）を頭をまたいでミュート確定させた後に取り消すと、5ms フェードインで段差なく戻る
        {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.3; 48_000]);
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.0; 500]);
            h.send(LooperCmd::BeginShort {
                token: 1,
                action: LooperAction::Mute,
            });
            let before = run(&mut eng, &vec![0.0; 48_500]); // 頭をまたいでミュート確定＋mute_gain が 0 まで下がる
            let prev = *before.last().unwrap();
            assert!(prev.abs() < 1e-4, "ミュート確定後に音が残った: {prev}");
            h.send(LooperCmd::RevertShort { token: 1 });
            let mut out = Vec::with_capacity(513);
            out.push(prev);
            out.extend(run(&mut eng, &vec![0.0; 512]));
            let step = max_step(&out);
            assert!(step < 0.02, "ミュート取り消しで段差が出た: step={step}");
        }

        // 2. 重ね録り中に短押し Undo を取り消しても、0 の層が 1.0 で急に鳴らない
        {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.0; 48_000]);
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.0; 500]);
            send_act(&mut h, LooperAction::Overdub);
            run(&mut eng, &vec![0.3; 48_000]);
            h.send(LooperCmd::BeginShort {
                token: 1,
                action: LooperAction::Undo,
            });
            let before = run(&mut eng, &vec![0.0; 12_000]);
            let prev = *before.last().unwrap();
            assert!(prev.abs() < 1e-4, "Undo 中に音が残った: {prev}");
            h.send(LooperCmd::RevertShort { token: 1 });
            let mut out = Vec::with_capacity(513);
            out.push(prev);
            out.extend(run(&mut eng, &vec![0.0; 512]));
            let step = max_step(&out);
            assert!(
                step < 0.02,
                "重ね録り中 Undo の取り消しで段差が出た: step={step}"
            );
        }

        // 3. 重ね録り終了後に短押し Undo → 取り消し → Rec / Overdub でも 1.0 で急に統合されない
        for next_action in [LooperAction::Rec, LooperAction::Overdub] {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.0; 48_000]);
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.0; 500]);
            send_act(&mut h, LooperAction::Overdub);
            run(&mut eng, &vec![0.3; 48_000]);
            send_act(&mut h, LooperAction::Overdub);
            h.send(LooperCmd::BeginShort {
                token: 1,
                action: LooperAction::Undo,
            });
            let before = run(&mut eng, &vec![0.0; 12_000]);
            let prev = *before.last().unwrap();
            assert!(prev.abs() < 1e-4);
            h.send(LooperCmd::RevertShort { token: 1 });
            h.send(LooperCmd::Action(next_action));
            let mut out = Vec::with_capacity(513);
            out.push(prev);
            out.extend(run(&mut eng, &vec![0.0; 512]));
            let step = max_step(&out);
            assert!(
                step < 0.02,
                "{next_action:?}: Undo 取り消し直後の統合で段差が出た: step={step}"
            );
        }
    }

    #[test]
    fn finish_rec_action_keeps_pending_and_auto_finish_but_finishes_first_and_overdub() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        // 最初の録音中に抜ける → 確定して再生へ
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; 4_000]);
        send_act(&mut h, LooperAction::FinishRec);
        run(&mut eng, &vec![0.0; 200]);
        assert_eq!(h.snapshot().phase, LooperPhase::Playing);

        // 重ね録り中に抜ける → 確定して再生へ
        send_act(&mut h, LooperAction::Overdub);
        run(&mut eng, &vec![0.1; 500]);
        assert_eq!(h.snapshot().phase, LooperPhase::Overdub);
        send_act(&mut h, LooperAction::FinishRec);
        run(&mut eng, &vec![0.0; 100]);
        assert_eq!(h.snapshot().phase, LooperPhase::Playing);

        // 録音待ち・ミュート待ち中に抜ける → 待ちを続け、抜けた後の頭で発火する
        send_act(&mut h, LooperAction::Rec);
        send_act(&mut h, LooperAction::TrackMute(1));
        send_act(&mut h, LooperAction::FinishRec);
        run(&mut eng, &[0.0; 1]);
        let snap = h.snapshot();
        assert!(snap.rec_pending);
        assert!(snap.tracks[0].pending_mute);
        run(&mut eng, &vec![0.3; 4_000]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::RecTrack);
        assert!(snap.tracks[0].muted);

        // 自動終了の録音中に抜ける → そのまま 1 周録って自動で終える
        send_act(&mut h, LooperAction::FinishRec);
        assert_eq!(h.snapshot().phase, LooperPhase::RecTrack);
        run(&mut eng, &vec![0.3; 4_500]);
        assert_eq!(h.snapshot().phase, LooperPhase::Playing);
    }

    #[test]
    fn reverting_short_finish_during_track_or_overdub_rec_restores_gap_audio() {
        for is_overdub in [false, true] {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.0; 48_000]);
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.0; 500]);

            // 録音開始 → 500 サンプル録音 → 別短押しで一時終了 → 隙間 12000 サンプル(0.3) → 取り消し → さらに 500 サンプル録音 → 終了
            let rec_cmd = if is_overdub {
                LooperAction::Overdub
            } else {
                LooperAction::Rec
            };
            send_act(&mut h, rec_cmd);
            if !is_overdub {
                run(&mut eng, &vec![0.0; 48_000]); // 2 本目録音は頭から開始
            }
            run(&mut eng, &vec![0.3; 500]);
            h.send(LooperCmd::BeginShort {
                token: 1,
                action: LooperAction::Mute,
            });
            run(&mut eng, &vec![0.3; 12_000]);
            h.send(LooperCmd::RevertShort { token: 1 });
            run(&mut eng, &vec![0.3; 500]);
            send_act(&mut h, rec_cmd);

            // 2 周目の録音区間（隙間の中央付近）を再生して音が抜けていないことを確かめる
            let out = run(&mut eng, &vec![0.0; 48_000]);
            let peak = out.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            // 隙間開始から約 6000 サンプル手前まで折り返した位置にも 0.3 が入っている
            let mid_samples: usize = out.iter().filter(|&&v| (v - 0.3).abs() < 0.01).count();
            assert!(
                peak > 0.29 && mid_samples > 11_000,
                "is_overdub={is_overdub}: 隙間中の入力が抜けている peak={peak} mid_samples={mid_samples}"
            );
        }
    }

    #[test]
    fn first_rec_finish_followed_by_stopping_or_undo_keeps_first_length() {
        // 1. 短押し Rec（終了）→ 2 回踏み PlayStop は 1 回目の踏みの長さで確定
        {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.2; 96_000]);
            h.send(LooperCmd::BeginShort {
                token: 1,
                action: LooperAction::Rec,
            });
            run(&mut eng, &vec![0.2; 12_000]);
            h.send(LooperCmd::ReplaceShort {
                token: 1,
                action: LooperAction::PlayStop,
            });
            run(&mut eng, &vec![0.0; 512]);
            assert_eq!(h.snapshot().phase, LooperPhase::Stopped);
            assert_eq!(eng.loop_len, 96_000);
        }

        // 2. 短押し Rec（終了）→ 長押し Undo → やり直しでも 1 回目の踏みの長さが戻る
        {
            let (mut eng, mut h) = new_looper(test_cfg(16));
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.2; 96_000]);
            h.send(LooperCmd::BeginShort {
                token: 1,
                action: LooperAction::Rec,
            });
            run(&mut eng, &vec![0.2; 24_000]);
            h.send(LooperCmd::ReplaceShort {
                token: 1,
                action: LooperAction::Undo,
            });
            run(&mut eng, &vec![0.0; 512]);
            assert_eq!(h.snapshot().phase, LooperPhase::Empty);
            send_act(&mut h, LooperAction::Undo);
            run(&mut eng, &vec![0.0; 512]);
            assert_eq!(h.snapshot().phase, LooperPhase::Playing);
            assert_eq!(eng.loop_len, 96_000);
        }
    }

    #[test]
    fn first_rec_finish_undo_then_redo_keeps_smooth_seam() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        let omega = std::f64::consts::TAU * 313.7 / 48_000.0;
        let sine = |start: usize, len: usize| -> Vec<f64> {
            (start..start + len)
                .map(|i| 0.3 * (omega * i as f64).sin())
                .collect()
        };
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &sine(0, 20_000));
        send_act(&mut h, LooperAction::Rec);
        // 短押しを使わず直後に Undo し、しばらく進めてから Redo する
        send_act(&mut h, LooperAction::Undo);
        run(&mut eng, &sine(20_000, 24_000));
        send_act(&mut h, LooperAction::Undo);
        let out = run(&mut eng, &vec![0.0; 20_000 * 3]);
        let step = max_step(&out);
        assert!(
            step < 0.06,
            "Undo → Redo 後のループ継ぎ目に段差が残った: step={step}"
        );
    }

    #[test]
    fn muted_track_short_mute_replaced_by_clear_or_undo_fades_without_step() {
        let omega = std::f64::consts::TAU * 313.7 / 48_000.0;
        let sine = |start: usize, len: usize| -> Vec<f64> {
            (start..start + len)
                .map(|i| 0.3 * (omega * i as f64).sin())
                .collect()
        };
        for loop_len in [48_000usize, 96_000] {
            for follow in [
                LooperAction::ClearTrack,
                LooperAction::ClearAll,
                LooperAction::Undo,
            ] {
                for offset in (0..10).map(|k| k * 15) {
                    let (mut eng, mut h) = new_looper(test_cfg(16));
                    send_act(&mut h, LooperAction::Rec);
                    run(&mut eng, &sine(0, loop_len));
                    send_act(&mut h, LooperAction::Rec);
                    run(&mut eng, &vec![0.0; 500]);
                    send_act(&mut h, LooperAction::Mute);
                    run(&mut eng, &vec![0.0; 500 + offset]);

                    // 初期値のボタン 2 相当: 短押し Mute で音を戻し、0.5 秒後に ClearTrack / ClearAll / Undo へ置換
                    h.send(LooperCmd::BeginShort {
                        token: 1,
                        action: LooperAction::Mute,
                    });
                    let mut out = run(&mut eng, &vec![0.0; 24_000]);
                    h.send(LooperCmd::ReplaceShort {
                        token: 1,
                        action: follow,
                    });
                    out.extend(run(&mut eng, &vec![0.0; 2_000]));
                    let step = max_step(&out);
                    assert!(
                        step < 0.06,
                        "loop_len={loop_len} follow={follow:?} offset={offset}: ミュート解除後の置換で段差 step={step}"
                    );
                }
            }
        }
    }

    #[test]
    fn undone_only_track_short_undo_replaced_by_other_op_fades_without_step() {
        let omega = std::f64::consts::TAU * 313.7 / 48_000.0;
        let sine = |start: usize, len: usize| -> Vec<f64> {
            (start..start + len)
                .map(|i| 0.3 * (omega * i as f64).sin())
                .collect()
        };
        for follow in [
            LooperAction::ClearAll,
            LooperAction::Rec,
            LooperAction::Overdub,
            LooperAction::TrackRec(1),
            LooperAction::Undo,
        ] {
            for offset in (0..10).map(|k| k * 15) {
                let (mut eng, mut h) = new_looper(test_cfg(16));
                send_act(&mut h, LooperAction::Rec);
                run(&mut eng, &sine(0, 48_000));
                send_act(&mut h, LooperAction::Rec);
                run(&mut eng, &vec![0.0; 500]);
                send_act(&mut h, LooperAction::Undo);
                run(&mut eng, &vec![0.0; 500 + offset]);

                h.send(LooperCmd::BeginShort {
                    token: 1,
                    action: LooperAction::Undo,
                });
                let mut out = run(&mut eng, &vec![0.0; 24_000]);
                h.send(LooperCmd::ReplaceShort {
                    token: 1,
                    action: follow,
                });
                out.extend(run(&mut eng, &vec![0.0; 2_000]));
                let step = max_step(&out);
                assert!(
                    step < 0.06,
                    "follow={follow:?} offset={offset}: 唯一トラックの Undo 置換で段差 step={step}"
                );
            }
        }
    }

    #[test]
    fn wrapped_overdub_short_undo_replaced_by_other_op_fades_without_step() {
        let omega = std::f64::consts::TAU * 313.7 / 48_000.0;
        let sine = |start: usize, len: usize| -> Vec<f64> {
            (start..start + len)
                .map(|i| 0.3 * (omega * i as f64).sin())
                .collect()
        };
        for follow in [
            LooperAction::Rec,
            LooperAction::Overdub,
            LooperAction::TrackRec(1),
            LooperAction::TrackRec(2),
            LooperAction::PlayStop,
            LooperAction::Mute,
            LooperAction::TrackMute(1),
            LooperAction::TrackMute(2),
            LooperAction::NextTrack,
            LooperAction::PrevTrack,
            LooperAction::Undo,
            LooperAction::ClearTrack,
            LooperAction::ClearAll,
            LooperAction::FinishRec,
        ] {
            for offset in (0..10).map(|k| k * 15) {
                let (mut eng, mut h) = new_looper(test_cfg(16));
                send_act(&mut h, LooperAction::Rec);
                run(&mut eng, &vec![0.0; 48_000]);
                send_act(&mut h, LooperAction::Rec);
                run(&mut eng, &vec![0.0; 500]);
                // 1 周を超えて重ね録りし、音が鳴っている状態を作る
                send_act(&mut h, LooperAction::Overdub);
                run(&mut eng, &sine(0, 52_000 + offset));

                h.send(LooperCmd::BeginShort {
                    token: 1,
                    action: LooperAction::Undo,
                });
                let mut out = run(&mut eng, &vec![0.0; 24_000]);
                h.send(LooperCmd::ReplaceShort {
                    token: 1,
                    action: follow,
                });
                out.extend(run(&mut eng, &vec![0.0; 2_000]));
                let step = max_step(&out);
                assert!(
                    step < 0.06,
                    "follow={follow:?} offset={offset}: 1周超え重ね録りの Undo 置換で段差 step={step}"
                );
            }
        }
    }

    fn test_sine_wave(freq: f64, start: usize, len: usize) -> Vec<f64> {
        let omega = std::f64::consts::TAU * freq / 48_000.0;
        (start..start + len)
            .map(|i| 0.3 * (omega * i as f64).sin())
            .collect()
    }

    /// 1 本目（無音 1 周）と 2 本目（97.3Hz 正弦波 1 周）を録った状態を作る
    fn setup_silent_and_sine_tracks(loop_len: usize) -> (LooperEngine, LooperHandle) {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; loop_len]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 500]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &test_sine_wave(97.3, 0, loop_len));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 500]);
        (eng, h)
    }

    #[test]
    fn undo_while_stopped_never_pops_on_next_recording_or_retarget() {
        for case in [
            "rec_then_rec",
            "rec_then_stop",
            "short_rec_retarget_overdub",
            "short_rec_replace_stop",
        ] {
            for offset in (0..12).map(|k| k * 40) {
                let (mut eng, mut h) = setup_silent_and_sine_tracks(48_000);

                // 停止して取り消し
                send_act(&mut h, LooperAction::PlayStop);
                run(&mut eng, &vec![0.0; 500 + offset]);
                send_act(&mut h, LooperAction::Undo);
                run(&mut eng, &vec![0.0; 500]);

                let mut out = Vec::new();
                match case {
                    "rec_then_rec" => {
                        send_act(&mut h, LooperAction::Rec);
                        out.extend(run(&mut eng, &vec![0.0; 4_000]));
                        send_act(&mut h, LooperAction::Rec);
                        out.extend(run(&mut eng, &vec![0.0; 2_000]));
                    }
                    "rec_then_stop" => {
                        send_act(&mut h, LooperAction::Rec);
                        out.extend(run(&mut eng, &vec![0.0; 4_000]));
                        send_act(&mut h, LooperAction::PlayStop);
                        out.extend(run(&mut eng, &vec![0.0; 2_000]));
                    }
                    "short_rec_retarget_overdub" => {
                        h.send(LooperCmd::BeginShort {
                            token: 1,
                            action: LooperAction::Rec,
                        });
                        out.extend(run(&mut eng, &vec![0.0; 4_000]));
                        h.send(LooperCmd::ReplaceShort {
                            token: 1,
                            action: LooperAction::Overdub,
                        });
                        out.extend(run(&mut eng, &vec![0.0; 2_000]));
                    }
                    "short_rec_replace_stop" => {
                        h.send(LooperCmd::BeginShort {
                            token: 1,
                            action: LooperAction::Rec,
                        });
                        out.extend(run(&mut eng, &vec![0.0; 4_000]));
                        h.send(LooperCmd::ReplaceShort {
                            token: 1,
                            action: LooperAction::PlayStop,
                        });
                        out.extend(run(&mut eng, &vec![0.0; 2_000]));
                    }
                    _ => unreachable!(),
                }
                let step = max_step(&out);
                assert!(
                    step < 0.02,
                    "case={case} offset={offset}: 停止中に取り消したトラックが鳴って段差が出た step={step}"
                );
            }
        }
    }

    #[test]
    fn undone_second_track_short_undo_replaced_by_undo_fades_without_step() {
        for offset in (0..12).map(|k| k * 40) {
            let (mut eng, mut h) = setup_silent_and_sine_tracks(48_000);
            run(&mut eng, &vec![0.0; offset]);
            send_act(&mut h, LooperAction::Undo);
            run(&mut eng, &vec![0.0; 500]);

            // 短押しでやり直し（0.5 秒再生）→ 長押しの取り消しで置換しても切れない
            h.send(LooperCmd::BeginShort {
                token: 1,
                action: LooperAction::Undo,
            });
            let mut out = run(&mut eng, &vec![0.0; 24_000]);
            h.send(LooperCmd::ReplaceShort {
                token: 1,
                action: LooperAction::Undo,
            });
            out.extend(run(&mut eng, &vec![0.0; 2_000]));
            let step = max_step(&out);
            assert!(
                step < 0.02,
                "offset={offset}: 2 本目の Undo 置換（Undo→Undo）で段差が出た step={step}"
            );
        }
    }

    #[test]
    fn undone_overdub_short_undo_replaced_by_clear_or_rec_fades_without_step() {
        for follow in [
            LooperAction::ClearAll,
            LooperAction::ClearTrack,
            LooperAction::Rec,
            LooperAction::Overdub,
            LooperAction::TrackRec(1),
            LooperAction::TrackRec(2),
            LooperAction::PlayStop,
            LooperAction::Undo,
        ] {
            for offset in (0..6).map(|k| k * 80) {
                let (mut eng, mut h) = new_looper(test_cfg(16));
                send_act(&mut h, LooperAction::Rec);
                run(&mut eng, &vec![0.0; 48_000]);
                send_act(&mut h, LooperAction::Rec);
                run(&mut eng, &vec![0.0; 500]);
                // 1 周と 3000 サンプル重ね録りしてから取り消す
                send_act(&mut h, LooperAction::Overdub);
                run(&mut eng, &test_sine_wave(97.3, 0, 51_000));
                send_act(&mut h, LooperAction::Overdub);
                run(&mut eng, &vec![0.0; 500 + offset]);
                send_act(&mut h, LooperAction::Undo);
                run(&mut eng, &vec![0.0; 500]);

                // 短押しでやり直し（0.5 秒再生）→ 別のルーパー操作で置き換えても切れない
                h.send(LooperCmd::BeginShort {
                    token: 1,
                    action: LooperAction::Undo,
                });
                let mut out = run(&mut eng, &vec![0.0; 24_000]);
                h.send(LooperCmd::ReplaceShort {
                    token: 1,
                    action: follow,
                });
                out.extend(run(&mut eng, &vec![0.0; 2_000]));
                let step = max_step(&out);
                assert!(
                    step < 0.02,
                    "follow={follow:?} offset={offset}: 取り消し済み重ね録りの Undo 置換で段差が出た step={step}"
                );
            }
        }
    }

    #[test]
    fn auto_finished_after_undo_only_track_never_pops_on_next_op() {
        let max_len = 48_000;
        let mut cfg = test_cfg(16);
        cfg.max_loop_samples = max_len;
        let (mut eng, mut h) = new_looper(cfg);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &test_sine_wave(97.3, 0, max_len));
        run(&mut eng, &vec![0.0; 500]);
        send_act(&mut h, LooperAction::Undo);
        run(&mut eng, &vec![0.0; 500]);
        // 短押し録音で上限長（5 分相当）まで録って自動終了させる
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::Rec,
        });
        run(&mut eng, &vec![0.0; max_len + 200]);
        assert!(matches!(eng.rec, ActiveRec::None));
        // 次の操作で消したはずの古いトラックが一瞬鳴らない
        send_act(&mut h, LooperAction::PlayStop);
        let out = run(&mut eng, &vec![0.0; 2_000]);
        let step = max_step(&out);
        assert!(
            step < 0.02,
            "自動終了後の次の操作で古いトラックが鳴った step={step}"
        );
    }

    #[test]
    fn short_overdub_twice_memory_full_keeps_first_layer_without_step() {
        for undo_first in [false, true] {
            let len = 70_000;
            let cfg = LooperConfig {
                sample_rate: 48_000,
                max_chunks: 5,
                reserve_chunks: 3,
                max_loop_samples: 48_000 * 300,
            };
            let (mut eng, mut h) = new_looper(cfg);
            // 1 本目（無音 2 チャンク）
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.0; len]);
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &vec![0.0; 500]);
            // 1 回目の重ね録り（97.3Hz 正弦波 2 チャンク）
            send_act(&mut h, LooperAction::Overdub);
            run(&mut eng, &test_sine_wave(97.3, 0, len + 1_000));
            send_act(&mut h, LooperAction::Overdub);
            run(&mut eng, &vec![0.0; 500]);
            if undo_first {
                send_act(&mut h, LooperAction::Undo);
                run(&mut eng, &vec![0.0; 500]);
            }
            // 2 回目の短押し重ね録りを開始し、2 チャンク目要求でメモリ満杯自動終了を起こす
            h.send(LooperCmd::BeginShort {
                token: 1,
                action: LooperAction::Overdub,
            });
            let mut out = run(&mut eng, &vec![0.0; len + 500]);
            assert!(
                eng.memory_full,
                "undo_first={undo_first}: メモリ満杯になっていない"
            );
            assert!(matches!(eng.rec, ActiveRec::None));
            // 続く操作でも取り消し済み層が一瞬鳴ったり、鳴っていた層が消えたりしない
            send_act(&mut h, LooperAction::PlayStop);
            out.extend(run(&mut eng, &vec![0.0; 2_000]));
            let step = max_step(&out);
            assert!(
                step < 0.02,
                "undo_first={undo_first}: 2 回目の短押し重ね録り満杯で段差 step={step}"
            );
        }
    }

    #[test]
    fn first_rec_finish_reverted_near_seam_does_not_step() {
        for elapsed in [10, 100, 200, 12_000, 24_000] {
            let len = 20_160;
            let (mut eng, mut h) = new_looper(test_cfg(16));
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &test_sine_wave(97.3, 0, len));
            // 短押しで最初の録音を終え、継ぎ目加工の途中または前後 5ms で取り消す
            h.send(LooperCmd::BeginShort {
                token: 1,
                action: LooperAction::Rec,
            });
            let mut out = run(&mut eng, &test_sine_wave(97.3, len, elapsed));
            h.send(LooperCmd::RevertShort { token: 1 });
            out.extend(run(&mut eng, &test_sine_wave(97.3, len + elapsed, 2_000)));
            let step = max_step(&out);
            assert!(
                step < 0.03,
                "elapsed={elapsed}: 最初の録音終了取り消し（継ぎ目付近）で段差 step={step}"
            );
        }
    }

    #[test]
    fn first_rec_finish_reverted_reaching_max_len_has_seamless_join() {
        // 書き戻し後に残るサンプル数が f（240）以上・途中・0 のいずれでも継ぎ目に段差を出さない
        for (rec_len, cancel_elapsed) in [(9_605, 24_000), (25_900, 200), (25_000, 1_000)] {
            let max_len = 26_000;
            let cfg = LooperConfig {
                sample_rate: 48_000,
                max_chunks: 16,
                reserve_chunks: 8,
                max_loop_samples: max_len,
            };
            let (mut eng, mut h) = new_looper(cfg);
            send_act(&mut h, LooperAction::Rec);
            run(&mut eng, &test_sine_wave(97.3, 0, rec_len));
            h.send(LooperCmd::BeginShort {
                token: 1,
                action: LooperAction::Rec,
            });
            run(&mut eng, &test_sine_wave(97.3, rec_len, cancel_elapsed));
            h.send(LooperCmd::RevertShort { token: 1 });
            // 取り消し後に 1 周半以上回して継ぎ目を通過させる
            let out = run(
                &mut eng,
                &test_sine_wave(97.3, rec_len + cancel_elapsed, max_len + 10_000),
            );
            assert_eq!(eng.loop_len, max_len);
            // 最初のフェードアウト（約 240 サンプル）が終わった後の継ぎ目で大きな段差が無いことを確かめる
            let step = max_step(&out);
            assert!(
                step < 0.05,
                "rec_len={rec_len}, elapsed={cancel_elapsed}: 最長到達時の短押し取り消しで継ぎ目に段差 step={step}"
            );
        }
    }

    #[test]
    fn pending_rec_and_mute_toggle_cancel_and_coexist() {
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; 4_000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 500]);

        // 録音待ちの再押しで取り消し
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &[0.0; 1]);
        assert!(h.snapshot().rec_pending);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &[0.0; 1]);
        assert!(!h.snapshot().rec_pending);

        // ミュート待ちの再押しで取り消し
        send_act(&mut h, LooperAction::TrackMute(1));
        run(&mut eng, &[0.0; 1]);
        assert!(h.snapshot().tracks[0].pending_mute);
        send_act(&mut h, LooperAction::TrackMute(1));
        run(&mut eng, &[0.0; 1]);
        assert!(!h.snapshot().tracks[0].pending_mute);

        // 録音待ちとミュート待ち・トラック選択は両立する
        send_act(&mut h, LooperAction::Rec);
        send_act(&mut h, LooperAction::TrackMute(1));
        send_act(&mut h, LooperAction::NextTrack);
        run(&mut eng, &[0.0; 1]);
        let snap = h.snapshot();
        assert!(snap.rec_pending);
        assert!(snap.tracks[0].pending_mute);

        // 停止で待ちは両方キャンセルされ、停止中のミュートは即切り替わる
        send_act(&mut h, LooperAction::PlayStop);
        run(&mut eng, &vec![0.0; 512]);
        let snap = h.snapshot();
        assert!(!snap.rec_pending);
        assert!(!snap.tracks[0].pending_mute);
        send_act(&mut h, LooperAction::TrackMute(1));
        run(&mut eng, &[0.0; 1]);
        let snap = h.snapshot();
        assert!(snap.tracks[0].muted);
        assert!(!snap.tracks[0].pending_mute);

        // 停止中の 2 本目録音は待たずにすぐ始まり、1 周で自動終了する
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &[0.0; 1]);
        assert_eq!(h.snapshot().phase, LooperPhase::RecTrack);
        run(&mut eng, &vec![0.3; 3_999]);
        assert_eq!(h.snapshot().phase, LooperPhase::Playing);
        assert_eq!(h.snapshot().tracks.len(), 2);
    }

    #[test]
    fn wave_updates_follow_rec_overdub_and_undo_and_send_only_diffs() {
        let wait_wave = |eng: &mut LooperEngine, h: &mut LooperHandle, tid: &str| {
            for _ in 0..10 {
                run(eng, &vec![0.0; 512]);
                let s = h.snapshot();
                if let Some(w) = s.wave_updates.get(tid) {
                    return Some(w.clone());
                }
            }
            None
        };

        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.5; 4_000]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 512]); // ポストロール完了・rebuild 予約
        let tid = h.snapshot().tracks[0].id.to_string();
        let w1 = wait_wave(&mut eng, &mut h, &tid).expect("初回録音後の波形が無い");
        assert_eq!(w1.peaks.len(), WAVE_BINS);
        assert!(w1.peaks[WAVE_BINS / 2] > 100);

        // 変化が無い次の取得では波形差分を送らない
        run(&mut eng, &vec![0.0; 512]);
        assert!(h.snapshot().wave_updates.is_empty());

        // 重ね録りで振幅を増やしたあと、Undo で元の高さに戻る
        send_act(&mut h, LooperAction::Overdub);
        run(&mut eng, &vec![0.4; 4_000]);
        send_act(&mut h, LooperAction::Overdub);
        let w_ov = wait_wave(&mut eng, &mut h, &tid).expect("重ね録り後の波形が無い");
        assert!(w_ov.peaks[WAVE_BINS / 2] > w1.peaks[WAVE_BINS / 2]);

        send_act(&mut h, LooperAction::Undo);
        let w_undo = wait_wave(&mut eng, &mut h, &tid).expect("Undo 後の波形が無い");
        let diff = (w_undo.peaks[WAVE_BINS / 2] as i32 - w1.peaks[WAVE_BINS / 2] as i32).abs();
        assert!(diff <= 2, "Undo 後の波形が元とずれた: {diff}");
    }

    #[test]
    fn wave_resends_after_new_track_undo_redo_and_short_reverts() {
        let wait_wave = |eng: &mut LooperEngine, h: &mut LooperHandle, tid: &str| {
            let mut got = None;
            for _ in 0..20 {
                run(eng, &vec![0.0; 512]);
                let s = h.snapshot();
                if let Some(w) = s.wave_updates.get(tid) {
                    got = Some(w.clone());
                    break;
                }
            }
            got
        };

        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.4; 4_000]);
        send_act(&mut h, LooperAction::Rec);
        let snap = h.snapshot();
        let _ = snap;
        // 録音直後の波形を取得
        run(&mut eng, &vec![0.0; 512]);
        let tid = h.snapshot().tracks[0].id.to_string();
        let orig = wait_wave(&mut eng, &mut h, &tid).expect("初回波形が無い");
        assert!(orig.peaks[WAVE_BINS / 2] > 80);

        // 1. 新しいトラックの Undo → Redo で波形が再送される
        send_act(&mut h, LooperAction::Undo);
        run(&mut eng, &vec![0.0; 512]);
        assert!(h.snapshot().tracks.is_empty());
        send_act(&mut h, LooperAction::Undo);
        let redone = wait_wave(&mut eng, &mut h, &tid).expect("Redo 後に波形が戻らない");
        assert_eq!(redone.peaks, orig.peaks);

        // 2. 短押し Undo → RevertShort で波形が再送される
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::Undo,
        });
        run(&mut eng, &vec![0.0; 512]);
        assert!(h.snapshot().tracks.is_empty());
        h.send(LooperCmd::RevertShort { token: 1 });
        let reverted_undo =
            wait_wave(&mut eng, &mut h, &tid).expect("短押し Undo の取り消し後に波形が戻らない");
        assert_eq!(reverted_undo.peaks, orig.peaks);

        // 3. 短押し ClearTrack → RevertShort で波形が再送される
        h.send(LooperCmd::BeginShort {
            token: 2,
            action: LooperAction::ClearTrack,
        });
        run(&mut eng, &vec![0.0; 512]);
        assert!(h.snapshot().tracks.is_empty());
        h.send(LooperCmd::RevertShort { token: 2 });
        let reverted_clear = wait_wave(&mut eng, &mut h, &tid)
            .expect("短押し ClearTrack の取り消し後に波形が戻らない");
        assert_eq!(reverted_clear.peaks, orig.peaks);

        // 4. 短押し ClearAll → RevertShort で波形が再送される
        h.send(LooperCmd::BeginShort {
            token: 3,
            action: LooperAction::ClearAll,
        });
        run(&mut eng, &vec![0.0; 512]);
        assert!(h.snapshot().tracks.is_empty());
        h.send(LooperCmd::RevertShort { token: 3 });
        let reverted_all = wait_wave(&mut eng, &mut h, &tid)
            .expect("短押し ClearAll の取り消し後に波形が戻らない");
        assert_eq!(reverted_all.peaks, orig.peaks);
    }

    #[test]
    fn mute_and_selection_coexist_with_rec_track_and_overdub() {
        let loop_len = 4_000;
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; loop_len]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 1_000]);
        assert_eq!(h.snapshot().tracks.len(), 1);

        // 停止から 2 本目録音（即開始・1 周自動終了）を始める
        send_act(&mut h, LooperAction::PlayStop);
        run(&mut eng, &vec![0.0; 512]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; 500]);
        assert_eq!(h.snapshot().phase, LooperPhase::RecTrack);
        assert_eq!(h.snapshot().tracks.len(), 2);

        // 別トラック（1）と録音中自身（2）へのミュートでも録音を切らない
        send_act(&mut h, LooperAction::TrackMute(1));
        send_act(&mut h, LooperAction::TrackMute(2));
        run(&mut eng, &vec![0.3; 500]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::RecTrack);
        assert!(snap.tracks[0].pending_mute);
        assert!(!snap.tracks[0].muted);
        assert!(snap.tracks[1].pending_mute);
        assert!(!snap.tracks[1].muted);

        // 録音中の選択移動（次 / 前）でも録音を切らない
        send_act(&mut h, LooperAction::NextTrack);
        run(&mut eng, &[0.3; 1]);
        assert_eq!(h.snapshot().phase, LooperPhase::RecTrack);
        assert_eq!(h.snapshot().selected, Some(1));
        send_act(&mut h, LooperAction::PrevTrack);
        run(&mut eng, &[0.3; 1]);
        assert_eq!(h.snapshot().phase, LooperPhase::RecTrack);
        assert_eq!(h.snapshot().selected, Some(2));

        // 残りの 1 周分を録り切ると自動終了し、頭で両方のミュート待ちが効く
        run(&mut eng, &vec![0.3; loop_len - 1_002]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::Playing);
        assert!(snap.tracks[0].muted);
        assert!(!snap.tracks[0].pending_mute);
        assert!(snap.tracks[1].muted);
        assert!(!snap.tracks[1].pending_mute);

        // 重ね録り中（トラック 2）に別トラック選択・ミュート（自身・他方）しても切らない
        send_act(&mut h, LooperAction::TrackMute(2));
        run(&mut eng, &vec![0.0; loop_len]); // トラック 2 を再生に戻す
        assert!(!h.snapshot().tracks[1].muted);
        send_act(&mut h, LooperAction::Overdub);
        run(&mut eng, &vec![0.4; 500]);
        assert_eq!(h.snapshot().phase, LooperPhase::Overdub);
        assert_eq!(h.snapshot().tracks[1].state, TrackState::Overdubbing);

        send_act(&mut h, LooperAction::NextTrack); // 選択は 1 に移るが重ね録り対象は 2 のまま
        send_act(&mut h, LooperAction::TrackMute(2));
        send_act(&mut h, LooperAction::TrackMute(1));
        run(&mut eng, &vec![0.4; 500]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::Overdub);
        assert_eq!(snap.selected, Some(1));
        assert_eq!(snap.tracks[0].state, TrackState::Muted);
        assert_eq!(snap.tracks[1].state, TrackState::Overdubbing);
        assert!(snap.tracks[0].pending_mute);
        assert!(snap.tracks[1].pending_mute);

        // 頭を越えると重ね録りは継続したまま、両方のミュート待ちが切り替わる
        run(&mut eng, &vec![0.4; loop_len - 900]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::Overdub);
        assert!(!snap.tracks[0].muted);
        assert!(snap.tracks[1].muted);
        assert!(!snap.tracks[0].pending_mute);
        assert!(!snap.tracks[1].pending_mute);
        assert_eq!(snap.tracks[1].state, TrackState::Overdubbing);
    }

    #[test]
    fn undone_track_pending_mute_clears_on_stop_and_redo() {
        let loop_len = 4_000;
        let (mut eng, mut h) = new_looper(test_cfg(16));
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.2; loop_len]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.0; 1_000]);
        // 停止から 2 本目を録って再生中にする
        send_act(&mut h, LooperAction::PlayStop);
        run(&mut eng, &vec![0.0; 512]);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.3; loop_len]);
        assert_eq!(h.snapshot().tracks.len(), 2);

        // トラック 2 をミュート待ちにしてから Undo → 停止 → Redo
        send_act(&mut h, LooperAction::TrackMute(2));
        run(&mut eng, &[0.0; 1]);
        assert!(h.snapshot().tracks[1].pending_mute);

        send_act(&mut h, LooperAction::Undo);
        run(&mut eng, &[0.0; 1]);
        assert_eq!(h.snapshot().tracks.len(), 1);

        send_act(&mut h, LooperAction::PlayStop);
        run(&mut eng, &vec![0.0; 512]);
        assert_eq!(h.snapshot().phase, LooperPhase::Stopped);

        send_act(&mut h, LooperAction::Undo); // Redo
        run(&mut eng, &[0.0; 1]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::Stopped);
        assert_eq!(snap.tracks.len(), 2);
        assert!(!snap.tracks[1].pending_mute);
    }

    #[test]
    fn first_rec_wave_grows_and_rescales_at_8s_16s_and_max() {
        // 48kHz で 8 -> 16 -> 32 -> 64 -> 128 -> 256 -> 300 の遷移を確かめる
        let sr48 = 48_000;
        let max48 = sr48 * MAX_LOOP_SEC;
        let cases = [
            (0, 8),
            (sr48 * 7 + 47_999, 8),
            (sr48 * 8, 16),
            (sr48 * 15 + 47_999, 16),
            (sr48 * 16, 32),
            (sr48 * 32, 64),
            (sr48 * 64, 128),
            (sr48 * 128, 256),
            (sr48 * 256, 300),
            (max48, 300),
        ];
        for (elapsed, expected_sec) in cases {
            assert_eq!(
                first_rec_window_for(elapsed, sr48, max48),
                sr48 * expected_sec,
                "elapsed={elapsed} のウィンドウ秒数が合わない"
            );
        }

        // 高速テスト用に 1kHz で実音の録音波形が 8s -> 16s -> 32s と縮み、終了後に 1 周へ広がることを検証
        let sr = 1_000;
        let cfg = LooperConfig {
            sample_rate: sr,
            max_chunks: 4,
            reserve_chunks: 2,
            max_loop_samples: sr * MAX_LOOP_SEC,
        };
        let (mut eng, mut h) = new_looper(cfg);
        send_act(&mut h, LooperAction::Rec);

        // 0〜4s は振幅 0.8、4〜5s は振幅 0.2（合計 5s < 8s）
        run(&mut eng, &vec![0.8; sr * 4]);
        run(&mut eng, &vec![0.2; sr]);
        let s5 = h.snapshot();
        assert_eq!(s5.phase, LooperPhase::RecFirst);
        assert_eq!(s5.rec_first_window, 8.0);
        let tid = s5.tracks[0].id.to_string();
        let w5 = s5
            .wave_updates
            .get(&tid)
            .expect("1本目録音 5s 時点の波形が無い");
        assert!(w5.peaks[24] > 180, "前半ピークが低い: {}", w5.peaks[24]); // 2s / 8s = 25%
        assert!(
            w5.peaks[54] > 35 && w5.peaks[54] < 80,
            "4〜5s ピークが想定外: {}",
            w5.peaks[54]
        ); // 4.5s / 8s = 56.25%
        assert_eq!(w5.peaks[70], 0, "5s を超えた位置に波形がある");

        // 途中接続・再接続向けの all_waves() でも同じ途中波形が取得できる
        let all = h.all_waves();
        assert_eq!(
            all.get(&tid).expect("all_waves に途中波形が無い").peaks,
            w5.peaks
        );

        // 5〜8s は無音、8〜12s は振幅 0.5（合計 12s → ウィンドウ 16s に拡大し前半が半分に縮む）
        run(&mut eng, &vec![0.0; sr * 3]);
        run(&mut eng, &vec![0.5; sr * 4]);
        let s12 = h.snapshot();
        assert_eq!(s12.rec_first_window, 16.0);
        let w12 = s12
            .wave_updates
            .get(&tid)
            .expect("1本目録音 12s 時点の縮小波形が無い");
        // 0〜4s (0.8) が 0..24 へ、4〜5s (0.2) が 24..30 へ、8〜12s (0.5) が 48..72 へ移る
        assert!(
            w12.peaks[12] > 180,
            "0〜4s が 16s 枠の 12.5% に無い: {}",
            w12.peaks[12]
        );
        assert!(
            w12.peaks[27] > 35 && w12.peaks[27] < 80,
            "4〜5s が 16s 枠の 28% に無い: {}",
            w12.peaks[27]
        );
        assert!(
            w12.peaks[60] > 110 && w12.peaks[60] < 150,
            "8〜12s が 16s 枠の 62.5% に無い: {}",
            w12.peaks[60]
        );
        assert_eq!(w12.peaks[80], 0, "12s を超えた位置に波形がある");

        // 12〜16s 無音 + 16〜17s に振幅 0.6 → 32s 枠へ縮小
        run(&mut eng, &vec![0.0; sr * 4]);
        run(&mut eng, &vec![0.6; sr]);
        let s17 = h.snapshot();
        assert_eq!(s17.rec_first_window, 32.0);
        let w17 = s17
            .wave_updates
            .get(&tid)
            .expect("1本目録音 17s 時点の縮小波形が無い");
        assert!(
            w17.peaks[6] > 180,
            "0〜4s が 32s 枠の 6.25% に無い: {}",
            w17.peaks[6]
        );
        assert!(
            w17.peaks[50] > 130,
            "16〜17s が 32s 枠の 51.5% に無い: {}",
            w17.peaks[50]
        );
        assert_eq!(w17.peaks[60], 0, "17s を超えた位置に波形がある");

        // 録音終了後は rec_first_window が 0 になり、波形が 1 周ぴったり（0..95）に再計算される
        send_act(&mut h, LooperAction::Rec);
        let mut final_wave = None;
        for _ in 0..40 {
            run(&mut eng, &vec![0.0; 1_000]);
            let s = h.snapshot();
            if let Some(w) = s.wave_updates.get(&tid) {
                final_wave = Some(w.clone());
            }
            if final_wave.as_ref().is_some_and(|w| w.peaks[93] > 130) {
                break;
            }
        }
        let s_done = h.snapshot();
        assert_eq!(s_done.rec_first_window, 0.0);
        let fw = final_wave.expect("終了後の 1 周ぴったり波形が無い");
        assert!(
            fw.peaks[93] > 130,
            "末尾まで 1 周に広がっていない: {}",
            fw.peaks[93]
        );
    }

    #[test]
    fn rescale_first_wave_handles_256s_to_300s_cap() {
        let sr = 100;
        let cfg = LooperConfig {
            sample_rate: sr,
            max_chunks: 2,
            reserve_chunks: 1,
            max_loop_samples: sr * MAX_LOOP_SEC,
        };
        let (mut eng, mut h) = new_looper(cfg);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &[0.0; 1]);
        let slot = eng.order[0];
        let mut wave = [0u8; WAVE_BINS];
        wave[0] = 200;
        wave[95] = 180;
        eng.tracks[slot as usize].wave = wave;
        eng.rescale_first_wave(slot, sr * 256, sr * 300);
        let next = eng.tracks[slot as usize].wave;
        assert_eq!(next[0], 200);
        // 256 / 300 * 96 = 81.92 → 最終ビン 81 に移り、82..96 は 0 のまま
        assert_eq!(next[81], 180);
        assert!(
            next[82..].iter().all(|&v| v == 0),
            "300s 枠の末尾が空いていない"
        );
    }

    #[test]
    fn first_rec_finish_immediately_emits_full_loop_stretched_wave() {
        let sr = 1_000;
        let cfg = LooperConfig {
            sample_rate: sr,
            max_chunks: 4,
            reserve_chunks: 2,
            max_loop_samples: sr * MAX_LOOP_SEC,
        };
        let (mut eng, mut h) = new_looper(cfg);
        send_act(&mut h, LooperAction::Rec);

        // 0〜4s は振幅 0.8、4〜5s は振幅 0.2（合計 5s、仮ウィンドウ 8s → 62.5%）
        run(&mut eng, &vec![0.8; sr * 4]);
        run(&mut eng, &vec![0.2; sr]);
        let tid = h.snapshot().tracks[0].id.to_string();

        // 終了直後の 1 ブロック（再計算完了前）で、即座に 1 周へ引き伸ばされた波形が届くこと
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &[0.0; 1]);
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::Playing);
        assert_eq!(snap.rec_first_window, 0.0);
        let w = snap
            .wave_updates
            .get(&tid)
            .expect("録音終了直後に引き伸ばし波形が届かない");
        // 0〜4s (0.8) が 0..76 へ、4〜5s (0.2) が 76..95 へ引き伸ばされる
        assert!(w.peaks[38] > 180, "前半ピークが低い: {}", w.peaks[38]);
        assert!(
            w.peaks[93] > 35 && w.peaks[93] < 80,
            "末尾まで 1 周に引き伸ばされていない: {}",
            w.peaks[93]
        );
    }

    #[test]
    fn reverting_short_first_rec_finish_restores_windowed_wave() {
        let sr = 1_000;
        let cfg = LooperConfig {
            sample_rate: sr,
            max_chunks: 4,
            reserve_chunks: 2,
            max_loop_samples: sr * MAX_LOOP_SEC,
        };
        let (mut eng, mut h) = new_looper(cfg);
        send_act(&mut h, LooperAction::Rec);
        run(&mut eng, &vec![0.7; sr]); // 1s 録音（8s 枠の 12.5%）
        let tid = h.snapshot().tracks[0].id.to_string();

        // 短押しで終了 → 0.45s 経過（1 周再計算が十分完了する時間）
        h.send(LooperCmd::BeginShort {
            token: 1,
            action: LooperAction::Rec,
        });
        run(&mut eng, &vec![0.3; 450]);

        // 長押し等で短押しが取り消され、1 本目録音が継続する
        h.send(LooperCmd::RevertShort { token: 1 });
        run(&mut eng, &vec![0.6; sr]); // 合計 2.45s（8s 枠の 30.6% = bin 29 付近）
        let snap = h.snapshot();
        assert_eq!(snap.phase, LooperPhase::RecFirst);
        assert_eq!(snap.rec_first_window, 8.0);
        let w = snap
            .wave_updates
            .get(&tid)
            .cloned()
            .or_else(|| h.all_waves().remove(&tid))
            .expect("取り消し後の波形が無い");
        assert!(w.peaks[5] > 140, "前半の波形が失われた: {}", w.peaks[5]);
        assert!(w.peaks[24] > 120, "再開後の波形が無い: {}", w.peaks[24]);
        assert!(
            w.peaks[40..].iter().all(|&v| v == 0),
            "録っていない範囲（40..95）に 1 周分の波形が残っている: {:?}",
            &w.peaks[40..50]
        );
    }
}

#[cfg(test)]
#[path = "looper_matrix_tests.rs"]
mod matrix_tests;
