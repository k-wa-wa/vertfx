//! MIDI のバイト列から、CC・PC・ノートを取り出す。

use crate::control::foot::Msg;
use crate::control::library::{Trigger, TriggerKind};

/// バイトを 1 つずつ受け取る（ステータスの省略と、間に挟まるリアルタイムメッセージに対応する）
#[derive(Default)]
pub struct Parser {
    /// 今のステータス（0 は無し。SysEx などの中では無しにして読み飛ばす）
    status: u8,
    first: Option<u8>,
}

impl Parser {
    pub fn push(&mut self, byte: u8) -> Option<Msg> {
        match byte {
            // クロックなどのリアルタイムメッセージは、他のメッセージの途中にも来る
            0xF8.. => None,
            0xF0..0xF8 => {
                *self = Self::default();
                None
            }
            0x80.. => {
                self.status = byte;
                self.first = None;
                None
            }
            data => self.data(data),
        }
    }

    fn data(&mut self, data: u8) -> Option<Msg> {
        let msg = |kind, number, value| {
            Some(Msg {
                trigger: Trigger { kind, number },
                value,
            })
        };
        match self.status & 0xF0 {
            0xC0 => msg(TriggerKind::Pc, data, 127),
            0x80 | 0x90 | 0xA0 | 0xB0 | 0xE0 => {
                let Some(first) = self.first.take() else {
                    self.first = Some(data);
                    return None;
                };
                match self.status & 0xF0 {
                    0xB0 => msg(TriggerKind::Cc, first, data),
                    // 強さ 0 のノートオンは、ノートオフと同じ意味である
                    0x90 if data > 0 => msg(TriggerKind::Note, first, 127),
                    0x80 | 0x90 => msg(TriggerKind::Note, first, 0),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(bytes: &[u8]) -> Vec<(TriggerKind, u8, u8)> {
        let mut p = Parser::default();
        bytes
            .iter()
            .filter_map(|b| p.push(*b))
            .map(|m| (m.trigger.kind, m.trigger.number, m.value))
            .collect()
    }

    #[test]
    fn reads_running_status_and_skips_other_messages() {
        use TriggerKind::{Cc, Note, Pc};
        // ステータスを省いた続きと、途中に挟まるクロック
        assert_eq!(
            parse(&[0xB0, 20, 0xF8, 127, 20, 0]),
            [(Cc, 20, 127), (Cc, 20, 0)]
        );
        assert_eq!(parse(&[0xC3, 5, 6]), [(Pc, 5, 127), (Pc, 6, 127)]);
        assert_eq!(
            parse(&[0x90, 60, 30, 60, 0, 0x81, 61, 64]),
            [(Note, 60, 127), (Note, 60, 0), (Note, 61, 0)]
        );
        // SysEx の中身と、ピッチベンド・チャンネルプレッシャーは番号にしない
        assert_eq!(
            parse(&[0xF0, 20, 127, 0xF7, 1, 2, 0xE0, 1, 2, 0xD0, 9, 0xB1, 7, 64]),
            [(Cc, 7, 64)]
        );
    }
}
