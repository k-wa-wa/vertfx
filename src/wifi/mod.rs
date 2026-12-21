//! Wi-Fi 管理（NetworkManager / `nmcli` の呼び出しと状態管理）。
//!
//! D-Bus クレート（zbus 等）を直接増やさず `nmcli` を呼び出す方式を採る。
//! 理由: 実機の SSH 調査と全く同じコマンド・出力を扱い、WPA2-PSK の秘密鍵保存
//! （`/etc/NetworkManager/system-connections/`）やプロファイル管理を NetworkManager に
//! 一任でき、polkit の権限判定も同じ経路で働くためである。

pub mod fake;
pub mod nmcli;
pub mod watch;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use self::fake::{FakeWifiMode, FakeWifiState};

pub const AP_CON_NAME: &str = "vertfx-ap";
pub const AP_IP: &str = "192.168.4.1";
pub const AP_IP_CIDR: &str = "192.168.4.1/24";
pub const DEFAULT_IFACE: &str = "wlan0";
pub const DEFAULT_RUN_DIR: &str = "/run/vertfx-wifi";

const SCAN_CACHE_FILE: &str = "wifi-scan.json";
const AP_ERROR_FILE: &str = "ap-error.json";
const ERROR_FILE: &str = "wifi-error.json";
const SWITCHING_FILE: &str = "wifi-switching";
const MANUAL_AP_FILE: &str = "manual-ap";
const AP_ACTIVE_FILE: &str = "ap-active";

/// 現在の Wi-Fi 動作状態。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WifiMode {
    Ap,
    Client,
    Disconnected,
    Unavailable,
}

/// スキャンで見つかった周辺の Wi-Fi ネットワーク。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub security: String,
    pub in_use: bool,
}

/// NetworkManager に保存済みの Wi-Fi 接続先（AP 用の `vertfx-ap` は含めない）。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SavedWifi {
    pub uuid: String,
    pub name: String,
    pub ssid: String,
    pub active: bool,
}

/// Wi-Fi エラーの種別（画面が見出しを切り替えるために使う）。
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum WifiErrorKind {
    #[default]
    Client,
    Ap,
}

/// 直前の接続切り替えや AP 起動が失敗した理由。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct WifiErrorInfo {
    pub ssid: String,
    pub reason: String,
    pub at: u64,
    #[serde(default)]
    pub kind: WifiErrorKind,
}

/// サーバー → UI へ返す Wi-Fi 全体の状態。
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct WifiState {
    pub available: bool,
    pub unavailable_reason: Option<String>,
    pub mode: WifiMode,
    pub manual_ap: bool,
    pub active_ssid: Option<String>,
    pub ap_ssid: Option<String>,
    pub ap_passphrase: Option<String>,
    pub switching_to: Option<String>,
    pub ip: Option<String>,
    pub networks: Vec<WifiNetwork>,
    pub scanned_at: Option<u64>,
    pub scan_from_cache: bool,
    pub scan_note: Option<String>,
    pub saved: Vec<SavedWifi>,
    pub last_error: Option<WifiErrorInfo>,
}

/// 接続・保存の依頼。
#[derive(Deserialize, Clone, Debug)]
pub struct ConnectRequest {
    pub ssid: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub hidden: bool,
}

/// 既存プロファイルへの切り替え依頼。
#[derive(Deserialize, Clone, Debug)]
pub struct UseSavedRequest {
    pub uuid: String,
}

/// スキャン結果のキャッシュ（AP 開始前に取得した一覧を保持する）。
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ScanCache {
    pub scanned_at: u64,
    pub networks: Vec<WifiNetwork>,
}

/// Wi-Fi 操作の設定（環境変数でテスト・擬似モード用に差し替えられる）。
#[derive(Clone, Debug)]
pub struct WifiConfig {
    pub iface: String,
    pub run_dir: PathBuf,
    pub fake: Option<Arc<Mutex<FakeWifiState>>>,
    switch_lock: Arc<tokio::sync::Mutex<()>>,
}

impl Default for WifiConfig {
    fn default() -> Self {
        let iface = std::env::var("VERTFX_WIFI_IFACE")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_IFACE.to_string());
        let run_dir = std::env::var("VERTFX_WIFI_RUN_DIR")
            .ok()
            .filter(|s| !s.is_empty())
            .map_or_else(|| PathBuf::from(DEFAULT_RUN_DIR), PathBuf::from);
        Self {
            iface,
            run_dir,
            fake: None,
            switch_lock: Arc::default(),
        }
    }
}

