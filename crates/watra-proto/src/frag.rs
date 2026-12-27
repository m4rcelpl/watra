//! Splits packets into BLE sized pieces.
//!
//! One header byte: `FIRST | LAST | sequence (6 bits)`. BLE delivers in order, so a gap only
//! happens when a write was dropped, and then the whole packet is dropped.

use crate::MAX_PACKET;

const FIRST: u8 = 0x80;
const LAST: u8 = 0x40;
const SEQ: u8 = 0x3f;

/// Calls `put(header, chunk)` for every piece of at most `mtu` bytes, header included.
pub fn split(packet: &[u8], mtu: usize, mut put: impl FnMut(u8, &[u8])) {
    let size = mtu.max(2) - 1;
    let count = packet.len().div_ceil(size);
    for (i, chunk) in packet.chunks(size).enumerate() {
        let mut head = i as u8 & SEQ;
        if i == 0 {
            head |= FIRST;
        }
        if i + 1 == count {
            head |= LAST;
        }
        put(head, chunk);
    }
}

pub struct Joiner {
    buf: [u8; MAX_PACKET],
    len: usize,
    next: Option<u8>,
}

impl Default for Joiner {
    fn default() -> Self {
        Self { buf: [0; MAX_PACKET], len: 0, next: None }
    }
}

impl Joiner {
    pub fn feed(&mut self, piece: &[u8]) -> Option<&mut [u8]> {
        let (head, data) = piece.split_first()?;
        if head & FIRST != 0 {
            self.len = 0;
            self.next = Some(0);
        }
        let end = self.len + data.len();
        if self.next != Some(head & SEQ) || end > MAX_PACKET {
            self.next = None;
            return None;
        }
        self.buf[self.len..end].copy_from_slice(data);
        self.len = end;
        if head & LAST != 0 {
            self.next = None;
            return Some(&mut self.buf[..end]);
        }
        self.next = Some((head + 1) & SEQ);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn pieces(data: &[u8], mtu: usize) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        split(data, mtu, |h, c| out.push([&[h], c].concat()));
        out
    }

    #[test]
    fn roundtrips_and_survives_loss() {
        let data: Vec<u8> = (0..1200).map(|i| (i * 7) as u8).collect();
        let mut j = Joiner::default();
        for mtu in [20, 182, 244, 1300] {
            let p = pieces(&data, mtu);
            assert!(p.iter().all(|x| x.len() <= mtu));
            let mut got = None;
            for x in &p {
                got = j.feed(x).map(|b| b.to_vec());
            }
            assert_eq!(got.unwrap(), data);
        }
        let p = pieces(&data, 182);
        assert!(p.iter().enumerate().filter(|(i, _)| *i != 3).all(|(_, x)| j.feed(x).is_none()));
        assert!(j.feed(&[]).is_none());
        assert_eq!(j.feed(&[FIRST | LAST, 5]).unwrap(), [5]);
    }
}
