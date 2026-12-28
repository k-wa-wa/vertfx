//! TONE3000 等の ZIP ファイルから複数 `.nam` を 1 台の機材（NAM パック）として取り込み・読み込みする。
//!
//! 展開先は `<追加用 NAM ディレクトリ>/packs/<pack_id>/` とし、各 `.nam` は `0000.nam` 等の
//! 安全な連番フラット名で保存する。元のファイル名との対応は `manifest.json` に持つ。
//! ファイル名からつまみ値は推定しない。

use std::cmp::Ordering;
use std::collections::HashSet;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use vertfx_dsp::core::BASE_RATE;
use vertfx_dsp::nam::NamModel;
use zip::ZipArchive;
use zip::result::ZipError;

/// `<extra_nams_dir>` 配下にパックを置くサブディレクトリ名
pub const PACKS_SUBDIR: &str = "packs";
pub const MANIFEST_FILE: &str = "manifest.json";
pub const MANIFEST_VERSION: u32 = 1;

/// アップロードを受け入れる ZIP の最大サイズ（64 MiB）
pub const MAX_ZIP_BYTES: usize = 64 * 1024 * 1024;
/// ZIP 内で走査するエントリ数の上限（ディレクトリ・無視対象を含む）
pub const MAX_ARCHIVE_ENTRIES: usize = 512;
/// 1 パックに含められる `.nam` の最大件数（`NAM_PACK_PARAMS` の `variant` 上限と合わせる）
pub const MAX_NAM_ENTRIES: usize = 128;
/// 単一 `.nam` の展開後サイズ上限（16 MiB）
pub const MAX_SINGLE_NAM_BYTES: u64 = 16 * 1024 * 1024;
/// 1 パック内の `.nam` 展開後合計サイズ上限（128 MiB）
pub const MAX_TOTAL_NAM_BYTES: u64 = 128 * 1024 * 1024;

/// パックごとにメモリへ保持する直近モデルの最大数（制御スレッド専用）
pub const MAX_CACHE_MODELS: usize = 16;
const MAX_DISPLAY_NAME_CHARS: usize = 80;
const MAX_PACK_ID_CHARS: usize = 48;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct NamPackVariant {
    /// ディスク上の安全なフラットファイル名（例: `0000.nam`）
    pub file: String,
    /// ZIP 内の元のファイル名（UI にそのまま表示する）
    pub label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NamPackManifest {
    pub version: u32,
    pub id: String,
    pub name: String,
    pub variants: Vec<NamPackVariant>,
}

/// ZIP 取り込み時にスキップした `.nam` ファイルと理由
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkippedNam {
    pub label: String,
    pub reason: String,
}

/// ZIP 取り込みの結果
#[derive(Debug)]
pub struct ImportResult {
    pub pack: NamPack,
    pub skipped: Vec<SkippedNam>,
}

/// 読み込み済みの NAM パック（実体の `.nam` は必要時に遅延読み込みする）
pub struct NamPack {
    pub id: String,
    pub name: String,
    pub dir: PathBuf,
    pub variants: Vec<NamPackVariant>,
    cache: Mutex<Vec<(usize, NamModel)>>,
}

impl std::fmt::Debug for NamPack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NamPack")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("dir", &self.dir)
            .field("variants", &self.variants)
            .finish()
    }
}

impl NamPack {
    pub fn kind(&self) -> String {
        format!("nampack:{}", self.id)
    }

    pub fn variant_labels(&self) -> Vec<String> {
        self.variants.iter().map(|v| v.label.clone()).collect()
    }

    /// 指定インデックスのバリアントを返す（LRU キャッシュ付き。制御スレッドで呼ぶ）
    pub fn load_variant(&self, index: usize, max_block: usize) -> Result<NamModel> {
        let variant = self.variants.get(index).with_context(|| {
            format!(
                "NAM パック「{}」に {index} 番目のファイルがありません",
                self.name
            )
        })?;
        {
            let mut cache = self.cache.lock().unwrap();
            if let Some(pos) = cache.iter().position(|(i, _)| *i == index) {
                let item = cache.remove(pos);
                let model = item.1.clone();
                cache.push(item);
                return Ok(model);
            }
        }
        let path = self.dir.join(&variant.file);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("モデルファイル「{}」を読めませんでした", variant.label))?;
        let model = NamModel::from_json_at_rate(&variant.label, &text, max_block, BASE_RATE as f64)
            .with_context(|| format!("モデルファイル「{}」を使えませんでした", variant.label))?;
        {
            let mut cache = self.cache.lock().unwrap();
            if let Some(pos) = cache.iter().position(|(i, _)| *i == index) {
                cache.remove(pos);
            }
            cache.push((index, model.clone()));
            if cache.len() > MAX_CACHE_MODELS {
                cache.remove(0);
            }
        }
        Ok(model)
    }

    /// 指定インデックスのバリアントの種別（`NamProfile`）を、重み構築・prewarm なしで判定する
    pub fn inspect_variant_profile(&self, index: usize) -> Result<vertfx_dsp::nam::NamProfile> {
        let variant = self.variants.get(index).with_context(|| {
            format!(
                "NAM パック「{}」に {index} 番目のファイルがありません",
                self.name
            )
        })?;
        let path = self.dir.join(&variant.file);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("モデルファイル「{}」を読めませんでした", variant.label))?;
        vertfx_dsp::nam::inspect_profile(&text).with_context(|| {
            format!(
                "モデルファイル「{}」の種別を判定できませんでした",
                variant.label
            )
        })
    }

    /// 読み込み済みのキャッシュに指定インデックスが含まれるか（テスト・先読み確認用）
    pub fn is_cached(&self, index: usize) -> bool {
        self.cache.lock().unwrap().iter().any(|(i, _)| *i == index)
    }

    fn with_seed(self, index: usize, model: NamModel) -> Self {
        self.cache.lock().unwrap().push((index, model));
        self
    }
}

