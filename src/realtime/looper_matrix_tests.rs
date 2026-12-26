//! 「状態 × 短押し × 続く操作 × 経過時間」を総当たりで検証する表テスト。
//!
//! 期待値は「短押しをせず、`elapsed` サンプルだけ進めてから続く操作を実行した場合（基準）」
//! および仕様上の不変条件（最初の録音を終える踏みの後に録音終了系操作が続いた場合は 1 回目の位置で確定、
//! `short=Rec` + `follow=Overdub` は出だしを保って切り替え）から決める。
//! 出力の段差、ループ長、再生位置、トラックの数・番号・選択・ミュート・状態、
//! 録音が終わるべき操作で終わっていること、領域の漏れ・二重解放が無いことをまとめて検査する。

use std::collections::BTreeMap;

use super::*;

const SAMPLE_RATE: usize = 48_000;
const LOOP_LEN: usize = 48_000; // 1.0 秒（0.25s と 0.50s がループ内に収まり、first_gap_buf 上限内）
const REC_FIRST_LEN: usize = 20_000;
const MID_FADE_ELAPSED: usize = 100; // フェード（240 サンプル）およびポストロールの途中
const DOUBLE_ELAPSED: usize = 12_000; // 0.25 秒（2 回踏み）
const LONG_ELAPSED: usize = 24_000; // 0.50 秒（長押し）
const AFTER_SAMPLES: usize = 1024; // 5ms (240 サンプル) のフェードが十分収まる長さ
const STEP_LIMIT: f64 = 0.05;
const DRY_T1: f64 = 0.25;
const DRY_T2: f64 = 0.15;
const DRY_CONT: f64 = 0.20;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum InitState {
    Empty,
    RecFirst,
    RecTrack,
    Overdub,
    PlayingOne,
    PlayingMulti,
    Stopped,
    Muted,
    UndoneTrack,
    UndoneOverdub,
    Merging,
    Fading,
}

const ALL_STATES: [InitState; 12] = [
    InitState::Empty,
    InitState::RecFirst,
    InitState::RecTrack,
    InitState::Overdub,
    InitState::PlayingOne,
    InitState::PlayingMulti,
    InitState::Stopped,
    InitState::Muted,
    InitState::UndoneTrack,
    InitState::UndoneOverdub,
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

    fn finishes_recording(self) -> bool {
        matches!(
            self,
            Self::PlayStop
                | Self::Mute
                | Self::TrackMute1
                | Self::TrackMute2
                | Self::NextTrack
                | Self::PrevTrack
                | Self::Undo
                | Self::ClearTrack
                | Self::ClearAll
                | Self::FinishRec
        )
    }

    fn is_non_rec_looper_op(self) -> bool {
        self != Self::None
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

const ALL_TIMINGS: [Timing; 3] = [Timing::MidFade, Timing::Double, Timing::Long];

fn cfg() -> LooperConfig {
    LooperConfig {
        sample_rate: SAMPLE_RATE,
        max_chunks: 16,
        reserve_chunks: 8,
        max_loop_samples: SAMPLE_RATE * 300,
    }
}

fn process_const(eng: &mut LooperEngine, val: f64, n: usize, out: &mut Vec<f64>) {
    let mut rem = n;
    let in_buf = [val; 512];
    let mut out_buf = [0.0f64; 512];
    while rem > 0 {
        let take = rem.min(512);
        eng.process(&in_buf[..take], &mut out_buf[..take], 1.0);
        out.extend_from_slice(&out_buf[..take]);
        rem -= take;
    }
}

fn process_silent(eng: &mut LooperEngine, val: f64, n: usize) {
    let mut rem = n;
    let in_buf = [val; 512];
    let mut out_buf = [0.0f64; 512];
    while rem > 0 {
        let take = rem.min(512);
        eng.process(&in_buf[..take], &mut out_buf[..take], 1.0);
        rem -= take;
    }
}

fn send_act(h: &mut LooperHandle, a: LooperAction) {
    assert!(h.send(LooperCmd::Action(a)));
}

fn setup_state(state: InitState) -> (LooperEngine, LooperHandle, f64) {
    let (mut eng, mut h) = new_looper(cfg());
    match state {
        InitState::Empty => {}
        InitState::RecFirst => {
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T1, REC_FIRST_LEN);
        }
        InitState::RecTrack => {
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T1, LOOP_LEN);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 1_000);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T2, 2_000);
        }
        InitState::Overdub => {
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T1, LOOP_LEN);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 1_000);
            send_act(&mut h, LooperAction::Overdub);
            process_silent(&mut eng, DRY_T2, 2_000);
        }
        InitState::PlayingOne => {
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T1, LOOP_LEN);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 1_000);
        }
        InitState::PlayingMulti => {
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T1, LOOP_LEN);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 500);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T2, 4_000);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 500);
        }
        InitState::Stopped => {
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T1, LOOP_LEN);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 500);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T2, 4_000);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 500);
            send_act(&mut h, LooperAction::PlayStop);
            process_silent(&mut eng, DRY_CONT, 500);
        }
        InitState::Muted => {
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T1, LOOP_LEN);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 500);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T2, 4_000);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 500);
            send_act(&mut h, LooperAction::Mute);
            process_silent(&mut eng, DRY_CONT, 500);
        }
        InitState::UndoneTrack => {
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T1, LOOP_LEN);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 500);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T2, 4_000);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 500);
            send_act(&mut h, LooperAction::Undo);
            process_silent(&mut eng, DRY_CONT, 500);
        }
        InitState::UndoneOverdub => {
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T1, LOOP_LEN);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 500);
            send_act(&mut h, LooperAction::Overdub);
            process_silent(&mut eng, DRY_T2, 4_000);
            send_act(&mut h, LooperAction::Overdub);
            process_silent(&mut eng, DRY_CONT, 500);
            send_act(&mut h, LooperAction::Undo);
            process_silent(&mut eng, DRY_CONT, 500);
        }
        InitState::Merging => {
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T1, LOOP_LEN);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 500);
            send_act(&mut h, LooperAction::Overdub);
            process_silent(&mut eng, DRY_T2, LOOP_LEN);
            send_act(&mut h, LooperAction::Overdub);
            // 次の録音開始で pending_merges を積み、同一ブロックで閉じて Playing + Merging を作る
            h.send(LooperCmd::Action(LooperAction::Rec));
            h.send(LooperCmd::Action(LooperAction::Rec));
            process_silent(&mut eng, DRY_CONT, 256);
            assert!(!eng.pending_merges.is_empty(), "Merging 状態を作れなかった");
        }
        InitState::Fading => {
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T1, LOOP_LEN);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 500);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_T2, 4_000);
            send_act(&mut h, LooperAction::Rec);
            process_silent(&mut eng, DRY_CONT, 500);
            send_act(&mut h, LooperAction::ClearTrack);
            // 1 サンプルだけ進めてフェード途中を作る
            process_silent(&mut eng, DRY_CONT, 1);
            assert!(!eng.fading_frees.is_empty(), "Fading 状態を作れなかった");
        }
    }
    let mut tail = Vec::with_capacity(1);
    process_const(&mut eng, DRY_CONT, 1, &mut tail);
    (eng, h, tail[0])
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StateView {
    phase: LooperPhase,
    loop_len: usize,
    play_pos: usize,
    tracks: Vec<(usize, bool, bool, TrackState)>,
    can_undo: bool,
    can_redo: bool,
}

