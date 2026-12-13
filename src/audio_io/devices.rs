//! オーディオインターフェースの列挙。

use cpal::traits::{DeviceTrait, HostTrait};
use serde::Serialize;

use super::input;
use crate::realtime::rig::MAX_CHANNELS;

pub(crate) const DEVICE_PREFIX: &str = "device:";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeviceInfo {
    pub id: String,
    pub label: String,
    /// 入力・出力のチャンネル数
    pub inputs: usize,
    pub outputs: usize,
}

/// 使えるオーディオインターフェースの一覧（サーバーの出力デバイス。入力のチャンネル数は同じ id の入力デバイスから取る）
pub fn list_devices() -> Vec<DeviceInfo> {
    let mut list = Vec::new();
    match cpal::default_host().output_devices() {
        Ok(devices) => {
            for d in devices {
                let Ok(id) = d.id() else { continue };
                let label = d
                    .description()
                    .map(|desc| desc.to_string())
                    .unwrap_or_else(|_| id.to_string());
                let outputs = d
                    .default_output_config()
                    .map_or(0, |c| (c.channels() as usize).min(MAX_CHANNELS));
                let id = id.to_string();
                list.push(DeviceInfo {
                    inputs: input::input_channels(&id),
                    outputs,
                    id: format!("{DEVICE_PREFIX}{id}"),
                    label,
                });
            }
        }
        Err(e) => tracing::warn!("出力デバイスを列挙できない: {e}"),
    }
    list
}
