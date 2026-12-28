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