impl WifiConfig {
    /// プロファイルを変更する前から非同期の切り替え完了まで、同時に一つだけ受け付ける。
    pub fn try_switch_lock(&self) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        let guard = self.switch_lock.clone().try_lock_owned().ok()?;
        let busy = match &self.fake {
            Some(fake) => fake.lock().unwrap().switching_to.is_some(),
            None => switching_to(&self.run_dir).is_some(),
        };
        (!busy).then_some(guard)
    }

    /// 環境変数から設定を読む（`VERTFX_WIFI_FAKE=ap|client` の検証を含む）。
    pub fn from_env() -> Result<Self> {
        let mut cfg = Self::default();
        if let Ok(raw) = std::env::var("VERTFX_WIFI_FAKE")
            && !raw.trim().is_empty()
        {
            let mode = FakeWifiMode::parse(&raw)?;
            tracing::info!("Wi-Fi 擬似モード（VERTFX_WIFI_FAKE={raw}）で起動する");
            cfg.fake = Some(Arc::new(Mutex::new(FakeWifiState::new(mode))));
        }
        Ok(cfg)
    }
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Wi-Fi QR コード（`WIFI:T:WPA;S:...;P:...;;`）の規格どおりに特殊文字をエスケープする。
pub fn escape_wifi_qr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' | ';' | ',' | ':' | '"' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// SSID を検証する（空文字・制御文字・32 バイト超を拒否する）。
pub fn validate_ssid(ssid: &str) -> Result<String> {
    let trimmed = ssid.trim();
    if trimmed.is_empty() {
        bail!("SSID を入力してください");
    }
    if trimmed.len() > 32 {
        bail!("SSID は 32 バイト以内で入力してください");
    }
    if trimmed.chars().any(char::is_control) {
        bail!("SSID に制御文字は使えません");
    }
    Ok(trimmed.to_string())
}

/// WPA2 パスフレーズを検証する（空ならオープンネットワークとして扱う）。
pub fn validate_password(password: &str) -> Result<()> {
    if password.is_empty() {
        return Ok(());
    }
    if password
        .chars()
        .any(|c| c == '\n' || c == '\r' || c == '\0')
    {
        bail!("パスワードに改行や制御文字は使えません");
    }
    let len = password.len();
    let is_64_hex = len == 64 && password.chars().all(|c| c.is_ascii_hexdigit());
    if !(8..=63).contains(&len) && !is_64_hex {
        bail!("パスワードは 8〜63 文字で入力してください（公開ネットワークの場合は空欄）");
    }
    Ok(())
}

/// `nmcli connection up` のエラー出力を人間向けの理由に整える。
pub fn friendly_connect_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("secrets were required")
        || lower.contains("no secrets")
        || lower.contains("802-11-wireless-security.psk")
        || lower.contains("wrong password")
        || lower.contains("4-way handshake")
    {
        return "パスワードが合っていない可能性があります（認証に失敗しました）".into();
    }
    if lower.contains("no network with ssid") || lower.contains("ssid not found") {
        return "指定した Wi-Fi（SSID）が見つかりませんでした".into();
    }
    if lower.contains("timeout") || lower.contains("expired") {
        return "接続がタイムアウトしました（電波が弱い、またはパスワードが違う可能性があります）"
            .into();
    }
    if raw.trim().is_empty() {
        return "接続に失敗しました".into();
    }
    format!("接続に失敗しました: {}", raw.trim())
}

fn write_atomic_json<T: Serialize>(dir: &Path, file: &str, value: &T) -> Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join(file);
    let tmp = dir.join(format!(".{file}.{}.tmp", std::process::id()));
    let body = serde_json::to_vec_pretty(value)?;
    fs::write(&tmp, body)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o664));
    }
    fs::rename(&tmp, &path)?;
    Ok(())
}

