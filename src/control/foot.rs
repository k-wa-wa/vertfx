//! 足元のスイッチの押し方の判定（短押し・長押し）。時刻を外から受け取り、何をするかは決めない。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::library::{Trigger, TriggerKind};

/// 長押しとみなす時間
pub const LONG_PRESS: Duration = Duration::from_millis(500);
/// 踏んだとみなす値
const DOWN: u8 = 64;

/// 受け取った信号。ノートは強さによらず 127（踏んだ）か 0（離した）にそろえる
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Msg {
    pub trigger: Trigger,
    pub value: u8,
}

/// 判定に使う、登録されたスイッチの情報
pub struct Registered {
    pub id: String,
    pub releases: bool,
}

#[derive(Debug, PartialEq)]
pub enum Out<U> {
    /// 踏んだ
    Short { switch: String },
    /// そのまま踏み続けた。undo は短押しの結果を取り消すもの
    Long { switch: String, undo: Option<U> },
    /// 離した信号を送る機器かどうかが分かった
    Releases { switch: String, on: bool },
}

type Key = (u64, Trigger);

struct Held<U> {
    key: Key,
    switch: String,
    due: Instant,
    undo: Option<U>,
}

/// 踏まれているスイッチの状態。番号は送り手（機器）ごとに分けて見る
pub struct Switchboard<U> {
    last: HashMap<Key, u8>,
    held: Vec<Held<U>>,
}

impl<U> Default for Switchboard<U> {
    fn default() -> Self {
        Self {
            last: HashMap::new(),
            held: Vec::new(),
        }
    }
}

impl<U> Switchboard<U> {
    /// 信号を 1 つ受け取る。先に、その時刻までの長押し（`due`）を取り出しておくこと
    pub fn message(
        &mut self,
        source: u64,
        msg: Msg,
        at: Instant,
        registered: Option<Registered>,
    ) -> Vec<Out<U>> {
        let key = (source, msg.trigger);
        if msg.trigger.kind == TriggerKind::Pc {
            return registered
                .map(|r| Out::Short { switch: r.id })
                .into_iter()
                .collect();
        }
        let prev = self.last.insert(key, msg.value).unwrap_or(0);
        let (down, was_down) = (msg.value >= DOWN, prev >= DOWN);
        if down && was_down && msg.value != prev {
            // エクスプレッションペダルのように動き続ける値は、踏み直しとみなさない
            return Vec::new();
        }
        self.held.retain(|h| h.key != key);
        let Some(r) = registered else {
            return Vec::new();
        };
        let mut out = Vec::new();
        match (was_down, down) {
            (true, true) => {
                // 離した信号が来ないまま、もう一度踏まれた
                if r.releases {
                    out.push(Out::Releases {
                        switch: r.id.clone(),
                        on: false,
                    });
                }
                out.push(Out::Short { switch: r.id });
            }
            (false, true) => {
                if r.releases {
                    self.held.push(Held {
                        key,
                        switch: r.id.clone(),
                        due: at + LONG_PRESS,
                        undo: None,
                    });
                }
                out.push(Out::Short { switch: r.id });
            }
            (true, false) if !r.releases => out.push(Out::Releases {
                switch: r.id,
                on: true,
            }),
            _ => {}
        }
        out
    }

    /// 短押しで行ったことの取り消し方を、踏まれているスイッチに持たせる
    pub fn set_undo(&mut self, source: u64, trigger: Trigger, undo: Option<U>) {
        if let Some(h) = self.held.iter_mut().find(|h| h.key == (source, trigger)) {
            h.undo = undo;
        }
    }

    /// 踏まれているスイッチを、長押しにしない
    pub fn cancel(&mut self, source: u64, trigger: Trigger) {
        self.held.retain(|h| h.key != (source, trigger));
    }

    /// 踏まれているスイッチをすべて、長押しにしない
    pub fn cancel_all(&mut self) {
        self.held.clear();
    }

    /// 指定したスイッチ以外で踏まれているスイッチを、長押しにしない
    pub fn cancel_except(&mut self, source: u64, trigger: Trigger) {
        self.held.retain(|h| h.key == (source, trigger));
    }

