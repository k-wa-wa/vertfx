//! ALSA MIDI 入力・割り当て解決・長押し判定・タップテンポ制御。
//! 音声スレッドとは分離して制御層（Tokio タスクと専用スレッド）で動く。

#[cfg(target_os = "linux")]
pub mod alsa;
pub mod router;

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::control::MidiTrigger;

pub use router::{HOLD_DURATION, HoldSchedule, MidiRouter, RouterOutcome};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum MidiMessage {
    Cc {
        #[serde(default)]
        channel: u8,
        number: u8,
        value: u8,
    },
    Pc {
        #[serde(default)]
        channel: u8,
        program: u8,
    },
    NoteOn {
        #[serde(default)]
        channel: u8,
        note: u8,
        velocity: u8,
    },
    NoteOff {
        #[serde(default)]
        channel: u8,
        note: u8,
    },
}

impl MidiMessage {
    pub fn summary(&self) -> String {
        match self {
            Self::Cc {
                channel,
                number,
                value,
            } => format!("CH{} CC {} ({})", channel + 1, number, value),
            Self::Pc { channel, program } => format!("CH{} PC {}", channel + 1, program),
            Self::NoteOn {
                channel,
                note,
                velocity,
            } => format!("CH{} Note {} ({})", channel + 1, note, velocity),
            Self::NoteOff { channel, note } => format!("CH{} Note {} OFF", channel + 1, note),
        }
    }

    pub fn to_trigger(&self) -> Option<MidiTrigger> {
        match *self {
            Self::Cc { number, value, .. } if value >= 64 => Some(MidiTrigger::Cc {
                channel: None,
                number,
            }),
            Self::Pc { program, .. } => Some(MidiTrigger::Pc {
                channel: None,
                program,
            }),
            Self::NoteOn { note, velocity, .. } if velocity > 0 => Some(MidiTrigger::Note {
                channel: None,
                note,
            }),
            _ => None,
        }
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        match *self {
            Self::Cc {
                channel,
                number,
                value,
            } => {
                if channel > 15 || number > 127 || value > 127 {
                    anyhow::bail!("MIDI CC の値が範囲外: ch={channel} cc={number} val={value}");
                }
            }
            Self::Pc { channel, program } => {
                if channel > 15 || program > 127 {
                    anyhow::bail!("MIDI PC の値が範囲外: ch={channel} pc={program}");
                }
            }
            Self::NoteOn {
                channel,
                note,
                velocity,
            } => {
                if channel > 15 || note > 127 || velocity > 127 {
                    anyhow::bail!(
                        "MIDI NoteOn の値が範囲外: ch={channel} note={note} vel={velocity}"
                    );
                }
            }
            Self::NoteOff { channel, note } => {
                if channel > 15 || note > 127 {
                    anyhow::bail!("MIDI NoteOff の値が範囲外: ch={channel} note={note}");
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct MidiDeviceInfo {
    pub id: String,
    pub name: String,
    pub connected: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct MidiLastEvent {
    pub trigger: MidiTrigger,
    pub summary: String,
    pub at_ms: u64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct MidiStatus {
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
    pub devices: Vec<MidiDeviceInfo>,
    pub learning: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub learning_target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_event: Option<MidiLastEvent>,
}

pub(crate) fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub enum MidiInputEvent {
    Message(MidiMessage),
    BackendState {
        available: bool,
        unavailable_reason: Option<String>,
        devices: Vec<MidiDeviceInfo>,
    },
}

/// テストや非 Linux 環境で使うダミーバックエンド
#[cfg(not(target_os = "linux"))]
pub fn spawn_backend(tx: mpsc::Sender<MidiInputEvent>) -> Arc<std::sync::atomic::AtomicBool> {
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _ = tx.try_send(MidiInputEvent::BackendState {
        available: false,
        unavailable_reason: Some("この環境では ALSA MIDI を利用できない".into()),
        devices: Vec::new(),
    });
    stop
}

#[cfg(target_os = "linux")]
pub fn spawn_backend(tx: mpsc::Sender<MidiInputEvent>) -> Arc<std::sync::atomic::AtomicBool> {
    alsa::spawn_alsa_midi(tx)
}