fn read_json_opt<T: for<'de> Deserialize<'de>>(dir: &Path, file: &str) -> Option<T> {
    let path = dir.join(file);
    let data = fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

pub fn save_scan_cache(run_dir: &Path, networks: &[WifiNetwork]) -> Result<ScanCache> {
    let cache = ScanCache {
        scanned_at: unix_now(),
        networks: networks.to_vec(),
    };
    write_atomic_json(run_dir, SCAN_CACHE_FILE, &cache)?;
    Ok(cache)
}

pub fn load_scan_cache(run_dir: &Path) -> Option<ScanCache> {
    read_json_opt(run_dir, SCAN_CACHE_FILE)
}

pub fn save_error_info(run_dir: &Path, ssid: &str, reason: &str) -> Result<WifiErrorInfo> {
    save_error_file(run_dir, ERROR_FILE, ssid, reason, WifiErrorKind::Client)
}

fn save_ap_error_info(run_dir: &Path, ssid: &str, reason: &str) -> Result<WifiErrorInfo> {
    save_error_file(run_dir, AP_ERROR_FILE, ssid, reason, WifiErrorKind::Ap)
}

fn save_error_file(
    run_dir: &Path,
    file: &str,
    ssid: &str,
    reason: &str,
    kind: WifiErrorKind,
) -> Result<WifiErrorInfo> {
    let info = WifiErrorInfo {
        ssid: ssid.to_string(),
        reason: reason.to_string(),
        at: unix_now(),
        kind,
    };
    write_atomic_json(run_dir, file, &info)?;
    Ok(info)
}

pub fn load_error_info(run_dir: &Path) -> Option<WifiErrorInfo> {
    read_json_opt(run_dir, ERROR_FILE)
}

/// 監視が接続失敗を検出するファイルには AP 自体の起動失敗を混ぜない。
fn display_error(run_dir: &Path) -> Option<WifiErrorInfo> {
    let client = load_error_info(run_dir);
    let ap: Option<WifiErrorInfo> = read_json_opt(run_dir, AP_ERROR_FILE);
    match (client, ap) {
        (Some(mut client), Some(ap)) => {
            if ap.reason.trim().is_empty() {
                client.reason.push_str("。AP を起動できませんでした");
            } else {
                client
                    .reason
                    .push_str(&format!("。AP を起動できませんでした: {}", ap.reason));
            }
            Some(client)
        }
        (client, ap) => client.or(ap),
    }
}

fn clear_ap_error(run_dir: &Path) {
    if let Err(e) = fs::remove_file(run_dir.join(AP_ERROR_FILE))
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::error!("AP 起動失敗理由の解除に失敗: {e}");
    }
}

pub fn clear_error_info(run_dir: &Path) {
    clear_ap_error(run_dir);
    let _ = fs::remove_file(run_dir.join(ERROR_FILE));
}

pub fn clear_error_info_for(cfg: &WifiConfig) {
    if let Some(fake) = &cfg.fake {
        fake.lock().unwrap().dismiss_error();
        return;
    }
    clear_error_info(&cfg.run_dir);
}

/// 応答前から切り替え先を共有する。異常終了で残った指定は 60 秒で無効にする。
pub fn begin_switch(cfg: &WifiConfig, ssid: &str) -> Result<()> {
    if let Some(fake) = &cfg.fake {
        let mut state = fake.lock().unwrap();
        state.switching_to = Some(ssid.to_owned());
        state.dismiss_error();
        return Ok(());
    }
    write_atomic_json(&cfg.run_dir, SWITCHING_FILE, &(unix_now(), ssid))
        .context("Wi-Fi の切り替えを開始できませんでした")?;
    clear_error_info(&cfg.run_dir);
    Ok(())
}

fn switching_to(run_dir: &Path) -> Option<String> {
    switching_to_at(run_dir, unix_now())
}

fn switching_to_at(run_dir: &Path, now: u64) -> Option<String> {
    let (ts, ssid): (u64, String) = read_json_opt(run_dir, SWITCHING_FILE)?;
    (now.saturating_sub(ts) < 60).then_some(ssid)
}

fn ap_passphrase() -> Result<String> {
    let value =
        std::env::var("VERTFX_AP_PASSPHRASE").context("AP のパスワードが設定されていません")?;
    if !(8..=63).contains(&value.len()) {
        bail!("AP のパスワードの長さが正しくありません");
    }
    Ok(value)
}

/// /run の手動指定を監視サービスが拾う。
pub fn request_manual_ap(cfg: &WifiConfig) -> Result<()> {
    if let Some(fake) = &cfg.fake {
        let mut state = fake.lock().unwrap();
        if state.switching_to.is_some() {
            bail!("Wi-Fi を切り替え中です");
        }
        state.activate_ap();
        return Ok(());
    }
    if switching_to(&cfg.run_dir).is_some() {
        bail!("Wi-Fi を切り替え中です");
    }
    ap_passphrase()?;
    mark_manual_ap(&cfg.run_dir)
}

// サーバーの再依頼と監視の照合・更新を直列化する。置き換わる指定ファイルではなく
// 両プロセスで共有するディレクトリをロックする。
fn lock_manual_ap(run_dir: &Path) -> Result<fs::File> {
    let dir = fs::File::open(run_dir).context("AP モードの切り替え準備に失敗しました")?;
    dir.lock()
        .context("AP モードの切り替え準備に失敗しました")?;
    Ok(dir)
}

