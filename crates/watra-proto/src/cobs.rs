//! COBS framing for the USB byte stream. A zero byte ends every frame.

use crate::MAX_PACKET;

/// Writes `packet` as one frame, one byte at a time, with a delimiter on both sides so that
/// stray output such as the ROM boot log cannot damage it.
pub fn encode(packet: &[u8], mut put: impl FnMut(u8)) {
    put(0);
    for block in Blocks(Some(packet)) {
        put(block.len() as u8 + 1);
        block.iter().for_each(|b| put(*b));
    }
    put(0);
}

/// Splits the input after every zero, and after 254 bytes without one.
struct Blocks<'a>(Option<&'a [u8]>);

impl<'a> Iterator for Blocks<'a> {
    type Item = &'a [u8];
    fn next(&mut self) -> Option<&'a [u8]> {
        let data = self.0?;
        let run = data.iter().take(254).position(|b| *b == 0).unwrap_or(data.len().min(254));
        self.0 = match () {
            _ if run == 254 && data.len() == 254 => None,
            _ if run == 254 => Some(&data[254..]),
            _ if run < data.len() => Some(&data[run + 1..]),
            _ => None,
        };
        Some(&data[..run])
    }
}

pub struct Decoder {
    buf: [u8; MAX_PACKET],
    len: usize,
    /// Bytes left in the current block.
    left: u8,
    zero_pending: bool,
    bad: bool,
}

impl Default for Decoder {
    fn default() -> Self {
        Self { buf: [0; MAX_PACKET], len: 0, left: 0, zero_pending: false, bad: false }
    }
}

impl Decoder {
    fn push(&mut self, b: u8) {
        if let Some(slot) = self.buf.get_mut(self.len) {
            *slot = b;
            self.len += 1;
        } else {
            self.bad = true;
        }
    }

    /// Feeds one byte and returns a packet when a frame is complete.
    pub fn feed(&mut self, b: u8) -> Option<&mut [u8]> {
        if b == 0 {
            let ok = !self.bad && self.left == 0 && self.len > 0;
            let len = self.len;
            (self.len, self.left, self.zero_pending, self.bad) = (0, 0, false, false);
            return ok.then(|| &mut self.buf[..len]);
        }
        if self.left > 0 {
            self.left -= 1;
            self.push(b);
        } else {
            if self.zero_pending {
                self.push(0);
            }
            self.left = b - 1;
            self.zero_pending = b != 255;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{vec, vec::Vec};

    fn roundtrip(data: &[u8]) {
        let mut wire = Vec::from(*b"boot noise");
        encode(data, |b| wire.push(b));
        let mut d = Decoder::default();
        let got: Vec<Vec<u8>> = wire.iter().filter_map(|b| d.feed(*b).map(|p| p.to_vec())).collect();
        assert_eq!(got.last().unwrap(), data);
    }

    #[test]
    fn roundtrips() {
        for len in [1, 2, 253, 254, 255, 256, 508, 509, 1200] {
            roundtrip(&vec![7; len]);
            roundtrip(&vec![0; len]);
            roundtrip(&(0..len).map(|i| i as u8).collect::<Vec<_>>());
        }
    }

    #[test]
    fn oversized_frame_is_dropped_and_decoder_recovers() {
        let mut d = Decoder::default();
        let mut wire = Vec::new();
        encode(&vec![1; MAX_PACKET + 1], |b| wire.push(b));
        assert!(wire.iter().all(|b| d.feed(*b).is_none()));
        wire.clear();
        encode(b"ok", |b| wire.push(b));
        assert_eq!(wire.iter().find_map(|b| d.feed(*b).map(|p| p.to_vec())).unwrap(), b"ok");
    }
}
