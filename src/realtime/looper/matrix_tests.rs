//! 「状態 × 短押し × 続く操作 × 経過時間」を総当たりで検証する表テスト。
//!
//! 入力には経過時間（100 / 12000 / 24000 サンプル）と周期が割り切れない連続正弦波（313.7Hz）を用い、
//! 取り消し・置換の後も 1 周以上（`loop_len + 1024` サンプル）回して、
//! 位置の飛び・違う場所の音の混入・毎周の継ぎ目雑音・不変条件違反・領域漏れを検出する。
//! 期待値は「短押しをせず経過分だけ進めてから続く操作だけをした場合（基準）」や、
//! 外部から観測できる仕様上の不変条件など、実装とは独立した根拠から決める。

use std::collections::BTreeMap;

use super::*;

const SAMPLE_RATE: usize = 48_000;
const SINE_FREQ: f64 = 313.7;
const SINE_AMP: f64 = 0.3;
const REC_FIRST_LEN: usize = 20_000;
const MID_FADE_ELAPSED: usize = 100; // フェード（240 サンプル）およびポストロールの途中
const DOUBLE_ELAPSED: usize = 12_000; // 0.25 秒（2 回踏み）
const LONG_ELAPSED: usize = 24_000; // 0.50 秒（長押し）
const EXTRA_AFTER: usize = 1024;
// 313.7Hz・振幅 0.3 の自然な 1 サンプル差分は約 0.0123。2〜3 本重なった場合も余裕を見つつ、
// 位置跳び・ハードカット・継ぎ目雑音（0.08 以上）を確実に検出するしきい値
const STEP_LIMIT: f64 = 0.06;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum InitState {
    Empty,
    RecFirst,
    RecTrack,
    PendingRec,
    PendingMute,
    PendingPlay,
    AutoFinishAlmost,
    AutoFinishJustDone,
    Overdub,
    WrappedOverdub,
    PlayingOne,
    PlayingMulti,
    Stopped,
    Muted,
    MutedOnlyTrack,
    UndoneTrack,
    UndoneOnlyTrack,
    UndoneOverdub,
    AutoFinishedAfterUndoOnly,
    MemoryFullAfterShortOverdub,
    MemoryFullAfterShortOverdubUndone,
    Merging,
    Fading,
}

// 2 本目以降の録音は常に 1 周で自動終了する新仕様により、1 周を超える RecTrack は存在しないため
// 代わりに PendingRec / PendingMute / PendingPlay / AutoFinishAlmost / AutoFinishJustDone を加える。
const ALL_STATES: [InitState; 23] = [
    InitState::Empty,
    InitState::RecFirst,
    InitState::RecTrack,
    InitState::PendingRec,
    InitState::PendingMute,
    InitState::PendingPlay,
    InitState::AutoFinishAlmost,
    InitState::AutoFinishJustDone,
    InitState::Overdub,
    InitState::WrappedOverdub,
    InitState::PlayingOne,
    InitState::PlayingMulti,
    InitState::Stopped,
    InitState::Muted,
    InitState::MutedOnlyTrack,
    InitState::UndoneTrack,
    InitState::UndoneOnlyTrack,
    InitState::UndoneOverdub,
    InitState::AutoFinishedAfterUndoOnly,
    InitState::MemoryFullAfterShortOverdub,
    InitState::MemoryFullAfterShortOverdubUndone,
    InitState::Merging,
    InitState::Fading,
];

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Op {
    None,
    Rec,
    Overdub,
    TrackRec1,
    TrackRec2,
    PlayStop,
    Mute,
    TrackMute1,
    TrackMute2,
    NextTrack,
    PrevTrack,
    Undo,
    ClearTrack,
    ClearAll,
    FinishRec,
}