fn manual_ap_request(run_dir: &Path) -> Result<Option<u128>> {
    match fs::read(run_dir.join(MANUAL_AP_FILE)) {
        Ok(data) => Ok(Some(
            serde_json::from_slice(&data).context("AP モード設定の形式が正しくありません")?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).context("AP モード設定を読み取れませんでした"),
    }
}

fn mark_manual_ap(run_dir: &Path) -> Result<()> {
    let _lock = lock_manual_ap(run_dir)?;
    let request = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("AP の起動を依頼できませんでした")?
        .as_nanos();
    write_atomic_json(run_dir, MANUAL_AP_FILE, &request)
        .context("AP の起動を依頼できませんでした")?;
    clear_error_info(run_dir);
    Ok(())
}

fn update_manual_ap_if_current(
    run_dir: &Path,
    request: u128,
    update: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let _lock = lock_manual_ap(run_dir)?;
    if manual_ap_request(run_dir)? == Some(request) {
        update()?;
    }
    Ok(())
}

/// 無線が利用できないときも手動指定を取り消せるようにする。失敗理由は残す。
pub fn cancel_manual_ap(cfg: &WifiConfig) -> Result<()> {
    if let Some(fake) = &cfg.fake {
        fake.lock().unwrap().cancel_manual_ap();
        return Ok(());
    }
    let _lock = lock_manual_ap(&cfg.run_dir)?;
    remove_manual_ap(&cfg.run_dir)
}

fn remove_manual_ap(run_dir: &Path) -> Result<()> {
    match fs::remove_file(run_dir.join(MANUAL_AP_FILE)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).context("AP モードを解除できませんでした"),
    }
}

pub fn set_ap_active_marker(run_dir: &Path, active: bool) {
    let path = run_dir.join(AP_ACTIVE_FILE);
    if active {
        let _ = fs::create_dir_all(run_dir);
        let _ = fs::write(&path, "1");
    } else {
        let _ = fs::remove_file(&path);
    }
}

/// 現在 AP モードが動作中かを高速に判定する（captive portal リダイレクト用）。
pub fn is_ap_active(cfg: &WifiConfig) -> bool {
    if cfg.fake.is_some() {
        return false;
    }
    cfg.run_dir.join(AP_ACTIVE_FILE).exists()
}

/// Wi-Fi 操作が利用可能かを判定する（擬似モード時は常に利用可能）。
pub fn check_available(cfg: &WifiConfig) -> Result<(), String> {
    if cfg.fake.is_some() {
        return Ok(());
    }
    nmcli::check_nm_available(&cfg.iface)
}

fn unavailable_state(cfg: &WifiConfig, reason: String) -> WifiState {
    WifiState {
        available: false,
        manual_ap: cfg.run_dir.join(MANUAL_AP_FILE).exists(),
        unavailable_reason: Some(reason),
        mode: WifiMode::Unavailable,
        active_ssid: None,
        ap_ssid: None,
        ap_passphrase: None,
        switching_to: None,
        ip: None,
        networks: Vec::new(),
        scanned_at: None,
        scan_from_cache: false,
        scan_note: None,
        saved: Vec::new(),
        last_error: None,
    }
}

/// 保存済みの Wi-Fi プロファイル一覧を返す（AP 用プロファイルは除く）。
pub fn list_saved_wifi() -> Result<Vec<SavedWifi>> {
    list_saved_wifi_with(nmcli::run_nmcli)
}

fn list_saved_wifi_with(run: impl Fn(&[&str]) -> Result<String>) -> Result<Vec<SavedWifi>> {
    let out = run(&["-t", "-f", "UUID,NAME,TYPE,DEVICE", "connection", "show"])
        .context("保存済みの Wi-Fi 一覧を取得できませんでした")?;
    let mut saved = Vec::new();
    for item in nmcli::parse_connection_list(&out) {
        if item.conn_type != "802-11-wireless" || item.name == AP_CON_NAME {
            continue;
        }
        let Some((ssid, mode)) = nmcli::connection_wifi_props(&item.uuid) else {
            continue;
        };
        if mode == "ap" || ssid.is_empty() {
            continue;
        }
        saved.push(SavedWifi {
            uuid: item.uuid,
            name: item.name,
            ssid,
            active: item.device.is_some(),
        });
    }
    saved.sort_by(|a, b| b.active.cmp(&a.active).then_with(|| a.ssid.cmp(&b.ssid)));
    Ok(saved)
}

