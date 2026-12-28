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
//! - 音声スレッドは ON で定常処理しているブロック（作成・差し替え直後とバイパス遷移・極端に短い端数を除く）の
//!   処理時間比率を、ロック・ヒープ確保・I/O なしで 1% 刻みヒストグラム（`LoadStats`）に記録する。
//! - 制御スレッドは定期的にビンを吸い上げて累積ヒストグラム（上限 `MAX_WINDOW` サンプル、超過時は全体を半減）へ
//!   統合し、`MIN_SAMPLES` ブロック以上溜まった時点で **p95（95 パーセンタイル）** を新しい重みとして書き込む。
//! - p95 を使う理由:
//!   - 平均は無音・弱打区間（ソルバー反復が少なく軽い）に引っ張られて軽く見積もってしまう。
//!   - 最大は 1 回だけの割り込み等で跳ね上がり、本来のコア配分を壊す。
//!   - p95 なら上位 5% の突発的スパイクを抑えつつ、演奏時の重い側の負荷を捉えられる。
//! - 書き込まれた重みは、`Pipeline::reconsider()` が ON / OFF・配線・パッチの切り替えで再評価するときだけ
//!   境界の計算に使われる。計測値の変化だけでは演奏中に境界を動かさない。

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use vertfx_dsp::nam::NamProfile;

/// ヒストグラムのビン数（0%〜200% を 1% 刻み。200% 超は最後のビンにまとめる）
pub const LOAD_BINS: usize = 201;
/// 表の値を実測で上書きするまでに必要な最小サンプル数（ブロック数）。
/// 32 フレームで約 0.17 秒、128 フレームで約 0.68 秒。上位 5% が 12〜13 件以上になるため、
/// 数回の突発的な遅れでは p95 が大きく外れない。
pub const MIN_SAMPLES: u64 = 256;
/// 累積ヒストグラムの最大サンプル数（超過時に全体を半減して新しい負荷傾向へ追従する）。
/// 32 フレームで約 40 秒分。
pub const MAX_WINDOW: u64 = 60_000;
/// 部品を作った直後・DSP 差し替え直後に記録から除外するブロック数
pub const WARMUP_BLOCKS: u16 = 8;
/// 端数ブロックの固定オーバーヘッドで過大計測しないための最小フレーム数
pub const MIN_MEASURE_FRAMES: usize = 16;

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

const fn unmeasured(weight: usize, note: &'static str) -> GearWeight {
    GearWeight {
        weight,
        measured: false,
        note,
    }
}

/// 固定エフェクト（`input` / `output` / `switcher` / `looper`・`nam:*`・`ir:*` を除く全製品）の重み表。
/// 新しい機材を足したら必ずここに追加する（テストで `gear.toml` と照合する）。
pub const EFFECT_WEIGHTS: &[(&str, GearWeight)] = &[
    (
        "bd2",
        measured(
            55,
            "Pi 5 演奏中 100ms 最大値: 中央値 45%・最大 52%（measure-weights での再計測前）",
        ),
    ),
    ("ts808", unmeasured(20, "未測定（旧既定値 20）")),
    ("janray", unmeasured(20, "未測定（旧既定値 20）")),
    ("acbooster", unmeasured(20, "未測定（旧既定値 20）")),
    ("rcbooster", unmeasured(20, "未測定（旧既定値 20）")),
    ("bbpreamp", unmeasured(20, "未測定（旧既定値 20）")),
    ("stella", unmeasured(80, "未測定（旧推定値 80）")),
    ("monica", unmeasured(20, "未測定（旧既定値 20）")),
    ("zendrive", unmeasured(35, "未測定（旧推定値 35）")),
    ("dumbloid", unmeasured(55, "未測定（旧推定値 55）")),
    ("octavia", unmeasured(20, "未測定（旧既定値 20）")),
    ("bigmuff", unmeasured(20, "未測定（旧既定値 20）")),
    ("dm2", unmeasured(20, "未測定（旧既定値 20）")),
    ("reverb", unmeasured(10, "未測定（旧推定値 10）")),
    ("spring", unmeasured(10, "未測定（旧推定値 10）")),
    ("delay", unmeasured(2, "未測定（旧推定値 2）")),
];

/// NAM モデル種別（アーキテクチャと規模）ごとの代表重み。
/// 個別ファイルの実測値が溜まった後は、そのファイル固有の値で上書きされる。
pub const fn nam_profile_weight(profile: NamProfile) -> GearWeight {
    match profile {
        NamProfile::WaveNetSmall => unmeasured(20, "未測定（仮: 小型 WaveNet）"),
        NamProfile::WaveNetLite => unmeasured(30, "未測定（仮: 軽量 WaveNet）"),
        NamProfile::WaveNetA2 => measured(
            42,
            "Pi 5 演奏中 100ms 最大値: JCM800 中央値 30%・最大 44%（measure-weights での再計測前）",
        ),
        NamProfile::WaveNetStandard => unmeasured(42, "未測定（仮: 標準 WaveNet）"),
        NamProfile::LstmSmall => unmeasured(15, "未測定（仮: 小型 LSTM）"),
        NamProfile::LstmStandard => unmeasured(35, "未測定（仮: 標準 LSTM）"),
    }
}

/// IR 畳み込み（`ir:*`）の重み
pub const IR_WEIGHT: GearWeight = unmeasured(5, "未測定（旧推定値 5）");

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
    weight: AtomicUsize,
}

impl LoadStats {
    pub fn new(base_weight: usize) -> Self {
        Self {
            bins: std::array::from_fn(|_| AtomicU32::new(0)),
            weight: AtomicUsize::new(base_weight.max(1)),
        }
    }