impl Op {
    fn to_action(self) -> Option<LooperAction> {
        match self {
            Self::None => None,
            Self::Rec => Some(LooperAction::Rec),
            Self::Overdub => Some(LooperAction::Overdub),
            Self::TrackRec1 => Some(LooperAction::TrackRec(1)),
            Self::TrackRec2 => Some(LooperAction::TrackRec(2)),
            Self::PlayStop => Some(LooperAction::PlayStop),
            Self::Mute => Some(LooperAction::Mute),
            Self::TrackMute1 => Some(LooperAction::TrackMute(1)),
            Self::TrackMute2 => Some(LooperAction::TrackMute(2)),
            Self::NextTrack => Some(LooperAction::NextTrack),
            Self::PrevTrack => Some(LooperAction::PrevTrack),
            Self::Undo => Some(LooperAction::Undo),
            Self::ClearTrack => Some(LooperAction::ClearTrack),
            Self::ClearAll => Some(LooperAction::ClearAll),
            Self::FinishRec => Some(LooperAction::FinishRec),
        }
    }

    /// 録音中であれば録音を終えて非録音状態へ移るべき操作か
    fn must_end_recording(self, state: InitState) -> bool {
        match self {
            // 自動終了する 2 本目以降の録音中は、ルーパーを抜けても 1 周録り切る
            Self::FinishRec => !matches!(state, InitState::RecTrack | InitState::AutoFinishAlmost),
            // 2 本目以降の録音中・重ね録り中は、ミュートとトラック選択で録音を切らない
            Self::Mute
            | Self::TrackMute1
            | Self::TrackMute2
            | Self::NextTrack
            | Self::PrevTrack => state == InitState::RecFirst,
            Self::PlayStop | Self::Undo | Self::ClearTrack | Self::ClearAll => true,
            _ => false,
        }
    }
}

const ALL_OPS: [Op; 15] = [
    Op::None,
    Op::Rec,
    Op::Overdub,
    Op::TrackRec1,
    Op::TrackRec2,
    Op::PlayStop,
    Op::Mute,
    Op::TrackMute1,
    Op::TrackMute2,
    Op::NextTrack,
    Op::PrevTrack,
    Op::Undo,
    Op::ClearTrack,
    Op::ClearAll,
    Op::FinishRec,
];

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Timing {
    MidFade,
    Double,
    Long,
}

impl Timing {
    fn elapsed(self) -> usize {
        match self {
            Self::MidFade => MID_FADE_ELAPSED,
            Self::Double => DOUBLE_ELAPSED,
            Self::Long => LONG_ELAPSED,
        }
    }
}

fn cfg_for(state: InitState, loop_len: usize) -> LooperConfig {
    let (max_chunks, reserve_chunks) = match state {
        InitState::MemoryFullAfterShortOverdub | InitState::MemoryFullAfterShortOverdubUndone => {
            // 1 本目（2 チャンク）+ 1 回目の重ね録り（2 チャンク）+ 2 回目の重ね録り先頭（1 チャンク）= 5 チャンク
            (5, 3)
        }
        _ => (16, 8),
    };
    LooperConfig {
        sample_rate: SAMPLE_RATE,
        max_chunks,
        reserve_chunks,
        // 5 分の自動終了を 1 周の長さで再現する
        max_loop_samples: if state == InitState::AutoFinishedAfterUndoOnly {
            loop_len
        } else {
            SAMPLE_RATE * 300
        },
    }
}

struct SineGen {
    idx: usize,
}

impl SineGen {
    fn new() -> Self {
        Self { idx: 0 }
    }

    fn process_record(&mut self, eng: &mut LooperEngine, n: usize, out: &mut Vec<f64>) {
        let mut rem = n;
        let mut in_buf = [0.0f64; 512];
        let mut out_buf = [0.0f64; 512];
        let omega = std::f64::consts::TAU * SINE_FREQ / SAMPLE_RATE as f64;
        while rem > 0 {
            let take = rem.min(512);
            for slot in &mut in_buf[..take] {
                *slot = SINE_AMP * (omega * self.idx as f64).sin();
                self.idx += 1;
            }
            eng.process(&in_buf[..take], &mut out_buf[..take], 1.0);
            out.extend_from_slice(&out_buf[..take]);
            rem -= take;
        }
    }

    fn process_skip(&mut self, eng: &mut LooperEngine, n: usize) {
        let mut rem = n;
        let mut in_buf = [0.0f64; 512];
        let mut out_buf = [0.0f64; 512];
        let omega = std::f64::consts::TAU * SINE_FREQ / SAMPLE_RATE as f64;
        while rem > 0 {
            let take = rem.min(512);
            for slot in &mut in_buf[..take] {
                *slot = SINE_AMP * (omega * self.idx as f64).sin();
                self.idx += 1;
            }
            eng.process(&in_buf[..take], &mut out_buf[..take], 1.0);
            rem -= take;
        }
    }
}

