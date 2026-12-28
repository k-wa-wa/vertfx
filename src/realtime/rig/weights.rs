//! 2 コア分割の境界を決める機材の重み（土台の表と、実行中の実測による上書き）。
//!
//! 重みは「48 kHz・32 フレーム処理時の実時間に対する負荷率（%）」を目安にする。
//!
//! ## 土台の表
//! - 全エフェクト・全 NAM 種別・IR の重みを列挙する。仮の既定値（かつての 20）は置かない。
//! - `measured` が `false` のエントリは Raspberry Pi 5 で未測定の暫定値である。
//!   開発機（x86_64）で測った値を実測値として書き込まない。
//!
//! ## 実行中の実測による上書き
//! - 音声スレッドは ON で定常処理しているブロック（作成・差し替え直後、バイパス遷移中、
//!   極端に短い端数、無音・ノイズフロア未満、バッファサイズ不一致を除く）の処理時間比率を、
//!   ロック・ヒープ確保・I/O なしで 1% 刻みヒストグラム（`LoadStats`）に記録する。
//! - 制御スレッドは定期的にビンを吸い上げ、`MIN_SAMPLES` ブロックが集まるたびにその区間の
//!   **p99.5（99.5 パーセンタイル、`HEAVY_PERMILLE`）** を計算し、上位 `CONFIRM_WINDOWS` 番目（`TopN::confirmed`）を確定値として使う。
//!   1 回だけの一時的な乱れ（区間の境目をまたいで 2 区間を汚す場合を含む）や散発的な乱れでは確定値が跳ね上がらない。
//! - 重い側と軽い側を分けて扱う理由:
//!   - 回路ソルバーは無音やハム（-50 dBFS 程度）・小信号で反復が減って軽くなる。
//!   - 表より重い負荷（確定 p99.5 > `base`）は `CONFIRM_WINDOWS` 区間以上で現れた時点で表を上書きする。
//!   - 表より軽い値へ下げるのは、明らかな演奏音量（`PLAYING_SIGNAL_PEAK` 以上）のブロックが
//!     `PLAYING_MIN_SAMPLES`（32 フレームで約 20 秒）以上溜まった後に限り、演奏音量の確定 p99.5 と
//!     全入力の確定 p99.5 の大きい方を採用する。
//!   - これにより、起動直後や曲間のハムで軽く見積もるのを防ぎつつ、表が過大な機材や軽い NAM ファイルの
//!     実測値も反映して 2 コアの釣り合いを保てる。
//! - バッファサイズごとに保持する理由:
//!   - 土台の表は 32 フレームに対する負荷率であり、バッファサイズが変わると負荷率の基準が変わるためである。
//!   - 機器の抜き差しや別サイズへの切り替えを挟んでも、元のバッファサイズに戻れば覚えた値を引き継げる。
//! - p99.5 を使う理由:
//!   - 平均は無音・弱打区間（ソルバー反復が少なく軽い）に引っ張られて軽く見積もってしまう。
//!   - p95 は NAM の重いブロックを見落とす。NAM は 4096 フレーム（`MAX_BLOCK` × 8）ごとに全層の履歴を
//!     まとめて先頭へ写すため、32 フレームでは 128 回に 1 回（0.8%）だけ処理時間が 2 倍近くになる。
//!     約 85 ms ごとに必ず来るので、締め切りに間に合うかはこの重いブロックで決まる。
//!   - 最大は 1 回だけの割り込み等で跳ね上がり、本来のコア配分を壊す。
//! - 書き込まれた重みは、`Pipeline::reconsider()` が ON / OFF・配線・パッチの切り替えで再評価するときだけ
//!   境界の計算に使われる。計測値の変化だけでは演奏中に境界を動かさない。

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use vertfx_dsp::nam::NamProfile;