    /// 指定したトリガーの直前の値（未受信なら 0）
    pub fn last_value(&self, source: u64, trigger: Trigger) -> u8 {
        self.last.get(&(source, trigger)).copied().unwrap_or(0)
    }

    /// now までに長押しになったもの
    pub fn due(&mut self, now: Instant) -> Vec<Out<U>> {
        self.held
            .extract_if(.., |h| h.due <= now)
            .map(|h| Out::Long {
                switch: h.switch,
                undo: h.undo,
            })
            .collect()
    }

    pub fn next_due(&self) -> Option<Instant> {
        self.held.iter().map(|h| h.due).min()
    }

    /// 送り手がいなくなった。踏まれたままにせず、長押しにもしない
    pub fn gone(&mut self, source: u64) {
        self.last.retain(|(s, _), _| *s != source);
        self.held.retain(|h| h.key.0 != source);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CC20: Trigger = Trigger {
        kind: TriggerKind::Cc,
        number: 20,
    };

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    fn send(b: &mut Switchboard<u8>, value: u8, at: Instant, releases: bool) -> Vec<Out<u8>> {
        let id = "w1".to_string();
        let msg = Msg {
            trigger: CC20,
            value,
        };
        b.message(1, msg, at, Some(Registered { id, releases }))
    }

    fn short() -> Out<u8> {
        Out::Short {
            switch: "w1".into(),
        }
    }

    #[test]
    fn short_press_fires_on_the_way_down_and_long_press_carries_undo() {
        let mut b = Switchboard::default();
        let t = Instant::now();
        assert_eq!(send(&mut b, 127, t, true), [short()]);
        b.set_undo(1, CC20, Some(7));
        assert!(b.due(t + ms(499)).is_empty());
        let long = Out::Long {
            switch: "w1".into(),
            undo: Some(7),
        };
        assert_eq!(b.due(t + ms(500)), [long]);
        assert!(b.due(t + ms(2000)).is_empty(), "長押しが 2 回効いた");
        assert!(send(&mut b, 0, t + ms(2000), true).is_empty());

        // 0.5 秒より前に離せば、長押しにならない
        assert_eq!(send(&mut b, 127, t + ms(3000), true), [short()]);
        send(&mut b, 0, t + ms(3400), true);
        assert!(b.due(t + ms(9000)).is_empty());
    }

    #[test]
    fn device_without_release_never_becomes_a_long_press() {
        let mut b = Switchboard::default();
        let t = Instant::now();
        assert_eq!(send(&mut b, 127, t, false), [short()]);
        assert!(b.due(t + ms(9000)).is_empty());
        assert_eq!(send(&mut b, 127, t + ms(9000), false), [short()]);
        // 離した信号が来れば、送る機器だと分かる
        let learned = Out::Releases {
            switch: "w1".into(),
            on: true,
        };
        assert_eq!(send(&mut b, 0, t + ms(9100), false), [learned]);

        // 送ると思っていた機器が離さずにもう一度踏んできたら、送らない機器だと分かる
        send(&mut b, 127, t + ms(10000), true);
        let unlearned = Out::Releases {
            switch: "w1".into(),
            on: false,
        };
        assert_eq!(send(&mut b, 127, t + ms(10100), true), [unlearned, short()]);
        assert!(b.due(t + ms(20000)).is_empty());

        // PC には離した信号が無い
        let pc = Msg {
            trigger: Trigger {
                kind: TriggerKind::Pc,
                number: 3,
            },
            value: 127,
        };
        let reg = Registered {
            id: "w1".into(),
            releases: true,
        };
        assert_eq!(b.message(1, pc, t, Some(reg)), [short()]);
        assert!(b.next_due().is_none());
    }

    #[test]
    fn moving_value_is_one_press_and_a_lost_device_is_not_a_long_press() {
        let mut b = Switchboard::default();
        let t = Instant::now();
        assert_eq!(send(&mut b, 70, t, true), [short()]);
        assert!(send(&mut b, 90, t + ms(10), true).is_empty());
        assert!(b.next_due().is_some());
        b.gone(1);
        assert!(b.due(t + ms(9000)).is_empty());
        assert_eq!(send(&mut b, 127, t + ms(9000), true), [short()]);
    }
}
