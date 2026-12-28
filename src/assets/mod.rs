//! 資材（WAV 音源・キャビ IR・NAM モデル）の読み込み（起動時・オフライン用）。

pub mod ir;
pub mod nam;
pub mod nampack;
pub mod wav;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use vertfx_dsp::core::BASE_RATE;
use vertfx_dsp::core::convolver::Ir;
use vertfx_dsp::nam::{DEFAULT_SAMPLE_RATE, NamModel};

/// 同梱モデルのクリーンチャンネルで使う、入力の補正（モデル名・dB）。
/// 歪むモデルを、小さい入力で使ってクリーンにする（resources/nams/README.md）
const BUNDLED_CLEAN_TRIM_DB: &[(&str, f64)] =
    &[("fender-deluxe-reverb", -42.0), ("marshall-jcm800", -54.0)];

/// IR を読み込む。ディレクトリが無ければ警告して空を返す
pub fn load_irs(dir: &Path) -> Result<Vec<Ir>> {
    if !dir.is_dir() {
        tracing::warn!(
            "IR のディレクトリ {} が無い（scripts/fetch_irs.sh で取得できる）",
            dir.display()
        );
        return Ok(Vec::new());
    }
    let irs = ir::load_ir_dir(dir, BASE_RATE)?;
    for ir in &irs {
        tracing::info!("IR: {}", ir.name);
    }
    if irs.is_empty() {
        tracing::warn!(
            "{} に IR が無い（scripts/fetch_irs.sh で取得できる）",
            dir.display()
        );
    }
    Ok(irs)
}