fn send_act(h: &mut LooperHandle, a: LooperAction) {
    assert!(h.send(LooperCmd::Action(a)));
}

fn setup_state(
    state: InitState,
    loop_len: usize,
) -> (LooperEngine, LooperHandle, SineGen, f64, StateView) {
    let (mut eng, mut h) = new_looper(cfg_for(state, loop_len));
    let mut osc = SineGen::new();
    match state {
        InitState::Empty => {}
        InitState::RecFirst => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, REC_FIRST_LEN);
        }
        InitState::RecTrack => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::Rec);
            // 次の頭で録音開始してから 2,000 サンプル進んだ状態
            osc.process_skip(&mut eng, loop_len - 500 + 2_000);
            assert_eq!(h.snapshot().phase, LooperPhase::RecTrack);
        }
        InitState::PendingRec => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 1_000);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 1);
            assert!(h.snapshot().rec_pending);
        }
        InitState::PendingMute => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 1_000);
            send_act(&mut h, LooperAction::Mute);
            osc.process_skip(&mut eng, 1);
            assert!(h.snapshot().tracks[0].pending_mute);
        }
        InitState::PendingPlay => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::PlayStop);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::Mute);
            send_act(&mut h, LooperAction::PlayStop);
            osc.process_skip(&mut eng, 1_000);
            send_act(&mut h, LooperAction::Mute);
            osc.process_skip(&mut eng, 1);
            assert!(h.snapshot().tracks[0].muted);
            assert!(h.snapshot().tracks[0].pending_mute);
        }
        InitState::AutoFinishAlmost => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            send_act(&mut h, LooperAction::PlayStop);
            osc.process_skip(&mut eng, 500);
            // 停止中から即録音し、1 周の自動終了まで残り 50 サンプルの位置にする
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len - 50);
            assert_eq!(h.snapshot().phase, LooperPhase::RecTrack);
        }
        InitState::AutoFinishJustDone => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            send_act(&mut h, LooperAction::PlayStop);
            osc.process_skip(&mut eng, 500);
            // 停止中から即録音し、ちょうど 1 周で自動終了した直後の位置にする
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            assert_eq!(h.snapshot().phase, LooperPhase::Playing);
        }
        InitState::Overdub => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 1_000);
            send_act(&mut h, LooperAction::Overdub);
            osc.process_skip(&mut eng, 2_000);
        }
        InitState::WrappedOverdub => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::Overdub);
            osc.process_skip(&mut eng, loop_len + 2_000);
        }
        InitState::PlayingOne => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 1_000);
        }
        InitState::PlayingMulti => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len - 500 + loop_len + 500);
        }
        InitState::Stopped => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len - 500 + loop_len + 500);
            send_act(&mut h, LooperAction::PlayStop);
            osc.process_skip(&mut eng, 500);
        }
        InitState::Muted => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len - 500 + loop_len + 500);
            send_act(&mut h, LooperAction::Mute);
            osc.process_skip(&mut eng, loop_len); // 頭をまたいでミュート確定＋フェード完了
            assert!(h.snapshot().tracks[1].muted);
        }
        InitState::MutedOnlyTrack => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::Mute);
            osc.process_skip(&mut eng, loop_len); // 頭をまたいでミュート確定＋フェード完了
            assert!(h.snapshot().tracks[0].muted);
        }
        InitState::UndoneTrack => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len - 500 + loop_len + 500);
            send_act(&mut h, LooperAction::Undo);
            osc.process_skip(&mut eng, 500);
        }
        InitState::UndoneOnlyTrack => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::Undo);
            // 残響フェード（240 サンプル）の途中で開始する
            osc.process_skip(&mut eng, 50);
        }
        InitState::UndoneOverdub => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::Overdub);
            // 1 周を超えて重ね、取り消し直後のやり直し置換時に必ず層が鳴っているようにする
            osc.process_skip(&mut eng, loop_len + 3_000);
            send_act(&mut h, LooperAction::Overdub);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::Undo);
            osc.process_skip(&mut eng, 500);
        }
        InitState::AutoFinishedAfterUndoOnly => {
            // 唯一のトラックを録って取り消し、残響が 0 に落ちた後に短押し録音で上限長（5 分相当）の自動終了を迎える
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            assert_eq!(eng.loop_len, loop_len);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::Undo);
            osc.process_skip(&mut eng, 500);
            assert!(h.send(LooperCmd::BeginShort {
                token: 99,
                action: LooperAction::Rec,
            }));
            osc.process_skip(&mut eng, loop_len + 200);
            assert_eq!(eng.loop_len, loop_len);
            assert_eq!(eng.order.len(), 1);
            assert!(matches!(eng.rec, ActiveRec::None));
            assert!(eng.pending_short.is_none());
        }
        InitState::MemoryFullAfterShortOverdub | InitState::MemoryFullAfterShortOverdubUndone => {
            // 1 周を 65,536 超（70,000）にすると、各層が 2 チャンク目を要求して満杯になる
            let len = loop_len.max(70_000);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 500);
            // 1 回目の重ね録り（2 チャンク使用）
            send_act(&mut h, LooperAction::Overdub);
            osc.process_skip(&mut eng, len + 1_000);
            send_act(&mut h, LooperAction::Overdub);
            osc.process_skip(&mut eng, 500);
            if state == InitState::MemoryFullAfterShortOverdubUndone {
                send_act(&mut h, LooperAction::Undo);
                osc.process_skip(&mut eng, 500);
            }
            // 2 回目の短押し重ね録りを開始し、2 チャンク目を踏ませてメモリ満杯で自動終了させる
            assert!(h.send(LooperCmd::BeginShort {
                token: 99,
                action: LooperAction::Overdub,
            }));
            osc.process_skip(&mut eng, len + 500);
            assert!(eng.memory_full, "メモリ満杯状態を作れなかった");
            assert!(matches!(eng.rec, ActiveRec::None));
        }
        InitState::Merging => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::Overdub);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Overdub);
            // 停止してすぐ録音を開始すると pending_merges が積まれる
            send_act(&mut h, LooperAction::PlayStop);
            osc.process_skip(&mut eng, 500);
            h.send(LooperCmd::Action(LooperAction::Rec));
            h.send(LooperCmd::Action(LooperAction::Rec));
            osc.process_skip(&mut eng, 256);
            assert!(!eng.pending_merges.is_empty(), "Merging 状態を作れなかった");
        }
        InitState::Fading => {
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, 500);
            send_act(&mut h, LooperAction::Rec);
            osc.process_skip(&mut eng, loop_len - 500 + loop_len + 500);
            send_act(&mut h, LooperAction::ClearTrack);
            // 1 サンプルだけ進めてフェード途中を作る
            osc.process_skip(&mut eng, 1);
            assert!(!eng.fading_frees.is_empty(), "Fading 状態を作れなかった");
        }
    }
    let mut tail = Vec::with_capacity(1);
    osc.process_record(&mut eng, 1, &mut tail);
    let view = capture_view(&eng, &mut h);
    (eng, h, osc, tail[0], view)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StateView {
    phase: LooperPhase,
    loop_len: usize,
    play_pos: usize,
    rec_pending: bool,
    tracks: Vec<(usize, bool, bool, bool, TrackState)>,
    can_undo: bool,
    can_redo: bool,
}

