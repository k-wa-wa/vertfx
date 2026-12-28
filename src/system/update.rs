//! OTA 更新要求・進捗状態・ロールバック情報・Release API からのチャンネル一覧取得。

use std::collections::BTreeMap;
use std::fs;
use std::process::Command;

use anyhow::{Context, Result, bail};

use serde::Deserialize;

use super::config::{SystemConfig, UPDATE_REQUEST_TIMEOUT_SECS, unix_now};
use super::settings::{is_valid_commit, is_valid_system_store_path, write_atomic_bytes};
use super::types::{
    ApplyUpdateRequest, ChannelInfo, RollbackInfo, UpdatePhaseState, UpdateRequestFile,
    UpdateStatus,
};

pub(super) fn write_update_request(config: &SystemConfig, req: &ApplyUpdateRequest) -> Result<()> {
    let body = serde_json::to_vec_pretty(&serde_json::json!({
        "channel": req.channel,
        "commit": req.commit,
        "toplevel": req.toplevel,
        "requested_at": unix_now(),
    }))?;
    write_atomic_bytes(
        &config.state_dir,
        &config.update_request_path(),
        &body,
        0o644,
    )
}

pub fn write_update_status(config: &SystemConfig, status: &UpdateStatus) -> Result<()> {
    write_atomic_bytes(
        &config.run_dir,
        &config.update_status_path(),
        &serde_json::to_vec_pretty(status)?,
        0o644,
    )
}

pub(super) fn read_update_status(config: &SystemConfig) -> UpdateStatus {
    read_update_status_at(config, unix_now())
}

pub(super) fn read_update_status_at(config: &SystemConfig, now_secs: u64) -> UpdateStatus {
    let req_path = config.update_request_path();
    if let Ok(raw) = fs::read(&req_path) {
        match serde_json::from_slice::<UpdateRequestFile>(&raw) {
            Ok(req)
                if req.requested_at == 0
                    || now_secs.saturating_sub(req.requested_at) < UPDATE_REQUEST_TIMEOUT_SECS =>
            {
                return UpdateStatus {
                    state: UpdatePhaseState::Running,
                    stage: Some("queued".to_string()),
                    message: Some("更新の準備をしています…".to_string()),
                    error: None,
                    target_commit: Some(req.commit),
                    target_channel: Some(req.channel),
                };
            }
            Ok(req) => {
                tracing::error!(
                    "更新要求（{}）が {} 秒経過しても処理されなかったため破棄する",
                    req.commit,
                    now_secs.saturating_sub(req.requested_at)
                );
                let _ = fs::remove_file(&req_path);
            }
            Err(e) => {
                tracing::error!("更新要求ファイルが破損しているため破棄する: {e:#}");
                let _ = fs::remove_file(&req_path);
            }
        }
    }
    let Ok(bytes) = fs::read(config.update_status_path()) else {
        return UpdateStatus::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub(super) fn read_rollback_info(config: &SystemConfig) -> Option<RollbackInfo> {
    let bytes = fs::read(config.rollback_path()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[derive(Deserialize)]
pub(super) struct ReleasePayload {
    assets: Option<Vec<ReleaseAsset>>,
    assets_url: Option<String>,
}

#[derive(Deserialize, Clone)]
pub(super) struct ReleaseAsset {
    #[serde(default)]
    pub(super) id: u64,
    pub(super) name: String,
    pub(super) browser_download_url: String,
    #[serde(default)]
    pub(super) updated_at: String,
    #[serde(default)]
    pub(super) created_at: String,
}

#[derive(Deserialize)]
pub(super) struct ChannelAssetBody {
    channel: String,
    #[serde(default)]
    pr_number: Option<u64>,
    #[serde(default)]
    pr_title: Option<String>,
    commit: String,
    toplevel: String,
    created_at: String,
}

fn curl_get_text(url: &str) -> Result<String> {
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "10",
            "--max-time",
            "20",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: vertfx-ota",
            url,
        ])
        .output()
        .context("curl を起動できませんでした")?;
    interpret_curl_output(url, out)
}

pub(super) fn interpret_curl_output(url: &str, out: std::process::Output) -> Result<String> {
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            out.status.to_string()
        };
        match out.status.code() {
            Some(22) => bail!("サーバーがエラーを返しました ({url}): {detail}"),
            Some(5..=7) => bail!("サーバーに接続できませんでした ({url}): {detail}"),
            _ => bail!("サーバーから取得できませんでした ({url}): {detail}"),
        }
    }
    String::from_utf8(out.stdout).context("サーバーからの応答を解釈できませんでした")
}

