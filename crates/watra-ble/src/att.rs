//! ATT server over a fixed attribute table.

use crate::{MTU, RX, SERVICE, TX};
use alloc::{vec, vec::Vec};

pub const CID: u16 = 4;
pub const NOTIFY: u8 = 0x1b;
pub const TX_VALUE: u16 = 8;
const RX_VALUE: u16 = 6;
const TX_CONFIG: u16 = 9;
const LAST: u16 = 9;

const PRIMARY: u16 = 0x2800;
const CHARACTERISTIC: u16 = 0x2803;
const CLIENT_CONFIG: u16 = 0x2902;
const DEVICE_NAME: u16 = 0x2a00;

const BAD_HANDLE: u8 = 0x01;
const NO_READ: u8 = 0x02;
const NO_WRITE: u8 = 0x03;
const BAD_PDU: u8 = 0x04;
const UNSUPPORTED: u8 = 0x06;
const BAD_OFFSET: u8 = 0x07;
const NOT_FOUND: u8 = 0x0a;
const BAD_GROUP: u8 = 0x10;

pub struct Client {
    pub mtu: usize,
    pub subscribed: bool,
}

/// Type of an attribute: 16 bit or 128 bit UUID, little-endian.
fn kind(handle: u16) -> Vec<u8> {
    match handle {
        1 | 4 => PRIMARY.to_le_bytes().to_vec(),
        2 | 5 | 7 => CHARACTERISTIC.to_le_bytes().to_vec(),
        3 => DEVICE_NAME.to_le_bytes().to_vec(),
        RX_VALUE => RX.to_vec(),
        TX_VALUE => TX.to_vec(),
        _ => CLIENT_CONFIG.to_le_bytes().to_vec(),
    }
}

fn characteristic(properties: u8, value: u16, uuid: &[u8]) -> Vec<u8> {
    let mut v = vec![properties];
    v.extend(value.to_le_bytes());
    v.extend(uuid);
    v
}

fn value(handle: u16, name: &[u8], client: &Client) -> Result<Vec<u8>, u8> {
    Ok(match handle {
        1 => vec![0x00, 0x18],
        2 => characteristic(0x02, 3, &DEVICE_NAME.to_le_bytes()),
        3 => name.to_vec(),
        4 => SERVICE.to_vec(),
        5 => characteristic(0x04 | 0x08, RX_VALUE, &RX),
        7 => characteristic(0x10, TX_VALUE, &TX),
        TX_CONFIG => vec![client.subscribed as u8, 0],
        RX_VALUE | TX_VALUE => return Err(NO_READ),
        _ => return Err(BAD_HANDLE),
    })
}

/// Handles one PDU and returns the answer, if the PDU asks for one.
pub fn handle(pdu: &[u8], name: &[u8], client: &mut Client, written: &mut impl FnMut(&[u8])) -> Option<Vec<u8>> {
    let (&op, body) = pdu.split_first()?;
    let at = body.first_chunk::<2>().map_or(0, |h| u16::from_le_bytes(*h));
    // Write without response.
    if op == 0x52 {
        if at == RX_VALUE {
            written(&body[2..]);
        }
        return None;
    }
    // Other commands, notifications and confirmations are not ours to answer.
    if op & 0x40 != 0 || op & 1 != 0 || op == 0x1e {
        return None;
    }
    Some(request(op, at, body, name, client, written).unwrap_or_else(|(h, code)| {
        let [a, b] = h.to_le_bytes();
        vec![0x01, op, a, b, code]
    }))
}