/// ヒストグラムのビン数（0%〜200% を 1% 刻み。200% 超は最後のビンにまとめる）
pub const LOAD_BINS: usize = 201;
/// 機材の「重いとき」として扱うパーミル（995 = p99.5）。`measure-weights` の推奨値にも同じ値を使う。
pub const HEAVY_PERMILLE: u64 = 995;
/// 1 区間の p99.5 を計算するまでに必要な最小サンプル数（ブロック数）。
/// 32 フレームで約 1.4 秒、128 フレームで約 5.5 秒。上位 0.5% が 11 件になるため、
/// 数回の突発的な遅れでは区間の値が大きく外れない。
pub const MIN_SAMPLES: u64 = 2048;
/// 確定値として採用するまでに必要な区間数（完了した区間 p99.5 の上位 N 番目を使う）。
/// 区間の境目をまたぐ 1 回の乱れ（最大 2 区間を汚す）や離れた散発的な乱れで固定されるのを防ぐ。
pub const CONFIRM_WINDOWS: usize = 5;
/// 部品を作った直後・DSP 差し替え直後に記録から除外するブロック数
pub const WARMUP_BLOCKS: u16 = 8;
/// 端数ブロックの固定オーバーヘッドで過大計測しないための最小フレーム数
pub const MIN_MEASURE_FRAMES: usize = 16;
/// 無音・ノイズフロアで回路ソルバーが軽くなったブロックを除外する入力ピークのしきい値（-60 dBFS）
pub const MIN_SIGNAL_PEAK: f64 = 1e-3;
/// 明らかな演奏音量として扱う入力ピークのしきい値（約 -34 dBFS）。
/// ハム（約 -50 dBFS）や微弱ノイズと分け、表の値より下げる判断に使う。
pub const PLAYING_SIGNAL_PEAK: f64 = 0.02;
/// 表の値より軽い実測値を採用するために必要な、明らかな演奏音量の最小サンプル数。
/// 32 フレームで約 20 秒、128 フレームで約 80 秒。
pub const PLAYING_MIN_SAMPLES: u64 = 30_000;

/// 土台の表の 1 エントリ
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GearWeight {
    /// 48 kHz・32 フレームに対する負荷率（%）の整数目安（1 以上）
    pub weight: usize,
    /// Raspberry Pi 5 実機で計測済みの値かどうか
    pub measured: bool,
    /// 出どころや未測定の注記
    pub note: &'static str,
}

const fn measured(weight: usize, note: &'static str) -> GearWeight {
    GearWeight {
        weight,
        measured: true,
        note,
    }
}

/// 機材を足した直後、Pi で測るまでの間だけ使う
#[allow(dead_code)]
const fn unmeasured(weight: usize, note: &'static str) -> GearWeight {
    GearWeight {
        weight,
        measured: false,
        note,
    }
}

/// 表の値の出どころ。32 フレーム・riff1・コア 2 固定で、既定と重い側の p99.5 の大きい方を切り上げた。
const MEASURED_NOTE: &str = "Pi 5 実測（measure-weights、2026-12-28）";

/// 固定エフェクト（`input` / `output` / `switcher` / `looper`・`nam:*`・`ir:*` を除く全製品）の重み表。
/// 新しい機材を足したら必ずここに追加する（テストで `gear.toml` と照合する）。
pub const EFFECT_WEIGHTS: &[(&str, GearWeight)] = &[
    ("bd2", measured(39, MEASURED_NOTE)),
    ("ts808", measured(11, MEASURED_NOTE)),
    ("janray", measured(10, MEASURED_NOTE)),
    ("acbooster", measured(11, MEASURED_NOTE)),
    ("rcbooster", measured(10, MEASURED_NOTE)),
    ("bbpreamp", measured(13, MEASURED_NOTE)),
    ("stella", measured(36, MEASURED_NOTE)),
    ("monica", measured(11, MEASURED_NOTE)),
    ("zendrive", measured(22, MEASURED_NOTE)),
    ("dumbloid", measured(33, MEASURED_NOTE)),
    ("octavia", measured(37, MEASURED_NOTE)),
    ("bigmuff", measured(42, MEASURED_NOTE)),
    ("dm2", measured(7, MEASURED_NOTE)),
    ("reverb", measured(2, MEASURED_NOTE)),
    ("spring", measured(7, MEASURED_NOTE)),
    ("delay", measured(1, MEASURED_NOTE)),
];