fn capture_view(eng: &LooperEngine, h: &mut LooperHandle) -> StateView {
    let snap = h.snapshot();
    StateView {
        phase: snap.phase,
        loop_len: eng.loop_len,
        // Empty（トラック 0 本）時の内部フェードアウト位置は外部へ公開されないため、公開位置を使う
        play_pos: if snap.phase == LooperPhase::Empty {
            0
        } else {
            eng.play_pos
        },
        rec_pending: snap.rec_pending,
        tracks: snap
            .tracks
            .iter()
            .map(|t| (t.number, t.muted, t.pending_mute, t.selected, t.state))
            .collect(),
        can_undo: snap.can_undo,
        can_redo: snap.can_redo,
    }
}

fn check_invariants(eng: &LooperEngine, ctx: &str, record: &mut impl FnMut(&str, String)) {
    let max_c = eng.cfg.max_chunks;
    let mut seen_t = vec![false; max_c];
    for &s in &eng.free_track_slots {
        let i = s as usize;
        if i >= max_c || seen_t[i] {
            record(
                "invariant_free_track",
                format!("{ctx}: free_track_slots 異常/重複 slot={s}"),
            );
            return;
        }
        seen_t[i] = true;
    }
    let mut seen_o = vec![false; max_c];
    for &s in &eng.order {
        let i = s as usize;
        if i >= max_c || seen_o[i] || seen_t[i] {
            record(
                "invariant_order",
                format!("{ctx}: order 異常/重複/freeと衝突 slot={s}"),
            );
            return;
        }
        seen_o[i] = true;
        if !eng.tracks[i].in_use || eng.tracks[i].is_layer {
            record(
                "invariant_order_slot",
                format!("{ctx}: order 内のスロット状態不正 slot={s}"),
            );
            return;
        }
    }
    let mut seen_c = vec![false; max_c];
    for &s in &eng.free_chunk_slots {
        let i = s as usize;
        if i >= max_c || seen_c[i] {
            record(
                "invariant_free_chunk",
                format!("{ctx}: free_chunk_slots 異常/重複 slot={s}"),
            );
            return;
        }
        seen_c[i] = true;
    }
    let live_chunks = eng.chunks.iter().filter(|c| c.is_some()).count();
    // `free_chunk` は `pending_trash` へ積むときに `used_chunks` を減らさないため、`live_chunks` と直接比較する
    if eng.used_chunks != live_chunks {
        record(
            "invariant_chunks",
            format!(
                "{ctx}: used_chunks={} != live_chunks={live_chunks} (pending_trash={})",
                eng.used_chunks,
                eng.pending_trash.len()
            ),
        );
    }
}

