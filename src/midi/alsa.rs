//! ALSA の rawmidi からの入力（USB の機器と、Pisound のような HAT の MIDI 端子）。
//! 使える入力を全部開き、抜き差しは数秒ごとに探し直して追う。

use std::collections::BTreeMap;
use std::ffi::CString;
use std::io::Read;
use std::time::{Duration, Instant};

use alsa::rawmidi::Rawmidi;
use alsa::{Ctl, Direction, card, poll};

use super::{Device, Input, Parser, Sink, Status};

const RESCAN: Duration = Duration::from_secs(2);

struct Open {
    /// `hw:カード,デバイス,サブデバイス`
    pcm: String,
    name: String,
    source: u64,
    midi: Rawmidi,
    parser: Parser,
}

/// 今ある入力（ALSA の名前 → 表示名）
fn scan() -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    for card in card::Iter::new().flatten() {
        let Ok(ctl) = Ctl::from_card(&card, false) else {
            continue;
        };
        let name = card.get_name().unwrap_or_else(|_| "MIDI 機器".into());
        let inputs: Vec<_> = alsa::rawmidi::Iter::new(&ctl)
            .flatten()
            .filter(|i| i.get_stream() == Direction::Capture)
            .collect();
        for i in &inputs {
            let (dev, sub) = (i.get_device(), i.get_subdevice());
            let label = match i.get_subdevice_name() {
                Ok(s) if inputs.len() > 1 && !s.is_empty() => format!("{name}（{s}）"),
                _ => name.clone(),
            };
            found.insert(format!("hw:{},{dev},{sub}", card.get_index()), label);
        }
    }
    found
}

fn open(pcm: &str) -> Result<Rawmidi, alsa::Error> {
    let name = CString::new(pcm).expect("名前に NUL は入らない");
    Rawmidi::open(&name, Direction::Capture, true)
}

pub(super) fn run(status: &Status, sink: &Sink) {
    let mut opened: Vec<Open> = Vec::new();
    // これまでに見えた機器。抜けても、探していることが分かるよう一覧に残す
    let mut seen: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut next_source = 1u64;
    let mut next_scan = Instant::now();
    loop {
        if Instant::now() >= next_scan {
            next_scan = Instant::now() + RESCAN;
            let found = scan();
            let lost = opened.extract_if(.., |o| found.get(&o.pcm) != Some(&o.name));
            for o in lost.collect::<Vec<_>>() {
                close(&o, "抜けた", sink);
            }
            seen.values_mut().for_each(|e| *e = None);
            for (pcm, name) in found {
                let error = if opened.iter().any(|o| o.pcm == pcm) {
                    None
                } else {
                    match open(&pcm) {
                        Ok(midi) => {
                            tracing::info!("MIDI 入力を開いた: {name}（{pcm}）");
                            opened.push(Open {
                                pcm,
                                name: name.clone(),
                                source: next_source,
                                midi,
                                parser: Parser::default(),
                            });
                            next_source += 1;
                            None
                        }
                        Err(e) => Some(format!("開けません: {e}")),
                    }
                };
                seen.insert(name, error);
            }
        }
        let devices = seen
            .iter()
            .map(|(name, error)| Device {
                name: name.clone(),
                connected: opened.iter().any(|o| o.name == *name),
                error: error.clone(),
            })
            .collect();
        if status.update(devices) && sink.send(Input::Devices).is_err() {
            return;
        }
        let wait = next_scan.saturating_duration_since(Instant::now());
        if opened.is_empty() {
            std::thread::sleep(wait);
            continue;
        }
        let items: Vec<&dyn poll::Descriptors> = opened.iter().map(|o| &o.midi as _).collect();
        if let Err(e) = poll::poll_all(&items, wait.as_millis() as i32) {
            tracing::warn!("MIDI 入力を待てない: {e}");
            std::thread::sleep(Duration::from_millis(200));
        }
        drop(items);
        let broken = opened.extract_if(.., |o| !receive(o, sink));
        for o in broken.collect::<Vec<_>>() {
            close(&o, "読めなくなった", sink);
        }
    }
}

fn close(o: &Open, why: &str, sink: &Sink) {
    tracing::warn!("MIDI 入力が{why}（探し直す）: {}", o.name);
    let _ = sink.send(Input::Gone { source: o.source });
}

/// 届いている分を全部読む。機器が使えなくなったら false
fn receive(o: &mut Open, sink: &Sink) -> bool {
    let mut buf = [0u8; 256];
    loop {
        match o.midi.io().read(&mut buf) {
            Ok(0) => return true,
            Ok(n) => {
                let at = Instant::now();
                for msg in buf[..n].iter().filter_map(|b| o.parser.push(*b)) {
                    let _ = sink.send(Input::Message {
                        source: o.source,
                        msg,
                        at,
                    });
                }
            }
            // alsa クレートは、負のままの errno を渡してくる
            Err(e) => match e.raw_os_error().map(i32::abs) {
                Some(libc_errno::EAGAIN | libc_errno::EINTR) => return true,
                // 取りこぼし。続きから読める
                Some(libc_errno::EPIPE) => {}
                _ => return false,
            },
        }
    }
}

/// Linux の errno（x86_64 と aarch64 で同じ値）
mod libc_errno {
    pub const EINTR: i32 = 4;
    pub const EAGAIN: i32 = 11;
    pub const EPIPE: i32 = 32;
}