/// NAM モデル種別（アーキテクチャと規模）ごとの代表重み。
/// 個別ファイルの実測値が溜まった後は、そのファイル固有の値で上書きされる。
pub const fn nam_profile_weight(profile: NamProfile) -> GearWeight {
    match profile {
        NamProfile::WaveNetSmall => measured(6, "Pi 5 実測（A1 Feather 相当の構造、2026-12-28）"),
        NamProfile::WaveNetLite => measured(12, "Pi 5 実測（A1 Lite 相当の構造、2026-12-28）"),
        NamProfile::WaveNetA2 => measured(
            17,
            "Pi 5 実測（fender-deluxe-reverb・virtues-signe、2026-12-28）",
        ),
        NamProfile::WaveNetStandard => measured(22, "Pi 5 実測（A1 Standard、2026-12-28）"),
        NamProfile::LstmSmall => measured(8, "Pi 5 実測（1 層 24 ユニット、2026-12-28）"),
        NamProfile::LstmStandard => measured(15, "Pi 5 実測（1 層 40 ユニット、2026-12-28）"),
    }
}

/// IR 畳み込み（`ir:*`）の重み
pub const IR_WEIGHT: GearWeight = measured(4, MEASURED_NOTE);

/// 固定エフェクトまたは `ir:*` の土台の重みを返す。表に無い製品は `None` を返す。
pub fn base_weight_entry(kind: &str) -> Option<GearWeight> {
    if kind.starts_with("ir:") {
        return Some(IR_WEIGHT);
    }
    EFFECT_WEIGHTS
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, entry)| *entry)
}

/// 固定エフェクトまたは `ir:*` の土台の重み値（%）を返す。表に無い製品は `None`。
pub fn base_weight(kind: &str) -> Option<usize> {
    base_weight_entry(kind).map(|e| e.weight)
}

/// NAM パックの 1 バリアントをファイル単位で識別するキー（他パックや別バリアントと衝突しない）。
pub fn nam_pack_weight_key(pack_id: &str, variant_file: &str) -> String {
    format!("nampack:{pack_id}:{variant_file}")
}

/// 負荷率（0.0〜、1.0 = 実時間の 100%）をヒストグラムのビン番号へ変換する。
/// 非有限値は記録しない。0 より大きい値は切り上げて最低 1% として扱う。
fn load_to_bin(load: f64) -> Option<usize> {
    if !load.is_finite() || load < 0.0 {
        return None;
    }
    let pct = (load * 100.0).ceil();
    Some((pct as usize).min(LOAD_BINS - 1))
}

/// 音声スレッドと制御スレッドの間で共有する、1 機材（NAM は 1 ファイル）分の実測器。
/// 音声スレッドは `record` と `weight` だけをロック・ヒープ・I/O なしで呼ぶ。
pub struct LoadStats {
    bins: [AtomicU32; LOAD_BINS],
    playing_bins: [AtomicU32; LOAD_BINS],
    weight: AtomicUsize,
    /// 計測対象のブロック長（フレーム数）。0 のときはサイズ制限なし。
    expected_block: AtomicUsize,
}

impl LoadStats {
    pub fn new(base_weight: usize) -> Self {
        Self::with_block(base_weight, 0)
    }

    pub fn with_block(base_weight: usize, block_size: usize) -> Self {
        Self {
            bins: std::array::from_fn(|_| AtomicU32::new(0)),
            playing_bins: std::array::from_fn(|_| AtomicU32::new(0)),
            weight: AtomicUsize::new(base_weight.max(1)),
            expected_block: AtomicUsize::new(block_size),
        }
    }

