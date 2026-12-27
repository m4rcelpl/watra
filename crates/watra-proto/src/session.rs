//! Sealed transport after the handshake.
//!
//! Wire format: `[DATA][session u32][counter u64][ciphertext][tag 16]`. The header is
//! authenticated. The counter is explicit because UDP loses and reorders packets.

use crate::crypto::{Key, Rejected, TAG, open, seal};
use crate::noise::Keys;
use crate::packet::DATA;

pub const HEADER: usize = 1 + 4 + 8;
pub const OVERHEAD: usize = HEADER + TAG;

pub struct Session {
    pub id: u32,
    send: Key,
    recv: Key,
    next: u64,
    window: Window,
}

impl Session {
    pub fn new(id: u32, keys: Keys) -> Self {
        Self { id, send: keys.send, recv: keys.recv, next: 0, window: Window::default() }
    }

    /// Seals `plain` into `out` and returns the packet length.
    pub fn seal(&mut self, plain: &[u8], out: &mut [u8]) -> Result<usize, Rejected> {
        let len = plain.len() + OVERHEAD;
        if out.len() < len || self.next == u64::MAX {
            return Err(Rejected);
        }
        let n = self.next;
        self.next += 1;
        let (head, rest) = out[..len].split_at_mut(HEADER);
        head[0] = DATA;
        head[1..5].copy_from_slice(&self.id.to_le_bytes());
        head[5..].copy_from_slice(&n.to_le_bytes());
        let (body, tag) = rest.split_at_mut(plain.len());
        body.copy_from_slice(plain);
        tag.copy_from_slice(&seal(&self.send, n, head, body));
        Ok(len)
    }

    /// Opens a packet in place. Replayed and forged packets are rejected.
    pub fn open<'a>(&mut self, packet: &'a mut [u8]) -> Result<&'a [u8], Rejected> {
        if session_id(packet) != Some(self.id) || packet.len() < OVERHEAD {
            return Err(Rejected);
        }
        let (head, rest) = packet.split_at_mut(HEADER);
        let n = u64::from_le_bytes(head[5..].try_into().map_err(|_| Rejected)?);
        if !self.window.is_new(n) {
            return Err(Rejected);
        }
        let (body, tag) = rest.split_last_chunk_mut::<TAG>().ok_or(Rejected)?;
        open(&self.recv, n, head, body, tag)?;
        self.window.mark(n);
        Ok(body)
    }
}

pub fn session_id(packet: &[u8]) -> Option<u32> {
    match packet {
        [DATA, a, b, c, d, ..] => Some(u32::from_le_bytes([*a, *b, *c, *d])),
        _ => None,
    }
}

/// Sliding window over the last 64 counters.
#[derive(Default)]
struct Window {
    /// One past the highest counter seen, so zero means nothing yet.
    top: u64,
    seen: u64,
}

impl Window {
    fn is_new(&self, n: u64) -> bool {
        if n >= self.top {
            return n != u64::MAX;
        }
        let age = self.top - 1 - n;
        age < 64 && self.seen & (1 << age) == 0
    }

    fn mark(&mut self, n: u64) {
        if n >= self.top {
            let shift = n + 1 - self.top;
            self.seen = if shift >= 64 { 0 } else { self.seen << shift };
            self.top = n + 1;
            self.seen |= 1;
        } else {
            self.seen |= 1 << (self.top - 1 - n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (Session, Session) {
        let k = |a, b| Keys { send: [a; 32], recv: [b; 32], hash: [0; 32] };
        (Session::new(7, k(1, 2)), Session::new(7, k(2, 1)))
    }

    #[test]
    fn roundtrip_reorder_and_replay() {
        let (mut a, mut b) = pair();
        let mut pkts = [[0u8; 64]; 3];
        let mut len = 0;
        for (i, p) in pkts.iter_mut().enumerate() {
            len = a.seal(&[i as u8; 5], p).unwrap();
        }
        for i in [2, 0, 1] {
            let mut p = pkts[i];
            assert_eq!(b.open(&mut p[..len]).unwrap(), [i as u8; 5]);
        }
        for p in &mut pkts {
            assert!(b.open(&mut p[..len]).is_err());
        }
    }

    #[test]
    fn reflected_and_forged_packets_are_rejected() {
        let (mut a, mut b) = pair();
        let mut p = [0; 64];
        let len = a.seal(b"x", &mut p).unwrap();
        assert!(a.open(&mut { p }[..len]).is_err());
        let mut forged = p;
        forged[5] = 40; // moving the counter must break authentication
        assert!(b.open(&mut forged[..len]).is_err());
        assert!(b.open(&mut p[..len]).is_ok());
        assert!(b.open(&mut []).is_err());
        assert!(b.open(&mut [DATA, 7, 0, 0, 0]).is_err());
    }

    #[test]
    fn window_edges() {
        let mut w = Window::default();
        assert!(w.is_new(0));
        w.mark(100);
        assert!(!w.is_new(100) && w.is_new(37) && !w.is_new(36));
        w.mark(37);
        assert!(!w.is_new(37));
        w.mark(1000);
        assert!(!w.is_new(100) && w.is_new(999));
        assert!(!w.is_new(u64::MAX));
    }
}
