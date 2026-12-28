//! 取り消し（Undo/Redo）・フェード解放・トラック消去の処理。

use super::*;

impl LooperEngine {
    /// 消去フェードアウト後に解放する予約（現在の再生位置・ループ長・音量を独立に持つ）。
    /// 未統合の `pending_merges` 層も同じ音量・位置で一緒にフェードする
    pub(super) fn schedule_fade_free_at(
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
    pub(super) fn schedule_fade_free(&mut self, slot: u16) {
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
    pub(super) fn fade_or_free_undo_slot(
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
    pub(super) fn fade_out_undone_only_track(&mut self, prev_undo: &UndoSlot) {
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
    pub(super) fn restore_undone_only_fade(&mut self, prev_undo: &UndoSlot) {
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

    pub(super) fn cancel_fade_free(&mut self, slot: u16) {
        self.fading_frees.retain(|f| f.slot != slot);
    }

    /// 前の短押しが確定したので、退避していたソフト削除を本解放する
    pub(super) fn commit_pending_short(&mut self) {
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
    pub(super) fn commit_undo(&mut self) {
        let prev = std::mem::replace(&mut self.undo, UndoSlot::None);
        self.commit_undo_slot(prev);
    }

    pub(super) fn commit_undo_slot(&mut self, prev: UndoSlot) {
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

    /// 再生時に足すべきオーバーダブレイヤー（短押しで退避中の `prev_undo` も含む）
    pub(super) fn active_undo_layer(&self) -> (u16, u64, bool) {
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

    pub(super) fn toggle_undo(&mut self, is_short: bool) -> Option<PendingShortKind> {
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

    pub(super) fn clear_selected(&mut self, is_short: bool) -> Option<PendingShortKind> {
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

    pub(super) fn clear_all(&mut self, is_short: bool) -> Option<PendingShortKind> {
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

}
