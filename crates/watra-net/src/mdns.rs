//! Answers to "who is `name.local`?", RFC 6762, and to those who look for our service, RFC 6763.
//! Nothing else of multicast DNS.

use alloc::vec::Vec;

use crate::wire::be16;
use crate::{Endpoint, Ip, Mac, Service};

pub const PORT: u16 = 5353;
pub const GROUP: Endpoint = Endpoint { mac: MAC, ip: [224, 0, 0, 251], port: PORT };
pub const MAC: Mac = [0x01, 0, 0x5e, 0, 0, 0xfb];

/// Every third question gets lost while Bluetooth uses the radio, but what we send arrives. So
/// the name is also announced without a question, and may be remembered for long.
pub const ANNOUNCE_MS: u64 = 60_000;
/// News are said twice, in case one gets lost.
pub const REPEAT_MS: u64 = 1_000;
const REMEMBER_S: u16 = 3600;
/// The service can be turned off, so it is forgotten sooner. Several announcements may get lost.
const REMEMBER_SERVICE_S: u16 = 300;

const A: u16 = 1;
const PTR: u16 = 12;
const TXT: u16 = 16;
const AAAA: u16 = 28;
const SRV: u16 = 33;
const NSEC: u16 = 47;
const ANY: u16 = 255;

/// Returns the answer and where it goes, if the query asks for `name` or for the service.
pub fn answer(
    query: &[u8],
    from: Endpoint,
    name: &str,
    ip: Ip,
    service: Option<&Service>,
) -> Option<(Endpoint, Vec<u8>)> {
    let (id, flags) = (be16(query, 0)?, be16(query, 2)?);
    // Only plain queries.
    if name.is_empty() || flags & 0xf800 != 0 {
        return None;
    }
    // Simple resolvers do not look for services.
    let service = service.filter(|_| from.port == PORT);
    let mut at = 12;
    for _ in 0..be16(query, 4)?.min(16) {
        let (ours, end) = is_name(query, at, &[name, "local"])?;
        let is = |labels: &[&str]| is_name(query, at, labels).is_some_and(|n| n.0);
        let (kind, class) = (be16(query, end)?, be16(query, end + 2)?);
        let wanted = ours && matches!(kind, A | AAAA | ANY)
            || service.is_some_and(|s| {
                matches!(kind, PTR | ANY) && is(&[s.kind, "_tcp", "local"])
                    || matches!(kind, SRV | TXT | ANY) && is(&[&s.name, s.kind, "_tcp", "local"])
            });
        at = end + 4;
        if !wanted || !matches!(class & 0x7fff, 1 | 255) {
            continue;
        }
        // A simple resolver asks from another port and expects an ordinary DNS answer.
        let simple = (from.port != PORT).then_some((id, kind));
        let to = if simple.is_some() || class & 0x8000 != 0 { from } else { GROUP };
        return Some((to, records(name, ip, service, simple)));
    }
    None
}

/// The kind of the service, and its own full name.
fn names(s: &Service) -> (Vec<u8>, Vec<u8>) {
    let label = |text: &str| [&[text.len() as u8], text.as_bytes()].concat();
    let kind = [&label(s.kind)[..], b"\x04_tcp\x05local\0"].concat();
    let own = [label(&s.name), kind.clone()].concat();
    (kind, own)
}

/// Says that the service is gone. Without it, phones show its old name for minutes, and may not
/// show the new one at all.
pub fn goodbye(s: &Service) -> Vec<u8> {
    let (kind, own) = names(s);
    // One answer, valid for zero seconds.
    let head = [0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    [&head[..], &kind, &[0, PTR as u8, 0, 1, 0, 0, 0, 0, 0, own.len() as u8], &own].concat()
}

/// The message that says who we are and what we offer. `simple` repeats the number and kind of a
/// question.
pub fn records(name: &str, ip: Ip, service: Option<&Service>, simple: Option<(u16, u16)>) -> Vec<u8> {
    let words = |list: &[u16]| list.iter().flat_map(|w| w.to_be_bytes()).collect::<Vec<u8>>();
    let label = |text: &str| [&[text.len() as u8], text.as_bytes()].concat();
    let full = [&label(name)[..], b"\x05local\0"].concat();
    let count = if service.is_some() { 5 } else { 2 };
    let mut out = words(&[simple.map_or(0, |s| s.0), 0x8400, simple.is_some().into(), count, 0, 0]);
    if let Some((_, kind)) = simple {
        out.extend(&full);
        out.extend(words(&[kind, 1]));
    }
    let (class, seconds) = if simple.is_some() { (1, 10) } else { (0x8001, REMEMBER_S) };
    // The second record says that there is no other address, or a phone waits for IPv6.
    let bitmap = [&full[..], &[0, 1, 0x40]].concat();
    let mut add = |owner: &[u8], kind: u16, class: u16, seconds: u16, data: &[u8]| {
        out.extend(owner);
        out.extend(words(&[kind, class, 0, seconds, data.len() as u16]));
        out.extend(data);
    };
    add(&full, A, class, seconds, &ip);
    add(&full, NSEC, class, seconds, &bitmap);
    if let Some(s) = service {
        let (kind, own) = names(s);
        // Other devices have this record too, so it must not replace theirs.
        add(&kind, PTR, 1, REMEMBER_SERVICE_S, &own);
        add(&own, SRV, class, REMEMBER_SERVICE_S, &[words(&[0, 0, s.port]), full].concat());
        add(&own, TXT, class, REMEMBER_SERVICE_S, &s.text.iter().flat_map(|t| label(t)).collect::<Vec<_>>());
    }
    out
}

/// Whether the name at `at` has these labels, and where it ends.
fn is_name(m: &[u8], mut at: usize, labels: &[&str]) -> Option<(bool, usize)> {
    let mut end = None;
    let mut wanted = labels.iter();
    let mut same = true;
    // Every step is a label or a jump, so a loop in the message ends here.
    for _ in 0..32 {
        let len = usize::from(*m.get(at)?);
        match len {
            0 => return Some((same && wanted.next().is_none(), end.unwrap_or(at + 1))),
            1..64 => {
                let label = m.get(at + 1..at + 1 + len)?;
                same &= wanted.next().is_some_and(|w| w.as_bytes().eq_ignore_ascii_case(label));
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
