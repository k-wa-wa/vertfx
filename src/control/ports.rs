//! 端子（入出力の port と、スイッチャーの send/ret）の解釈。

use anyhow::{Result, anyhow, bail};

use super::model::{INPUT, OUTPUT, SWITCHER, WAV};
use crate::realtime::rig::{LOOPS, MAX_CHANNELS, PORT_DEFAULT};

/// port の文字列を、チャンネルの番号（1 始まり）とデバイスの id に分ける
pub fn parse_channel(port: &str) -> Option<(usize, &str)> {
    let (ch, dev) = port.strip_prefix("ch:")?.split_once('@')?;
    if dev.is_empty() {
        return None;
    }
    Some((ch.parse().ok()?, dev))
}

/// port の文字列を数にする（PORT_DEFAULT か、チャンネルの番号 0..）
pub(super) fn port_value(kind: &str, port: &str) -> Result<i32> {
    let default = if kind == INPUT { WAV } else { "browser" };
    if port == default {
        return Ok(PORT_DEFAULT);
    }
    let (n, _) = parse_channel(port)
        .ok_or_else(|| anyhow!("{kind} の port は {default} か ch:<番号>@<デバイス>: {port}"))?;
    if n == 0 || n > MAX_CHANNELS {
        bail!("チャンネルは 1〜{MAX_CHANNELS}: {port}");
    }
    Ok(n as i32 - 1)
}

/// ループ番号（1..=LOOPS）を読む（send3 → 3）
fn loop_no(port: &str, prefix: &str) -> Option<usize> {
    let k: usize = port.strip_prefix(prefix)?.parse().ok()?;
    (1..=LOOPS).contains(&k).then_some(k)
}

/// 出力端子を、それを作る段と出口の番号にする（無い端子なら None）
pub(super) fn out_port(kind: &str, port: &str) -> Option<(u8, u8)> {
    match (kind, port) {
        (OUTPUT, _) => None,
        (SWITCHER, "") => Some((LOOPS as u8, 0)),
        (SWITCHER, p) => loop_no(p, "send").map(|k| ((k - 1) as u8, k as u8)),
        (_, "") => Some((0, 0)),
        _ => None,
    }
}

/// 入力端子を、それを受け取る段にする（無い端子なら None）
pub(super) fn in_port(kind: &str, port: &str) -> Option<u8> {
    match (kind, port) {
        (INPUT, _) => None,
        (SWITCHER, "") => Some(0),
        (SWITCHER, p) => loop_no(p, "ret").map(|k| k as u8),
        (_, "") => Some(0),
        _ => None,
    }
}