fn check_no_leak(
    eng: &mut LooperEngine,
    h: &mut LooperHandle,
    osc: &mut SineGen,
    ctx: &str,
    record: &mut impl FnMut(&str, String),
) {
    let max_c = eng.cfg.max_chunks;
    send_act(h, LooperAction::ClearAll);
    osc.process_skip(eng, EXTRA_AFTER);
    h.maintain();
    if eng.used_chunks != 0
        || !eng.order.is_empty()
        || !eng.pending_merges.is_empty()
        || !eng.fading_frees.is_empty()
        || !eng.pending_trash.is_empty()
        || eng.free_track_slots.len() != max_c
        || eng.free_chunk_slots.len() != max_c
    {
        record(
            "leak",
            format!(
                "{ctx}: used={} order={} merges={} fades={} trash={} free_t={}/{max_c} free_c={}/{max_c}",
                eng.used_chunks,
                eng.order.len(),
                eng.pending_merges.len(),
                eng.fading_frees.len(),
                eng.pending_trash.len(),
                eng.free_track_slots.len(),
                eng.free_chunk_slots.len(),
            ),
        );
    }
}

fn max_step(samples: &[f64]) -> f64 {
    samples
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f64, f64::max)
}

/// 実装の内部構造を写さず、外部仕様だけから Overdub 切替（`ReplaceShort`）の結果を組み立てる
fn expected_retarget_spec(
    state: InitState,
    short: Op,
    init: &StateView,
    elapsed: usize,
    after: usize,
) -> StateView {
    match state {
        InitState::Empty | InitState::UndoneOnlyTrack => {
            let num = match short {
                Op::TrackRec2 => 2,
                _ => 1,
            };
            StateView {
                phase: LooperPhase::RecFirst,
                loop_len: 0,
                play_pos: elapsed + after,
                rec_pending: false,
                tracks: vec![(num, false, false, true, TrackState::Recording)],
                can_undo: false,
                can_redo: false,
            }
        }
        InitState::RecFirst => {
            let len = REC_FIRST_LEN + 1;
            StateView {
                phase: LooperPhase::Overdub,
                loop_len: len,
                play_pos: (elapsed + after) % len,
                rec_pending: false,
                tracks: vec![(1, false, false, true, TrackState::Overdubbing)],
                can_undo: false,
                can_redo: false,
            }
        }
        InitState::RecTrack | InitState::AutoFinishAlmost => {
            // 既に録音中（2 本目）なので 1 回目で終わり、経過後に選択中のトラックへ重ね録り
            let len = init.loop_len;
            let tracks = init
                .tracks
                .iter()
                .map(|&(num, muted, pending_mute, selected, _)| {
                    let st = if selected {
                        TrackState::Overdubbing
                    } else if muted {
                        TrackState::Muted
                    } else {
                        TrackState::Playing
                    };
                    (num, muted, pending_mute, selected, st)
                })
                .collect();
            StateView {
                phase: LooperPhase::Overdub,
                loop_len: len,
                play_pos: (init.play_pos + elapsed + after) % len,
                rec_pending: false,
                tracks,
                can_undo: false,
                can_redo: false,
            }
        }
        _ => {
            let len = init.loop_len;
            let base_pos = if state == InitState::Stopped {
                0
            } else {
                init.play_pos
            };
            let wraps = state != InitState::Stopped && base_pos + elapsed + after >= len;
            let tracks = init
                .tracks
                .iter()
                .map(|&(num, muted, pending_mute, selected, _)| {
                    let (eff_muted, eff_pm) = if wraps && pending_mute {
                        (!muted, false)
                    } else {
                        (muted, pending_mute)
                    };
                    let st = if selected {
                        TrackState::Overdubbing
                    } else if eff_muted {
                        TrackState::Muted
                    } else {
                        TrackState::Playing
                    };
                    (num, eff_muted, eff_pm, selected, st)
                })
                .collect();
            StateView {
                phase: LooperPhase::Overdub,
                loop_len: len,
                play_pos: (base_pos + elapsed + after) % len,
                rec_pending: false,
                tracks,
                can_undo: false,
                can_redo: false,
            }
        }
    }
}