/// 現在の Wi-Fi 状態を取得する。`force_rescan` が true なら周辺をスキャンする。
pub fn get_state(cfg: &WifiConfig, force_rescan: bool) -> WifiState {
    if let Some(fake) = &cfg.fake {
        return fake.lock().unwrap().get_state(force_rescan);
    }
    if let Err(reason) = nmcli::check_nm_available(&cfg.iface) {
        return unavailable_state(cfg, reason);
    }

    let switching_to = switching_to(&cfg.run_dir);
    let dev = match nmcli::device_status(&cfg.iface) {
        Ok(d) => d,
        Err(e) => return unavailable_state(cfg, format!("Wi-Fi の状態を取得できません: {e:#}")),
    };

    let (mode, active_ssid, ap_ssid) = match (dev.state.as_str(), dev.connection.as_deref()) {
        ("connected", Some(AP_CON_NAME)) => {
            let ap = nmcli::connection_wifi_props(AP_CON_NAME)
                .map(|(s, _)| s)
                .filter(|s| !s.is_empty())
                .or_else(|| nmcli::read_ap_ssid(&cfg.iface).ok());
            (WifiMode::Ap, None, ap)
        }
        ("connected", Some(con_name)) => {
            let ssid = nmcli::connection_wifi_props(con_name)
                .map(|(s, _)| s)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| con_name.to_string());
            (WifiMode::Client, Some(ssid), None)
        }
        _ => (WifiMode::Disconnected, None, None),
    };

    let ip = nmcli::device_ipv4(&cfg.iface).or_else(|| {
        if mode == WifiMode::Ap {
            Some(AP_IP.to_string())
        } else {
            None
        }
    });

    let (networks, scanned_at, scan_from_cache, scan_note) =
        resolve_scan_networks(cfg, &mode, force_rescan);

    let saved = match list_saved_wifi() {
        Ok(list) => list,
        Err(e) => {
            tracing::warn!("保存済み Wi-Fi の一覧取得に失敗: {e:#}");
            Vec::new()
        }
    };

    let last_error = display_error(&cfg.run_dir);

    WifiState {
        available: true,
        manual_ap: cfg.run_dir.join(MANUAL_AP_FILE).exists(),
        unavailable_reason: None,
        switching_to,
        ap_passphrase: if mode == WifiMode::Ap {
            ap_passphrase().ok()
        } else {
            None
        },
        mode,
        active_ssid,
        ap_ssid,
        ip,
        networks,
        scanned_at,
        scan_from_cache,
        scan_note,
        saved,
        last_error,
    }
}

fn resolve_scan_networks(
    cfg: &WifiConfig,
    mode: &WifiMode,
    force_rescan: bool,
) -> (Vec<WifiNetwork>, Option<u64>, bool, Option<String>) {
    let cached = load_scan_cache(&cfg.run_dir);

    // AP 動作中は単一無線ハードウェアでスキャンが失敗したり AP が揺れたりすることがあるため、
    // 明示的な再スキャン時以外は AP 開始前に取ったキャッシュを優先する
    if *mode == WifiMode::Ap && !force_rescan {
        if let Some(c) = cached {
            return (
                c.networks,
                Some(c.scanned_at),
                true,
                Some("AP 動作中のため、AP 開始前に取得した一覧を表示しています".into()),
            );
        }
        if let Ok(list) = nmcli::scan_wifi_list(&cfg.iface, false)
            && !list.is_empty()
        {
            let now = unix_now();
            return (list, Some(now), false, None);
        }
        return (
            Vec::new(),
            None,
            true,
            Some("周辺の一覧を取得できませんでした。SSID を手入力して接続できます。".into()),
        );
    }

    let do_rescan = force_rescan;
    match nmcli::scan_wifi_list(&cfg.iface, do_rescan) {
        Ok(list) if !list.is_empty() => {
            let ts = match save_scan_cache(&cfg.run_dir, &list) {
                Ok(c) => c.scanned_at,
                Err(e) => {
                    tracing::warn!("スキャン結果のキャッシュ保存に失敗: {e:#}");
                    unix_now()
                }
            };
            (list, Some(ts), false, None)
        }
        Ok(_) | Err(_) if cached.is_some() => {
            let c = cached.unwrap();
            let note = if *mode == WifiMode::Ap {
                "AP 動作中のため再スキャンできず、AP 開始前に取得した一覧を表示しています"
            } else {
                "周辺のネットワークが見つからなかったため、直前に取得した一覧を表示しています"
            };
            (c.networks, Some(c.scanned_at), true, Some(note.into()))
        }
        Ok(_) => (Vec::new(), Some(unix_now()), false, None),
        Err(e) => {
            tracing::warn!("Wi-Fi スキャンに失敗: {e:#}");
            (
                Vec::new(),
                None,
                false,
                Some(format!("Wi-Fi のスキャンに失敗しました: {e:#}")),
            )
        }
    }
}