struct StagingDir {
    path: PathBuf,
    committed: bool,
}

impl StagingDir {
    fn create(parent: &Path) -> Result<Self> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, AtomicOrdering::Relaxed);
        let path = parent.join(format!(".staging-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path)
            .with_context(|| format!("一時ディレクトリを作れませんでした: {}", path.display()))?;
        Ok(Self {
            path,
            committed: false,
        })
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

fn sync_dir(dir: &Path) {
    if let Err(e) = crate::storage::sync_dir(dir) {
        tracing::warn!("ディレクトリを同期できなかった（{}）: {e}", dir.display());
    }
}

fn write_synced(path: &Path, bytes: &[u8]) -> Result<()> {
    crate::storage::write_synced(path, bytes)
        .with_context(|| format!("ファイルを保存できませんでした: {}", path.display()))
}

/// 表示名（ZIP ファイル名から拡張子を除いたもの）を整える
pub fn display_name_from_filename(filename: Option<&str>) -> String {
    let raw = filename.unwrap_or("").trim();
    // Windows / POSIX どちらの区切りが来ても末尾のファイル名だけを取る
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    let without_ext = if base
        .as_bytes()
        .last_chunk::<4>()
        .is_some_and(|c| c.eq_ignore_ascii_case(b".zip"))
    {
        &base[..base.len() - 4]
    } else {
        base
    };
    let cleaned: String = without_ext
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_DISPLAY_NAME_CHARS)
        .collect();
    if cleaned.is_empty() {
        "NAM パック".to_string()
    } else {
        cleaned
    }
}

/// ファイル名から安全なパック ID（英小文字・数字・ハイフン）を作る
fn slugify_pack_id(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= MAX_PACK_ID_CHARS {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "pack".to_string()
    } else {
        trimmed
    }
}

fn unique_pack_id(packs_dir: &Path, base_name: &str, existing_ids: &HashSet<String>) -> String {
    let base = slugify_pack_id(base_name);
    let taken = |id: &str| existing_ids.contains(id) || packs_dir.join(id).exists();
    if !taken(&base) {
        return base;
    }
    for n in 2u32.. {
        let suffix = format!("-{n}");
        let prefix_len = MAX_PACK_ID_CHARS.saturating_sub(suffix.len());
        let prefix = base[..base.len().min(prefix_len)].trim_matches('-');
        let candidate = if prefix.is_empty() {
            format!("pack{suffix}")
        } else {
            format!("{prefix}{suffix}")
        };
        if !taken(&candidate) {
            return candidate;
        }
    }
    unreachable!("u32 の範囲で空き ID が見つかる")
}

/// 数字の並びを数値として比べる自然順比較（つまみ値の推定はせず、ファイル名の並びだけを整える）
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ia = a.bytes().peekable();
    let mut ib = b.bytes().peekable();
    while ia.peek().is_some() || ib.peek().is_some() {
        match (ia.peek().copied(), ib.peek().copied()) {
            (Some(ca), Some(cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut da = Vec::new();
                while let Some(&c) = ia.peek() {
                    if c.is_ascii_digit() {
                        da.push(c);
                        ia.next();
                    } else {
                        break;
                    }
                }
                let mut db = Vec::new();
                while let Some(&c) = ib.peek() {
                    if c.is_ascii_digit() {
                        db.push(c);
                        ib.next();
                    } else {
                        break;
                    }
                }
                let sa = trim_leading_zeros(&da);
                let sb = trim_leading_zeros(&db);
                let ord = sa
                    .len()
                    .cmp(&sb.len())
                    .then_with(|| sa.cmp(sb))
                    .then_with(|| da.len().cmp(&db.len()));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(ca), Some(cb)) => {
                ia.next();
                ib.next();
                let ord = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(_), None) => return Ordering::Greater,
            (None, Some(_)) => return Ordering::Less,
            (None, None) => break,
        }
    }
    a.cmp(b)
}

fn trim_leading_zeros(digits: &[u8]) -> &[u8] {
    let first_nonzero = digits
        .iter()
        .position(|&d| d != b'0')
        .unwrap_or(digits.len());
    &digits[first_nonzero..]
}

fn is_ignored_path(parts: &[String]) -> bool {
    parts.iter().any(|p| {
        p.eq_ignore_ascii_case("__MACOSX")
            || p.eq_ignore_ascii_case(".DS_Store")
            || p.starts_with('.')
    })
}

fn is_safe_flat_filename(name: &str) -> bool {
    if name.is_empty() || name.starts_with('.') {
        return false;
    }
    if name.contains('/') || name.contains('\\') || name.contains("..") {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

fn is_encryption_error_msg(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("encrypt") || lower.contains("password")
}

/// 内部向けのモデル検証エラーを、画面表示用の丁寧な日本語（です・ます調）へ整える
fn friendly_nam_skip_reason(err: &anyhow::Error) -> String {
    let raw = format!("{err:#}");
    if raw.contains("Hz のモデル") {
        if let Some((hz, _)) = raw.split_once("Hz のモデル") {
            return format!("サンプリング周波数が 48kHz ではありません（{hz}Hz）。");
        }
        return "サンプリング周波数が 48kHz ではないため使えません。".to_string();
    }
    if raw.contains("JSON として読めない") {
        return "ファイルの内容を読み取れませんでした（形式が壊れている可能性があります）。"
            .to_string();
    }
    if raw.contains("未対応の形式") {
        return "対応していないモデル形式です（WaveNet・SlimmableContainer・LSTM に対応しています）。"
            .to_string();
    }
    if raw.contains("未対応の活性化関数")
        || raw.contains("未対応の設定")
        || raw.contains("FiLM は未対応")
        || raw.contains("未対応の")
    {
        return "対応していない拡張設定が含まれています。".to_string();
    }
    if raw.contains("architecture が無い") || raw.contains("weights") {
        return "必要なモデル情報が足りないか壊れています。".to_string();
    }
    "モデルを読み込めませんでした（非対応または壊れている可能性があります）。".to_string()
}

fn strip_common_prefix<T>(entries: &mut [(Vec<String>, T)]) {
    while entries.len() >= 2 || entries.first().is_some_and(|(p, _)| p.len() >= 2) {
        let first = entries[0].0.first().cloned();
        let Some(first) = first else { break };
        let all_nested_same = entries
            .iter()
            .all(|(parts, _)| parts.len() >= 2 && parts[0] == first);
        if all_nested_same {
            for (parts, _) in entries.iter_mut() {
                parts.remove(0);
            }
        } else {
            break;
        }
    }
}

/// ZIP バイト列を検証・展開して新しい NAM パックとして保存する。
///
/// 不正な ZIP・暗号化・パストラバーサル・上限超過・使える `.nam` が 0 件の場合は
/// 何も残さずにエラーを返す。一部の `.nam` だけが非対応・破損している場合は
/// そのファイルをスキップし、`ImportResult::skipped` に記録して返す。
pub fn import_nam_pack_zip(
    extra_nams_dir: &Path,
    zip_filename: Option<&str>,
    zip_bytes: &[u8],
    max_block: usize,
    existing_ids: &HashSet<String>,
) -> Result<ImportResult> {
    if zip_bytes.is_empty() {
        bail!("ZIP ファイルが空です");
    }
    if zip_bytes.len() > MAX_ZIP_BYTES {
        bail!(
            "ZIP ファイルが大きすぎます（上限 {} MB）",
            MAX_ZIP_BYTES / (1024 * 1024)
        );
    }

    let mut archive = ZipArchive::new(Cursor::new(zip_bytes)).map_err(|e| match e {
        ZipError::UnsupportedArchive(msg) => anyhow::anyhow!("対応していない ZIP 形式です: {msg}"),
        other => anyhow::anyhow!("ZIP ファイルを開けませんでした: {other}"),
    })?;

    if archive.len() > MAX_ARCHIVE_ENTRIES {
        bail!("ZIP 内のファイル数が多すぎます（上限 {MAX_ARCHIVE_ENTRIES} 件）");
    }

    let mut raw_entries: Vec<(Vec<String>, Result<String, String>)> = Vec::new();
    let mut total_bytes: u64 = 0;
    let mut nam_count: usize = 0;

    for i in 0..archive.len() {
        // 先にヘッダだけ検査し、非 .nam ファイルの非対応圧縮方式などで ZIP 全体を弾かないようにする
        let (is_nam, parts, display_hint) = {
            let raw = match archive.by_index_raw(i) {
                Ok(e) => e,
                Err(ZipError::UnsupportedArchive(msg)) if is_encryption_error_msg(msg) => {
                    bail!("暗号化された ZIP ファイルには対応していません");
                }
                Err(ZipError::UnsupportedArchive(msg)) => {
                    bail!("対応していない ZIP エントリが含まれています: {msg}");
                }
                Err(e) => bail!("ZIP 内のファイルを読み取れませんでした: {e}"),
            };
            if raw.encrypted() {
                bail!("暗号化された ZIP ファイルには対応していません");
            }
            if raw.is_dir() || raw.is_symlink() {
                continue;
            }
            let Some(enclosed) = raw.enclosed_name() else {
                bail!("ZIP 内に不正なパスが含まれています");
            };
            let parts: Vec<String> = enclosed
                .components()
                .filter_map(|c| match c {
                    Component::Normal(os) => Some(os.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect();
            if parts.is_empty() || is_ignored_path(&parts) {
                continue;
            }
            let is_nam = Path::new(parts.last().expect("非空"))
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("nam"));
            if !is_nam {
                continue;
            }
            let display_hint = parts.join("/");
            (is_nam, parts, display_hint)
        };
        debug_assert!(is_nam);

        if nam_count >= MAX_NAM_ENTRIES {
            bail!("ZIP 内の .nam ファイルが多すぎます（上限 {MAX_NAM_ENTRIES} 件）");
        }
        nam_count += 1;

        let entry = match archive.by_index(i) {
            Ok(e) => e,
            Err(ZipError::UnsupportedArchive(msg)) if is_encryption_error_msg(msg) => {
                bail!("暗号化された ZIP ファイルには対応していません");
            }
            Err(ZipError::UnsupportedArchive(msg)) => {
                tracing::warn!("NAM パックの「{display_hint}」をスキップ: 非対応圧縮 ({msg})");
                raw_entries.push((
                    parts,
                    Err("対応していない圧縮方式のため展開できませんでした。".to_string()),
                ));
                continue;
            }
            Err(e) => {
                tracing::warn!("NAM パックの「{display_hint}」をスキップ: 展開エラー ({e})");
                raw_entries.push((
                    parts,
                    Err(
                        "ファイルを展開できませんでした（壊れている可能性があります）。"
                            .to_string(),
                    ),
                ));
                continue;
            }
        };

        let mut buf = Vec::new();
        if let Err(e) = entry.take(MAX_SINGLE_NAM_BYTES + 1).read_to_end(&mut buf) {
            tracing::warn!("NAM パックの「{display_hint}」をスキップ: 読み取り失敗 ({e})");
            raw_entries.push((
                parts,
                Err("ファイルを展開できませんでした（壊れている可能性があります）。".to_string()),
            ));
            continue;
        }
        if buf.len() as u64 > MAX_SINGLE_NAM_BYTES {
            bail!(
                "「{display_hint}」のサイズが大きすぎます（上限 {} MB）",
                MAX_SINGLE_NAM_BYTES / (1024 * 1024)
            );
        }
        total_bytes = total_bytes.saturating_add(buf.len() as u64);
        if total_bytes > MAX_TOTAL_NAM_BYTES {
            bail!(
                "展開後の合計サイズが大きすぎます（上限 {} MB）",
                MAX_TOTAL_NAM_BYTES / (1024 * 1024)
            );
        }
        match String::from_utf8(buf) {
            Ok(text) => raw_entries.push((parts, Ok(text))),
            Err(e) => {
                tracing::warn!("NAM パックの「{display_hint}」をスキップ: 非 UTF-8 ({e})");
                raw_entries.push((
                    parts,
                    Err("文字コードが UTF-8 ではないため読み込めませんでした。".to_string()),
                ));
            }
        }
    }

    if raw_entries.is_empty() {
        bail!("ZIP 内に .nam ファイルが見つかりませんでした");
    }

    strip_common_prefix(&mut raw_entries);
    let mut labeled: Vec<(String, Result<String, String>)> = raw_entries
        .into_iter()
        .map(|(parts, text)| (parts.join("/"), text))
        .collect();
    labeled.sort_by(|a, b| natural_cmp(&a.0, &b.0));

    // 各ファイルを検証し、使える分だけ取り込む（非対応・破損・非 48kHz はスキップして理由を返す）
    let mut valid: Vec<(String, String)> = Vec::new();
    let mut skipped: Vec<SkippedNam> = Vec::new();
    let mut first_model: Option<NamModel> = None;
    for (label, item) in labeled {
        let text = match item {
            Ok(t) => t,
            Err(reason) => {
                skipped.push(SkippedNam { label, reason });
                continue;
            }
        };
        match NamModel::from_json_at_rate(&label, &text, max_block, BASE_RATE as f64) {
            Ok(model) => {
                if first_model.is_none() {
                    first_model = Some(model);
                }
                valid.push((label, text));
            }
            Err(e) => {
                let raw = format!("{e:#}");
                tracing::warn!("NAM パックの「{label}」をスキップ: {raw}");
                skipped.push(SkippedNam {
                    label,
                    reason: friendly_nam_skip_reason(&e),
                });
            }
        }
    }

    if valid.is_empty() {
        let detail = skipped
            .iter()
            .take(3)
            .map(|s| format!("「{}」: {}", s.label, s.reason))
            .collect::<Vec<_>>()
            .join(" / ");
        bail!(
            "ZIP 内に使える .nam ファイルがありませんでした（48kHz の対応モデルのみ使えます）。{detail}"
        );
    }

    let name = display_name_from_filename(zip_filename);
    let packs_dir = extra_nams_dir.join(PACKS_SUBDIR);
    std::fs::create_dir_all(&packs_dir)
        .with_context(|| format!("パック保存先を作れませんでした: {}", packs_dir.display()))?;
    let id = unique_pack_id(&packs_dir, &name, existing_ids);
    let final_dir = packs_dir.join(&id);
    if final_dir.exists() {
        bail!("同じ ID のパックが既に存在します: {id}");
    }

    let staging = StagingDir::create(&packs_dir)?;
    let mut variants = Vec::with_capacity(valid.len());
    for (idx, (label, text)) in valid.into_iter().enumerate() {
        let file = format!("{idx:04}.nam");
        write_synced(&staging.path().join(&file), text.as_bytes())?;
        variants.push(NamPackVariant { file, label });
    }

    let manifest = NamPackManifest {
        version: MANIFEST_VERSION,
        id: id.clone(),
        name: name.clone(),
        variants: variants.clone(),
    };
    let manifest_json = serde_json::to_vec_pretty(&manifest)
        .context("パックの定義ファイルを生成できませんでした")?;
    let manifest_path = staging.path().join(MANIFEST_FILE);
    crate::storage::write_atomic(&manifest_path, &manifest_json)
        .context("パックの定義ファイルを配置できませんでした")?;

    std::fs::rename(staging.path(), &final_dir)
        .with_context(|| format!("パックを保存できませんでした: {}", final_dir.display()))?;
    staging.commit();
    sync_dir(&packs_dir);

    tracing::info!(
        "NAM パックを追加: {id}（「{name}」、{} ファイル、スキップ {} 件）",
        variants.len(),
        skipped.len()
    );

    let pack = NamPack {
        id,
        name,
        dir: final_dir,
        variants,
        cache: Mutex::new(Vec::new()),
    };
    let pack = match first_model {
        Some(m) => pack.with_seed(0, m),
        None => pack,
    };
    Ok(ImportResult { pack, skipped })
}

fn load_single_pack(dir: &Path) -> Result<NamPack> {
    let manifest_path = dir.join(MANIFEST_FILE);
    let raw = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("manifest を読めない: {}", manifest_path.display()))?;
    let manifest: NamPackManifest = serde_json::from_str(&raw)
        .with_context(|| format!("manifest を解釈できない: {}", manifest_path.display()))?;
    if manifest.version != MANIFEST_VERSION {
        bail!(
            "知らない manifest 版 {}（対応: {MANIFEST_VERSION}）",
            manifest.version
        );
    }
    if manifest.id.is_empty() || !is_safe_flat_filename(&manifest.id) {
        bail!("パック ID が不正: {}", manifest.id);
    }
    if manifest.name.trim().is_empty() {
        bail!("パック名が空");
    }
    if manifest.variants.is_empty() || manifest.variants.len() > MAX_NAM_ENTRIES {
        bail!("バリアント数が不正: {}", manifest.variants.len());
    }
    for v in &manifest.variants {
        if !is_safe_flat_filename(&v.file) {
            bail!("ファイル名が不正: {}", v.file);
        }
        let path = dir.join(&v.file);
        if !path.is_file() {
            bail!("モデルファイルが無い: {}", path.display());
        }
    }
    Ok(NamPack {
        id: manifest.id,
        name: manifest.name,
        dir: dir.to_path_buf(),
        variants: manifest.variants,
        cache: Mutex::new(Vec::new()),
    })
}

/// `<extra_nams_dir>/packs/` 配下のパック一覧を読み込む（実体の `.nam` は遅延読み込み）。
/// 壊れたパックや `.staging-*` 等の隠しディレクトリは警告して飛ばす
pub fn load_nam_packs(extra_nams_dir: &Path) -> Vec<Arc<NamPack>> {
    let packs_dir = extra_nams_dir.join(PACKS_SUBDIR);
    if !packs_dir.is_dir() {
        return Vec::new();
    }
    let entries = match std::fs::read_dir(&packs_dir) {
        Ok(e) => e,
        Err(e) => {
            tracing::warn!(
                "NAM パックのディレクトリ {} を読めない: {e}",
                packs_dir.display()
            );
            return Vec::new();
        }
    };
    let mut packs = Vec::new();
    let mut seen = HashSet::new();
    let mut dirs = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if name.starts_with(".staging-") && path.is_dir() {
            match std::fs::remove_dir_all(&path) {
                Ok(()) => {
                    tracing::info!("残っていた一時ディレクトリを削除した: {}", path.display());
                }
                Err(e) => {
                    tracing::warn!("一時ディレクトリを削除できない（{}）: {e}", path.display());
                }
            }
            continue;
        }
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            dirs.push(path);
        }
    }
    dirs.sort();
    for dir in dirs {
        match load_single_pack(&dir) {
            Ok(pack) => {
                if !seen.insert(pack.id.clone()) {
                    tracing::warn!(
                        "NAM パックを外す: ID {} が重複している（{}）",
                        pack.id,
                        dir.display()
                    );
                    continue;
                }
                tracing::info!(
                    "NAM パック（追加）: {}（「{}」、{} ファイル）",
                    pack.id,
                    pack.name,
                    pack.variants.len()
                );
                packs.push(Arc::new(pack));
            }
            Err(e) => {
                tracing::warn!("NAM パックを外す（{}）: {e:#}", dir.display());
            }
        }
    }
    packs
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    const MAX_BLOCK: usize = 512;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let n = SEQ.fetch_add(1, AtomicOrdering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("vertfx-nampack-{label}-{}-{n}", std::process::id()));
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

    fn fixture_bytes(name: &str) -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/nam")
            .join(name);
        std::fs::read(path).unwrap()
    }

    fn make_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            for (name, data) in files {
                zw.start_file(*name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn imports_multiple_nams_strips_common_dir_and_ignores_metadata() {
        let dir = TempDir::new("multi");
        let lstm = fixture_bytes("lstm.nam");
        let wn = fixture_bytes("wavenet.nam");
        let zip = make_zip(&[
            ("__MACOSX/._gain10.nam", b"junk"),
            ("Tone3000-Twin/.DS_Store", b"junk"),
            ("Tone3000-Twin/README.txt", b"hello"),
            ("Tone3000-Twin/gain10.nam", &wn),
            ("Tone3000-Twin/gain2.nam", &lstm),
            ("Tone3000-Twin/._hidden.nam", b"junk"),
        ]);

        let res = import_nam_pack_zip(
            dir.path(),
            Some("Fender Twin Reverb.zip"),
            &zip,
            MAX_BLOCK,
            &HashSet::new(),
        )
        .unwrap();
        let pack = res.pack;
        assert!(res.skipped.is_empty());

        assert_eq!(pack.id, "fender-twin-reverb");
        assert_eq!(pack.name, "Fender Twin Reverb");
        assert_eq!(pack.variant_labels(), vec!["gain2.nam", "gain10.nam"]);
        assert_eq!(pack.variants[0].file, "0000.nam");
        assert_eq!(pack.variants[1].file, "0001.nam");

        // 再起動相当の読み込み
        let loaded = load_nam_packs(dir.path());
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, pack.id);
        assert_eq!(loaded[0].variant_labels(), vec!["gain2.nam", "gain10.nam"]);
        let m0 = loaded[0].load_variant(0, MAX_BLOCK).unwrap();
        let m1 = loaded[0].load_variant(1, MAX_BLOCK).unwrap();
        assert_eq!(m0.info.architecture, "LSTM");
        assert_eq!(m1.info.architecture, "WaveNet");
    }

    #[test]
    fn imports_single_nam_and_deduplicates_pack_ids() {
        let dir = TempDir::new("dup-id");
        let lstm = fixture_bytes("lstm.nam");
        let zip = make_zip(&[("solo.nam", &lstm)]);

        let mut existing = HashSet::new();
        let p1 = import_nam_pack_zip(dir.path(), Some("MyAmp.zip"), &zip, MAX_BLOCK, &existing)
            .unwrap()
            .pack;
        existing.insert(p1.id.clone());
        let p2 = import_nam_pack_zip(dir.path(), Some("MyAmp.zip"), &zip, MAX_BLOCK, &existing)
            .unwrap()
            .pack;

        assert_eq!(p1.id, "myamp");
        assert_eq!(p2.id, "myamp-2");
        assert_eq!(p1.variant_labels(), vec!["solo.nam"]);
        assert_eq!(load_nam_packs(dir.path()).len(), 2);
    }

    #[test]
    fn keeps_relative_paths_when_nested_dirs_differ() {
        let dir = TempDir::new("nested");
        let lstm = fixture_bytes("lstm.nam");
        let wn = fixture_bytes("wavenet.nam");
        let zip = make_zip(&[("Amp/Clean/gain5.nam", &lstm), ("Amp/Lead/gain5.nam", &wn)]);

        let pack = import_nam_pack_zip(
            dir.path(),
            Some("Amp.zip"),
            &zip,
            MAX_BLOCK,
            &HashSet::new(),
        )
        .unwrap()
        .pack;
        assert_eq!(
            pack.variant_labels(),
            vec!["Clean/gain5.nam", "Lead/gain5.nam"]
        );
    }

    #[test]
    fn skips_invalid_and_wrong_sr_entries_when_valid_entry_exists() {
        let dir = TempDir::new("partial-skip");
        let lstm = fixture_bytes("lstm.nam");
        let mut v: serde_json::Value = serde_json::from_slice(&lstm).unwrap();
        v["sample_rate"] = serde_json::json!(44100.0);
        let sr44 = serde_json::to_vec(&v).unwrap();

        let mixed = make_zip(&[
            ("ok.nam", &lstm),
            ("bad.nam", b"{broken json"),
            ("sr44100.nam", &sr44),
        ]);
        let res = import_nam_pack_zip(
            dir.path(),
            Some("Mixed.zip"),
            &mixed,
            MAX_BLOCK,
            &HashSet::new(),
        )
        .unwrap();
        assert_eq!(res.pack.variant_labels(), vec!["ok.nam"]);
        assert_eq!(res.skipped.len(), 2);
        let skipped_labels: Vec<&str> = res.skipped.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(skipped_labels, vec!["bad.nam", "sr44100.nam"]);
    }

    #[test]
    fn rejects_path_traversal_empty_all_invalid_and_wrong_sr_without_leftovers() {
        let dir = TempDir::new("reject");
        let lstm = fixture_bytes("lstm.nam");

        let traversal = make_zip(&[("../evil.nam", &lstm)]);
        assert!(
            import_nam_pack_zip(
                dir.path(),
                Some("evil.zip"),
                &traversal,
                MAX_BLOCK,
                &HashSet::new()
            )
            .is_err()
        );

        let no_nam = make_zip(&[("notes.txt", b"no models here")]);
        assert!(
            import_nam_pack_zip(
                dir.path(),
                Some("empty.zip"),
                &no_nam,
                MAX_BLOCK,
                &HashSet::new()
            )
            .is_err()
        );

        let all_bad = make_zip(&[("bad.nam", b"{broken json")]);
        let err = import_nam_pack_zip(
            dir.path(),
            Some("broken.zip"),
            &all_bad,
            MAX_BLOCK,
            &HashSet::new(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("bad.nam"), "got: {err}");

        let mut v: serde_json::Value = serde_json::from_slice(&lstm).unwrap();
        v["sample_rate"] = serde_json::json!(44100.0);
        let sr44 = serde_json::to_vec(&v).unwrap();
        let wrong_sr = make_zip(&[("sr44100.nam", &sr44)]);
        assert!(
            import_nam_pack_zip(
                dir.path(),
                Some("sr44.zip"),
                &wrong_sr,
                MAX_BLOCK,
                &HashSet::new()
            )
            .is_err()
        );

        assert!(load_nam_packs(dir.path()).is_empty());
        let packs_dir = dir.path().join(PACKS_SUBDIR);
        if packs_dir.exists() {
            assert_eq!(std::fs::read_dir(packs_dir).unwrap().count(), 0);
        }
    }

    #[test]
    fn display_name_handles_multibyte_filenames_without_panicking() {
        assert_eq!(display_name_from_filename(Some("アンプ")), "アンプ");
        assert_eq!(display_name_from_filename(Some("アンプ.zip")), "アンプ");
        assert_eq!(display_name_from_filename(Some("あ.ZIP")), "あ");
        assert_eq!(display_name_from_filename(Some("dir/日本語.zip")), "日本語");
        assert_eq!(display_name_from_filename(Some(".zip")), "NAM パック");
        assert_eq!(display_name_from_filename(Some("")), "NAM パック");
        assert_eq!(display_name_from_filename(None), "NAM パック");
    }

    #[test]
    fn enforces_archive_entry_nam_entry_and_single_size_limits() {
        let dir = TempDir::new("limits");
        let lstm = fixture_bytes("lstm.nam");

        // エントリ総数上限超過
        let many_names: Vec<String> = (0..=MAX_ARCHIVE_ENTRIES)
            .map(|i| format!("note-{i}.txt"))
            .collect();
        let many_entries: Vec<(&str, &[u8])> = many_names
            .iter()
            .map(|s| (s.as_str(), b"x".as_slice()))
            .collect();
        let too_many_archive = make_zip(&many_entries);
        let err = import_nam_pack_zip(
            dir.path(),
            Some("many.zip"),
            &too_many_archive,
            MAX_BLOCK,
            &HashSet::new(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("多すぎ"), "got: {err}");

        // .nam 件数上限超過
        let nam_names: Vec<String> = (0..=MAX_NAM_ENTRIES)
            .map(|i| format!("m-{i}.nam"))
            .collect();
        let nam_entries: Vec<(&str, &[u8])> = nam_names
            .iter()
            .map(|s| (s.as_str(), lstm.as_slice()))
            .collect();
        let too_many_nams = make_zip(&nam_entries);
        let err = import_nam_pack_zip(
            dir.path(),
            Some("many-nams.zip"),
            &too_many_nams,
            MAX_BLOCK,
            &HashSet::new(),
        )
        .unwrap_err();
        assert!(err.to_string().contains(".nam"), "got: {err}");

        // 単一 .nam 展開後サイズ上限超過（deflate 圧縮された空白列で高速に再現）
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("bomb.nam", opts).unwrap();
            let chunk = vec![b' '; 64 * 1024];
            let target = (MAX_SINGLE_NAM_BYTES as usize) + 1;
            let mut written = 0;
            while written < target {
                let n = (target - written).min(chunk.len());
                zw.write_all(&chunk[..n]).unwrap();
                written += n;
            }
            zw.finish().unwrap();
        }
        let err = import_nam_pack_zip(
            dir.path(),
            Some("bomb.zip"),
            &buf.into_inner(),
            MAX_BLOCK,
            &HashSet::new(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("大きすぎ"), "got: {err}");
    }

    #[test]
    fn rejects_encrypted_zip_entry() {
        let dir = TempDir::new("encrypted");
        let lstm = fixture_bytes("lstm.nam");
        // 有効な ZIP のローカルヘッダ・セントラルディレクトリの暗号化ビット（flag bit 0）を立てる
        let mut raw = make_zip(&[("secret.nam", &lstm)]);
        assert!(raw.len() > 8);
        raw[6] |= 0x01; // local file header general purpose bit flag
        if let Some(pos) = raw.windows(4).position(|w| w == b"PK\x01\x02") {
            raw[pos + 8] |= 0x01; // central directory general purpose bit flag
        }
        let err = import_nam_pack_zip(
            dir.path(),
            Some("secret.zip"),
            &raw,
            MAX_BLOCK,
            &HashSet::new(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("暗号化"), "got: {err}");
    }

    #[test]
    fn skips_non_utf8_crc_bad_nam_and_ignores_unsupported_non_nam_entries() {
        let dir = TempDir::new("partial-binary-skip");
        let lstm = fixture_bytes("lstm.nam");

        // 正常な .nam + 非 UTF-8 の .nam + CRC 不一致の .nam + 非対応圧縮方式の README.txt
        let mut raw = make_zip(&[
            ("Amp/ok.nam", &lstm),
            ("Amp/binary.nam", &[0xff, 0xfe, 0xfd, 0x80]),
            ("Amp/crc_bad.nam", &lstm),
            ("Amp/README.txt", b"ignored non-nam file"),
        ]);

        // crc_bad.nam のローカルヘッダとセントラルディレクトリの CRC を壊す
        let target_name = b"Amp/crc_bad.nam";
        let mut patched = 0;
        for pos in 0..raw.len().saturating_sub(46) {
            if &raw[pos..pos + 4] == b"PK\x03\x04" {
                let name_len = u16::from_le_bytes([raw[pos + 26], raw[pos + 27]]) as usize;
                let extra_len = u16::from_le_bytes([raw[pos + 28], raw[pos + 29]]) as usize;
                let start = pos + 30;
                if start + name_len <= raw.len() && &raw[start..start + name_len] == target_name {
                    raw[pos + 14] ^= 0xff;
                    patched += 1;
                }
                let _ = extra_len;
            } else if &raw[pos..pos + 4] == b"PK\x01\x02" {
                let name_len = u16::from_le_bytes([raw[pos + 28], raw[pos + 29]]) as usize;
                let start = pos + 46;
                if start + name_len <= raw.len() && &raw[start..start + name_len] == target_name {
                    raw[pos + 16] ^= 0xff;
                    patched += 1;
                }
            }
        }
        assert_eq!(patched, 2, "crc_bad.nam の両ヘッダの CRC を壊すはず");

        // README.txt の圧縮方式を未対応の 99 に書き換える
        let readme_name = b"Amp/README.txt";
        let mut readme_patched = 0;
        for pos in 0..raw.len().saturating_sub(46) {
            if &raw[pos..pos + 4] == b"PK\x03\x04" {
                let name_len = u16::from_le_bytes([raw[pos + 26], raw[pos + 27]]) as usize;
                let start = pos + 30;
                if start + name_len <= raw.len() && &raw[start..start + name_len] == readme_name {
                    raw[pos + 8] = 99;
                    raw[pos + 9] = 0;
                    readme_patched += 1;
                }
            } else if &raw[pos..pos + 4] == b"PK\x01\x02" {
                let name_len = u16::from_le_bytes([raw[pos + 28], raw[pos + 29]]) as usize;
                let start = pos + 46;
                if start + name_len <= raw.len() && &raw[start..start + name_len] == readme_name {
                    raw[pos + 10] = 99;
                    raw[pos + 11] = 0;
                    readme_patched += 1;
                }
            }
        }
        assert_eq!(
            readme_patched, 2,
            "README.txt の両ヘッダの圧縮方式を書き換えるはず"
        );

        let res = import_nam_pack_zip(
            dir.path(),
            Some("MixedBin.zip"),
            &raw,
            MAX_BLOCK,
            &HashSet::new(),
        )
        .unwrap();
        assert_eq!(res.pack.variant_labels(), vec!["ok.nam"]);
        let skipped_labels: Vec<&str> = res.skipped.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(skipped_labels, vec!["binary.nam", "crc_bad.nam"]);
        assert!(res.skipped[0].reason.contains("UTF-8"));
        assert!(res.skipped[1].reason.contains("展開できませんでした"));
    }

    #[test]
    fn skips_corrupted_pack_and_removes_leftover_staging_on_startup() {
        let dir = TempDir::new("corrupt");
        let bad = dir.path().join(PACKS_SUBDIR).join("broken-pack");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join(MANIFEST_FILE), "{not json").unwrap();

        let staging = dir.path().join(PACKS_SUBDIR).join(".staging-leftover");
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join("0000.nam"), "partial").unwrap();

        assert!(load_nam_packs(dir.path()).is_empty());
        assert!(
            !staging.exists(),
            "残った .staging-* ディレクトリを削除すべき"
        );
        assert!(
            bad.exists(),
            "通常の壊れたパックディレクトリは勝手に消さない"
        );
    }
}
