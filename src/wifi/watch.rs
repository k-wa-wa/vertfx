//! Wi-Fi の接続状態を監視し、保存済み Wi-Fi へつながらないときに自分の AP を出す処理。
//!
//! 音声スレッドには一切関わらない制御専用のループである。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use super::nmcli::{self, DeviceStatus};
use super::{
    AP_CON_NAME, AP_IP_CIDR, WifiConfig, WifiErrorInfo, clear_error_info, load_error_info,
    save_scan_cache, set_ap_active_marker, switching_to,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkState {
    Client(String),
    Ap,
    Disconnected,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchPhase {
    Searching { since: Instant },
    ManualAp,
    ManualApFailed { since: Instant, request: u128 },
    Client,
    Ap { idle_since: Option<Instant> },
}

pub struct WatchOptions {
    pub iface: String,
    pub run_dir: PathBuf,
    pub ap_passphrase: String,
    pub boot_wait: Duration,
    pub ap_idle: Duration,
    pub poll_interval: Duration,
}

/// 監視ループが外部コマンドを差し替えられるようにする抽象（単体テスト用）。
pub trait WatchBackend {
    fn ensure_ready(&mut self) -> Result<String>;
    fn link_state(&mut self) -> Result<LinkState>;
    fn scan_and_cache(&mut self);
    fn activate_ap(&mut self, ap_ssid: &str) -> Result<()>;
    fn deactivate_ap_and_rescan(&mut self) -> Result<()>;
    fn ap_clients(&mut self) -> Result<usize>;
    fn manual_ap_request(&self) -> Result<Option<u128>>;
    fn cancel_manual_ap(&mut self, request: u128) -> Result<()>;
    fn manual_ap_failed(&mut self, request: u128, ssid: &str, reason: &str);
    fn is_switching(&self) -> bool;
    fn latest_error(&self) -> Option<WifiErrorInfo>;
    fn mark_ap_active(&self, active: bool);
}

pub struct NmWatchBackend {
    pub cfg: WifiConfig,
    pub ap_passphrase: String,
    ap_ssid: Option<String>,
}

impl NmWatchBackend {
    pub fn new(cfg: WifiConfig, ap_passphrase: String) -> Self {
        Self {
            cfg,
            ap_passphrase,
            ap_ssid: None,
        }
    }

    fn ensure_ap_profile(&mut self, ap_ssid: &str) -> Result<()> {
        let needs_recreate = match nmcli::run_nmcli(&[
            "-t",
            "-f",
            "802-11-wireless.ssid,802-11-wireless.mode,connection.autoconnect,ipv4.method,ipv4.addresses",
            "connection",
            "show",
            AP_CON_NAME,
        ]) {
            Ok(out) => {
                !(out.contains(&format!("802-11-wireless.ssid:{ap_ssid}"))
                    && out.contains("802-11-wireless.mode:ap")
                    && out.contains("connection.autoconnect:no")
                    && out.contains("ipv4.method:shared")
                    && out.contains(AP_IP_CIDR))
            }
            Err(_) => true,
        };

        if !needs_recreate {
            return Ok(());
        }

        let _ = nmcli::run_nmcli(&["connection", "delete", AP_CON_NAME]);
        tracing::info!("AP 用プロファイル '{AP_CON_NAME}' (SSID: {ap_ssid}) を作成する");
        nmcli::run_nmcli(&[
            "connection",
            "add",
            "type",
            "wifi",
            "ifname",
            &self.cfg.iface,
            "con-name",
            AP_CON_NAME,
            "autoconnect",
            "no",
            "ssid",
            ap_ssid,
            "802-11-wireless.mode",
            "ap",
            "802-11-wireless.band",
            "bg",
            "802-11-wireless-security.key-mgmt",
            "wpa-psk",
            "802-11-wireless-security.proto",
            "rsn",
            "802-11-wireless-security.pairwise",
            "ccmp",
            "802-11-wireless-security.group",
            "ccmp",
            "802-11-wireless-security.psk",
            &self.ap_passphrase,
            "ipv4.method",
            "shared",
            "ipv4.addresses",
            AP_IP_CIDR,
            "ipv6.method",
            "disabled",
        ])
        .context("AP 用の設定を作成できませんでした")?;
        Ok(())
    }
}

fn classify_device(dev: &DeviceStatus) -> LinkState {
    match (dev.state.as_str(), dev.connection.as_deref()) {
        ("connected", Some(AP_CON_NAME)) => LinkState::Ap,
        ("connected", Some(conn)) => LinkState::Client(conn.to_string()),
        _ => LinkState::Disconnected,
    }
}

impl WatchBackend for NmWatchBackend {
    fn ensure_ready(&mut self) -> Result<String> {
        nmcli::ensure_wifi_radio_on();
        nmcli::check_nm_available(&self.cfg.iface).map_err(anyhow::Error::msg)?;
        let ssid = nmcli::read_ap_ssid(&self.cfg.iface)?;
        self.ensure_ap_profile(&ssid)?;
        self.ap_ssid = Some(ssid.clone());
        Ok(ssid)
    }

    fn link_state(&mut self) -> Result<LinkState> {
        let dev = nmcli::device_status(&self.cfg.iface)?;
        Ok(classify_device(&dev))
    }

    fn scan_and_cache(&mut self) {
        match nmcli::scan_wifi_list(&self.cfg.iface, true) {
            Ok(list) => {
                if let Err(e) = save_scan_cache(&self.cfg.run_dir, &list) {
                    tracing::warn!("Wi-Fi スキャンキャッシュの保存に失敗: {e:#}");
                } else {
                    tracing::info!("周辺 Wi-Fi を {} 件キャッシュした", list.len());
                }
            }
            Err(e) => {
                tracing::warn!("AP 前の Wi-Fi スキャンに失敗: {e:#}");
            }
        }
    }

    fn activate_ap(&mut self, ap_ssid: &str) -> Result<()> {
        self.ensure_ap_profile(ap_ssid)?;
        tracing::info!("自分の AP ({ap_ssid}, {AP_IP_CIDR}) を起動する");
        nmcli::run_nmcli(&["connection", "up", AP_CON_NAME])?;
        Ok(())
    }

    fn deactivate_ap_and_rescan(&mut self) -> Result<()> {
        tracing::info!("AP を停止し、保存済み Wi-Fi を再探索する");
        if let Err(e) = nmcli::run_nmcli(&["connection", "down", AP_CON_NAME]) {
            tracing::warn!("AP 停止時の警告: {e:#}");
        }
        if let Err(e) = nmcli::run_nmcli(&["device", "set", &self.cfg.iface, "autoconnect", "yes"])
        {
            tracing::warn!("autoconnect 有効化の警告: {e:#}");
        }
        if let Err(e) = nmcli::run_nmcli(&["device", "wifi", "rescan", "ifname", &self.cfg.iface]) {
            tracing::warn!("Wi-Fi 再スキャンの警告: {e:#}");
        }
        Ok(())
    }

    fn ap_clients(&mut self) -> Result<usize> {
        nmcli::ap_client_count(&self.cfg.iface)
    }

    fn manual_ap_request(&self) -> Result<Option<u128>> {
        super::manual_ap_request(&self.cfg.run_dir)
    }

    fn cancel_manual_ap(&mut self, request: u128) -> Result<()> {
        let dir = &self.cfg.run_dir;
        super::update_manual_ap_if_current(dir, request, || super::remove_manual_ap(dir))
    }

    fn manual_ap_failed(&mut self, request: u128, ssid: &str, reason: &str) {
        let dir = &self.cfg.run_dir;
        if let Err(e) = super::update_manual_ap_if_current(dir, request, || {
            super::save_ap_error_info(dir, ssid, reason)?;
            Ok(())
        }) {
            tracing::error!("AP 起動失敗理由の保存に失敗: {e:#}");
        }
    }

    fn is_switching(&self) -> bool {
        switching_to(&self.cfg.run_dir).is_some()
    }

    fn latest_error(&self) -> Option<WifiErrorInfo> {
        load_error_info(&self.cfg.run_dir)
    }

    fn mark_ap_active(&self, active: bool) {
        set_ap_active_marker(&self.cfg.run_dir, active);
        if active {
            super::clear_ap_error(&self.cfg.run_dir);
        }
    }
}

/// 状態機械を 1 ステップ進める（単体テストしやすいよう純粋な遷移として切り出す）。
pub struct WatchMachine {
    pub phase: WatchPhase,
    pub ap_ssid: String,
    pub boot_wait: Duration,
    pub ap_idle: Duration,
    pub last_error_at: u64,
}

impl WatchMachine {
    pub fn new(ap_ssid: String, boot_wait: Duration, ap_idle: Duration, now: Instant) -> Self {
        Self {
            phase: WatchPhase::Searching { since: now },
            ap_ssid,
            boot_wait,
            ap_idle,
            last_error_at: 0,
        }
    }

    pub fn step<B: WatchBackend>(&mut self, backend: &mut B, now: Instant) {
        if backend.is_switching() {
            return;
        }

        let link = match backend.link_state() {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!("Wi-Fi デバイス状態の取得に失敗: {e:#}");
                return;
            }
        };

        // 手動指定中は端末数に依存しない。接続失敗後に別の保存先へ自動接続しても AP を優先する。
        let request = match backend.manual_ap_request() {
            Ok(request) => request,
            Err(e) => {
                tracing::error!("{e:#}");
                return;
            }
        };
        if let Some(request) = request {
            if link == LinkState::Ap {
                backend.mark_ap_active(true);
                self.phase = WatchPhase::ManualAp;
                return;
            }
            // 待機と自動解除は失敗した依頼だけに適用する。選び直したらすぐ起動する。
            let failed_since = match self.phase {
                WatchPhase::ManualApFailed {
                    since,
                    request: failed,
                } if failed == request => Some(since),
                _ => None,
            };
            if let Some(since) = failed_since {
                // AP 自体が起動できず Wi-Fi に戻れたら、その接続を再試行で切らない。
                if matches!(link, LinkState::Client(_)) {
                    if let Err(e) = backend.cancel_manual_ap(request) {
                        tracing::error!("{e:#}");
                        return;
                    }
                    self.phase = WatchPhase::Client;
                    return;
                }
                if now.duration_since(since) < self.boot_wait {
                    return;
                }
            }
            if let Some(err) = backend.latest_error() {
                // 手動指定の解除後に同じ接続失敗で再び AP が起動するのを防ぐ。
                self.last_error_at = err.at;
            }
            backend.scan_and_cache();
            if !backend.is_switching() {
                match backend.manual_ap_request() {
                    Ok(Some(current)) if current == request => {}
                    Ok(_) => return,
                    Err(e) => {
                        tracing::error!("{e:#}");
                        return;
                    }
                }
                // スキャン中に保存済み Wi-Fi に復帰した場合も次の監視で解除する。
                if failed_since.is_some() {
                    match backend.link_state() {
                        Ok(LinkState::Disconnected) => {}
                        Ok(_) => return,
                        Err(e) => {
                            tracing::warn!("再試行前の Wi-Fi 状態の取得に失敗: {e:#}");
                            return;
                        }
                    }
                }
                self.enter_ap(backend, now, Some(request));
            }
            return;
        }

        match (&self.phase, link) {
            (_, LinkState::Client(conn)) => {
                if !matches!(self.phase, WatchPhase::Client) {
                    tracing::info!("保存済み Wi-Fi（{conn}）に接続した");
                }
                backend.mark_ap_active(false);
                self.phase = WatchPhase::Client;
            }
            (WatchPhase::ManualAp, LinkState::Ap) => {
                self.stop_ap(backend, now);
            }
            (WatchPhase::Ap { idle_since }, LinkState::Ap) => {
                backend.mark_ap_active(true);
                let clients = match backend.ap_clients() {
                    Ok(c) => c,
                    Err(e) => {
                        tracing::warn!("AP 接続端末数の取得に失敗: {e:#}");
                        return;
                    }
                };
                if clients > 0 {
                    if idle_since.is_some() {
                        tracing::info!("AP に端末が接続した（{clients} 台）");
                    }
                    self.phase = WatchPhase::Ap { idle_since: None };
                } else {
                    let started = idle_since.unwrap_or(now);
                    if now.duration_since(started) >= self.ap_idle {
                        tracing::info!(
                            "AP に端末がつながっていない状態が {} 秒続いたため再探索する",
                            self.ap_idle.as_secs()
                        );
                        self.stop_ap(backend, now);
                    } else {
                        self.phase = WatchPhase::Ap {
                            idle_since: Some(started),
                        };
                    }
                }
            }
            (_, LinkState::Ap) => {
                tracing::info!("AP（{}）が稼働中になった", self.ap_ssid);
                backend.mark_ap_active(true);
                self.phase = WatchPhase::Ap { idle_since: None };
            }
            (
                WatchPhase::Client | WatchPhase::ManualAp | WatchPhase::ManualApFailed { .. },
                LinkState::Disconnected,
            ) => {
                tracing::warn!("Wi-Fi が切断されたため、保存済み Wi-Fi の再接続を待つ");
                backend.mark_ap_active(false);
                self.phase = WatchPhase::Searching { since: now };
            }
            (WatchPhase::Ap { .. }, LinkState::Disconnected) => {
                backend.mark_ap_active(false);
                if let Some(err) = backend.latest_error()
                    && err.at > self.last_error_at
                {
                    self.last_error_at = err.at;
                    tracing::warn!(
                        "Wi-Fi '{}' への切り替えに失敗したため直ちに AP へ戻る: {}",
                        err.ssid,
                        err.reason
                    );
                    self.enter_ap(backend, now, None);
                } else {
                    tracing::info!("AP が停止したため、保存済み Wi-Fi を確認する");
                    self.phase = WatchPhase::Searching { since: now };
                }
            }
            (WatchPhase::Searching { since }, LinkState::Disconnected) => {
                backend.mark_ap_active(false);
                if let Some(err) = backend.latest_error()
                    && err.at > self.last_error_at
                {
                    self.last_error_at = err.at;
                    tracing::warn!(
                        "Wi-Fi '{}' への接続に失敗したため AP へ戻る: {}",
                        err.ssid,
                        err.reason
                    );
                    self.enter_ap(backend, now, None);
                    return;
                }
                if now.duration_since(*since) >= self.boot_wait {
                    tracing::info!(
                        "{} 秒以内に保存済み Wi-Fi へつながらなかったため AP を開始する",
                        self.boot_wait.as_secs()
                    );
                    backend.scan_and_cache();
                    self.enter_ap(backend, now, None);
                }
            }
        }
    }

    fn stop_ap<B: WatchBackend>(&mut self, backend: &mut B, now: Instant) {
        backend.mark_ap_active(false);
        if let Err(e) = backend.deactivate_ap_and_rescan() {
            tracing::error!("AP 停止と再探索に失敗: {e:#}");
        }
        self.phase = WatchPhase::Searching { since: now };
    }

    fn enter_ap<B: WatchBackend>(&mut self, backend: &mut B, now: Instant, request: Option<u128>) {
        let ap_ssid = self.ap_ssid.clone();
        match backend.activate_ap(&ap_ssid) {
            Ok(()) => {
                backend.mark_ap_active(true);
                self.phase = if request.is_some() {
                    WatchPhase::ManualAp
                } else {
                    WatchPhase::Ap { idle_since: None }
                };
            }
            Err(e) => {
                tracing::error!("AP ({ap_ssid}) の起動に失敗: {e:#}");
                if let Some(request) = request {
                    // 手動指定は残し、クライアント接続の失敗とは別に記録する。
                    backend.mark_ap_active(false);
                    backend.manual_ap_failed(request, &ap_ssid, &format!("{e:#}"));
                    self.phase = WatchPhase::ManualApFailed {
                        since: now,
                        request,
                    };
                    return;
                }
                // 次の待機サイクルで再試行する
                self.phase = WatchPhase::Searching { since: now };
            }
        }
    }
}

/// `vertfx wifi-watch` の本体。
pub fn run(opts: WatchOptions) -> Result<()> {
    if opts.ap_passphrase.len() < 8 || opts.ap_passphrase.len() > 63 {
        anyhow::bail!(
            "AP のパスフレーズ長が不正（{} 文字。8〜63 文字が必要）",
            opts.ap_passphrase.len()
        );
    }
    let cfg = WifiConfig {
        iface: opts.iface,
        run_dir: opts.run_dir,
        fake: None,
        switch_lock: Default::default(),
    };
    let mut backend = NmWatchBackend::new(cfg.clone(), opts.ap_passphrase);

    // 起動直後は NetworkManager や無線ドライバの準備に数秒かかることがあるため待ってから始める
    let ap_ssid = loop {
        match backend.ensure_ready() {
            Ok(ssid) => break ssid,
            Err(e) => {
                tracing::warn!("Wi-Fi デバイス（{}）の準備待ち: {e:#}", cfg.iface);
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    };

    tracing::info!(
        "Wi-Fi 監視を開始する（デバイス: {}, AP SSID: {}, 接続待ち: {}秒, AP 無通信タイムアウト: {}秒）",
        cfg.iface,
        ap_ssid,
        opts.boot_wait.as_secs(),
        opts.ap_idle.as_secs()
    );

    // 既に直前の接続に失敗していなければ、起動直後の接続状態を見守る
    clear_error_info(&cfg.run_dir);
    let mut machine = WatchMachine::new(ap_ssid, opts.boot_wait, opts.ap_idle, Instant::now());
    loop {
        machine.step(&mut backend, Instant::now());
        std::thread::sleep(opts.poll_interval);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::wifi::WifiErrorKind;

    struct MockBackend {
        link: LinkState,
        clients: usize,
        switching: bool,
        manual: Option<u128>,
        fail_ap: bool,
        ap_error: Option<String>,
        err: Option<WifiErrorInfo>,
        ap_active_marked: Cell<bool>,
        activated: usize,
        deactivated: usize,
        scanned: usize,
    }

    impl MockBackend {
        fn new() -> Self {
            Self {
                link: LinkState::Disconnected,
                clients: 0,
                switching: false,
                manual: None,
                fail_ap: false,
                ap_error: None,
                err: None,
                ap_active_marked: Cell::new(false),
                activated: 0,
                deactivated: 0,
                scanned: 0,
            }
        }
    }

    impl WatchBackend for MockBackend {
        fn ensure_ready(&mut self) -> Result<String> {
            Ok("vertfx-1234".into())
        }
        fn link_state(&mut self) -> Result<LinkState> {
            Ok(self.link.clone())
        }
        fn scan_and_cache(&mut self) {
            self.scanned += 1;
        }
        fn activate_ap(&mut self, _ap_ssid: &str) -> Result<()> {
            self.activated += 1;
            if self.fail_ap {
                anyhow::bail!("テスト用の起動失敗");
            }
            self.link = LinkState::Ap;
            Ok(())
        }
        fn deactivate_ap_and_rescan(&mut self) -> Result<()> {
            self.deactivated += 1;
            self.link = LinkState::Disconnected;
            Ok(())
        }
        fn ap_clients(&mut self) -> Result<usize> {
            Ok(self.clients)
        }
        fn manual_ap_request(&self) -> Result<Option<u128>> {
            Ok(self.manual)
        }
        fn cancel_manual_ap(&mut self, request: u128) -> Result<()> {
            assert_eq!(self.manual, Some(request));
            self.manual = None;
            Ok(())
        }
        fn manual_ap_failed(&mut self, request: u128, _: &str, reason: &str) {
            assert_eq!(self.manual, Some(request));
            self.ap_error = Some(reason.to_owned());
        }
        fn is_switching(&self) -> bool {
            self.switching
        }
        fn latest_error(&self) -> Option<WifiErrorInfo> {
            self.err.clone()
        }
        fn mark_ap_active(&self, active: bool) {
            self.ap_active_marked.set(active);
        }
    }

    #[test]
    fn enters_ap_after_boot_wait_when_no_wifi_connects() {
        let t0 = Instant::now();
        let mut m = WatchMachine::new(
            "vertfx-1234".into(),
            Duration::from_secs(30),
            Duration::from_secs(120),
            t0,
        );
        let mut b = MockBackend::new();

        m.step(&mut b, t0 + Duration::from_secs(29));
        assert_eq!(b.activated, 0);
        assert!(matches!(m.phase, WatchPhase::Searching { .. }));

        m.step(&mut b, t0 + Duration::from_secs(30));
        assert_eq!(b.scanned, 1);
        assert_eq!(b.activated, 1);
        assert!(b.ap_active_marked.get());
        assert!(matches!(m.phase, WatchPhase::Ap { idle_since: None }));
    }

    #[test]
    fn stays_client_if_saved_wifi_connects_within_boot_wait() {
        let t0 = Instant::now();
        let mut m = WatchMachine::new(
            "vertfx-1234".into(),
            Duration::from_secs(30),
            Duration::from_secs(120),
            t0,
        );
        let mut b = MockBackend::new();
        b.link = LinkState::Client("home-wifi".into());

        m.step(&mut b, t0 + Duration::from_secs(5));
        assert_eq!(b.activated, 0);
        assert_eq!(m.phase, WatchPhase::Client);
    }

    #[test]
    fn ap_idle_timeout_rescans_and_falls_back_to_ap() {
        let t0 = Instant::now();
        let mut m = WatchMachine::new(
            "vertfx-1234".into(),
            Duration::from_secs(30),
            Duration::from_secs(120),
            t0,
        );
        let mut b = MockBackend::new();

        // AP に入る
        m.step(&mut b, t0 + Duration::from_secs(30));
        assert_eq!(b.activated, 1);

        // 端末がつながっている間はタイムアウトしない
        b.clients = 1;
        m.step(&mut b, t0 + Duration::from_secs(200));
        assert_eq!(b.deactivated, 0);

        // 端末が離れて 120 秒後に AP を止めて再探索する
        b.clients = 0;
        m.step(&mut b, t0 + Duration::from_secs(202));
        assert_eq!(b.deactivated, 0);
        m.step(&mut b, t0 + Duration::from_secs(321));
        assert_eq!(b.deactivated, 0);
        m.step(&mut b, t0 + Duration::from_secs(322));
        assert_eq!(b.deactivated, 1);
        assert!(matches!(m.phase, WatchPhase::Searching { .. }));

        // 再探索で見つからなければ 30 秒後にまた AP を出す
        m.step(&mut b, t0 + Duration::from_secs(352));
        assert_eq!(b.activated, 2);
        assert!(matches!(m.phase, WatchPhase::Ap { .. }));
    }

    #[test]
    fn failed_manual_ap_keeps_manual_mode_and_client_error() {
        let t = Instant::now();
        let mut m = WatchMachine::new(
            "vertfx-1234".into(),
            Duration::from_secs(30),
            Duration::from_secs(120),
            t,
        );
        let mut b = MockBackend::new();
        b.manual = Some(1);
        b.fail_ap = true;
        b.err = Some(WifiErrorInfo {
            ssid: "Home".into(),
            reason: "認証失敗".into(),
            at: 1,
            kind: WifiErrorKind::Client,
        });
        m.step(&mut b, t);
        assert!(b.ap_error.as_ref().unwrap().contains("テスト用の起動失敗"));
        assert_eq!(b.err.as_ref().unwrap().reason, "認証失敗");
        assert_eq!(b.manual, Some(1));
        assert!(!b.ap_active_marked.get());
        b.fail_ap = false;
        m.step(&mut b, t + Duration::from_secs(2));
        assert_eq!(b.activated, 1);
        m.step(&mut b, t + Duration::from_secs(30));
        assert_eq!(b.activated, 2);
        assert!(b.ap_active_marked.get());
        m.step(&mut b, t + Duration::from_secs(31));
        m.step(&mut b, t + Duration::from_secs(152));
        assert_eq!(b.deactivated, 0);
    }

    #[test]
    fn new_manual_ap_request_after_failure_starts_immediately() {
        for link in [LinkState::Client("Home".into()), LinkState::Disconnected] {
            let t = Instant::now();
            let mut m = WatchMachine::new(
                "vertfx-1234".into(),
                Duration::from_secs(30),
                Duration::from_secs(120),
                t,
            );
            let mut b = MockBackend::new();
            b.manual = Some(1);
            b.fail_ap = true;
            m.step(&mut b, t);
            assert_eq!(b.activated, 1);

            b.manual = Some(2);
            b.link = link;
            b.fail_ap = false;
            m.step(&mut b, t + Duration::from_secs(2));
            assert_eq!(b.activated, 2);
            assert_eq!(b.manual, Some(2));
            assert_eq!(m.phase, WatchPhase::ManualAp);
        }
    }

    #[test]
    fn failed_manual_ap_stops_retrying_when_saved_wifi_recovers() {
        let t = Instant::now();
        let mut m = WatchMachine::new(
            "vertfx-1234".into(),
            Duration::from_secs(30),
            Duration::from_secs(120),
            t,
        );
        let mut b = MockBackend::new();
        b.manual = Some(1);
        b.fail_ap = true;
        m.step(&mut b, t);
        b.link = LinkState::Client("Home".into());
        for seconds in [2, 30, 60, 120] {
            m.step(&mut b, t + Duration::from_secs(seconds));
            assert_eq!(m.phase, WatchPhase::Client);
            assert_eq!(b.manual, None);
            assert_eq!(b.activated, 1);
            assert!(b.ap_error.as_ref().unwrap().contains("テスト用の起動失敗"));
        }
    }

    #[test]
    fn cancelling_manual_ap_rescans_without_replaying_client_error() {
        let t = Instant::now();
        let mut m = WatchMachine::new(
            "vertfx-1234".into(),
            Duration::from_secs(30),
            Duration::from_secs(120),
            t,
        );
        let mut b = MockBackend::new();
        b.manual = Some(1);
        m.step(&mut b, t);
        b.link = LinkState::Client("Other".into());
        b.err = Some(WifiErrorInfo {
            ssid: "Home".into(),
            reason: "認証失敗".into(),
            at: 1,
            kind: WifiErrorKind::Client,
        });
        m.step(&mut b, t + Duration::from_secs(2));
        assert_eq!(b.activated, 2);
        b.manual = None;
        m.step(&mut b, t + Duration::from_secs(4));
        m.step(&mut b, t + Duration::from_secs(6));
        assert_eq!(b.deactivated, 1);
        assert_eq!(b.activated, 2);
        assert!(matches!(m.phase, WatchPhase::Searching { .. }));
    }

    #[test]
    fn manual_ap_survives_idle_and_failed_switch_until_client_succeeds() {
        let t = Instant::now();
        let mut m = WatchMachine::new(
            "vertfx-1234".into(),
            Duration::from_secs(30),
            Duration::from_secs(120),
            t,
        );
        let mut b = MockBackend::new();
        b.link = LinkState::Client("Home".into());
        b.manual = Some(1);
        m.step(&mut b, t);
        assert_eq!(b.activated, 1);
        m.step(&mut b, t + Duration::from_secs(2));
        m.step(&mut b, t + Duration::from_secs(123));
        assert_eq!(b.deactivated, 0);
        b.switching = true;
        b.link = LinkState::Disconnected;
        m.step(&mut b, t + Duration::from_secs(124));
        assert_eq!(b.activated, 1);
        b.switching = false;
        m.step(&mut b, t + Duration::from_secs(125));
        assert_eq!(b.activated, 2);
        b.manual = None;
        b.link = LinkState::Client("Home".into());
        m.step(&mut b, t + Duration::from_secs(126));
        assert_eq!(m.phase, WatchPhase::Client);
    }

    #[test]
    fn failed_ui_switch_returns_to_ap_immediately() {
        let t0 = Instant::now();
        let mut m = WatchMachine::new(
            "vertfx-1234".into(),
            Duration::from_secs(30),
            Duration::from_secs(120),
            t0,
        );
        let mut b = MockBackend::new();

        m.step(&mut b, t0 + Duration::from_secs(30));
        assert_eq!(b.activated, 1);

        // UI が切り替えを開始し、AP が落ちてからエラーを記録する
        b.switching = true;
        b.link = LinkState::Disconnected;
        m.step(&mut b, t0 + Duration::from_secs(32));
        assert_eq!(b.activated, 1);

        b.switching = false;
        b.err = Some(WifiErrorInfo {
            ssid: "WrongNet".into(),
            reason: "パスワードが違う".into(),
            at: 100,
            kind: WifiErrorKind::Client,
        });
        m.step(&mut b, t0 + Duration::from_secs(40));
        assert_eq!(b.activated, 2);
        assert!(matches!(m.phase, WatchPhase::Ap { .. }));
    }
}