/// 資産名 `channel-master-<commit>.json` または `channel-pr-<番号>-<commit>.json` からチャンネル ID を取り出す。
pub fn parse_channel_asset_name(name: &str) -> Option<String> {
    let stem = name.strip_prefix("channel-")?.strip_suffix(".json")?;
    if let Some(commit) = stem.strip_prefix("master-") {
        if is_valid_commit(commit) {
            return Some("master".to_string());
        }
        return None;
    }
    if let Some(rest) = stem.strip_prefix("pr-")
        && let Some((num, commit)) = rest.split_once('-')
        && !num.is_empty()
        && num.bytes().all(|b| b.is_ascii_digit())
        && is_valid_commit(commit)
    {
        return Some(format!("pr-{num}"));
    }
    None
}

pub(super) fn fetch_channels_from_release(release_api_url: &str) -> Result<Vec<ChannelInfo>> {
    let raw = curl_get_text(release_api_url)?;
    let release: ReleasePayload =
        serde_json::from_str(&raw).context("更新一覧の JSON 解析に失敗しました")?;
    let mut assets = release.assets.unwrap_or_default();

    // GitHub API の /releases/tags/{tag} が 100 件で切られた場合のみ /assets をページング取得する
    if assets.len() >= 100
        && let Some(assets_url) = release.assets_url.as_deref()
    {
        let mut all = Vec::new();
        for page in 1..=10 {
            let sep = if assets_url.contains('?') { '&' } else { '?' };
            let url = format!("{assets_url}{sep}per_page=100&page={page}");
            let page_raw = curl_get_text(&url)?;
            let page_assets: Vec<ReleaseAsset> = serde_json::from_str(&page_raw)
                .context("更新一覧ページの JSON 解析に失敗しました")?;
            let count = page_assets.len();
            all.extend(page_assets);
            if count < 100 {
                break;
            }
        }
        if !all.is_empty() {
            assets = all;
        }
    }

    select_channels_from_assets(&assets, curl_get_text)
}

pub(super) fn select_channels_from_assets<F>(
    assets: &[ReleaseAsset],
    mut fetch: F,
) -> Result<Vec<ChannelInfo>>
where
    F: FnMut(&str) -> Result<String>,
{
    let mut newest_by_channel: BTreeMap<String, &ReleaseAsset> = BTreeMap::new();
    for asset in assets {
        let Some(channel_id) = parse_channel_asset_name(&asset.name) else {
            continue;
        };
        let key_ts = if asset.updated_at.is_empty() {
            &asset.created_at
        } else {
            &asset.updated_at
        };
        match newest_by_channel.get(&channel_id) {
            Some(prev) => {
                let prev_ts = if prev.updated_at.is_empty() {
                    &prev.created_at
                } else {
                    &prev.updated_at
                };
                if (key_ts, asset.id) > (prev_ts, prev.id) {
                    newest_by_channel.insert(channel_id, asset);
                }
            }
            None => {
                newest_by_channel.insert(channel_id, asset);
            }
        }
    }

    let mut channels = Vec::with_capacity(newest_by_channel.len());
    for (channel_id, asset) in newest_by_channel {
        let body_raw = fetch(&asset.browser_download_url)?;
        let body: ChannelAssetBody = serde_json::from_str(&body_raw)
            .with_context(|| format!("{} の JSON 解析に失敗しました", asset.name))?;
        if body.channel != channel_id {
            bail!(
                "{} のチャンネル ({}) がファイル名 ({channel_id}) と一致しません",
                asset.name,
                body.channel
            );
        }
        if !is_valid_commit(&body.commit) || !is_valid_system_store_path(&body.toplevel) {
            bail!("{} の更新データの形式が正しくありません", asset.name);
        }
        let label = match (body.pr_number, body.pr_title.as_deref()) {
            (Some(num), Some(title)) if !title.trim().is_empty() => format!("PR #{num}: {title}"),
            (Some(num), _) => format!("PR #{num}"),
            _ => channel_id.clone(),
        };
        channels.push(ChannelInfo {
            id: channel_id,
            label,
            pr_number: body.pr_number,
            pr_title: body.pr_title,
            commit: body.commit,
            toplevel: body.toplevel,
            created_at: body.created_at,
        });
    }

    channels.sort_by(|a, b| {
        let rank_a = if a.id == "master" {
            (0, 0)
        } else {
            (1, a.pr_number.unwrap_or(u64::MAX))
        };
        let rank_b = if b.id == "master" {
            (0, 0)
        } else {
            (1, b.pr_number.unwrap_or(u64::MAX))
        };
        rank_a.cmp(&rank_b)
    });

    Ok(channels)
}