/// 指定した SSID/パスワードを保存（既存プロファイルがあれば更新）し、作成した UUID を返す。
pub fn save_wifi_profile(cfg: &WifiConfig, req: &ConnectRequest) -> Result<(String, String)> {
    if let Some(fake) = &cfg.fake {
        return fake.lock().unwrap().save_profile(req);
    }
    nmcli::check_nm_available(&cfg.iface).map_err(anyhow::Error::msg)?;
    let ssid = validate_ssid(&req.ssid)?;
    validate_password(&req.password)?;

    let saved = list_saved_wifi()?;
    if let Some(existing) = saved.into_iter().find(|c| c.ssid == ssid) {
        return reuse_wifi_profile(existing, req, nmcli::run_nmcli);
    }

    let con_name = unique_con_name(&ssid);
    let hidden = if req.hidden { "yes" } else { "no" };
    let mut args = vec![
        "connection",
        "add",
        "type",
        "wifi",
        "ifname",
        &cfg.iface,
        "con-name",
        &con_name,
        "ssid",
        &ssid,
        "connection.autoconnect",
        "yes",
        "802-11-wireless.hidden",
        hidden,
    ];
    if !req.password.is_empty() {
        args.extend([
            "wifi-sec.key-mgmt",
            "wpa-psk",
            "wifi-sec.psk",
            &req.password,
        ]);
    }
    nmcli::run_nmcli(&args).context("Wi-Fi 設定を保存できませんでした")?;

    let created = list_saved_wifi()?
        .into_iter()
        .find(|c| c.name == con_name || c.ssid == ssid)
        .with_context(|| format!("保存した接続「{ssid}」の情報を取得できませんでした"))?;
    Ok((created.uuid, ssid))
}

/// 空欄は保存済みの認証情報を使う。公開 Wi-Fi に変更する場合は先に設定を削除する。
fn reuse_wifi_profile(
    existing: SavedWifi,
    req: &ConnectRequest,
    run: impl FnOnce(&[&str]) -> Result<String>,
) -> Result<(String, String)> {
    if !req.password.is_empty() {
        // 一覧への掲載有無ではステルス設定を判別できない。既存の値には触れない。
        run(&[
            "connection",
            "modify",
            "uuid",
            &existing.uuid,
            "connection.autoconnect",
            "yes",
            "802-11-wireless-security.key-mgmt",
            "wpa-psk",
            "802-11-wireless-security.psk",
            &req.password,
        ])
        .context("保存済みの Wi-Fi 設定を更新できませんでした")?;
    }
    Ok((existing.uuid, existing.ssid))
}

fn unique_con_name(ssid: &str) -> String {
    let base: String = ssid
        .chars()
        .map(|c| if c.is_control() { '_' } else { c })
        .collect();
    let candidate = format!("vertfx-{base}");
    let existing = nmcli::run_nmcli(&["-t", "-f", "NAME", "connection", "show"])
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect::<Vec<_>>();
    if !existing.iter().any(|n| n == &candidate) {
        return candidate;
    }
    for i in 2..100 {
        let numbered = format!("{candidate}-{i}");
        if !existing.iter().any(|n| n == &numbered) {
            return numbered;
        }
    }
    format!("{candidate}-{}", unix_now())
}

/// 既存プロファイルの UUID を検証して `(uuid, ssid)` を返す。
pub fn lookup_saved_wifi(cfg: &WifiConfig, uuid: &str) -> Result<(String, String)> {
    if let Some(fake) = &cfg.fake {
        return fake.lock().unwrap().lookup_saved(uuid);
    }
    nmcli::check_nm_available(&cfg.iface).map_err(anyhow::Error::msg)?;
    let target = list_saved_wifi()?
        .into_iter()
        .find(|c| c.uuid == uuid)
        .with_context(|| format!("保存済みの Wi-Fi 設定が見つかりません（{uuid}）"))?;
    Ok((target.uuid, target.ssid))
}

/// 保存済み Wi-Fi プロファイルを削除する（AP 用プロファイルは削除できない）。
pub fn delete_saved_wifi(cfg: &WifiConfig, uuid: &str) -> Result<()> {
    if let Some(fake) = &cfg.fake {
        return fake.lock().unwrap().delete_saved(uuid);
    }
    nmcli::check_nm_available(&cfg.iface).map_err(anyhow::Error::msg)?;
    let saved = list_saved_wifi()?;
    if !saved.iter().any(|c| c.uuid == uuid) {
        bail!("指定した Wi-Fi 設定が見つからないか、削除できません");
    }
    nmcli::run_nmcli(&["connection", "delete", "uuid", uuid])
        .context("Wi-Fi 設定を削除できませんでした")?;
    Ok(())
}

