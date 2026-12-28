//! The encrypted connection after a phone has proven who it is.

use alloc::vec::Vec;
use watra_proto::crypto::{self, Key, Rejected, TAG};

use crate::crypto::derive;

/// Largest piece that is encrypted at once.
const PIECE: usize = 1024;

pub struct Channel {
    /// Of what we send, and of what we receive.
    keys: [Key; 2],
    counts: [u64; 2],
}

impl Channel {
    pub fn new(shared: &Key) -> Self {
        let key = |info| derive(shared, "Control-Salt", info);
        // The names are from the point of view of the phone.
        Self { keys: [key("Control-Read-Encryption-Key"), key("Control-Write-Encryption-Key")], counts: [0; 2] }
    }

    pub fn seal(&mut self, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len() + (data.len() / PIECE + 1) * (2 + TAG));
        for piece in data.chunks(PIECE) {
            let head = (piece.len() as u16).to_le_bytes();
            let start = out.len() + 2;
            out.extend(head);
            out.extend(piece);
            let tag = crypto::seal(&self.keys[0], self.counts[0], &head, &mut out[start..]);
            out.extend(tag);
            self.counts[0] += 1;
        }
        out
    }

    /// Takes the first piece out of `data`. None while it is not complete.
    pub fn open(&mut self, data: &mut Vec<u8>) -> Result<Option<Vec<u8>>, Rejected> {
        let Some((head, rest)) = data.split_first_chunk::<2>() else { return Ok(None) };
        let len = usize::from(u16::from_le_bytes(*head));
        if len > PIECE {
            return Err(Rejected);
        }
        let Some((body, tag)) = rest.get(..len + TAG).and_then(|r| r.split_last_chunk::<TAG>()) else {
            return Ok(None);
        };
        let mut body = body.to_vec();
        crypto::open(&self.keys[1], self.counts[1], head, &mut body, tag)?;
        self.counts[1] += 1;
        data.drain(..2 + len + TAG);
        Ok(Some(body))
    }

    #[cfg(test)]
    pub fn other_side(shared: &Key) -> Self {
        let mut c = Self::new(shared);
        c.keys.swap(0, 1);
        c
    }
}
