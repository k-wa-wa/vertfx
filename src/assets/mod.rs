//! 資材（WAV 音源・キャビ IR・NAM モデル）の読み込み（起動時・オフライン用）。

pub mod ir;
pub mod nam;
pub mod wav;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use vertfx_dsp::core::BASE_RATE;
use vertfx_dsp::core::convolver::Ir;
use vertfx_dsp::nam::{DEFAULT_SAMPLE_RATE, NamModel};

/// IR を読み込む。ディレクトリが無ければ警告して空を返す（キャビは簡易 EQ だけになる）
pub fn load_irs(dir: &Path) -> Result<Vec<Ir>> {
    if !dir.is_dir() {
        tracing::warn!(
            "IR のディレクトリ {} が無い。キャビは簡易 EQ だけになる（scripts/fetch_irs.sh で取得できる）",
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
            "{} に IR が無い。キャビは簡易 EQ だけになる（scripts/fetch_irs.sh で取得できる）",
            dir.display()
        );
    }
    Ok(irs)
}

/// NAM を読み込む。ディレクトリが無ければ警告して空を返す。
/// 読めないモデルと 48kHz でないモデルは、警告して一覧から外す
pub fn load_nams(dir: &Path, max_block: usize) -> Result<Vec<NamModel>> {
    if !dir.is_dir() {
        tracing::warn!(
            "NAM のディレクトリ {} が無い。アンプは OFF と回路モデルだけになる（.nam を置くと選べる）",
            dir.display()
        );
        return Ok(Vec::new());
    }
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("{} を読めない", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nam")))
        .collect();
    paths.sort();
    let mut models = Vec::new();
    for path in paths {
        let m = match nam::load_nam(&path, max_block) {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!("NAM を外す: {e:#}");
                continue;
            }
        };
        match m.info.sample_rate {
            Some(sr) if (sr - BASE_RATE as f64).abs() > 0.5 => {
                tracing::warn!(
                    "NAM を外す: {} は {sr}Hz のモデル（{}Hz のものだけを使う）",
                    path.display(),
                    BASE_RATE
                );
                continue;
            }
            Some(_) => {}
            None => tracing::info!(
                "{} にサンプリング周波数が書かれていない。{}Hz とみなす",
                path.display(),
                DEFAULT_SAMPLE_RATE
            ),
        }
        tracing::info!(
            "NAM: {}（{}、入力 {}）",
            m.name,
            m.info.architecture,
            match m.info.input_level_dbu {
                Some(d) => format!("{d} dBu"),
                None => "レベルの記載なし。1V をフルスケールとする".to_string(),
            }
        );
        models.push(m);
    }
    if models.is_empty() {
        tracing::warn!(
            "{} に使える NAM が無い。アンプは OFF と回路モデルだけになる",
            dir.display()
        );
    }
    Ok(models)
}
