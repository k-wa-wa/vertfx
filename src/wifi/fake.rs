//! 開発・画面確認用の Wi-Fi 擬似モード（`VERTFX_WIFI_FAKE=ap|client`）。
//!
//! NetworkManager（`nmcli`）や `/run/vertfx-wifi` に一切触れず、
//! メモリ上で決まった Wi-Fi 状態と操作結果（スキャン・接続・削除・エラー消去）を返す。

use anyhow::{Context, Result, bail};

use super::{
    AP_IP, ConnectRequest, SavedWifi, WifiErrorInfo, WifiErrorKind, WifiMode, WifiNetwork,
    WifiState, unix_now, validate_password, validate_ssid,
};

const FAKE_AP_SSID: &str = "vertfx-FAKE";
const FAKE_CLIENT_IP: &str = "192.168.5.42";

/// `VERTFX_WIFI_FAKE` で指定する初期状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FakeWifiMode {
    Ap,
    Client,
}

impl FakeWifiMode {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ap" => Ok(Self::Ap),
            "client" => Ok(Self::Client),
            other => bail!("VERTFX_WIFI_FAKE の値が不正: {other}（ap または client を指定する）"),
        }
    }
}

/// メモリ上で保持する擬似 Wi-Fi 状態。
#[derive(Clone, Debug)]
pub struct FakeWifiState {
    mode: WifiMode,
    manual_ap: bool,
    active_ssid: Option<String>,
    ap_ssid: Option<String>,
    ip: Option<String>,
    networks: Vec<WifiNetwork>,
    scanned_at: Option<u64>,
    scan_from_cache: bool,
    scan_note: Option<String>,
    saved: Vec<SavedWifi>,
    last_error: Option<WifiErrorInfo>,
    next_id: u64,
    pub switching_to: Option<String>,
}

impl FakeWifiState {
    pub fn new(initial: FakeWifiMode) -> Self {
        let now = unix_now();
        let is_client = initial == FakeWifiMode::Client;
        let networks = vec![
            WifiNetwork {
                ssid: "HomeWiFi".into(),
                signal: 88,
                security: "WPA2".into(),
                in_use: is_client,
            },
            WifiNetwork {
                ssid: "Studio-5G".into(),
                signal: 74,
                security: "WPA2".into(),
                in_use: false,
            },
            WifiNetwork {
                ssid: "iPhone-Hotspot".into(),
                signal: 61,
                security: "WPA2".into(),
                in_use: false,
            },
            WifiNetwork {
                ssid: "CafeFree".into(),
                signal: 42,
                security: String::new(),
                in_use: false,
            },
        ];
        let saved = vec![
            SavedWifi {
                uuid: "fake-uuid-1".into(),
                name: "vertfx-HomeWiFi".into(),
                ssid: "HomeWiFi".into(),
                active: is_client,
            },
            SavedWifi {
                uuid: "fake-uuid-2".into(),
                name: "vertfx-Studio-5G".into(),
                ssid: "Studio-5G".into(),
                active: false,
            },
            SavedWifi {
                uuid: "fake-uuid-3".into(),
                name: "vertfx-Office".into(),
                ssid: "Office".into(),
                active: false,
            },
        ];

        match initial {
            FakeWifiMode::Ap => Self {
                mode: WifiMode::Ap,
                manual_ap: false,
                active_ssid: None,
                ap_ssid: Some(FAKE_AP_SSID.into()),
                ip: Some(AP_IP.into()),
                networks,
                scanned_at: Some(now),
                scan_from_cache: true,
                scan_note: Some(
                    "AP 動作中のため、AP 開始前に取得した一覧を表示しています（擬似モード）".into(),
                ),
                saved,
                last_error: None,
                next_id: 4,
                switching_to: None,
            },
            FakeWifiMode::Client => Self {
                mode: WifiMode::Client,
                manual_ap: false,
                active_ssid: Some("HomeWiFi".into()),
                ap_ssid: None,
                ip: Some(FAKE_CLIENT_IP.into()),
                networks,
                scanned_at: Some(now),
                scan_from_cache: false,
                scan_note: Some("擬似モード（VERTFX_WIFI_FAKE=client）で動作しています".into()),
                saved,
                last_error: None,
                next_id: 4,
                switching_to: None,
            },
        }
    }

    pub fn get_state(&mut self, force_rescan: bool) -> WifiState {
        if force_rescan {
            self.scanned_at = Some(unix_now());
            self.scan_from_cache = false;
            self.scan_note = Some("擬似モードで再スキャンしました".into());
        }
        WifiState {
            available: true,
            unavailable_reason: None,
            mode: self.mode.clone(),
            manual_ap: self.manual_ap,
            active_ssid: self.active_ssid.clone(),
            ap_ssid: self.ap_ssid.clone(),
            ap_passphrase: self.ap_ssid.as_ref().map(|_| "vertfx-setup".into()),
            switching_to: self.switching_to.clone(),
            ip: self.ip.clone(),
            networks: self.networks.clone(),
            scanned_at: self.scanned_at,
            scan_from_cache: self.scan_from_cache,
            scan_note: self.scan_note.clone(),
            saved: self.saved.clone(),
            last_error: self.last_error.clone(),
        }
    }

