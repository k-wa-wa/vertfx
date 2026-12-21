//! NetworkManager（`nmcli`）・`iw`・MAC アドレス読み取りの下回り。

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use super::WifiNetwork;

/// `nmcli -t` のエスケープ（`\:`・`\\`）を解釈してフィールドに分割する。
pub fn split_nmcli_terse(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for ch in line.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == ':' {
            fields.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    if escaped {
        current.push('\\');
    }
    fields.push(current);
    fields
}

/// MAC アドレス文字列（例: `d8:3a:dd:12:ab:cd`）から AP の SSID（`vertfx-ABCD`）を組み立てる。
pub fn ap_ssid_from_mac(mac: &str) -> Option<String> {
    let hex: String = mac.trim().chars().filter(char::is_ascii_hexdigit).collect();
    if hex.len() < 4 {
        return None;
    }
    let suffix = hex[hex.len() - 4..].to_ascii_uppercase();
    Some(format!("vertfx-{suffix}"))
}

/// sysfs からネットワークインターフェースの MAC アドレスを読み、AP の SSID を返す。
pub fn read_ap_ssid(iface: &str) -> Result<String> {
    let path = format!("/sys/class/net/{iface}/address");
    let mac = fs::read_to_string(&path).with_context(|| format!("{path} を読めない"))?;
    ap_ssid_from_mac(&mac).with_context(|| format!("{path} の MAC アドレスが不正: {}", mac.trim()))
}

/// `nmcli` が利用可能か調べ、利用できない場合は日本語の理由を返す。
pub fn check_nm_available(iface: &str) -> Result<(), String> {
    let out = match Command::new("nmcli")
        .args(["-t", "-f", "RUNNING", "general", "status"])
        .output()
    {
        Ok(o) => o,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err("この環境では Wi-Fi を設定できません（nmcli が見つかりません）".into());
        }
        Err(e) => {
            return Err(format!(
                "この環境では Wi-Fi を設定できません（nmcli を実行できません: {e}）"
            ));
        }
    };
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!(
            "この環境では Wi-Fi を設定できません（NetworkManager を利用できません: {stderr}）"
        ));
    }
    let running = String::from_utf8_lossy(&out.stdout);
    if running.trim() != "running" {
        return Err(
            "この環境では Wi-Fi を設定できません（NetworkManager が動作していません）".into(),
        );
    }
    // 指定の Wi-Fi デバイスが存在するか確認する
    let dev_out = Command::new("nmcli")
        .args(["-t", "-f", "DEVICE,TYPE", "device", "status"])
        .output()
        .map_err(|e| {
            format!("この環境では Wi-Fi を設定できません（デバイス一覧を取得できません: {e}）")
        })?;
    if !dev_out.status.success() {
        return Err("この環境では Wi-Fi を設定できません（デバイス一覧を取得できません）".into());
    }
    let stdout = String::from_utf8_lossy(&dev_out.stdout);
    let has_iface = stdout.lines().any(|line| {
        let fields = split_nmcli_terse(line);
        fields.first().map(String::as_str) == Some(iface)
            && fields.get(1).map(String::as_str) == Some("wifi")
    });
    if !has_iface {
        return Err(format!(
            "この環境では Wi-Fi を設定できません（Wi-Fi デバイス {iface} が見つかりません）"
        ));
    }
    Ok(())
}

/// `nmcli` の引数から操作の種類（先頭のコマンド・サブコマンド 2 語）だけを抜き出す。
fn nmcli_operation(args: &[&str]) -> String {
    let mut words = Vec::with_capacity(2);
    let mut skip_next = false;
    for &arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if matches!(
            arg,
            "-f" | "--fields"
                | "-g"
                | "--get-values"
                | "-m"
                | "--mode"
                | "-w"
                | "--wait"
                | "-e"
                | "--escape"
                | "-c"
                | "--colors"
        ) {
            skip_next = true;
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        if is_secret_key(arg) {
            break;
        }
        words.push(arg);
        if words.len() == 2 {
            break;
        }
    }
    words.join(" ")
}

