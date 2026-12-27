//! "Which IPv4 address has this name?", RFC 1035. The answer may be forged, so whoever uses it
//! must check who is there.

use alloc::vec::Vec;

use crate::Ip;
use crate::wire::be16;

pub const PORT: u16 = 53;
pub const A: u16 = 1;
pub const IN: u16 = 1;

pub fn query(id: u16, name: &str) -> Vec<u8> {
    let mut m = Vec::new();
    // One question, and please ask other servers for me.
    for word in [id, 0x0100, 1, 0, 0, 0] {
        m.extend(word.to_be_bytes());
    }
    for label in name.split('.') {
        m.push(label.len() as u8);
        m.extend(label.as_bytes());
    }
    m.extend([0, 0, A as u8, 0, IN as u8]);
    m
}

/// The first address, if this answers that question. Aliases on the way do not matter.
pub fn answer(m: &[u8], question: &[u8]) -> Option<Ip> {
    let flags = be16(m, 2)?;
    // The same number and question back, marked as an answer without an error.
    if m.get(..2)? != question.get(..2)? || flags & 0x800f != 0x8000 || m.get(12..question.len())? != &question[12..] {
        return None;
    }
    let mut at = question.len();
    for _ in 0..be16(m, 6)?.min(32) {
        at = name_end(m, at)?;
        let len = usize::from(be16(m, at + 8)?);
        let data = m.get(at + 10..at + 10 + len)?;
        if (be16(m, at)?, be16(m, at + 2)?) == (A, IN) {
            return data.try_into().ok();
        }
        at += 10 + len;
    }
    None
}

pub fn name_end(m: &[u8], mut at: usize) -> Option<usize> {
    loop {
        match *m.get(at)? {
            0 => return Some(at + 1),
            len @ 1..64 => at += 1 + usize::from(len),
            0xc0.. => return Some(at + 2),
            _ => return None,
        }
    }
}
