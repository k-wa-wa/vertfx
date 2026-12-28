//! 録音・オーバーダブ・短押し取り消し・置換・操作実行の処理。

use super::*;

impl LooperEngine {
    /// 次のループの頭で、待ち中のミュート切替と新トラック録音を同時に発火させる
    pub(super) fn on_loop_boundary(&mut self) {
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

    /// 最初の録音終了直後のポストロール捕捉を 1 サンプル進める
    pub(super) fn step_first_tail_capture(&mut self, dry: f64) {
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
    pub(super) fn feed_first_tail_from_rec_gap(&mut self, start: usize, end: usize) {
        for j in start..end {
            if self.first_tail_capture.is_none() {
                break;
            }
            let post = self.rec_gap_buf[j] as f64;
            self.step_first_tail_capture(post);
        }
    }

    pub(super) fn abort_empty_first_rec(&mut self, slot: u16) {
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
    pub(super) fn finish_recording_now(&mut self) -> (bool, bool, usize) {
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

    pub(super) fn finish_recording_snapshot(
        &mut self,
        is_short: bool,
    ) -> Option<RecFinishSnapshot> {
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

    /// 操作を実行し、短押しなら取り消し用の `(PendingShortKind, 録音終了スナップショット)` を返す
    pub(super) fn exec_action(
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
    pub(super) fn toggle_mute_slot(
        &mut self,
        slot: u16,
        is_short: bool,
    ) -> Option<PendingShortKind> {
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
    pub(super) fn move_selection(
        &mut self,
        forward: bool,
        is_short: bool,
    ) -> Option<PendingShortKind> {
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
    pub(super) fn finalize_first_overflow(
        &mut self,
        next_idx: usize,
        written: usize,
        max_len: bool,
    ) {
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

    pub(super) fn restore_rec_finish(&mut self, rf: RecFinishSnapshot, elapsed: usize) {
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
    pub(super) fn restore_track_or_overdub_gap(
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

    pub(super) fn start_rec_new(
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

    pub(super) fn start_rec_new_now(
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

    pub(super) fn start_overdub_selected(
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

    pub(super) fn start_overdub_on(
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
    pub(super) fn restore_playback_after_revert(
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
    pub(super) fn revert_short(&mut self, token: u64) {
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
    pub(super) fn revert_short_inner(&mut self, p: &PendingShort, keep_first_finish: bool) {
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
    pub(super) fn replace_short(&mut self, token: u64, action: LooperAction) {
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
}