fn is_secret_key(arg: &str) -> bool {
    matches!(
        arg,
        "wifi-sec.psk" | "802-11-wireless-security.psk" | "psk" | "password"
    )
}

fn secret_values<'a>(args: &'a [&'a str]) -> Vec<&'a str> {
    let mut secrets = Vec::new();
    let mut iter = args.iter().copied();
    while let Some(arg) = iter.next() {
        if is_secret_key(arg)
            && let Some(val) = iter.next()
            && !val.is_empty()
        {
            secrets.push(val);
        }
    }
    secrets
}

fn mask_secrets(text: &str, secrets: &[&str]) -> String {
    let mut masked = text.to_string();
    for secret in secrets {
        masked = masked.replace(secret, "***");
    }
    masked
}

fn interpret_nmcli_output(args: &[&str], out: &std::process::Output) -> Result<String> {
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let raw_detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else if let Some(code) = out.status.code() {
            format!("nmcli が終了コード {code} で終了しました")
        } else {
            "nmcli が異常終了しました".to_string()
        };
        let secrets = secret_values(args);
        let detail = mask_secrets(&raw_detail, &secrets);
        bail!("{detail}");
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// `nmcli` を実行し、失敗時は stderr を含めてエラーにする。
pub fn run_nmcli(args: &[&str]) -> Result<String> {
    run_nmcli_with("nmcli", args)
}

fn run_nmcli_with(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program).args(args).output().with_context(|| {
        let op = nmcli_operation(args);
        if op.is_empty() {
            "nmcli を実行できませんでした".to_string()
        } else {
            format!("nmcli {op} を実行できませんでした")
        }
    })?;
    interpret_nmcli_output(args, &out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceStatus {
    pub state: String,
    pub connection: Option<String>,
}

/// 指定インターフェースの状態と接続中プロファイル名を返す。
pub fn device_status(iface: &str) -> Result<DeviceStatus> {
    let out = run_nmcli(&["-t", "-f", "DEVICE,STATE,CONNECTION", "device", "status"])?;
    for line in out.lines() {
        let f = split_nmcli_terse(line);
        if f.first().map(String::as_str) == Some(iface) {
            let state = f.get(1).cloned().unwrap_or_default();
            let conn = f
                .get(2)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && *s != "--")
                .map(str::to_string);
            return Ok(DeviceStatus {
                state,
                connection: conn,
            });
        }
    }
    bail!("デバイス {iface} が NetworkManager に見つかりません")
}

/// 指定インターフェースの IPv4 アドレス（プレフィックス無し）を返す。
pub fn device_ipv4(iface: &str) -> Option<String> {
    let out = run_nmcli(&["-t", "-f", "IP4.ADDRESS", "device", "show", iface]).ok()?;
    for line in out.lines() {
        let f = split_nmcli_terse(line);
        if f.first().is_some_and(|k| k.starts_with("IP4.ADDRESS"))
            && let Some(cidr) = f.get(1)
        {
            let ip = cidr.split('/').next().unwrap_or(cidr).trim();
            if !ip.is_empty() {
                return Some(ip.to_string());
            }
        }
    }
    None
}

/// `nmcli device wifi list` の出力をパースし、SSID ごとに最大強度の 1 件へまとめる。
pub fn parse_wifi_list(output: &str) -> Vec<WifiNetwork> {
    use std::collections::HashMap;

    let mut by_ssid: HashMap<String, WifiNetwork> = HashMap::new();
    for line in output.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let f = split_nmcli_terse(line);
        if f.len() < 4 {
            continue;
        }
        let in_use = f[0].trim() == "*";
        let ssid = f[1].trim().to_string();
        if ssid.is_empty() {
            continue;
        }
        let signal: u8 = f[2].trim().parse().unwrap_or(0);
        let security = f[3].trim().to_string();

        by_ssid
            .entry(ssid.clone())
            .and_modify(|e| {
                e.in_use |= in_use;
                if signal > e.signal {
                    e.signal = signal;
                    e.security = security.clone();
                }
            })
            .or_insert(WifiNetwork {
                ssid,
                signal,
                security,
                in_use,
            });
    }

    let mut list: Vec<WifiNetwork> = by_ssid.into_values().collect();
    list.sort_by(|a, b| {
        b.in_use
            .cmp(&a.in_use)
            .then_with(|| b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.cmp(&b.ssid))
    });
    list
}

/// 周辺の Wi-Fi 一覧を取得する。
pub fn scan_wifi_list(iface: &str, rescan: bool) -> Result<Vec<WifiNetwork>> {
    let mode = if rescan { "yes" } else { "no" };
    let out = run_nmcli(&[
        "-t",
        "-f",
        "IN-USE,SSID,SIGNAL,SECURITY",
        "device",
        "wifi",
        "list",
        "ifname",
        iface,
        "--rescan",
        mode,
    ])?;
    Ok(parse_wifi_list(&out))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionSummary {
    pub uuid: String,
    pub name: String,
    pub conn_type: String,
    pub device: Option<String>,
}

/// `nmcli -t -f UUID,NAME,TYPE,DEVICE connection show` をパースする。
pub fn parse_connection_list(output: &str) -> Vec<ConnectionSummary> {
    output
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| {
            let f = split_nmcli_terse(line);
            if f.len() < 4 {
                return None;
            }
            let dev = f[3].trim();
            Some(ConnectionSummary {
                uuid: f[0].clone(),
                name: f[1].clone(),
                conn_type: f[2].clone(),
                device: if dev.is_empty() || dev == "--" {
                    None
                } else {
                    Some(dev.to_string())
                },
            })
        })
        .collect()
}

/// 保存済みプロファイルの詳細（SSID と mode）を取得する（UUID またはプロファイル名を指定する）。
pub fn connection_wifi_props(id_or_uuid: &str) -> Option<(String, String)> {
    let out = run_nmcli(&[
        "-t",
        "-f",
        "802-11-wireless.ssid,802-11-wireless.mode",
        "connection",
        "show",
        id_or_uuid,
    ])
    .ok()?;
    let mut ssid = String::new();
    let mut mode = String::from("infrastructure");
    for line in out.lines() {
        let f = split_nmcli_terse(line);
        if f.len() >= 2 {
            match f[0].as_str() {
                "802-11-wireless.ssid" => ssid = f[1].clone(),
                "802-11-wireless.mode" if !f[1].is_empty() => mode = f[1].clone(),
                _ => {}
            }
        }
    }
    Some((ssid, mode))
}

/// `iw dev <iface> station dump` の出力から AP へ接続中の端末数を数える。
pub fn parse_station_count(output: &str) -> usize {
    output.lines().filter(|l| l.starts_with("Station ")).count()
}

/// AP に接続中の Wi-Fi クライアント数を返す。
pub fn ap_client_count(iface: &str) -> Result<usize> {
    let out = Command::new("iw")
        .args(["dev", iface, "station", "dump"])
        .output()
        .with_context(|| format!("iw dev {iface} station dump の実行に失敗"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("iw station dump が失敗した: {stderr}");
    }
    Ok(parse_station_count(&String::from_utf8_lossy(&out.stdout)))
}

/// `rfkill unblock wifi` と `nmcli radio wifi on` で無線の有効化を確かめる。
pub fn ensure_wifi_radio_on() {
    if Path::new("/run").exists() {
        let _ = Command::new("rfkill").args(["unblock", "wifi"]).output();
    }
    let _ = run_nmcli(&["radio", "wifi", "on"]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_nmcli_handles_escaped_colons_and_backslashes() {
        assert_eq!(
            split_nmcli_terse(r"*:My\:Home\\WiFi:72:WPA2"),
            vec!["*", r"My:Home\WiFi", "72", "WPA2"]
        );
        assert_eq!(split_nmcli_terse("::50:"), vec!["", "", "50", ""]);
    }

    #[test]
    fn ap_ssid_uses_last_4_hex_uppercase() {
        assert_eq!(
            ap_ssid_from_mac("d8:3a:dd:12:ab:cd").as_deref(),
            Some("vertfx-ABCD")
        );
        assert_eq!(ap_ssid_from_mac("00:11").as_deref(), Some("vertfx-0011"));
        assert_eq!(ap_ssid_from_mac("bad"), None);
    }

    #[test]
    fn parse_wifi_list_deduplicates_and_sorts() {
        let raw = "\
:Home\\:5G:65:WPA2
*:Home\\:5G:50:WPA2
::90:WPA2
:CafeFree:80:
";
        let list = parse_wifi_list(raw);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].ssid, "Home:5G");
        assert!(list[0].in_use);
        assert_eq!(list[0].signal, 65);
        assert_eq!(list[1].ssid, "CafeFree");
        assert_eq!(list[1].security, "");
    }

    #[test]
    fn parse_station_count_counts_stations() {
        let dump = "\
Station aa:bb:cc:dd:ee:ff (on wlan0)
\tinactive time:\t120 ms
Station 11:22:33:44:55:66 (on wlan0)
\tinactive time:\t40 ms
";
        assert_eq!(parse_station_count(dump), 2);
        assert_eq!(parse_station_count(""), 0);
    }

    #[test]
    fn run_nmcli_does_not_leak_psk_in_error() {
        let secret = "SuperSecretPassphrase99";
        let err = run_nmcli_with(
            "/nonexistent/vertfx-nmcli-missing",
            &[
                "connection",
                "add",
                "type",
                "wifi",
                "ifname",
                "wlan0",
                "con-name",
                "vertfx-Home",
                "ssid",
                "Home",
                "wifi-sec.key-mgmt",
                "wpa-psk",
                "wifi-sec.psk",
                secret,
            ],
        )
        .unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            !msg.contains(secret),
            "エラー文にパスワードが含まれている: {msg}"
        );
        assert!(
            msg.contains("nmcli connection add を実行できませんでした"),
            "{msg}"
        );

        let ap_secret = "ApSecretPassphrase88";
        let err2 = run_nmcli_with(
            "/nonexistent/vertfx-nmcli-missing",
            &[
                "connection",
                "modify",
                "uuid",
                "u1",
                "802-11-wireless-security.key-mgmt",
                "wpa-psk",
                "802-11-wireless-security.psk",
                ap_secret,
            ],
        )
        .unwrap_err();
        let msg2 = format!("{err2:#}");
        assert!(
            !msg2.contains(ap_secret),
            "エラー文にパスワードが含まれている: {msg2}"
        );
        assert!(
            msg2.contains("nmcli connection modify を実行できませんでした"),
            "{msg2}"
        );

        assert_eq!(
            nmcli_operation(&["--wait", "25", "connection", "up", "uuid", "abc"]),
            "connection up"
        );
        assert_eq!(
            nmcli_operation(&["-t", "-f", "DEVICE,STATE", "device", "status"]),
            "device status"
        );
    }

    #[cfg(unix)]
    #[test]
    fn interpret_nmcli_output_masks_psk_in_stderr() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::{ExitStatus, Output};

        let secret = "MyWifiSecret42";
        let err = interpret_nmcli_output(
            &["connection", "add", "wifi-sec.psk", secret],
            &Output {
                status: ExitStatus::from_raw(1 << 8),
                stdout: Vec::new(),
                stderr: format!("Error: invalid psk '{secret}'").into_bytes(),
            },
        )
        .unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            !msg.contains(secret),
            "stderr 経由でパスワードが漏れている: {msg}"
        );
        assert!(msg.contains("***"), "{msg}");

        let empty_err = interpret_nmcli_output(
            &["connection", "up", "uuid", "u1"],
            &Output {
                status: ExitStatus::from_raw(4 << 8),
                stdout: Vec::new(),
                stderr: Vec::new(),
            },
        )
        .unwrap_err();
        let empty_msg = format!("{empty_err:#}");
        assert_eq!(empty_msg, "nmcli が終了コード 4 で終了しました");
        assert!(!empty_msg.contains("exit status"), "{empty_msg}");
    }
}
