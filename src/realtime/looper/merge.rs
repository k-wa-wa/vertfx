//! オーバーダブ層の漸進的合成（merge）の処理。

use super::*;

impl LooperEngine {
    /// オーバーダブレイヤーを 1 ブロックあたり一定量ずつマージするジョブを登録
    pub(super) fn enqueue_merge(&mut self, target_slot: u16, target_id: u64, layer_slot: u16) {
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
    pub(super) fn step_merges(&mut self, mut budget: usize) {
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

    /// `pos` が指定 `MergeJob` でまだ統合されていない側か（二重加算を避ける）
    pub(super) fn is_unmerged(&self, job: &MergeJob, pos: usize) -> bool {
        let cno = pos / CHUNK_SAMPLES;
        let off = pos % CHUNK_SAMPLES;
        cno > job.next_chunk || (cno == job.next_chunk && off >= job.next_offset)
    }

}