/// `RecFirst` 中に短押しで録音終了し、続く操作がルーパー操作だった場合の期待値（1 回目の位置で確定）。
/// 続く操作が「録音」「番号 1 に録音」「ルーパーを抜ける」のときは二重に働かず再生のまま残る。
fn expected_rec_first_keep_first_len(elapsed: usize, after: usize, follow: Op) -> StateView {
    let (mut eng, mut h, mut osc, _, _) = setup_state(InitState::RecFirst, REC_FIRST_LEN);
    send_act(&mut h, LooperAction::Rec);
    osc.process_skip(&mut eng, elapsed);
    if !matches!(follow, Op::Rec | Op::TrackRec1 | Op::FinishRec)
        && let Some(a) = follow.to_action()
    {
        send_act(&mut h, a);
    }
    osc.process_skip(&mut eng, after);
    capture_view(&eng, &mut h)
}

fn run_matrix(
    states: &[InitState],
    timings: &[Timing],
    loop_len: usize,
    after_extra: usize,
    label: &str,
) {
    let after = loop_len + after_extra;
    let mut by_kind: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut total_cases = 0usize;
    let mut record = |kind: &str, msg: String| {
        by_kind.entry(kind.to_string()).or_default().push(msg);
    };

    for &state in states {
        for &timing in timings {
            let elapsed = timing.elapsed();

            let baselines: Vec<StateView> = ALL_OPS
                .iter()
                .map(|&follow| {
                    let (mut eng, mut h, mut osc, _, _) = setup_state(state, loop_len);
                    osc.process_skip(&mut eng, elapsed);
                    if let Some(a) = follow.to_action() {
                        send_act(&mut h, a);
                    }
                    osc.process_skip(&mut eng, after);
                    capture_view(&eng, &mut h)
                })
                .collect();

            for short in ALL_OPS {
                for (fi, &follow) in ALL_OPS.iter().enumerate() {
                    let ctx = format!(
                        "{label} / {state:?} / {timing:?} / short={short:?} / follow={follow:?}"
                    );
                    total_cases += 1;

                    let (mut eng, mut h, mut osc, prev_sample, init_view) =
                        setup_state(state, loop_len);
                    let init_internal_pos = eng.play_pos;
                    let mut out = Vec::with_capacity(1 + elapsed + after);
                    out.push(prev_sample);

                    if let Some(sa) = short.to_action() {
                        assert!(h.send(LooperCmd::BeginShort {
                            token: 1,
                            action: sa
                        }));
                    }
                    osc.process_record(&mut eng, elapsed, &mut out);

                    if let Some(fa) = follow.to_action() {
                        if short != Op::None {
                            assert!(h.send(LooperCmd::ReplaceShort {
                                token: 1,
                                action: fa
                            }));
                        } else {
                            send_act(&mut h, fa);
                        }
                    } else if short != Op::None {
                        assert!(h.send(LooperCmd::RevertShort { token: 1 }));
                    }
                    osc.process_record(&mut eng, after, &mut out);

                    // 1. 段差検査（1 周以上先まで通して位置跳び・継ぎ目雑音を検出する）
                    let step = max_step(&out);
                    if step >= STEP_LIMIT {
                        record("step", format!("{ctx}: step={step:.4}"));
                    }

                    // 2. 状態比較
                    let got = capture_view(&eng, &mut h);
                    // メモリ満杯直後（MidFade）は空きチャンクが戻っていないため Rec→Overdub 切替ではなく基準（Playing 維持）と比べる
                    let mem_full_now = matches!(
                        state,
                        InitState::MemoryFullAfterShortOverdub
                            | InitState::MemoryFullAfterShortOverdubUndone
                    ) && timing == Timing::MidFade;
                    let is_retarget = !mem_full_now
                        && follow == Op::Overdub
                        && ((short == Op::Rec
                            && !matches!(state, InitState::Overdub | InitState::WrappedOverdub))
                            || (matches!(state, InitState::Empty | InitState::UndoneOnlyTrack)
                                && matches!(short, Op::Overdub | Op::TrackRec1 | Op::TrackRec2)));
                    let expected = if is_retarget {
                        expected_retarget_spec(state, short, &init_view, elapsed, after)
                    } else if state == InitState::RecFirst
                        && short != Op::None
                        && follow != Op::None
                        && !matches!(follow, Op::ClearTrack | Op::ClearAll)
                    {
                        expected_rec_first_keep_first_len(elapsed, after, follow)
                    } else {
                        let mut exp = baselines[fi].clone();
                        // 停止状態から短押しで再生を始めており、まだ停止フェード中で音が鳴っている間に
                        // 再生・録音系の操作で置き換えた場合は、頭へ飛ばさず今の位置から滑らかに続ける
                        let short_starts_play = matches!(
                            short,
                            Op::Rec | Op::Overdub | Op::TrackRec1 | Op::TrackRec2 | Op::PlayStop
                        );
                        let follow_resumes = matches!(
                            follow,
                            Op::Rec | Op::Overdub | Op::TrackRec1 | Op::TrackRec2 | Op::PlayStop
                        );
                        if state == InitState::Stopped
                            && short_starts_play
                            && follow_resumes
                            && exp.loop_len > 0
                        {
                            exp.play_pos = (elapsed + after) % exp.loop_len;
                        }
                        // UndoneOnlyTrack の無音化後（Double / Long）に短押しを取り消してやり直すとき、
                        // 残響フェードで進んだ端数分ではなく、short=Undo なら再生進行後、それ以外は開始前の位置から再開する
                        if state == InitState::UndoneOnlyTrack
                            && timing != Timing::MidFade
                            && follow == Op::Undo
                            && matches!(
                                short,
                                Op::Rec
                                    | Op::Overdub
                                    | Op::TrackRec1
                                    | Op::TrackRec2
                                    | Op::ClearAll
                                    | Op::Undo
                            )
                            && exp.loop_len > 0
                        {
                            let extra = if short == Op::Undo { elapsed } else { 0 };
                            exp.play_pos = (init_internal_pos + extra + after) % exp.loop_len;
                        }
                        exp
                    };
                    // 極短ループ（loop_len < elapsed）では、短押し中にループ頭を越えてしまい
                    // 過去の開始／確定を巻き戻せない組み合わせは状態比較だけ除外する（段差・不変条件・漏れは常に検査）
                    let crossed_loop = init_view.loop_len > 0
                        && init_view.play_pos + elapsed >= init_view.loop_len;
                    let pending_rec_crossed = state == InitState::PendingRec
                        && crossed_loop
                        && matches!(
                            short,
                            Op::ClearAll
                                | Op::ClearTrack
                                | Op::Overdub
                                | Op::PlayStop
                                | Op::Rec
                                | Op::TrackRec1
                                | Op::TrackRec2
                                | Op::Undo
                        );
                    let pending_mute_crossed =
                        matches!(state, InitState::PendingMute | InitState::PendingPlay)
                            && crossed_loop
                            && matches!(
                                short,
                                Op::ClearAll | Op::ClearTrack | Op::PlayStop | Op::Undo
                            )
                            && follow == Op::PlayStop;
                    let stopped_auto_finished_in_short = state == InitState::Stopped
                        && init_view.loop_len > 0
                        && elapsed >= init_view.loop_len
                        && short == Op::Rec;
                    if got != expected
                        && !(pending_rec_crossed
                            || pending_mute_crossed
                            || stopped_auto_finished_in_short)
                    {
                        record(
                            "state_mismatch",
                            format!("{ctx}\n  got     : {got:?}\n  expected: {expected:?}"),
                        );
                    }

                    // 3. 録音が終わるべき操作で終わっているか
                    if matches!(
                        state,
                        InitState::RecFirst
                            | InitState::RecTrack
                            | InitState::AutoFinishAlmost
                            | InitState::Overdub
                            | InitState::WrappedOverdub
                    ) && follow.must_end_recording(state)
                        && matches!(
                            got.phase,
                            LooperPhase::RecFirst | LooperPhase::RecTrack | LooperPhase::Overdub
                        )
                    {
                        record("rec_not_finished", format!("{ctx}: phase={:?}", got.phase));
                    }

                    // 4. 不変条件と領域漏れ
                    check_invariants(&eng, &ctx, &mut record);
                    check_no_leak(&mut eng, &mut h, &mut osc, &ctx, &mut record);
                }
            }
        }
    }

    if !by_kind.is_empty() {
        let mut summary = String::new();
        let total_fail: usize = by_kind.values().map(Vec::len).sum();
        for (kind, items) in &by_kind {
            let mut groups: BTreeMap<String, usize> = BTreeMap::new();
            for item in items {
                let key = item
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split(" / follow=")
                    .next()
                    .unwrap_or("")
                    .to_string();
                *groups.entry(key).or_default() += 1;
            }
            summary.push_str(&format!("\n[{kind}: {} 件]\n", items.len()));
            for (g, cnt) in groups.iter().take(20) {
                summary.push_str(&format!("  {g}: {cnt} 件\n"));
            }
            if groups.len() > 20 {
                summary.push_str(&format!("  ... 他 {} グループ\n", groups.len() - 20));
            }
            summary.push_str("  -- サンプル --\n");
            for item in items.iter().take(4) {
                summary.push_str("  ");
                summary.push_str(item);
                summary.push('\n');
            }
        }
        panic!("総当たりテスト失敗 ({label}): {total_fail} 件 / {total_cases} ケース{summary}");
    }
}

#[test]
fn looper_exhaustive_state_short_follow_matrix() {
    run_matrix(
        &ALL_STATES,
        &[Timing::MidFade, Timing::Double, Timing::Long],
        48_000,
        EXTRA_AFTER,
        "loop=1.0s",
    );
}

#[test]
fn looper_short_loop_long_press_matrix() {
    // 0.42 秒・0.50 秒の短いループでは長押し（0.50 秒）の隙間書き戻しや 1 周超え置換が起きる
    let states = [
        InitState::RecTrack,
        InitState::PendingRec,
        InitState::PendingMute,
        InitState::PendingPlay,
        InitState::AutoFinishAlmost,
        InitState::Overdub,
        InitState::PlayingOne,
        InitState::Stopped,
        InitState::Muted,
        InitState::MutedOnlyTrack,
        InitState::UndoneTrack,
    ];
    run_matrix(&states, &[Timing::Long], 20_160, EXTRA_AFTER, "loop=0.42s");
    run_matrix(&states, &[Timing::Long], 24_000, EXTRA_AFTER, "loop=0.50s");
}