fn list_nam_paths(dir: &Path, strict: bool) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("{} を読めない", dir.display()))?
    {
        let entry = match entry {
            Ok(e) => e,
            Err(e) if strict => {
                return Err(e).with_context(|| format!("{} の一覧を読めない", dir.display()));
            }
            Err(e) => {
                tracing::warn!("NAM の一覧の要素を読めなかった（{}）: {e}", dir.display());
                continue;
            }
        };
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("nam"))
        {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

fn check_sample_rate(path: &Path, m: &NamModel) -> Result<()> {
    match m.info.sample_rate {
        Some(sr) if (sr - BASE_RATE as f64).abs() > 0.5 => {
            bail!(
                "{} は {sr}Hz のモデル（{}Hz のものだけを使う）",
                path.display(),
                BASE_RATE
            );
        }
        Some(_) => {}
        None => tracing::info!(
            "{} にサンプリング周波数が書かれていない。{}Hz とみなす",
            path.display(),
            DEFAULT_SAMPLE_RATE
        ),
    }
    Ok(())
}

fn log_nam(m: &NamModel, kind: &str) {
    tracing::info!(
        "NAM（{kind}）: {}（{}、入力 {}）",
        m.name,
        m.info.architecture,
        match m.info.input_level_dbu {
            Some(d) => format!("{d} dBu"),
            None => "レベルの記載なし。1V をフルスケールとする".to_string(),
        }
    );
}

/// 同梱用の NAM を読み込む。
/// ディレクトリが無い、`.nam` が 1 本も無い、読めないモデルや 48kHz でないモデルがある場合はエラーにする
pub fn load_bundled_nams(dir: &Path, max_block: usize) -> Result<Vec<NamModel>> {
    if !dir.is_dir() {
        bail!("同梱用の NAM ディレクトリ {} が無い", dir.display());
    }
    let paths = list_nam_paths(dir, true)?;
    if paths.is_empty() {
        bail!(
            "同梱用の NAM ディレクトリ {} に .nam が 1 本も無い",
            dir.display()
        );
    }
    let mut models = Vec::with_capacity(paths.len());
    for path in paths {
        let m = nam::load_nam(&path, max_block)
            .with_context(|| format!("同梱用の NAM を読めない: {}", path.display()))?;
        check_sample_rate(&path, &m)
            .with_context(|| format!("同梱用の NAM を使えない: {}", path.display()))?;
        log_nam(&m, "同梱");
        models.push(
            match BUNDLED_CLEAN_TRIM_DB.iter().find(|(n, _)| *n == m.name) {
                Some(&(_, db)) => m.with_clean_channel(db, max_block),
                None => m,
            },
        );
    }
    Ok(models)
}

/// 同梱用と追加用の NAM を読み込む（同梱の名前順 → 追加用の名前順）。
/// 同梱用の欠落・空・不正・48kHz 以外はエラーにする。
/// 追加用の欠落・不正・48kHz 以外、および既存名（同梱を含む）との重複は警告して外す
pub fn load_nams(bundled_dir: &Path, extra_dir: &Path, max_block: usize) -> Result<Vec<NamModel>> {
    let mut models = load_bundled_nams(bundled_dir, max_block)?;
    let mut seen: HashSet<String> = models.iter().map(|m| m.name.clone()).collect();
    if !extra_dir.is_dir() {
        tracing::warn!(
            "追加用の NAM ディレクトリ {} が無い。同梱モデルだけを使う（.nam を置くと追加できる）",
            extra_dir.display()
        );
        return Ok(models);
    }
    for path in list_nam_paths(extra_dir, false)? {
        let name = nam::nam_name(&path);
        if seen.contains(&name) {
            tracing::warn!(
                "NAM を外す: 追加用の {} は同梱モデルと同名のため同梱モデルを使う",
                path.display()
            );
            continue;
        }
        let m = match nam::load_nam(&path, max_block) {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!("NAM を外す: {e:#}");
                continue;
            }
        };
        if let Err(e) = check_sample_rate(&path, &m) {
            tracing::warn!("NAM を外す: {e:#}");
            continue;
        }
        log_nam(&m, "追加");
        seen.insert(m.name.clone());
        models.push(m);
    }
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    const MAX_BLOCK: usize = 512;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("vertfx-nams-{label}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/nam")
            .join(name)
    }

    #[test]
    fn bundled_missing_empty_broken_and_wrong_sr_error() {
        let missing =
            std::env::temp_dir().join(format!("vertfx-nams-nonexistent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&missing);
        assert!(load_bundled_nams(&missing, MAX_BLOCK).is_err());

        let empty = TempDir::new("empty");
        std::fs::write(empty.path().join("README.md"), "not a nam").unwrap();
        assert!(load_bundled_nams(empty.path(), MAX_BLOCK).is_err());

        let broken = TempDir::new("broken");
        std::fs::write(broken.path().join("bad.nam"), "{broken json").unwrap();
        assert!(load_bundled_nams(broken.path(), MAX_BLOCK).is_err());

        let wrong_sr = TempDir::new("wrong-sr");
        let raw = std::fs::read_to_string(fixture("lstm.nam")).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        v["sample_rate"] = serde_json::json!(44100.0);
        std::fs::write(
            wrong_sr.path().join("sr44100.nam"),
            serde_json::to_string(&v).unwrap(),
        )
        .unwrap();
        assert!(load_bundled_nams(wrong_sr.path(), MAX_BLOCK).is_err());
    }

    #[test]
    fn duplicate_name_prefers_bundled() {
        let bundled = TempDir::new("dup-bundled");
        let extra = TempDir::new("dup-extra");
        // 同梱は WaveNet、追加側は別内容（LSTM）を同じファイル名で置く
        std::fs::copy(
            fixture("wavenet_a1_standard.nam"),
            bundled.path().join("shared.nam"),
        )
        .unwrap();
        std::fs::copy(fixture("lstm.nam"), extra.path().join("shared.nam")).unwrap();

        let models = load_nams(bundled.path(), extra.path(), MAX_BLOCK).unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].name, "shared");
        assert_eq!(models[0].info.architecture, "WaveNet");
    }

    #[test]
    fn extra_broken_and_wrong_sr_are_skipped_while_others_load() {
        let bundled = TempDir::new("extra-bundled");
        let extra = TempDir::new("extra-dir");
        std::fs::copy(
            fixture("wavenet_a1_standard.nam"),
            bundled.path().join("base.nam"),
        )
        .unwrap();
        std::fs::write(extra.path().join("01-broken.nam"), "{broken").unwrap();
        let raw = std::fs::read_to_string(fixture("lstm.nam")).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        v["sample_rate"] = serde_json::json!(44100.0);
        std::fs::write(
            extra.path().join("02-sr44100.nam"),
            serde_json::to_string(&v).unwrap(),
        )
        .unwrap();
        // 最上位 sample_rate 無しで submodel が異常な sample_rate (1e18) でも panic せず外れる
        let a2_raw = std::fs::read_to_string(fixture("A2.nam")).unwrap();
        let mut a2_bad: serde_json::Value = serde_json::from_str(&a2_raw).unwrap();
        a2_bad.as_object_mut().unwrap().remove("sample_rate");
        a2_bad["config"]["submodels"][0]["model"]["sample_rate"] = serde_json::json!(1e18);
        a2_bad["config"]["submodels"][1]["model"]["sample_rate"] = serde_json::json!(1e18);
        std::fs::write(
            extra.path().join("02b-sr-huge.nam"),
            serde_json::to_string(&a2_bad).unwrap(),
        )
        .unwrap();
        std::fs::copy(fixture("lstm.nam"), extra.path().join("03-good.nam")).unwrap();

        let models = load_nams(bundled.path(), extra.path(), MAX_BLOCK).unwrap();
        let names: Vec<&str> = models.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, vec!["base", "03-good"]);
    }

    #[test]
    fn extra_missing_returns_bundled_only() {
        let bundled = TempDir::new("missing-extra-bundled");
        std::fs::copy(fixture("lstm.nam"), bundled.path().join("base.nam")).unwrap();
        let missing = std::env::temp_dir().join(format!(
            "vertfx-nams-extra-nonexistent-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&missing);

        let models = load_nams(bundled.path(), &missing, MAX_BLOCK).unwrap();
        let names: Vec<&str> = models.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, vec!["base"]);
    }
}
