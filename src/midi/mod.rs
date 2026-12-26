//! 足元のスイッチャーからの MIDI 入力。
//!
//! 専用のスレッドで受け、番号と値だけを `Sink` へ渡す（音声スレッドには触らない）。
//! 何をするかは `control` の割り当てが決める。

#[cfg(target_os = "linux")]
mod alsa;
mod parser;

use std::sync::Mutex;
use std::time::Instant;

use serde::Serialize;

pub use parser::Parser;

use crate::control::foot::Msg;

/// MIDI の受け口からの知らせ。source は機器ごとの番号
pub enum Input {
    Message {
        source: u64,
        msg: Msg,
        at: Instant,
    },
    /// 機器が抜けた（踏まれたままのスイッチを片付ける）
    Gone {
        source: u64,
    },
    /// 機器の一覧が変わった
    Devices,
}

pub type Sink = std::sync::mpsc::Sender<Input>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Device {
    pub name: String,
    /// false は、抜けたか開けない（数秒ごとに探し直している）
    pub connected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// 画面に出す、MIDI の受け口の状態
#[derive(Default)]
pub struct Status {
    devices: Mutex<Vec<Device>>,
}

impl Status {
    pub fn devices(&self) -> Vec<Device> {
        self.devices.lock().unwrap().clone()
    }

    /// 変わったら true
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn update(&self, next: Vec<Device>) -> bool {
        let mut cur = self.devices.lock().unwrap();
        if *cur == next {
            return false;
        }
        *cur = next;
        true
    }
}

/// この環境で MIDI 入力を受けられない理由
pub fn unavailable_reason() -> Option<&'static str> {
    (!cfg!(target_os = "linux")).then_some("この OS では MIDI 入力に対応していません")
}

/// 受け口のスレッドを始める
#[cfg(target_os = "linux")]
pub fn spawn(status: std::sync::Arc<Status>, sink: Sink) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("midi-in".into())
        .spawn(move || alsa::run(&status, &sink))
        .map(|_| ())
}

#[cfg(not(target_os = "linux"))]
pub fn spawn(_: std::sync::Arc<Status>, _: Sink) -> std::io::Result<()> {
    Ok(())
}
