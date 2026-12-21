//! Linux ALSA Sequencer からの MIDI 入力監視と自動再接続。

use std::collections::{BTreeMap, HashSet};
use std::ffi::CString;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use alsa::Direction;
use alsa::poll::{self, Descriptors};
use alsa::seq::{
    Addr, ClientIter, EvCtrl, EvNote, EventType, PortCap, PortIter, PortSubscribe, PortType, Seq,
};
use tokio::sync::mpsc;

use super::{MidiDeviceInfo, MidiInputEvent, MidiMessage};

const RESCAN_INTERVAL: Duration = Duration::from_secs(2);

pub fn spawn_alsa_midi(tx: mpsc::Sender<MidiInputEvent>) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    std::thread::Builder::new()
        .name("alsa-midi".into())
        .spawn(move || run_loop(&tx, &stop2))
        .expect("spawn alsa-midi thread");
    stop
}

fn run_loop(tx: &mpsc::Sender<MidiInputEvent>, stop: &AtomicBool) {
    let seq = match Seq::open(None, Some(Direction::Capture), true) {
        Ok(s) => s,
        Err(e) => {
            let reason = format!("ALSA MIDI を開けない: {e}");
            tracing::warn!("{reason}");
            let _ = tx.blocking_send(MidiInputEvent::BackendState {
                available: false,
                unavailable_reason: Some(reason),
                devices: Vec::new(),
            });
            return;
        }
    };

    if let Err(e) = seq.set_client_name(&CString::new("vertfx").unwrap()) {
        tracing::warn!("ALSA MIDI クライアント名の設定に失敗: {e}");
    }
    let my_port = match seq.create_simple_port(
        &CString::new("midi-in").unwrap(),
        PortCap::WRITE | PortCap::SUBS_WRITE,
        PortType::MIDI_GENERIC | PortType::APPLICATION,
    ) {
        Ok(p) => p,
        Err(e) => {
            let reason = format!("ALSA MIDI 入力ポートを作れない: {e}");
            tracing::warn!("{reason}");
            let _ = tx.blocking_send(MidiInputEvent::BackendState {
                available: false,
                unavailable_reason: Some(reason),
                devices: Vec::new(),
            });
            return;
        }
    };

    let my_client = seq.client_id().unwrap_or(-1);
    let my_addr = Addr {
        client: my_client,
        port: my_port,
    };

    // デバイス挿抜の通知を受けるため System Announce ポートを購読する
    if let Ok(sub) = PortSubscribe::empty() {
        sub.set_sender(Addr::system_announce());
        sub.set_dest(my_addr);
        let _ = seq.subscribe_port(&sub);
    }

    let mut subscribed: HashSet<(i32, i32)> = HashSet::new();
    let mut last_devices: Option<Vec<MidiDeviceInfo>> = None;
    let mut last_scan = Instant::now() - RESCAN_INTERVAL;
    let mut needs_scan = true;

    while !stop.load(Ordering::Relaxed) {
        if needs_scan || last_scan.elapsed() >= RESCAN_INTERVAL {
            let devices = sync_subscriptions(&seq, my_client, my_addr, &mut subscribed);
            if last_devices.as_ref() != Some(&devices) {
                match tx.try_send(MidiInputEvent::BackendState {
                    available: true,
                    unavailable_reason: None,
                    devices: devices.clone(),
                }) {
                    Ok(()) => last_devices = Some(devices),
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        tracing::warn!("MIDI 状態通知キューが満杯のため次回再試行する");
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => break,
                }
            }
            last_scan = Instant::now();
            needs_scan = false;
        }

        if let Ok(mut fds) = (&seq, Some(Direction::Capture)).get() {
            let _ = poll::poll(&mut fds, 200);
        } else {
            std::thread::sleep(Duration::from_millis(200));
        }

        let mut input = seq.input();
        while let Ok(ev) = input.event_input() {
            let t = ev.get_type();
            match t {
                EventType::PortStart | EventType::PortChange => {
                    if let Some(addr) = ev.get_data::<Addr>() {
                        subscribed.remove(&(addr.client, addr.port));
                    }
                    needs_scan = true;
                }
                EventType::PortExit => {
                    if let Some(addr) = ev.get_data::<Addr>() {
                        subscribed.remove(&(addr.client, addr.port));
                    }
                    needs_scan = true;
                }
                EventType::ClientStart => {
                    if let Some(addr) = ev.get_data::<Addr>() {
                        subscribed.retain(|&(c, _)| c != addr.client);
                    }
                    needs_scan = true;
                }
                EventType::ClientExit => {
                    if let Some(addr) = ev.get_data::<Addr>() {
                        subscribed.retain(|&(c, _)| c != addr.client);
                    }
                    needs_scan = true;
                }
                EventType::Controller => {
                    if let Some(d) = ev.get_data::<EvCtrl>() {
                        try_send_msg(
                            tx,
                            MidiMessage::Cc {
                                channel: d.channel & 0x0f,
                                number: (d.param as u8) & 0x7f,
                                value: d.value.clamp(0, 127) as u8,
                            },
                        );
                    }
                }
                EventType::Pgmchange => {
                    if let Some(d) = ev.get_data::<EvCtrl>() {
                        try_send_msg(
                            tx,
                            MidiMessage::Pc {
                                channel: d.channel & 0x0f,
                                program: (d.value.clamp(0, 127)) as u8,
                            },
                        );
                    }
                }
                EventType::Noteon => {
                    if let Some(d) = ev.get_data::<EvNote>() {
                        let msg = if d.velocity == 0 {
                            MidiMessage::NoteOff {
                                channel: d.channel & 0x0f,
                                note: d.note & 0x7f,
                            }
                        } else {
                            MidiMessage::NoteOn {
                                channel: d.channel & 0x0f,
                                note: d.note & 0x7f,
                                velocity: d.velocity & 0x7f,
                            }
                        };
                        try_send_msg(tx, msg);
                    }
                }
                EventType::Noteoff => {
                    if let Some(d) = ev.get_data::<EvNote>() {
                        try_send_msg(
                            tx,
                            MidiMessage::NoteOff {
                                channel: d.channel & 0x0f,
                                note: d.note & 0x7f,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
    }
}

fn try_send_msg(tx: &mpsc::Sender<MidiInputEvent>, msg: MidiMessage) {
    if let Err(mpsc::error::TrySendError::Full(_)) = tx.try_send(MidiInputEvent::Message(msg)) {
        tracing::warn!("MIDI イベントキューが満杯のため入力を 1 件落とした");
    }
}

fn sync_subscriptions(
    seq: &Seq,
    my_client: i32,
    my_addr: Addr,
    subscribed: &mut HashSet<(i32, i32)>,
) -> Vec<MidiDeviceInfo> {
    let mut active_ports = HashSet::new();
    let mut devices: BTreeMap<String, MidiDeviceInfo> = BTreeMap::new();
    let want_cap = PortCap::READ | PortCap::SUBS_READ;

    for client in ClientIter::new(seq) {
        let cid = client.get_client();
        if cid == 0 || cid == my_client {
            continue;
        }
        let cname = client.get_name().unwrap_or("MIDI 機器").trim().to_string();
        for port in PortIter::new(seq, cid) {
            let cap = port.get_capability();
            if !cap.contains(want_cap) || cap.contains(PortCap::NO_EXPORT) {
                continue;
            }
            let pid = port.get_port();
            let pname = port.get_name().unwrap_or("").trim().to_string();
            let key = (cid, pid);
            active_ports.insert(key);
            if !subscribed.contains(&key)
                && let Ok(sub) = PortSubscribe::empty()
            {
                sub.set_sender(Addr {
                    client: cid,
                    port: pid,
                });
                sub.set_dest(my_addr);
                if seq.subscribe_port(&sub).is_ok() {
                    subscribed.insert(key);
                    tracing::info!("MIDI 入力に接続: {cname} ({pname}) [{cid}:{pid}]");
                }
            }
            let display = if pname.is_empty() || pname == cname {
                cname.clone()
            } else {
                format!("{cname} · {pname}")
            };
            let id = format!("{cid}:{pid}");
            devices.insert(
                id.clone(),
                MidiDeviceInfo {
                    id,
                    name: display,
                    connected: subscribed.contains(&key),
                },
            );
        }
    }

    subscribed.retain(|k| active_ports.contains(k));
    devices.into_values().collect()
}
