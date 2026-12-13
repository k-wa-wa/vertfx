//! ポット（可変抵抗）のカーブ。

/// オーディオテーパー（A カーブ）の近似。回転角 0..1 → 抵抗の比 0..1
pub fn audio_taper(x: f64) -> f64 {
    (10f64.powf(2.0 * x.clamp(0.0, 1.0)) - 1.0) / 99.0
}

/// G カーブ（S 字）のポットの近似。中央付近で細かく動く。回転角 0..1 → 抵抗の比 0..1
pub fn g_taper(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    if x < 0.5 {
        0.5 * audio_taper(2.0 * x)
    } else {
        1.0 - 0.5 * audio_taper(2.0 * (1.0 - x))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g_taper_is_an_s_curve() {
        assert_eq!(g_taper(0.0), 0.0);
        assert!((g_taper(0.5) - 0.5).abs() < 1e-12);
        assert!((g_taper(1.0) - 1.0).abs() < 1e-12);
        // 中央付近の傾きが端より大きい
        let slope = |x: f64| (g_taper(x + 0.01) - g_taper(x)) / 0.01;
        assert!(slope(0.49) > slope(0.05) && slope(0.49) > slope(0.94));
    }
}