    /// 音声スレッドから 1 ブロック分の負荷率を記録する（ロック・ヒープ・I/O なし）
    pub fn record(&self, load: f64, frames: usize, input_peak: f64) {
        if !input_peak.is_finite() || input_peak < MIN_SIGNAL_PEAK {
            return;
        }
        let expected = self.expected_block.load(Ordering::Relaxed);
        if expected > 0 && frames != expected {
            return;
        }
        if let Some(bin) = load_to_bin(load) {
            self.bins[bin].fetch_add(1, Ordering::Relaxed);
            if input_peak >= PLAYING_SIGNAL_PEAK {
                self.playing_bins[bin].fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// 現在の重み（確定するまでは表の値、確定後は `CONFIRM_WINDOWS` 区間以上で確認された区間 p99.5）
    pub fn weight(&self) -> usize {
        self.weight.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub fn set_weight_for_test(&self, weight: usize) {
        self.weight.store(weight.max(1), Ordering::Relaxed);
    }

    fn reset(&self, weight: usize, block_size: usize) {
        for slot in &self.bins {
            slot.store(0, Ordering::Relaxed);
        }
        for slot in &self.playing_bins {
            slot.store(0, Ordering::Relaxed);
        }
        self.weight.store(weight.max(1), Ordering::Relaxed);
        self.expected_block.store(block_size, Ordering::Relaxed);
    }

    fn drain_pair(
        &self,
        dst: &mut [u64; LOAD_BINS],
        play_dst: &mut [u64; LOAD_BINS],
    ) -> (u64, u64) {
        let mut added = 0u64;
        let mut play_added = 0u64;
        for (slot, acc) in self.bins.iter().zip(dst.iter_mut()) {
            let n = slot.swap(0, Ordering::Relaxed) as u64;
            if n > 0 {
                *acc += n;
                added += n;
            }
        }
        for (slot, acc) in self.playing_bins.iter().zip(play_dst.iter_mut()) {
            let n = slot.swap(0, Ordering::Relaxed) as u64;
            if n > 0 {
                *acc += n;
                play_added += n;
            }
        }
        (added, play_added)
    }
}

/// ヒストグラムからパーミル（例: `p = 995` なら p99.5）を計算する。
pub fn permille_from_hist(hist: &[u64; LOAD_BINS], total: u64, p: u64) -> usize {
    if total == 0 {
        return 1;
    }
    let target = (total.saturating_mul(p)).div_ceil(1000).max(1);
    let mut cum = 0u64;
    for (bin, &count) in hist.iter().enumerate() {
        cum += count;
        if cum >= target {
            return bin.max(1);
        }
    }
    LOAD_BINS - 1
}

/// 完了した区間 p99.5 の上位 `CONFIRM_WINDOWS` 値を降順で保持し、最下位を確定値とする。
/// 区間の境目をまたぐ 1 回の乱れやまれな散発的スパイクでは確定値が跳ね上がらない。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct TopN {
    values: [Option<usize>; CONFIRM_WINDOWS],
}

impl TopN {
    fn push(&mut self, value: usize) {
        let mut v = value;
        for slot in &mut self.values {
            match *slot {
                None => {
                    *slot = Some(v);
                    return;
                }
                Some(cur) if v > cur => {
                    *slot = Some(v);
                    v = cur;
                }
                _ => {}
            }
        }
    }

    fn confirmed(&self) -> Option<usize> {
        self.values[CONFIRM_WINDOWS - 1]
    }
}

struct WindowTracker {
    hist: [u64; LOAD_BINS],
    window_samples: u64,
    total: u64,
    top: TopN,
}

impl WindowTracker {
    fn new() -> Self {
        Self {
            hist: [0; LOAD_BINS],
            window_samples: 0,
            total: 0,
            top: TopN::default(),
        }
    }

    fn add_and_check(&mut self, added: u64) -> bool {
        if added == 0 {
            return false;
        }
        self.window_samples += added;
        self.total += added;
        if self.window_samples >= MIN_SAMPLES {
            let window_heavy = permille_from_hist(&self.hist, self.window_samples, HEAVY_PERMILLE);
            self.hist = [0; LOAD_BINS];
            self.window_samples = 0;
            self.top.push(window_heavy);
            return true;
        }
        false
    }
}

struct EntryState {
    all: WindowTracker,
    playing: WindowTracker,
    effective: usize,
    overridden: bool,
}

impl EntryState {
    fn new(base: usize) -> Self {
        Self {
            all: WindowTracker::new(),
            playing: WindowTracker::new(),
            effective: base,
            overridden: false,
        }
    }
}

struct WeightBookEntry {
    stats: Arc<LoadStats>,
    base: usize,
    active: EntryState,
    /// 別のバッファサイズで測った状態（機器の抜き差しやサイズ変更から戻ったときに引き継ぐ）
    saved: HashMap<usize, EntryState>,
}

impl WeightBookEntry {
    fn new(base: usize, block_size: usize) -> Self {
        let base = base.max(1);
        Self {
            stats: Arc::new(LoadStats::with_block(base, block_size)),
            base,
            active: EntryState::new(base),
            saved: HashMap::new(),
        }
    }

    fn switch_block_size(&mut self, old_block: usize, new_block: usize) {
        self.poll();
        let next = self
            .saved
            .remove(&new_block)
            .unwrap_or_else(|| EntryState::new(self.base));
        let prev = std::mem::replace(&mut self.active, next);
        if prev.all.total > 0 || prev.playing.total > 0 {
            self.saved.insert(old_block, prev);
        }
        self.stats.reset(self.active.effective, new_block);
    }

    fn poll(&mut self) {
        let (added, play_added) = self
            .stats
            .drain_pair(&mut self.active.all.hist, &mut self.active.playing.hist);
        let all_updated = self.active.all.add_and_check(added);
        let play_updated = self.active.playing.add_and_check(play_added);
        if !all_updated && !play_updated {
            return;
        }
        // 表より下げるのは、明らかな演奏音量のサンプルが PLAYING_MIN_SAMPLES 以上溜まった後だけ。
        let lowered_allowed = self.active.playing.total >= PLAYING_MIN_SAMPLES;
        let (next, overridden) = match (
            lowered_allowed,
            self.active.playing.top.confirmed(),
            self.active.all.top.confirmed(),
        ) {
            (true, Some(play), Some(all)) => (play.max(all), true),
            (true, Some(play), None) => (play, true),
            (false, _, Some(all)) if all > self.base => (all, true),
            _ => (self.base, false),
        };
        self.active.overridden = overridden;
        if next != self.active.effective {
            self.active.effective = next;
            self.stats.weight.store(next, Ordering::Relaxed);
        }
    }
}

/// 制御スレッドでプロセス中だけ保持する、機材（NAM はファイル）ごとの重み帳。
/// ファイルには保存しない。起動直後は表の値を使い、`CONFIRM_WINDOWS` 区間以上で確定した p99.5 で上書きする。
#[derive(Default)]
pub struct WeightBook {
    entries: HashMap<String, WeightBookEntry>,
    block_size: usize,
}

impl WeightBook {
    /// 現在のバッファサイズ（フレーム数）を設定する。
    /// 異なる値に変わったときは元のサイズの状態を退避し、切り替え先のサイズの状態（無ければ表の値）を戻す。
    pub fn set_block_size(&mut self, block: usize) {
        if self.block_size == block {
            return;
        }
        let old = std::mem::replace(&mut self.block_size, block);
        for entry in self.entries.values_mut() {
            entry.switch_block_size(old, block);
        }
    }

    /// 指定キーの実測器を返す。既存のキーなら同じ `Arc<LoadStats>` を返し、覚えた値を引き継ぐ。
    pub fn stats_for(&mut self, key: &str, base_weight: usize) -> Arc<LoadStats> {
        let block = self.block_size;
        let entry = self
            .entries
            .entry(key.to_string())
            .or_insert_with(|| WeightBookEntry::new(base_weight, block));
        entry.stats.clone()
    }

    /// 音声スレッドから溜まったヒストグラムを吸い上げ、閾値以上のキーの重みを更新する。
    pub fn poll(&mut self) {
        for entry in self.entries.values_mut() {
            entry.poll();
        }
    }

    /// 指定キーの現在の重みと、実測で上書き済みかどうか・サンプル数を返す。
    pub fn status(&self, key: &str) -> Option<WeightStatus> {
        self.entries.get(key).map(|e| WeightStatus {
            base: e.base,
            effective: e.active.effective,
            samples: e.active.all.total,
            playing_samples: e.active.playing.total,
            confirmed: e.active.all.top.confirmed(),
            overridden: e.active.overridden,
        })
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct WeightStatus {
    pub base: usize,
    pub effective: usize,
    pub samples: u64,
    pub playing_samples: u64,
    pub confirmed: Option<usize>,
    pub overridden: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_kind_returns_none_instead_of_default() {
        assert_eq!(base_weight("does-not-exist"), None);
        assert_eq!(base_weight(""), None);
        assert_eq!(base_weight("nam:missing"), None);
        assert_eq!(base_weight("nampack:missing"), None);
    }

    #[test]
    fn all_weights_are_positive_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for &(k, entry) in EFFECT_WEIGHTS {
            assert!(seen.insert(k), "重み表に重複がある: {k}");
            assert!(entry.weight >= 1, "{k} の重みが 0");
        }
        const { assert!(IR_WEIGHT.weight >= 1) };
        for &profile in NamProfile::ALL {
            assert!(
                nam_profile_weight(profile).weight >= 1,
                "{} の重みが 0",
                profile.id()
            );
        }
    }

    #[test]
    fn heavy_value_ignores_isolated_spikes_and_requires_confirm_windows() {
        let mut book = WeightBook::default();
        let stats = book.stats_for("bd2", 30);

        // 十分な量が溜まるまでは表の値を維持する
        for _ in 0..MIN_SAMPLES - 1 {
            stats.record(0.40, 32, 0.2);
        }
        book.poll();
        assert_eq!(stats.weight(), 30);
        assert!(!book.status("bd2").unwrap().overridden);
        assert_eq!(book.status("bd2").unwrap().confirmed, None);

        // 1 区間目が終わっても、1 回だけの割り込みスパイク（180%）では外れず、まだ確定もしない
        stats.record(1.80, 32, 0.2);
        book.poll();
        let st1 = book.status("bd2").unwrap();
        assert!(!st1.overridden, "1 区間だけでは確定しない");
        assert_eq!(st1.confirmed, None);
        assert_eq!(stats.weight(), 30);

        // CONFIRM_WINDOWS - 1 区間までは未確定のまま
        for _ in 0..(CONFIRM_WINDOWS - 2) {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.40, 32, 0.2);
            }
            book.poll();
            assert!(!book.status("bd2").unwrap().overridden);
            assert_eq!(stats.weight(), 30);
        }

        // CONFIRM_WINDOWS 区間目で確定・上書きされる
        for _ in 0..MIN_SAMPLES {
            stats.record(0.40, 32, 0.2);
        }
        book.poll();
        let st = book.status("bd2").unwrap();
        assert!(st.overridden);
        assert_eq!(st.confirmed, Some(40));
        assert_eq!(st.effective, 40, "1 回のスパイクで跳ねない");
        assert_eq!(stats.weight(), 40);

        // 通常の演奏で重い側（52%）が 10% 分ある区間が続けば、平均ではなく重い側を採る
        for _ in 0..CONFIRM_WINDOWS {
            for _ in 0..MIN_SAMPLES * 9 / 10 {
                stats.record(0.30, 32, 0.2);
            }
            for _ in 0..MIN_SAMPLES / 10 + 1 {
                stats.record(0.52, 32, 0.2);
            }
            book.poll();
        }
        assert!(stats.weight() >= 50, "重い側を反映する: {}", stats.weight());
    }

    #[test]
    fn periodic_nam_rewind_blocks_are_reflected() {
        // NAM の履歴の巻き戻し: 32 フレームでは 128 回に 1 回だけ重い。この重い側を重みにする
        let mut book = WeightBook::default();
        let stats = book.stats_for("nam", 17);
        for i in 0..MIN_SAMPLES * (CONFIRM_WINDOWS as u64 + 1) {
            stats.record(if i % 128 == 0 { 0.30 } else { 0.16 }, 32, 0.2);
            if i % 150 == 0 {
                book.poll();
            }
        }
        book.poll();
        assert_eq!(stats.weight(), 30);
    }

    #[test]
    fn boundary_straddling_and_distant_glitches_do_not_latch_weight() {
        let mut book = WeightBook::default();
        let stats = book.stats_for("bd2", 20);

        // 普段 25% を流して確定させる（150 ブロックごとの吸い上げを再現）
        let poll_step = 150u64;
        for _ in 0..(MIN_SAMPLES / poll_step + 1) * CONFIRM_WINDOWS as u64 {
            for _ in 0..poll_step {
                stats.record(0.25, 32, 0.2);
            }
            book.poll();
        }
        assert_eq!(stats.weight(), 25);

        // 1. 区間の境目をまたぐ連続 32 ブロックの乱れ（90%）でも跳ね上がらない
        let remaining = MIN_SAMPLES - book.entries["bd2"].active.all.window_samples;
        for _ in 0..remaining.saturating_sub(16) {
            stats.record(0.25, 32, 0.2);
        }
        for _ in 0..32 {
            stats.record(0.90, 32, 0.2);
        }
        book.poll();
        for _ in 0..MIN_SAMPLES {
            stats.record(0.25, 32, 0.2);
        }
        book.poll();
        assert_eq!(stats.weight(), 25, "境目をまたぐ 1 回の乱れで固定されない");

        // 2. 2 区間をまるごと汚す大きな乱れ（90%）が 2 回離れて起きても跳ね上がらない
        for _ in 0..MIN_SAMPLES {
            stats.record(0.90, 32, 0.2);
        }
        book.poll();
        for _ in 0..20 {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.25, 32, 0.2);
            }
            book.poll();
        }
        for _ in 0..MIN_SAMPLES {
            stats.record(0.90, 32, 0.2);
        }
        book.poll();
        assert_eq!(
            stats.weight(),
            25,
            "離れた 2 回の乱れでも 90% に固定されない"
        );
        assert_eq!(book.status("bd2").unwrap().confirmed, Some(25));

        // 3. 本当に重い負荷（75%）が CONFIRM_WINDOWS 区間続いたときは 90% ではなく 75% を採用する
        for _ in 0..CONFIRM_WINDOWS {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.75, 32, 0.2);
            }
            book.poll();
        }
        assert_eq!(stats.weight(), 75);
    }

    #[test]
    fn silence_and_hum_never_lower_base_or_learned_weight() {
        let mut book = WeightBook::default();
        let stats = book.stats_for("stella", 20);

        // 起動直後に完全な無音が長く続いても記録されず、表の値を維持する
        for _ in 0..2000 {
            stats.record(0.05, 32, 0.0);
        }
        book.poll();
        assert_eq!(book.status("stella").unwrap().samples, 0);
        assert_eq!(stats.weight(), 20);

        // 起動直後にしきい値を超えるハム（-50 dBFS ≒ 0.003）が長く続いても表の値より下げない
        for _ in 0..20 {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.06, 32, 0.003);
            }
            book.poll();
        }
        assert_eq!(stats.weight(), 20);
        assert!(!book.status("stella").unwrap().overridden);

        // 演奏中の重い値（48%）を CONFIRM_WINDOWS 区間流して覚える
        for _ in 0..CONFIRM_WINDOWS {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.48, 32, 0.2);
            }
            book.poll();
        }
        assert_eq!(stats.weight(), 48);
        assert!(book.status("stella").unwrap().overridden);

        // 曲間の無音が長く続いても覚えた値が下がらない
        for _ in 0..20 {
            for _ in 0..5000 {
                stats.record(0.05, 32, MIN_SIGNAL_PEAK * 0.5);
            }
            book.poll();
        }
        assert_eq!(stats.weight(), 48);

        // 演奏後にしきい値を超えるハム（0.003）が長く続いても覚えた値が下がらない
        for _ in 0..100 {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.06, 32, 0.003);
            }
            book.poll();
        }
        assert_eq!(stats.weight(), 48);
    }

    #[test]
    fn block_size_switch_keeps_learned_weights_per_size() {
        let mut book = WeightBook::default();
        book.set_block_size(128);
        let stats = book.stats_for("bd2", 30);

        // 異なるフレーム数は記録しない
        for _ in 0..MIN_SAMPLES * CONFIRM_WINDOWS as u64 {
            stats.record(0.40, 32, 0.2);
        }
        book.poll();
        assert_eq!(book.status("bd2").unwrap().samples, 0);

        // 一致するフレーム数（128）を CONFIRM_WINDOWS 区間記録して上書きする
        for _ in 0..CONFIRM_WINDOWS {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.45, 128, 0.2);
            }
            book.poll();
        }
        assert_eq!(stats.weight(), 45);
        assert!(book.status("bd2").unwrap().overridden);

        // 同じ 128 の再設定なら維持する
        book.set_block_size(128);
        assert_eq!(stats.weight(), 45);

        // 32 に変わったら 32 側は未計測なので表の値（30）になる
        book.set_block_size(32);
        assert_eq!(stats.weight(), 30);
        assert!(!book.status("bd2").unwrap().overridden);
        assert_eq!(book.status("bd2").unwrap().confirmed, None);
        assert_eq!(book.status("bd2").unwrap().samples, 0);

        // 128 に戻ったら以前の 128 の実測値（45）が復活する
        book.set_block_size(128);
        let restored = book.status("bd2").unwrap();
        assert_eq!(stats.weight(), 45);
        assert!(restored.overridden);
        assert_eq!(restored.confirmed, Some(45));
        assert_eq!(restored.samples, MIN_SAMPLES * CONFIRM_WINDOWS as u64);

        // 機器なし（0）を挟んで 128 に戻っても保持される
        book.set_block_size(0);
        assert_eq!(stats.weight(), 30);
        book.set_block_size(128);
        assert_eq!(stats.weight(), 45);
        assert!(book.status("bd2").unwrap().overridden);
    }

    #[test]
    fn sustained_higher_load_updates_only_after_confirm_windows_and_never_drops() {
        let mut book = WeightBook::default();
        let stats = book.stats_for("stella", 20);

        for _ in 0..CONFIRM_WINDOWS {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.30, 32, 0.2);
            }
            book.poll();
        }
        assert_eq!(stats.weight(), 30);

        // CONFIRM_WINDOWS - 1 区間だけ重くても上がらない
        for _ in 0..(CONFIRM_WINDOWS - 1) {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.75, 32, 0.2);
            }
            book.poll();
            assert_eq!(stats.weight(), 30);
        }

        // CONFIRM_WINDOWS 区間目で上書きし、その後軽い区間が続いても下がらない
        for _ in 0..MIN_SAMPLES {
            stats.record(0.75, 32, 0.2);
        }
        book.poll();
        assert_eq!(stats.weight(), 75);

        for _ in 0..20 {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.25, 32, 0.2);
            }
            book.poll();
        }
        assert_eq!(stats.weight(), 75);
    }

    #[test]
    fn lighter_measured_weight_overrides_base_only_after_enough_playing() {
        let mut book = WeightBook::default();
        let stats = book.stats_for("stella", 80);

        // 演奏音量でも PLAYING_MIN_SAMPLES に届くまでは表の値（80）を維持する
        let batch = MIN_SAMPLES;
        let mut sent = 0u64;
        while sent + batch < PLAYING_MIN_SAMPLES {
            for _ in 0..batch {
                stats.record(0.30, 32, 0.2);
            }
            book.poll();
            sent += batch;
            assert_eq!(stats.weight(), 80);
            assert!(!book.status("stella").unwrap().overridden);
        }

        // 途中で 2 区間分の乱れ（90%）が混ざっても妨げない
        for _ in 0..2 {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.90, 32, 0.2);
            }
            book.poll();
            sent += MIN_SAMPLES;
        }

        // 十分な演奏量が溜まったら表（80）より軽い実測値（30）で上書きする
        while sent < PLAYING_MIN_SAMPLES + MIN_SAMPLES {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.30, 32, 0.2);
            }
            book.poll();
            sent += MIN_SAMPLES;
        }
        let st = book.status("stella").unwrap();
        assert!(st.overridden);
        assert_eq!(st.effective, 30);
        assert_eq!(stats.weight(), 30);

        // その後でハム（0.003）が長く続いても 30 から下がらない
        for _ in 0..100 {
            for _ in 0..MIN_SAMPLES {
                stats.record(0.06, 32, 0.003);
            }
            book.poll();
        }
        assert_eq!(stats.weight(), 30);
    }

    #[test]
    fn ignores_non_finite_and_caps_over_200_percent() {
        let mut book = WeightBook::default();
        let stats = book.stats_for("delay", 2);
        stats.record(f64::NAN, 32, 0.2);
        stats.record(f64::INFINITY, 32, 0.2);
        stats.record(-0.5, 32, 0.2);
        stats.record(0.5, 32, f64::NAN);
        book.poll();
        assert_eq!(book.status("delay").unwrap().samples, 0);

        for _ in 0..CONFIRM_WINDOWS {
            for _ in 0..MIN_SAMPLES {
                stats.record(5.0, 32, 0.2);
            }
            book.poll();
        }
        assert_eq!(stats.weight(), LOAD_BINS - 1);
    }

    #[test]
    fn weight_keys_separate_different_nam_pack_variants() {
        let a = nam_pack_weight_key("pack1", "0000.nam");
        let b = nam_pack_weight_key("pack1", "0001.nam");
        let c = nam_pack_weight_key("pack2", "0000.nam");
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_ne!(b, c);
    }
}
