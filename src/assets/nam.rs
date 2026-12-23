//! Neural Amp Modeler（NAM）のモデル（`.nam`）の読み込み（起動時・オフライン用）。

use std::path::Path;

use anyhow::{Context, Result};
use vertfx_dsp::core::BASE_RATE;
use vertfx_dsp::nam::NamModel;

/// `.nam` のファイル名（拡張子なし）をモデル名として返す。
pub(crate) fn nam_name(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// ファイルから読む。name はファイル名（拡張子なし）
pub fn load_nam(path: &Path, max_block: usize) -> Result<NamModel> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("NAM のモデルを読めない: {}", path.display()))?;
    let name = nam_name(path);
    NamModel::from_json_at_rate(&name, &text, max_block, BASE_RATE as f64)
        .with_context(|| format!("NAM のモデルを使えない: {}", path.display()))
}
