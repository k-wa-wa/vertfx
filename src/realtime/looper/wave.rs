//! 波形プレビュー（96 ビン）の更新・再スケーリング・再構築の処理。

use super::*;

impl LooperEngine {
    /// 録音・再生中の波形 1 サンプルをトラックの粗いピーク配列へ反映する
    #[inline]
    pub(super) fn update_wave_bin(&mut self, slot: u16, pos: usize, abs_val: f64) {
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
    pub(super) fn update_first_wave_bin(&mut self, slot: u16, pos: usize, abs_val: f64) {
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
    pub(super) fn rescale_first_wave(&mut self, slot: u16, old_win: usize, new_win: usize) {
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
    pub(super) fn stretch_first_wave_to_loop(
        &mut self,
        slot: u16,
        old_win: usize,
        loop_len: usize,
    ) {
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
    pub(super) fn schedule_wave_rebuild(&mut self, slot: u16) {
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
    pub(super) fn mark_wave_resend(&mut self, slot: u16) {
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
    pub(super) fn step_wave_rebuilds(&mut self, mut budget: usize) {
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
}