fn capture_view(eng: &LooperEngine, h: &mut LooperHandle) -> StateView {
    let snap = h.snapshot();
    StateView {
        phase: snap.phase,
        loop_len: eng.loop_len,
        play_pos: eng.play_pos,
        tracks: snap
            .tracks
            .iter()
            .map(|t| (t.number, t.muted, t.selected, t.state))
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
    if eng.used_chunks + eng.pending_trash.len() != live_chunks {
        record(
            "invariant_chunks",
            format!(
                "{ctx}: used_chunks={} + pending_trash={} != live_chunks={live_chunks}",
                eng.used_chunks,
                eng.pending_trash.len()
            ),
        );
    }
}

fn check_no_leak(
    eng: &mut LooperEngine,
    h: &mut LooperHandle,
    ctx: &str,
    record: &mut impl FnMut(&str, String),
) {
    let max_c = eng.cfg.max_chunks;
    send_act(h, LooperAction::ClearAll);
    process_silent(eng, 0.0, AFTER_SAMPLES);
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

/// `Empty` 状態での `short=Overdub|TrackRec1|TrackRec2` + `follow=Overdub` や、
/// `short=Rec` + `follow=Overdub`（`ReplaceShort` の Overdub 切替）の期待値。
/// 短押しをそのまま維持して `elapsed` 後に `Overdub` 相当へ切り替えた結果と一致する。
fn expected_retarget(state: InitState, short: Op, elapsed: usize) -> StateView {
    let (mut eng, mut h, _) = setup_state(state);
    send_act(&mut h, short.to_action().unwrap());
    process_silent(&mut eng, DRY_CONT, elapsed);
    // すでに録音中（RecFirst / RecTrack / Overdub）なら短押しで終わっている
    if matches!(
        state,
        InitState::RecFirst | InitState::RecTrack | InitState::Overdub
    ) {
        send_act(&mut h, LooperAction::Overdub);
    } else if !matches!(state, InitState::Empty) {
        // 2 本目の録音中をそのままオーバーダブへ変換したのと同じ状態
        if let ActiveRec::Track {
            slot,
            prev_selected_slot,
            prev_selected_id,
        } = eng.rec
        {
            eng.order.retain(|&s| s != slot);
            eng.tracks[slot as usize].is_layer = true;
            eng.tracks[slot as usize].id = 0;
            eng.tracks[slot as usize].number = 0;
            eng.selected_id = prev_selected_id;
            eng.active_layer_gain = 1.0;
            eng.rec = ActiveRec::Overdub {
                target_slot: prev_selected_slot,
                target_id: prev_selected_id,
                layer_slot: slot,
            };
            eng.dirty_events = true;
        }
    }
    process_silent(&mut eng, DRY_CONT, AFTER_SAMPLES);
    capture_view(&eng, &mut h)
}

/// `RecFirst` 中に短押しで録音終了し、続く操作が録音終了系だった場合の期待値（1 回目の位置で確定）。
fn expected_rec_first_keep_first_len(elapsed: usize, follow: Op) -> StateView {
    let (mut eng, mut h, _) = setup_state(InitState::RecFirst);
    send_act(&mut h, LooperAction::Rec);
    process_silent(&mut eng, DRY_CONT, elapsed);
    if let Some(a) = follow.to_action() {
        send_act(&mut h, a);
    }
    process_silent(&mut eng, DRY_CONT, AFTER_SAMPLES);
    capture_view(&eng, &mut h)
}

#[test]
fn looper_exhaustive_state_short_follow_matrix() {
    let mut by_kind: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut total_cases = 0usize;
    let mut record = |kind: &str, msg: String| {
        by_kind.entry(kind.to_string()).or_default().push(msg);
    };

    for state in ALL_STATES {
        for timing in ALL_TIMINGS {
            let elapsed = timing.elapsed();

            // 基準（短押しをせず elapsed サンプル進めてから follow だけを実行）
            let baselines: Vec<StateView> = ALL_OPS
                .iter()
                .map(|&follow| {
                    let (mut eng, mut h, _) = setup_state(state);
                    process_silent(&mut eng, DRY_CONT, elapsed);
                    if let Some(a) = follow.to_action() {
                        send_act(&mut h, a);
                    }
                    process_silent(&mut eng, DRY_CONT, AFTER_SAMPLES);
                    capture_view(&eng, &mut h)
                })
                .collect();

            for short in ALL_OPS {
                // `FinishRec`（ルーパーを抜ける）は live.rs で Action(FinishRec) として送られ、
                // 取り消し対象にならないため、この表では「取り消される短押し」から除外する。
                if short == Op::FinishRec {
                    continue;
                }
                for (fi, &follow) in ALL_OPS.iter().enumerate() {
                    let ctx =
                        format!("{state:?} / {timing:?} / short={short:?} / follow={follow:?}");
                    total_cases += 1;

                    let (mut eng, mut h, prev_sample) = setup_state(state);
                    let mut out = Vec::with_capacity(1 + elapsed + AFTER_SAMPLES);
                    out.push(prev_sample);

                    if let Some(sa) = short.to_action() {
                        assert!(h.send(LooperCmd::BeginShort {
                            token: 1,
                            action: sa
                        }));
                    }
                    process_const(&mut eng, DRY_CONT, elapsed, &mut out);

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
                    process_const(&mut eng, DRY_CONT, AFTER_SAMPLES, &mut out);

                    // 1. 段差検査
                    let step = max_step(&out);
                    if step >= STEP_LIMIT {
                        record("step", format!("{ctx}: step={step:.4}"));
                    }

                    // 2. 状態比較
                    let got = capture_view(&eng, &mut h);
                    let is_retarget = follow == Op::Overdub
                        && ((short == Op::Rec && state != InitState::Overdub)
                            || (state == InitState::Empty
                                && matches!(short, Op::Overdub | Op::TrackRec1 | Op::TrackRec2)));
                    let expected = if is_retarget {
                        // 短押しの録音開始を 2 回踏みの Overdub（空なら First 継続）へ継ぎ目なく付け替える仕様
                        expected_retarget(state, short, elapsed)
                    } else if state == InitState::RecFirst
                        && short != Op::None
                        && follow.is_non_rec_looper_op()
                        && !matches!(follow, Op::ClearTrack | Op::ClearAll)
                    {
                        // 最初の録音を終える短押しの後に録音終了系操作が続いたら、
                        // 1 回目に踏んだ位置（REC_FIRST_LEN + 1）で長さを確定する
                        expected_rec_first_keep_first_len(elapsed, follow)
                    } else {
                        baselines[fi].clone()
                    };
                    if got != expected {
                        record(
                            "state_mismatch",
                            format!("{ctx}\n  got     : {got:?}\n  expected: {expected:?}"),
                        );
                    }

                    // 3. 録音が終わるべき操作で終わっているか
                    if matches!(
                        state,
                        InitState::RecFirst | InitState::RecTrack | InitState::Overdub
                    ) && follow.finishes_recording()
                        && matches!(
                            got.phase,
                            LooperPhase::RecFirst | LooperPhase::RecTrack | LooperPhase::Overdub
                        )
                    {
                        record("rec_not_finished", format!("{ctx}: phase={:?}", got.phase));
                    }

                    // 4. 不変条件と領域漏れ
                    check_invariants(&eng, &ctx, &mut record);
                    check_no_leak(&mut eng, &mut h, &ctx, &mut record);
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
            for (g, cnt) in &groups {
                summary.push_str(&format!("  {g}: {cnt} 件\n"));
            }
            summary.push_str("  -- サンプル --\n");
            for item in items.iter().take(4) {
                summary.push_str("  ");
                summary.push_str(item);
                summary.push('\n');
            }
        }
        panic!("総当たりテスト失敗: {total_fail} 件 / {total_cases} ケース{summary}");
    }
}
