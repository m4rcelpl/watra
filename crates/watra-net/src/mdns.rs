//! Answers to "who is `name.local`?", RFC 6762. Nothing else of multicast DNS.

use alloc::vec::Vec;

use crate::wire::be16;
use crate::{Endpoint, Ip, Mac};

pub const PORT: u16 = 5353;
pub const GROUP: Endpoint = Endpoint { mac: MAC, ip: [224, 0, 0, 251], port: PORT };
pub const MAC: Mac = [0x01, 0, 0x5e, 0, 0, 0xfb];

/// Every third question gets lost while Bluetooth uses the radio, but what we send arrives. So
/// the name is also announced without a question, and may be remembered for long.
pub const ANNOUNCE_MS: u64 = 60_000;
const REMEMBER_S: u16 = 3600;

const A: u16 = 1;
const AAAA: u16 = 28;
const NSEC: u16 = 47;
const ANY: u16 = 255;

/// Returns the answer and where it goes, if the query asks for `name`.
pub fn answer(query: &[u8], from: Endpoint, name: &str, ip: Ip) -> Option<(Endpoint, Vec<u8>)> {
    let (id, flags) = (be16(query, 0)?, be16(query, 2)?);
    // Only plain queries.
    if name.is_empty() || flags & 0xf800 != 0 {
        return None;
    }
    let mut at = 12;
    for _ in 0..be16(query, 4)?.min(16) {
        let (ours, end) = is_name(query, at, name)?;
        let (kind, class) = (be16(query, end)?, be16(query, end + 2)?);
        at = end + 4;
        if !ours || !matches!(kind, A | AAAA | ANY) || !matches!(class & 0x7fff, 1 | 255) {
            continue;
        }
        // A simple resolver asks from another port and expects an ordinary DNS answer.
        let simple = (from.port != PORT).then_some((id, kind));
        let to = if simple.is_some() || class & 0x8000 != 0 { from } else { GROUP };
        return Some((to, records(name, ip, simple)));
    }
    None
}

/// The message that says who we are. `simple` repeats the number and kind of a question.
pub fn records(name: &str, ip: Ip, simple: Option<(u16, u16)>) -> Vec<u8> {
    let words = |list: &[u16]| list.iter().flat_map(|w| w.to_be_bytes()).collect::<Vec<u8>>();
    let full = [&[name.len() as u8], name.as_bytes(), b"\x05local\0"].concat();
    let mut out = words(&[simple.map_or(0, |s| s.0), 0x8400, simple.is_some().into(), 2, 0, 0]);
    if let Some((_, kind)) = simple {
        out.extend(&full);
        out.extend(words(&[kind, 1]));
    }
    let (class, seconds) = if simple.is_some() { (1, 10) } else { (0x8001, REMEMBER_S) };
    // The second record says that there is no other address, or a phone waits for IPv6.
    let bitmap = [&full[..], &[0, 1, 0x40]].concat();
    for (kind, data) in [(A, &ip[..]), (NSEC, &bitmap[..])] {
        out.extend(&full);
        out.extend(words(&[kind, class, 0, seconds, data.len() as u16]));
        out.extend(data);
    }
    out
}

/// Whether the name at `at` is `name.local`, and where it ends.
fn is_name(m: &[u8], mut at: usize, name: &str) -> Option<(bool, usize)> {
    let mut end = None;
    let mut wanted = [name.as_bytes(), b"local"].into_iter();
    let mut same = true;
    // Every step is a label or a jump, so a loop in the message ends here.
    for _ in 0..32 {
        let len = usize::from(*m.get(at)?);
        match len {
            0 => return Some((same && wanted.next().is_none(), end.unwrap_or(at + 1))),
            1..64 => {
                let label = m.get(at + 1..at + 1 + len)?;
                same &= wanted.next().is_some_and(|w| w.eq_ignore_ascii_case(label));
                at += 1 + len;
            }
            0xc0.. => {
                end = end.or(Some(at + 2));
                at = usize::from(be16(m, at)? & 0x3fff);
            }
            _ => return None,
        }
    }
    None
}