    /// 音声スレッドから 1 ブロック分の負荷率を記録する（ロック・ヒープ・I/O なし）
    pub fn record(&self, load: f64) {
        if let Some(bin) = load_to_bin(load) {
            self.bins[bin].fetch_add(1, Ordering::Relaxed);
        }
    }

    /// 現在の重み（十分測るまでは表の値、以後は p95）
    pub fn weight(&self) -> usize {
        self.weight.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub fn set_weight_for_test(&self, weight: usize) {
        self.weight.store(weight.max(1), Ordering::Relaxed);
    }

    fn drain_into(&self, dst: &mut [u64; LOAD_BINS]) -> u64 {
        let mut added = 0u64;
        for (slot, acc) in self.bins.iter().zip(dst.iter_mut()) {
            let n = slot.swap(0, Ordering::Relaxed) as u64;
            if n > 0 {
                *acc += n;
                added += n;
            }
        }
        added
    }
}

/// 累積ヒストグラムからパーセンタイル（例: `p = 95`）を計算する。
pub fn percentile_from_hist(hist: &[u64; LOAD_BINS], total: u64, p: u64) -> usize {
    if total == 0 {
        return 1;
    }
    let target = (total.saturating_mul(p)).div_ceil(100).max(1);
    let mut cum = 0u64;
    for (bin, &count) in hist.iter().enumerate() {
        cum += count;
        if cum >= target {
            return bin.max(1);
        }
    }
    LOAD_BINS - 1
}

struct WeightBookEntry {
    stats: Arc<LoadStats>,
    hist: [u64; LOAD_BINS],
    total: u64,
    base: usize,
    effective: usize,
    overridden: bool,
}

impl WeightBookEntry {
    fn new(base: usize) -> Self {
        let base = base.max(1);
        Self {
            stats: Arc::new(LoadStats::new(base)),
            hist: [0; LOAD_BINS],
            total: 0,
            base,
            effective: base,
            overridden: false,
        }
    }

    fn poll(&mut self) {
        let added = self.stats.drain_into(&mut self.hist);
        if added == 0 {
            return;
        }
        self.total += added;
        if self.total > MAX_WINDOW {
            let mut next = 0u64;
            for v in &mut self.hist {
                *v >>= 1;
                next += *v;
            }
            self.total = next;
        }
        if self.total >= MIN_SAMPLES {
            let p95 = percentile_from_hist(&self.hist, self.total, 95);
            self.effective = p95;
            self.overridden = true;
            self.stats.weight.store(p95, Ordering::Relaxed);
        }
    }
}

/// 制御スレッドでプロセス中だけ保持する、機材（NAM はファイル）ごとの重み帳。
/// ファイルには保存しない。起動直後は表の値を使い、十分な実測が溜まると p95 で上書きする。
#[derive(Default)]
pub struct WeightBook {
    entries: HashMap<String, WeightBookEntry>,
}

impl WeightBook {
    /// 指定キーの実測器を返す。既存のキーなら同じ `Arc<LoadStats>` を返し、覚えた値を引き継ぐ。
    pub fn stats_for(&mut self, key: &str, base_weight: usize) -> Arc<LoadStats> {
        let entry = self
            .entries
            .entry(key.to_string())
            .or_insert_with(|| WeightBookEntry::new(base_weight));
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
            effective: e.effective,
            samples: e.total,
            overridden: e.overridden,
        })
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct WeightStatus {
    pub base: usize,
    pub effective: usize,
    pub samples: u64,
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
    fn p95_ignores_isolated_spikes_and_requires_min_samples() {
        let mut book = WeightBook::default();
        let stats = book.stats_for("bd2", 55);

        // 十分な量が溜まるまでは表の値を維持する
        for _ in 0..MIN_SAMPLES - 1 {
            stats.record(0.40);
        }
        book.poll();
        assert_eq!(stats.weight(), 55);
        assert!(!book.status("bd2").unwrap().overridden);

        // 1 回だけの割り込みスパイク（180%）が入っても、p95 は大きく外れない
        stats.record(1.80);
        book.poll();
        let st = book.status("bd2").unwrap();
        assert!(st.overridden);
        assert_eq!(st.effective, 40, "1 回のスパイクで跳ねない");
        assert_eq!(stats.weight(), 40);

        // 通常の演奏で重い側（52%）が 10% 分あれば、平均ではなく重い側（52%）を採る
        for _ in 0..270 {
            stats.record(0.30);
        }
        for _ in 0..30 {
            stats.record(0.52);
        }
        book.poll();
        assert!(stats.weight() >= 50, "重い側を反映する: {}", stats.weight());
    }

    #[test]
    fn window_decay_allows_following_sustained_load_change() {
        let mut book = WeightBook::default();
        let stats = book.stats_for("stella", 80);

        for _ in 0..1000 {
            stats.record(0.30);
        }
        book.poll();
        assert_eq!(stats.weight(), 30);

        // 上限を超えて新しい負荷（75%）が続くと古い値を半減しつつ追従する
        for _ in 0..20 {
            for _ in 0..4000 {
                stats.record(0.75);
            }
            book.poll();
        }
        assert_eq!(stats.weight(), 75);
    }

    #[test]
    fn ignores_non_finite_and_caps_over_200_percent() {
        let mut book = WeightBook::default();
        let stats = book.stats_for("delay", 2);
        stats.record(f64::NAN);
        stats.record(f64::INFINITY);
        stats.record(-0.5);
        book.poll();
        assert_eq!(book.status("delay").unwrap().samples, 0);

        for _ in 0..MIN_SAMPLES {
            stats.record(5.0);
        }
        book.poll();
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
