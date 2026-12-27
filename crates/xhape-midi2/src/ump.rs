//! MIDI 1.0 messages as the packets of 32-bit words (UMP) that Windows MIDI Services speaks, and back.

/// The most bytes of one SysEx kept; a longer one is left out.
const MAX_SYSEX: usize = 1 << 16;

/// Calls `send` with each packet of one MIDI 1.0 message, on group 0, until it answers `false`. Answers whether all went
/// out; what is not a whole message sends nothing.
pub fn encode(message: &[u8], mut send: impl FnMut(&[u32]) -> bool) -> bool {
    let Some((&status, data)) = message.split_first() else {
        return false;
    };
    if status == 0xF0 {
        let Some((0xF7, data)) = data.split_last().map(|(last, data)| (*last, data)) else {
            return false;
        };
        return data.iter().all(|byte| *byte < 0x80) && encode_sysex(data, send);
    }
    if data_len(status) != Some(data.len()) || data.iter().any(|byte| *byte >= 0x80) {
        return false;
    }
    let kind = if status < 0xF0 { 0x2 } else { 0x1 };
    let byte = |at: usize| data.get(at).copied().unwrap_or(0);
    send(&[u32::from_be_bytes([kind << 4, status, byte(0), byte(1)])])
}

fn encode_sysex(data: &[u8], mut send: impl FnMut(&[u32]) -> bool) -> bool {
    let last = data.len().div_ceil(6).max(1) - 1;
    (0..=last).all(|at| {
        let chunk = &data[at * 6..data.len().min(at * 6 + 6)];
        // Whole, start, continue, end.
        let part = match (at == 0, at == last) {
            (true, true) => 0,
            (true, false) => 1,
            (false, false) => 2,
            (false, true) => 3,
        };
        let mut bytes = [0; 8];
        bytes[0] = 0x3 << 4;
        bytes[1] = part << 4 | chunk.len() as u8;
        bytes[2..2 + chunk.len()].copy_from_slice(chunk);
        let [a, b, c, d, e, f, g, h] = bytes;
        send(&[
            u32::from_be_bytes([a, b, c, d]),
            u32::from_be_bytes([e, f, g, h]),
        ])
    })
}

/// How many data bytes follow a status byte, or `None` for a byte that starts no message of a fixed length.
fn data_len(status: u8) -> Option<usize> {
    match status {
        0xC0..=0xDF | 0xF1 | 0xF3 => Some(1),
        0x80..=0xEF | 0xF2 => Some(2),
        0xF6 | 0xF8 | 0xFA..=0xFC | 0xFE | 0xFF => Some(0),
        _ => None,
    }
}

/// Puts the packets that arrive back into MIDI 1.0 messages.
#[derive(Debug, Default)]
pub struct Decoder {
    /// The SysEx that is arriving, `F0` first; empty while there is none.
    sysex: Vec<u8>,
}

impl Decoder {
    /// Takes one packet and calls `on` with the message it ends, if any. MIDI 2.0 messages are left out: the port says it
    /// is a MIDI 1.0 one, so none should come.
    pub fn feed(&mut self, words: &[u32], on: impl FnOnce(&[u8])) {
        let Some(&first) = words.first() else {
            return;
        };
        let [head, status, a, b] = first.to_be_bytes();
        match head >> 4 {
            0x1 | 0x2 => {
                if let Some(len) = data_len(status) {
                    on(&[status, a, b][..=len]);
                }
            }
            0x3 => {
                let Some(&second) = words.get(1) else {
                    return;
                };
                let [c, d, e, f] = second.to_be_bytes();
                let (part, len) = (status >> 4, usize::from(status & 0xF).min(6));
                match part {
                    0 | 1 => {
                        self.sysex.clear();
                        self.sysex.push(0xF0);
                    }
                    // The start was lost, or it was too long.
                    _ if self.sysex.is_empty() => return,
                    _ => {}
                }
                self.sysex.extend_from_slice(&[a, b, c, d, e, f][..len]);
                if self.sysex.len() > MAX_SYSEX {
                    self.sysex = Vec::new();
                } else if part == 0 || part == 3 {
                    self.sysex.push(0xF7);
                    on(&self.sysex);
                    self.sysex.clear();
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packets(message: &[u8]) -> Vec<Vec<u32>> {
        let mut sent = Vec::new();
        encode(message, |words| {
            sent.push(words.to_vec());
            true
        });
        sent
    }

    #[test]
    fn encode_should_write_the_words_of_the_specification() {
        assert_eq!(packets(&[0x93, 60, 100]), [[0x2093_3C64]]);
        assert_eq!(packets(&[0xC0, 5]), [[0x20C0_0500]]);
        assert_eq!(packets(&[0xF1, 0x23]), [[0x10F1_2300]]);
        assert_eq!(packets(&[0xF8]), [[0x10F8_0000]]);
        assert_eq!(
            packets(&[0xF0, 0x7F, 0x7F, 1, 1, 0x21, 2, 3, 4, 0xF7]),
            [[0x3016_7F7F, 0x0101_2102], [0x3032_0304, 0]]
        );
    }

    #[test]
    fn every_message_should_come_back_as_it_was_sent() {
        let long: Vec<u8> = std::iter::once(0xF0)
            .chain((0..100).map(|n| n as u8))
            .chain([0xF7])
            .collect();
        let six = [0xF0, 1, 2, 3, 4, 5, 6, 0xF7];
        for message in [
            &[0x80, 60, 0][..],
            &[0xB2, 7, 127],
            &[0xD4, 9],
            &[0xE0, 0, 64],
            &[0xF2, 1, 2],
            &[0xFA],
            &[0xF0, 0xF7],
            &six,
            &long,
        ] {
            let (mut decoder, mut heard) = (Decoder::default(), Vec::new());
            for words in packets(message) {
                decoder.feed(&words, |bytes| heard.push(bytes.to_vec()));
            }
            assert_eq!(heard, [message]);
        }
    }

    #[test]
    fn what_is_not_a_whole_message_should_send_nothing() {
        for message in [
            &[][..],
            &[60, 100],
            &[0x90, 60],
            &[0x90, 60, 200],
            &[0xF0, 1, 2],
            &[0xF0, 0x90, 0xF7],
            &[0xF4],
        ] {
            assert!(!encode(message, |_| panic!("sent {message:02X?}")));
        }
    }

    #[test]
    fn a_clock_inside_a_sysex_should_not_break_it() {
        let (mut decoder, mut heard) = (Decoder::default(), Vec::new());
        let message = [0xF0, 1, 2, 3, 4, 5, 6, 7, 0xF7];
        let sysex = packets(&message);
        for words in [&sysex[0][..], &[0x10F8_0000], &sysex[1]] {
            decoder.feed(words, |bytes| heard.push(bytes.to_vec()));
        }
        assert_eq!(heard, [vec![0xF8], message.to_vec()]);
    }

    #[test]
    fn a_sysex_without_its_start_should_be_left_out() {
        let end = &packets(&[0xF0, 1, 2, 3, 4, 5, 6, 7, 0xF7])[1];
        Decoder::default().feed(end, |bytes| panic!("heard {bytes:02X?}"));
    }
}