fn request(
    op: u8,
    at: u16,
    body: &[u8],
    name: &[u8],
    client: &mut Client,
    written: &mut impl FnMut(&[u8]),
) -> Result<Vec<u8>, (u16, u8)> {
    if body.len() < 2 {
        return Err((0, BAD_PDU));
    }
    let room = client.mtu - 2;
    match op {
        // Exchange MTU.
        0x02 => {
            client.mtu = (at as usize).clamp(23, MTU);
            let [a, b] = (MTU as u16).to_le_bytes();
            Ok(vec![0x03, a, b])
        }
        // Find information: types of a range of handles, all of one size.
        0x04 => {
            let mut size = 0;
            let mut out = vec![0x05, 0];
            for h in range(body)? {
                let k = kind(h);
                if size == 0 {
                    size = k.len();
                    out[1] = if size == 2 { 1 } else { 2 };
                }
                if k.len() != size || out.len() + 2 + size > client.mtu {
                    break;
                }
                out.extend(h.to_le_bytes());
                out.extend(k);
            }
            some_entries(out, 2, at)
        }
        // Find by type value: only primary services by UUID.
        0x06 => {
            let handles = range(body)?;
            let (what, wanted) = body[4..].split_first_chunk::<2>().ok_or((at, BAD_PDU))?;
            let mut out = vec![0x07];
            if *what == PRIMARY.to_le_bytes() {
                for (start, end) in SERVICES {
                    if handles.contains(&start) && value(start, name, client).as_deref() == Ok(wanted) {
                        out.extend(start.to_le_bytes());
                        out.extend(end.to_le_bytes());
                    }
                }
            }
            some_entries(out, 1, at)
        }
        // Read by type.
        0x08 => {
            let handles = range(body)?;
            let wanted = &body[4..];
            let mut out = vec![0x09, 0];
            for h in handles.filter(|h| kind(*h) == wanted) {
                let mut v = match value(h, name, client) {
                    Ok(v) => v,
                    Err(code) if out.len() == 2 => return Err((h, code)),
                    Err(_) => break,
                };
                v.truncate(room - 2);
                if !push_entry(&mut out, client.mtu, &h.to_le_bytes(), &v) {
                    break;
                }
            }
            some_entries(out, 2, at)
        }
        // Read, and read at an offset.
        0x0a | 0x0c => {
            let mut v = value(at, name, client).map_err(|code| (at, code))?;
            if op == 0x0c {
                let offset = body.get(2..4).ok_or((at, BAD_PDU))?;
                let offset = u16::from_le_bytes([offset[0], offset[1]]) as usize;
                if offset > v.len() {
                    return Err((at, BAD_OFFSET));
                }
                v.drain(..offset);
            }
            v.truncate(client.mtu - 1);
            v.insert(0, op + 1);
            Ok(v)
        }
        // Read by group type: list of services.
        0x10 => {
            let handles = range(body)?;
            if body[4..] != PRIMARY.to_le_bytes() {
                return Err((at, BAD_GROUP));
            }
            let mut out = vec![0x11, 0];
            for (start, end) in SERVICES.into_iter().filter(|s| handles.contains(&s.0)) {
                let [a, b] = start.to_le_bytes();
                let [c, d] = end.to_le_bytes();
                let v = value(start, name, client).map_err(|code| (start, code))?;
                if !push_entry(&mut out, client.mtu, &[a, b, c, d], &v) {
                    break;
                }
            }
            some_entries(out, 2, at)
        }
        // Write with response.
        0x12 => {
            match at {
                RX_VALUE => written(&body[2..]),
                TX_CONFIG => client.subscribed = body.get(2).is_some_and(|v| v & 1 != 0),
                1..=LAST => return Err((at, NO_WRITE)),
                _ => return Err((at, BAD_HANDLE)),
            }
            Ok(vec![0x13])
        }
        _ => Err((0, UNSUPPORTED)),
    }
}

const SERVICES: [(u16, u16); 2] = [(1, 3), (4, LAST)];

fn range(body: &[u8]) -> Result<core::ops::RangeInclusive<u16>, (u16, u8)> {
    let b = body.first_chunk::<4>().ok_or((0, BAD_PDU))?;
    let (start, end) = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
    if start == 0 || start > end {
        return Err((start, BAD_HANDLE));
    }
    Ok(start..=end.min(LAST))
}

/// Appends an entry if it has the same length as the others and fits.
fn push_entry(out: &mut Vec<u8>, mtu: usize, head: &[u8], v: &[u8]) -> bool {
    let len = head.len() + v.len();
    if out.len() == 2 {
        out[1] = len as u8;
    }
    if out[1] as usize != len || out.len() + len > mtu {
        return false;
    }
    out.extend(head);
    out.extend(v);
    true
}

fn some_entries(out: Vec<u8>, empty: usize, at: u16) -> Result<Vec<u8>, (u16, u8)> {
    if out.len() == empty { Err((at, NOT_FOUND)) } else { Ok(out) }
}
