//! ALSA の探索・受信と長押し判定の時計。音声スレッドには渡さない。
use super::{App, commands::perform};
use crate::control::live::Event;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub fn start(app: Arc<App>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let demo = app.shared.graph.demo();
    assert!(app.midi.set(tx.clone()).is_ok());
    // 受信スレッドでは時刻を記録するだけにし、部品の構築やファイル同期を待たない。
    std::thread::spawn(move || {
        let apply = |event, at| {
            if let Err(e) = perform(&app, event, at) {
                tracing::warn!("MIDI 操作に失敗した: {e:#}");
                let _ = app
                    .events_tx
                    .send(serde_json::json!({"t":"error","message":e.to_string()}).to_string());
            }
        };
        loop {
            match rx.recv_timeout(Duration::from_millis(5)) {
                Ok((event, at)) => {
                    // 受信が途切れない間も、次の操作の受信時刻までに成立した長押しを先に処理する。
                    apply(Event::Tick, at);
                    apply(event, at);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    apply(Event::Tick, Instant::now());
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    std::thread::spawn(move || {
        let dispatch = |event| {
            if tx.send((event, Instant::now())).is_err() {
                tracing::error!("MIDI 制御スレッドが停止した");
            }
        };
        let mut scan = Instant::now();
        #[cfg(target_os = "linux")]
        let mut input = None;
        loop {
            if Instant::now() >= scan {
                scan = Instant::now() + Duration::from_secs(3);
                #[cfg(target_os = "linux")]
                let mut devices = match linux::scan(&mut input) {
                    Ok(names) => names,
                    Err(e) => {
                        input = None;
                        vec![format!("ALSA 接続待ち（{e}）")]
                    }
                };
                #[cfg(not(target_os = "linux"))]
                let mut devices = vec!["ALSA 非対応".into()];
                if demo {
                    devices.insert(0, "デモスイッチ（接続中）".into());
                }
                dispatch(Event::Devices(devices));
            }
            #[cfg(target_os = "linux")]
            if let Some((seq, _)) = &input
                && let Err(e) = linux::receive(seq, &dispatch)
            {
                tracing::warn!("MIDI 受信に失敗した: {e}");
                input = None;
                dispatch(Event::Devices(vec![format!("MIDI 再接続待ち（{e}）")]));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
}

#[cfg(target_os = "linux")]
mod linux {
    use crate::control::live::{Event, Key, MidiKind};
    use alsa::seq::{
        Addr, ClientIter, EvCtrl, EvNote, EventType, PortCap, PortIter, PortSubscribe,
        PortSubscribeIter, PortType, QuerySubsType, Seq,
    };

    pub fn scan(input: &mut Option<(Seq, Addr)>) -> alsa::Result<Vec<String>> {
        if input.is_none() {
            let seq = Seq::open(None, Some(alsa::Direction::Capture), true)?;
            seq.set_client_name(c"vertfx")?;
            let port = seq.create_simple_port(
                c"vertfx",
                PortCap::WRITE | PortCap::SUBS_WRITE,
                PortType::MIDI_GENERIC | PortType::APPLICATION,
            )?;
            let dest = Addr {
                client: seq.client_id()?,
                port,
            };
            *input = Some((seq, dest));
        }
        let (seq, dest) = input.as_ref().unwrap();
        let mut devices = vec![];
        for client in ClientIter::new(seq) {
            for port in PortIter::new(seq, client.get_client()) {
                if !port.get_type().contains(PortType::HARDWARE)
                    || !port
                        .get_capability()
                        .contains(PortCap::READ | PortCap::SUBS_READ)
                {
                    continue;
                }
                let name = port.get_name().unwrap_or("MIDI");
                if !PortSubscribeIter::new(seq, *dest, QuerySubsType::WRITE)
                    .any(|s| s.get_sender() == port.addr())
                {
                    let sub = PortSubscribe::empty()?;
                    sub.set_sender(port.addr());
                    sub.set_dest(*dest);
                    if let Err(e) = seq.subscribe_port(&sub) {
                        devices.push(format!("{name}（接続失敗 {e}）"));
                        continue;
                    }
                }
                devices.push(format!("{name}（接続中）"));
            }
        }
        Ok(devices)
    }

    pub fn receive(seq: &Seq, dispatch: &impl Fn(Event)) -> alsa::Result<()> {
        let mut input = seq.input();
        while input.event_input_pending(true)? > 0 {
            let e = input.event_input()?;
            let (kind, number, down) = match e.get_type() {
                EventType::Controller | EventType::Pgmchange => {
                    let Some(c) = e.get_data::<EvCtrl>() else {
                        continue;
                    };
                    if e.get_type() == EventType::Pgmchange {
                        (MidiKind::Pc, c.value as u8, true)
                    } else {
                        (MidiKind::Cc, c.param as u8, c.value > 0)
                    }
                }
                EventType::Noteon | EventType::Noteoff => {
                    let Some(n) = e.get_data::<EvNote>() else {
                        continue;
                    };
                    (
                        MidiKind::Note,
                        n.note,
                        e.get_type() == EventType::Noteon && n.velocity > 0,
                    )
                }
                _ => continue,
            };
            dispatch(Event::Signal(Key { kind, number }, down));
        }
        Ok(())
    }
}
