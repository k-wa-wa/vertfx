//! チャンクプール・トラック領域・サンプル読み書き・先頭継ぎ目の処理。

use super::*;

impl LooperEngine {
    pub(super) fn map_idx(&self, track_slot: u16, chunk_no: usize) -> usize {
        track_slot as usize * self.max_loop_chunks + chunk_no
    }

    pub(super) fn flush_trash(&mut self) {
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

    pub(super) fn has_free_chunk(&self) -> bool {
        !self.chunk_free_rx.is_empty() || !self.local_free.is_empty()
    }

    pub(super) fn alloc_chunk(&mut self) -> Option<u16> {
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

    pub(super) fn free_chunk(&mut self, slot: u16) {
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

    pub(super) fn ensure_chunk(&mut self, track_slot: u16, chunk_no: usize) -> Option<u16> {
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
    pub(super) fn read_sample_at(&self, track_slot: u16, cno: usize, off: usize) -> f32 {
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

    pub(super) fn read_sample(&self, track_slot: u16, pos: usize) -> f32 {
        self.read_sample_at(track_slot, pos / CHUNK_SAMPLES, pos % CHUNK_SAMPLES)
    }

    pub(super) fn write_sample(&mut self, track_slot: u16, pos: usize, val: f32) -> bool {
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

    pub(super) fn add_sample(&mut self, track_slot: u16, pos: usize, val: f32) -> bool {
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

    pub(super) fn record_delta(&mut self, pos: usize, val: f32) {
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

    pub(super) fn clear_deltas(&mut self) {
        self.recent_head = 0;
        self.recent_count = 0;
    }

    /// 今回書き足した直近の差分だけを `1 -> 0` で絞り、前の周の音は一切削らない
    pub(super) fn fade_out_recent_deltas(&mut self, track_slot: u16, written: usize) -> usize {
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

    pub(super) fn restore_delta_fade(&mut self, track_slot: u16, f: usize) {
        for i in 0..f {
            let (pos, sub) = self.last_delta_fade[i];
            let _ = self.add_sample(track_slot, pos, sub);
        }
    }

    pub(super) fn snapshot_pre_roll(&mut self) {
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
    pub(super) fn finalize_first_seam(&mut self, cap: &FirstTailCapture) {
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

    pub(super) fn restore_first_seam(&mut self, slot: u16, id: u64, len: usize) {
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
    pub(super) fn next_free_track_number(&self) -> usize {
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
    pub(super) fn insert_order_sorted(&mut self, slot: u16) {
        let num = self.tracks[slot as usize].number;
        let at = self
            .order
            .iter()
            .position(|&s| self.tracks[s as usize].number > num)
            .unwrap_or(self.order.len());
        self.order.insert(at, slot);
    }

    pub(super) fn alloc_track_slot(&mut self, is_layer: bool, number: usize) -> Option<(u16, u64)> {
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

    pub(super) fn free_track_slot(&mut self, slot: u16) {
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
    pub(super) fn read_track_with_unmerged(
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

    pub(super) fn clear_rec_gap(&mut self) {
        self.rec_gap_active = false;
        self.rec_gap_written = 0;
        self.rec_gap_overflow = false;
    }

    pub(super) fn find_order_by_id(&self, id: u64) -> Option<usize> {
        if id == 0 {
            return None;
        }
        self.order
            .iter()
            .position(|&s| self.tracks[s as usize].id == id)
    }

    pub(super) fn find_slot_by_id(&self, id: u64) -> Option<u16> {
        self.find_order_by_id(id).map(|i| self.order[i])
    }

    pub(super) fn find_slot_by_number(&self, number: usize) -> Option<u16> {
        if number == 0 {
            return None;
        }
        self.order
            .iter()
            .copied()
            .find(|&s| self.tracks[s as usize].number == number)
    }

    pub(super) fn notify_memory_full(&mut self) {
        if !self.memory_full {
            self.memory_full = true;
            let _ = self.event_tx.push(LooperEvent::MemoryFull);
            self.dirty_events = true;
        }
    }

    /// `pending_rec` で使う予定のトラック番号（1 始まり）を返す
    pub(super) fn pending_rec_number(&self) -> Option<usize> {
        let p = self.pending_rec?;
        Some(p.number.unwrap_or_else(|| self.next_free_track_number()))
    }

    pub(super) fn active_rec_track_number(&self) -> Option<usize> {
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

}
