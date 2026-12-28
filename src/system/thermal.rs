//! CPU 温度と温度制限状態（Raspberry Pi の VideoCore mailbox `/dev/vcio`）の読み取り。
//!
//! 音声スレッドの外（サーバーの定期配信ループ）から 1〜2 秒ごとに呼ぶ。
//! 読めない環境（Mac・VM 等）や異常値では `None` を返し、0℃ などの偽の値を出さない。

use std::fs;
use std::path::Path;

use serde::Serialize;

pub const DEFAULT_THERMAL_DIR: &str = "/sys/class/thermal";
#[cfg(target_os = "linux")]
pub const DEFAULT_VCIO_PATH: &str = "/dev/vcio";

/// `vcgencmd get_throttled` の bit 3: 今、ソフト温度制限中。
pub const THROTTLED_SOFT_TEMP_ACTIVE: u32 = 1 << 3;
/// `vcgencmd get_throttled` の bit 19: 起動後に一度でもソフト温度制限があった。
pub const THROTTLED_SOFT_TEMP_OCCURRED: u32 = 1 << 19;

/// CPU ゾーンとして妥当とみなす温度範囲（ミリ℃）。
/// 0℃ 以下（未初期化のセンサーが返す偽の 0℃ を含む）と 150℃ 超（異常値）は除外する。
const MIN_VALID_MILLIDEG: i64 = 1;
const MAX_VALID_MILLIDEG: i64 = 150_000;

/// CPU 温度と温度制限の計測結果。
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ThermalReading {
    /// CPU 温度（℃、小数第 1 位丸め）。
    pub temp_c: f32,
    /// 今、温度制限中か（`/dev/vcio` を読めない環境では `None`）。
    pub throttled: Option<bool>,
    /// 起動後に一度でも温度制限があったか（`/dev/vcio` を読めない環境では `None`）。
    pub throttled_occurred: Option<bool>,
}

/// CPU 温度ゾーン名の優先順位（小さいほど優先）。
fn cpu_zone_priority(zone_type: &str) -> Option<u8> {
    match zone_type {
        "cpu-thermal" => Some(0),
        "cpu_thermal" => Some(1),
        "x86_pkg_temp" => Some(2),
        _ => None,
    }
}

/// `thermal_dir` 配下の `thermal_zone*` から CPU 温度（℃）を読む。
pub fn read_cpu_temp_from(thermal_dir: &Path) -> Option<f32> {
    let entries = fs::read_dir(thermal_dir).ok()?;
    let mut best: Option<(u8, String, f32)> = None;

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("thermal_zone") {
            continue;
        }
        let path = entry.path();
        let Ok(raw_type) = fs::read_to_string(path.join("type")) else {
            continue;
        };
        let Some(prio) = cpu_zone_priority(raw_type.trim()) else {
            continue;
        };
        let Ok(raw_temp) = fs::read_to_string(path.join("temp")) else {
            continue;
        };
        let Ok(milli) = raw_temp.trim().parse::<i64>() else {
            continue;
        };
        if !(MIN_VALID_MILLIDEG..=MAX_VALID_MILLIDEG).contains(&milli) {
            continue;
        }
        let temp_c = (milli as f32 / 100.0).round() / 10.0;
        let better = match &best {
            None => true,
            Some((best_prio, best_name, _)) => (prio, &name) < (*best_prio, best_name),
        };
        if better {
            best = Some((prio, name, temp_c));
        }
    }

    best.map(|(_, _, temp_c)| temp_c)
}

/// `get_throttled` のビットマスクから `(今温度制限中, 起動後に温度制限があった)` を返す。
pub fn parse_throttled_mask(mask: u32) -> (bool, bool) {
    (
        (mask & THROTTLED_SOFT_TEMP_ACTIVE) != 0,
        (mask & THROTTLED_SOFT_TEMP_OCCURRED) != 0,
    )
}

#[cfg(target_os = "linux")]
const VCIO_MAGIC: u64 = b'd' as u64; // 100

/// Linux `drivers/char/broadcom/vcio.c` の `IOCTL_MBOX_PROPERTY` (`_IOWR(100, 0, char *)`)。
#[cfg(target_os = "linux")]
const IOCTL_MBOX_PROPERTY: libc::Ioctl = ((3u64 << 30)
    | ((std::mem::size_of::<*mut libc::c_void>() as u64) << 16)
    | (VCIO_MAGIC << 8)) as libc::Ioctl;

#[cfg(target_os = "linux")]
const RPI_FIRMWARE_GET_THROTTLED: u32 = 0x0003_0046;
#[cfg(target_os = "linux")]
const MBOX_RESPONSE_SUCCESS: u32 = 0x8000_0000;

#[cfg(target_os = "linux")]
#[repr(C, align(16))]
struct MboxBuf([u32; 7]);

