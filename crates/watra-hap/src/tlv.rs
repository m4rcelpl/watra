//! The format of everything about pairing: a type, a length and up to 255 bytes. Longer values
//! continue in the next item of the same type.

use alloc::vec::Vec;
use watra_proto::crypto::Rejected;

pub const METHOD: u8 = 0;
pub const IDENTIFIER: u8 = 1;
pub const SALT: u8 = 2;
pub const PUBLIC_KEY: u8 = 3;
pub const PROOF: u8 = 4;
pub const ENCRYPTED: u8 = 5;
pub const STATE: u8 = 6;
pub const ERROR: u8 = 7;
pub const SIGNATURE: u8 = 10;
pub const PERMISSIONS: u8 = 11;
/// An empty item between the entries of a list.
pub const SEPARATOR: u8 = 255;
/// More than any message has, even the list of all pairings. Every item costs far more memory here than the
/// two bytes it takes on the way, and strangers send them too.
const MAX_ITEMS: usize = 64;

pub struct Tlv(pub Vec<(u8, Vec<u8>)>);

impl Tlv {
    pub fn parse(mut data: &[u8]) -> Result<Self, Rejected> {
        let mut items: Vec<(u8, Vec<u8>)> = Vec::new();
        let mut continues = false;
        while let [kind, len, rest @ ..] = data {
            let (value, rest) = rest.split_at_checked(usize::from(*len)).ok_or(Rejected)?;
            let full = items.len() == MAX_ITEMS;
            match items.last_mut() {
                Some(last) if continues && last.0 == *kind => last.1.extend(value),
                _ if full => return Err(Rejected),
                _ => items.push((*kind, value.to_vec())),
            }
            continues = *len == 255;
            data = rest;
        }
        if data.is_empty() { Ok(Self(items)) } else { Err(Rejected) }
    }

    pub fn get(&self, kind: u8) -> Result<&[u8], Rejected> {
        self.0.iter().find(|i| i.0 == kind).map(|i| &i.1[..]).ok_or(Rejected)
    }

    pub fn array<const N: usize>(&self, kind: u8) -> Result<[u8; N], Rejected> {
        self.get(kind)?.try_into().map_err(|_| Rejected)
    }

    pub fn byte(&self, kind: u8) -> Result<u8, Rejected> {
        self.array(kind).map(|[b]| b)
    }
}

pub fn encode(items: &[(u8, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (kind, value) in items {
        if value.is_empty() {
            out.extend([*kind, 0]);
        }
        for part in value.chunks(255) {
            out.extend([*kind, part.len() as u8]);
            out.extend(part);
        }
    }
    out
}