/// バックグラウンドで AP を落として指定 Wi-Fi へ切り替える。
/// 失敗時は理由を記録し、監視サービスが即座に AP へ戻せるよう状態を片付ける。
pub async fn switch_to_profile_after_reply(
    cfg: WifiConfig,
    uuid: String,
    ssid: String,
    _guard: tokio::sync::OwnedMutexGuard<()>,
) {
    // 先に HTTP 応答をクライアントへ届け切ってから AP を落とす
    tokio::time::sleep(Duration::from_millis(800)).await;
    if let Some(fake) = &cfg.fake {
        tokio::time::sleep(Duration::from_secs(1)).await;
        tracing::info!("擬似モード: Wi-Fi '{ssid}' へ切り替える");
        fake.lock().unwrap().switch_to(&uuid, &ssid);
        return;
    }
    let _ = tokio::task::spawn_blocking(move || {
        tracing::info!("Wi-Fi '{ssid}' へ切り替える");
        set_ap_active_marker(&cfg.run_dir, false);
        clear_error_info(&cfg.run_dir);

        if let Err(e) = nmcli::run_nmcli(&["connection", "down", AP_CON_NAME]) {
            tracing::debug!("AP 停止のスキップまたは失敗（未起動の可能性）: {e:#}");
        }

        match nmcli::run_nmcli(&["--wait", "25", "connection", "up", "uuid", &uuid]) {
            Ok(_) => {
                if let Err(e) = cancel_manual_ap(&cfg) {
                    tracing::error!("{e:#}");
                }
                clear_error_info(&cfg.run_dir);
                tracing::info!("Wi-Fi '{ssid}' に接続した");
            }
            Err(e) => {
                let reason = friendly_connect_error(&format!("{e:#}"));
                tracing::warn!("Wi-Fi '{ssid}' に接続できなかった: {reason}");
                if let Err(save_err) = save_error_info(&cfg.run_dir, &ssid, &reason) {
                    tracing::error!("接続失敗理由の保存に失敗: {save_err:#}");
                }
            }
        }
        if let Err(e) = fs::remove_file(cfg.run_dir.join(SWITCHING_FILE)) {
            tracing::error!("Wi-Fi 切り替え完了の通知に失敗: {e}");
        }
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_marker_expires_and_manual_ap_is_released_on_success() {
        let dir = std::env::temp_dir().join(format!("vertfx-wifi-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let cfg = WifiConfig {
            run_dir: dir.clone(),
            ..WifiConfig::default()
        };
        let guard = cfg.try_switch_lock().unwrap();
        assert!(cfg.clone().try_switch_lock().is_none());
        begin_switch(&cfg, "Home").unwrap();
        drop(guard);
        assert!(cfg.try_switch_lock().is_none());
        assert_eq!(
            request_manual_ap(&cfg).unwrap_err().to_string(),
            "Wi-Fi を切り替え中です"
        );
        assert!(!dir.join(MANUAL_AP_FILE).exists());
        let (ts, _): (u64, String) = read_json_opt(&dir, SWITCHING_FILE).unwrap();
        assert_eq!(switching_to_at(&dir, ts + 59).as_deref(), Some("Home"));
        assert_eq!(switching_to_at(&dir, ts + 60), None);
        fs::remove_file(dir.join(SWITCHING_FILE)).unwrap();
        let _guard = cfg.try_switch_lock().unwrap();
        mark_manual_ap(&dir).unwrap();
        assert!(dir.join(MANUAL_AP_FILE).exists());
        let client = save_error_info(&dir, "Home", "認証失敗").unwrap();
        assert_eq!(client.kind, WifiErrorKind::Client);
        save_ap_error_info(&dir, "vertfx-ABCD", "Connection activation failed").unwrap();
        let combined = display_error(&dir).unwrap();
        assert_eq!(combined.kind, WifiErrorKind::Client);
        assert_eq!(
            combined.reason,
            "認証失敗。AP を起動できませんでした: Connection activation failed"
        );
        assert_eq!(load_error_info(&dir), Some(client.clone()));
        clear_ap_error(&dir);
        assert_eq!(display_error(&dir), Some(client));
        clear_error_info(&dir);
        save_ap_error_info(&dir, "vertfx-ABCD", "Connection activation failed").unwrap();
        let ap_only = display_error(&dir).unwrap();
        assert_eq!(ap_only.kind, WifiErrorKind::Ap);
        assert_eq!(ap_only.ssid, "vertfx-ABCD");
        assert_eq!(ap_only.reason, "Connection activation failed");
        cancel_manual_ap(&cfg).unwrap();
        assert!(!dir.join(MANUAL_AP_FILE).exists());
        clear_error_info(&dir);
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn wifi_errors_wrap_os_and_nmcli_messages_in_japanese() {
        let missing_dir =
            std::env::temp_dir().join(format!("vertfx-wifi-missing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&missing_dir);
        let lock_err = lock_manual_ap(&missing_dir).unwrap_err();
        let lock_msg = format!("{lock_err:#}");
        assert!(
            lock_msg.starts_with("AP モードの切り替え準備に失敗しました:"),
            "{lock_msg}"
        );
        assert!(
            lock_msg.contains("os error") || lock_msg.contains("No such"),
            "{lock_msg}"
        );

        let file_as_dir =
            std::env::temp_dir().join(format!("vertfx-wifi-notdir-{}", std::process::id()));
        fs::write(&file_as_dir, b"x").unwrap();
        let cfg = WifiConfig {
            run_dir: file_as_dir.clone(),
            ..WifiConfig::default()
        };
        let switch_err = begin_switch(&cfg, "Home").unwrap_err();
        let switch_msg = format!("{switch_err:#}");
        assert!(
            switch_msg.starts_with("Wi-Fi の切り替えを開始できませんでした:"),
            "{switch_msg}"
        );
        let _ = fs::remove_file(&file_as_dir);

        let list_err =
            list_saved_wifi_with(|_| bail!("Error: NetworkManager is not running")).unwrap_err();
        let list_msg = format!("{list_err:#}");
        assert!(
            list_msg.starts_with("保存済みの Wi-Fi 一覧を取得できませんでした:"),
            "{list_msg}"
        );
        assert!(
            list_msg.contains("NetworkManager is not running"),
            "{list_msg}"
        );
    }

    #[test]
    fn previous_ap_failure_cannot_cancel_a_new_request() {
        let dir = std::env::temp_dir().join(format!("vertfx-ap-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        mark_manual_ap(&dir).unwrap();
        let first = manual_ap_request(&dir).unwrap().unwrap();
        mark_manual_ap(&dir).unwrap();
        let second = manual_ap_request(&dir).unwrap().unwrap();
        assert_ne!(first, second);
        update_manual_ap_if_current(&dir, first, || remove_manual_ap(&dir)).unwrap();
        assert_eq!(manual_ap_request(&dir).unwrap(), Some(second));
        update_manual_ap_if_current(&dir, second, || remove_manual_ap(&dir)).unwrap();
        assert_eq!(manual_ap_request(&dir).unwrap(), None);
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn new_password_modifies_saved_uuid_without_changing_hidden() {
        let saved = SavedWifi {
            uuid: "saved-id".into(),
            name: "vertfx-Home".into(),
            ssid: "Home".into(),
            active: false,
        };
        for hidden in [false, true] {
            let req = ConnectRequest {
                ssid: "Home".into(),
                password: "x".repeat(12),
                hidden,
            };
            let mut modified = false;
            let result = reuse_wifi_profile(saved.clone(), &req, |args| {
                assert_eq!(&args[..4], &["connection", "modify", "uuid", "saved-id"]);
                assert!(!args.contains(&"802-11-wireless.hidden"));
                let psk = ["802-11-wireless-security.psk", req.password.as_str()];
                assert!(args.windows(2).any(|pair| pair == psk));
                modified = true;
                Ok(String::new())
            })
            .unwrap();
            assert!(modified);
            assert_eq!(result, ("saved-id".into(), "Home".into()));
        }
    }

    #[test]
    fn empty_password_keeps_saved_profile_without_nmcli_changes() {
        let saved = SavedWifi {
            uuid: "saved-id".into(),
            name: "vertfx-Home".into(),
            ssid: "Home".into(),
            active: false,
        };
        let req = ConnectRequest {
            ssid: "Home".into(),
            password: String::new(),
            hidden: false,
        };
        let result =
            reuse_wifi_profile(saved, &req, |_| panic!("保存済み設定を変更してはいけない"))
                .unwrap();
        assert_eq!(result, ("saved-id".into(), "Home".into()));
    }

    #[test]
    fn escape_wifi_qr_escapes_spec_characters() {
        assert_eq!(escape_wifi_qr(r#"a\b;c,d:e"f"#), r#"a\\b\;c\,d\:e\"f"#);
        assert_eq!(escape_wifi_qr("vertfx-setup"), "vertfx-setup");
    }

    #[test]
    fn validate_ssid_and_password_checks_bounds() {
        assert!(validate_ssid("  ").is_err());
        assert!(validate_ssid("a\nb").is_err());
        assert!(validate_ssid(&"x".repeat(33)).is_err());
        assert_eq!(validate_ssid(" MyWifi ").unwrap(), "MyWifi");

        assert!(validate_password("").is_ok());
        assert!(validate_password("short").is_err());
        assert!(validate_password("12345678").is_ok());
        assert!(validate_password(&"a".repeat(64)).is_ok()); // 64 hex
        assert!(validate_password(&"z".repeat(64)).is_err());
    }

    #[test]
    fn friendly_connect_error_translates_common_cases() {
        assert!(
            friendly_connect_error(
                "Error: Connection activation failed: Secrets were required, but not provided."
            )
            .contains("パスワード")
        );
        assert!(
            friendly_connect_error("Error: No network with SSID 'Foo' found.")
                .contains("見つかりませんでした")
        );
        assert!(friendly_connect_error("Timeout 25 sec expired.").contains("タイムアウト"));
    }
}