#[cfg(target_os = "linux")]
fn read_vcio_throttled() -> Option<u32> {
    use std::fs::OpenOptions;
    use std::os::unix::io::AsRawFd;
    use std::sync::Once;

    static LOG_ONCE: Once = Once::new();

    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .open(DEFAULT_VCIO_PATH)
    {
        Ok(f) => f,
        Err(e) => {
            LOG_ONCE.call_once(|| {
                tracing::info!("{DEFAULT_VCIO_PATH} を開けないため温度制限の判定を無効にする: {e}");
            });
            return None;
        }
    };

    let mut buf = MboxBuf([
        std::mem::size_of::<MboxBuf>() as u32,
        0,
        RPI_FIRMWARE_GET_THROTTLED,
        4,
        0,
        0,
        0,
    ]);

    // SAFETY: `buf` は 16 バイト境界に揃えた 28 バイトの有効なメモリ領域であり、
    // `vcio` ドライバの `IOCTL_MBOX_PROPERTY` が要求する構造（先頭が全体バイト長）を満たす。
    let ret = unsafe { libc::ioctl(file.as_raw_fd(), IOCTL_MBOX_PROPERTY, buf.0.as_mut_ptr()) };
    if ret < 0 {
        let err = std::io::Error::last_os_error();
        LOG_ONCE.call_once(|| {
            tracing::info!("温度制限の取得（ioctl）に失敗した: {err}");
        });
        return None;
    }
    if buf.0[1] != MBOX_RESPONSE_SUCCESS {
        LOG_ONCE.call_once(|| {
            tracing::info!(
                "温度制限の取得応答が異常（code=0x{:08x}）のため判定を無効にする",
                buf.0[1]
            );
        });
        return None;
    }
    Some(buf.0[5])
}

#[cfg(not(target_os = "linux"))]
fn read_vcio_throttled() -> Option<u32> {
    None
}

/// 現在の CPU 温度と温度制限状態を読む。温度が読めなければ `None` を返す。
pub fn read_thermal() -> Option<ThermalReading> {
    let temp_c = read_cpu_temp_from(Path::new(DEFAULT_THERMAL_DIR))?;
    let (throttled, throttled_occurred) = match read_vcio_throttled() {
        Some(mask) => {
            let (active, occurred) = parse_throttled_mask(mask);
            (Some(active), Some(occurred))
        }
        None => (None, None),
    };
    Some(ThermalReading {
        temp_c,
        throttled,
        throttled_occurred,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::{parse_throttled_mask, read_cpu_temp_from};

    fn write_zone(base: &Path, name: &str, zone_type: &str, temp: &str) {
        let dir = base.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("type"), format!("{zone_type}\n")).unwrap();
        fs::write(dir.join("temp"), format!("{temp}\n")).unwrap();
    }

    #[test]
    fn read_cpu_temp_prefers_cpu_thermal_and_ignores_invalid_values() {
        let dir = std::env::temp_dir().join(format!("vertfx-thermal-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // 存在しないゾーンのみ・非 CPU ゾーンのみは None
        write_zone(&dir, "thermal_zone0", "acpitz", "45000");
        write_zone(&dir, "thermal_zone1", "gpu-thermal", "50000");
        assert_eq!(read_cpu_temp_from(&dir), None);

        // 0℃・負数・異常値・非数値は偽値として捨てる
        write_zone(&dir, "thermal_zone2", "cpu-thermal", "0");
        assert_eq!(read_cpu_temp_from(&dir), None);
        write_zone(&dir, "thermal_zone2", "cpu-thermal", "-1000");
        assert_eq!(read_cpu_temp_from(&dir), None);
        write_zone(&dir, "thermal_zone2", "cpu-thermal", "200000");
        assert_eq!(read_cpu_temp_from(&dir), None);
        write_zone(&dir, "thermal_zone2", "cpu-thermal", "invalid");
        assert_eq!(read_cpu_temp_from(&dir), None);

        // x86_pkg_temp をフォールバックとして読める
        write_zone(&dir, "thermal_zone3", "x86_pkg_temp", "61234");
        assert_eq!(read_cpu_temp_from(&dir), Some(61.2));

        // cpu-thermal があれば x86_pkg_temp より優先する
        write_zone(&dir, "thermal_zone2", "cpu-thermal", "52350");
        assert_eq!(read_cpu_temp_from(&dir), Some(52.4));

        let _ = fs::remove_dir_all(&dir);
        // ディレクトリが存在しなければ None
        assert_eq!(read_cpu_temp_from(&dir), None);
    }

    #[test]
    fn parse_throttled_mask_checks_soft_temp_bits_only() {
        assert_eq!(parse_throttled_mask(0x0), (false, false));
        // 低電圧や履歴（bit 0, 1, 2, 16, 17, 18）は温度制限と混同しない
        assert_eq!(parse_throttled_mask(0x0007_0007), (false, false));
        // bit 3: 今、温度制限中
        assert_eq!(parse_throttled_mask(0x0000_0008), (true, false));
        // bit 19: 起動後に一度でも温度制限があった
        assert_eq!(parse_throttled_mask(0x0008_0000), (false, true));
        // 両方
        assert_eq!(parse_throttled_mask(0x0008_0008), (true, true));
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn vcio_ioctl_number_matches_linux_abi() {
        assert_eq!(super::IOCTL_MBOX_PROPERTY, 0xc008_6400);
    }
}