    pub fn save_profile(&mut self, req: &ConnectRequest) -> Result<(String, String)> {
        let ssid = validate_ssid(&req.ssid)?;
        validate_password(&req.password)?;

        if let Some(existing) = self.saved.iter().find(|s| s.ssid == ssid) {
            return Ok((existing.uuid.clone(), ssid));
        }

        let uuid = format!("fake-uuid-{}", self.next_id);
        self.next_id += 1;
        self.saved.push(SavedWifi {
            uuid: uuid.clone(),
            name: format!("vertfx-{ssid}"),
            ssid: ssid.clone(),
            active: false,
        });
        Ok((uuid, ssid))
    }

    pub fn lookup_saved(&self, uuid: &str) -> Result<(String, String)> {
        let target = self
            .saved
            .iter()
            .find(|s| s.uuid == uuid)
            .with_context(|| format!("保存済みの Wi-Fi 設定が見つかりません（{uuid}）"))?;
        Ok((target.uuid.clone(), target.ssid.clone()))
    }

    pub fn cancel_manual_ap(&mut self) {
        if self.manual_ap {
            self.manual_ap = false;
            self.mode = WifiMode::Disconnected;
            self.ap_ssid = None;
            self.ip = None;
            self.scan_from_cache = false;
            self.scan_note = None;
        }
    }

    pub fn activate_ap(&mut self) {
        self.manual_ap = true;
        self.enter_ap();
    }

    fn enter_ap(&mut self) {
        self.mode = WifiMode::Ap;
        self.active_ssid = None;
        self.ap_ssid = Some(FAKE_AP_SSID.into());
        self.ip = Some(AP_IP.into());
        self.scan_from_cache = true;
        self.scan_note = Some("AP 開始前の一覧を表示しています（擬似モード）".into());
        self.last_error = None;
        for s in &mut self.saved {
            s.active = false;
        }
        for n in &mut self.networks {
            n.in_use = false;
        }
    }

    pub fn switch_to(&mut self, uuid: &str, ssid: &str) {
        self.switching_to = None;
        if ssid == "WrongNet" {
            self.last_error = Some(WifiErrorInfo {
                ssid: ssid.into(),
                reason: "認証に失敗しました（擬似モード）".into(),
                at: unix_now(),
                kind: WifiErrorKind::Client,
            });
            return;
        }
        self.manual_ap = false;
        self.mode = WifiMode::Client;
        self.active_ssid = Some(ssid.to_string());
        self.ap_ssid = None;
        self.ip = Some(FAKE_CLIENT_IP.into());
        self.last_error = None;
        self.scan_from_cache = false;
        self.scan_note = Some(format!("擬似モードで「{ssid}」に接続しました"));

        for s in &mut self.saved {
            s.active = s.uuid == uuid;
        }
        self.saved
            .sort_by(|a, b| b.active.cmp(&a.active).then_with(|| a.ssid.cmp(&b.ssid)));

        for n in &mut self.networks {
            n.in_use = n.ssid == ssid;
        }
    }

    pub fn delete_saved(&mut self, uuid: &str) -> Result<()> {
        let idx = self
            .saved
            .iter()
            .position(|s| s.uuid == uuid)
            .context("指定した Wi-Fi 設定が見つからないか、削除できません")?;
        let removed = self.saved.remove(idx);
        if removed.active {
            self.enter_ap();
        }
        Ok(())
    }

    pub fn dismiss_error(&mut self) {
        self.last_error = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_fake_mode_accepts_ap_and_client_only() {
        assert_eq!(FakeWifiMode::parse("ap").unwrap(), FakeWifiMode::Ap);
        assert_eq!(FakeWifiMode::parse("CLIENT").unwrap(), FakeWifiMode::Client);
        assert!(FakeWifiMode::parse("invalid").is_err());
    }

    #[test]
    fn cancellation_only_stops_manual_ap() {
        let mut st = FakeWifiState::new(FakeWifiMode::Ap);
        st.cancel_manual_ap();
        assert_eq!(st.get_state(false).mode, WifiMode::Ap);
        st.activate_ap();
        st.switch_to("wrong", "WrongNet");
        assert!(st.get_state(false).manual_ap);
        st.cancel_manual_ap();
        let state = st.get_state(false);
        assert!(!state.manual_ap);
        assert_eq!(state.mode, WifiMode::Disconnected);
        assert!(state.last_error.is_some());
    }

    #[test]
    fn fake_ap_state_connect_and_delete_updates_in_memory_only() {
        let mut st = FakeWifiState::new(FakeWifiMode::Ap);
        let initial = st.get_state(false);
        assert_eq!(initial.mode, WifiMode::Ap);
        assert!(initial.ap_passphrase.is_some());
        st.switch_to("wrong", "WrongNet");
        assert!(st.get_state(false).last_error.is_some());
        assert_eq!(st.get_state(false).mode, WifiMode::Ap);
        assert!(initial.scan_from_cache);

        st.dismiss_error();
        assert!(st.get_state(false).last_error.is_none());

        let rescanned = st.get_state(true);
        assert!(!rescanned.scan_from_cache);

        let (uuid, ssid) = st
            .save_profile(&ConnectRequest {
                ssid: "NewStudio".into(),
                password: "password123".into(),
                hidden: false,
            })
            .unwrap();
        st.switch_to(&uuid, &ssid);
        let connected = st.get_state(false);
        assert_eq!(connected.mode, WifiMode::Client);
        assert_eq!(connected.active_ssid.as_deref(), Some("NewStudio"));
        assert!(connected.saved.iter().any(|s| s.uuid == uuid && s.active));

        st.delete_saved(&uuid).unwrap();
        let after_delete = st.get_state(false);
        assert_eq!(after_delete.mode, WifiMode::Ap);
        assert!(!after_delete.saved.iter().any(|s| s.uuid == uuid));
    }
}
