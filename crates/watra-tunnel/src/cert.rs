//! Checks the certificates of a server: a chain from one of the authorities we know to one name.
//!
//! The device has no clock, so it cannot check the dates. The authorities sign for everybody,
//! therefore the name matters as much as the signature, and so does the question who may sign.

use alloc::vec::Vec;
use watra_proto::crypto::Rejected;

use crate::crypto::verify;

pub struct Authority {
    /// A part of its name that no other authority has. It only chooses the key, which then decides.
    pub name: &'static str,
    /// An uncompressed P-256 or P-384 point.
    pub key: &'static [u8],
}

/// Whom to believe.
#[derive(Clone, Copy)]
pub struct Trust {
    pub authorities: &'static [Authority],
    pub name: &'static str,
}

/// Certificates between the server and the authority. Each costs the device a slow calculation.
pub const MAX_BETWEEN: usize = 3;

const SEQUENCE: u8 = 0x30;
const BITS: u8 = 0x03;
const OCTETS: u8 = 0x04;
const OID: u8 = 0x06;
const BOOLEAN: u8 = 0x01;
const INTEGER: u8 = 0x02;
const EXTENSIONS: u8 = 0xa3;
const DNS_NAME: u8 = 0x82;
/// `subjectAltName`
const NAMES: &[u8] = &[0x55, 0x1d, 0x11];
/// `keyUsage`
const USAGE: &[u8] = &[0x55, 0x1d, 0x0f];
/// The bit for "may sign certificates".
const CERT_SIGN: u8 = 0x04;
/// `basicConstraints`
const BASIC: &[u8] = &[0x55, 0x1d, 0x13];
/// `extKeyUsage`, and the one purpose we look for: a server.
const PURPOSES: &[u8] = &[0x55, 0x1d, 0x25];
const SERVER: &[u8] = &[0x2b, 6, 1, 5, 5, 7, 3, 1];
/// `nameConstraints`
const LIMITED_NAMES: &[u8] = &[0x55, 0x1d, 0x1e];
/// `id-ecPublicKey` and `secp384r1`.
const P384_KEY: &[u8] = &[6, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1, 6, 5, 0x2b, 0x81, 4, 0, 0x22];
/// A key on P-256: `id-ecPublicKey` and `prime256v1`.
const P256_KEY: &[u8] = &[6, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1, 6, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 3, 1, 7];

/// Elements of DER, one after another.
#[derive(Clone, Copy)]
struct Der<'a>(&'a [u8]);

impl<'a> Der<'a> {
    /// The kind of the next element, its content, and all of it with the head.
    fn next(&mut self) -> Result<(u8, &'a [u8], &'a [u8]), Rejected> {
        let [kind, first, rest @ ..] = self.0 else { return Err(Rejected) };
        let extra = if *first < 0x80 { 0 } else { usize::from(first & 0x7f) };
        if extra > 2 || *first == 0x80 {
            return Err(Rejected);
        }
        let (long, body) = rest.split_at_checked(extra).ok_or(Rejected)?;
        let len = if extra == 0 { (*first).into() } else { long.iter().fold(0, |n, b| n << 8 | usize::from(*b)) };
        let body = body.get(..len).ok_or(Rejected)?;
        let (whole, after) = self.0.split_at(2 + extra + len);
        self.0 = after;
        Ok((*kind, body, whole))
    }

    fn expect(&mut self, kind: u8) -> Result<&'a [u8], Rejected> {
        let (found, body, _) = self.next()?;
        if found == kind { Ok(body) } else { Err(Rejected) }
    }
}

/// A bit string that has only whole bytes.
fn bits(body: &[u8]) -> Result<&[u8], Rejected> {
    body.strip_prefix(&[0]).ok_or(Rejected)
}

/// What we need from one certificate. Nothing in it is true before its [`Signature`] is checked.
struct Certificate<'a> {
    signed: &'a [u8],
    signature: &'a [u8],
    issuer: &'a [u8],
    subject: &'a [u8],
    key: &'a [u8],
    /// Content of `subjectAltName`.
    names: &'a [u8],
    /// For an authority, how many others may stand between it and the server.
    below: Option<u8>,
    signs: bool,
}

impl<'a> Certificate<'a> {
    fn read(certificate: &'a [u8]) -> Result<Self, Rejected> {
        let mut all = Der(Der(certificate).expect(SEQUENCE)?);
        let (kind, body, signed) = all.next()?;
        if kind != SEQUENCE {
            return Err(Rejected);
        }
        all.expect(SEQUENCE)?;
        let signature = bits(all.expect(BITS)?)?;

        // Version, serial number and algorithm.
        let mut fields = Der(body);
        for _ in 0..3 {
            fields.next()?;
        }
        let issuer = fields.expect(SEQUENCE)?;
        // Dates.
        fields.next()?;
        let subject = fields.expect(SEQUENCE)?;
        let mut key = Der(fields.expect(SEQUENCE)?);
        let len = match key.expect(SEQUENCE)? {
            P256_KEY => 65,
            P384_KEY => 97,
            _ => return Err(Rejected),
        };
        let key = bits(key.expect(BITS)?)?;
        if key.len() != len {
            return Err(Rejected);
        }
        let extensions = loop {
            let (kind, body, _) = fields.next()?;
            if kind == EXTENSIONS {
                break Der(body).expect(SEQUENCE)?;
            }
        };
        let mut new = Self { signed, signature, issuer, subject, key, names: &[], below: None, signs: false };
        new.extensions(Der(extensions))?;
        Ok(new)
    }

    fn extensions(&mut self, mut list: Der<'a>) -> Result<(), Rejected> {
        while !list.0.is_empty() {
            let mut extension = Der(list.expect(SEQUENCE)?);
            let id = extension.expect(OID)?;
            let (mut kind, mut value, _) = extension.next()?;
            let critical = kind == BOOLEAN && value != [0];
            if kind == BOOLEAN {
                (kind, value, _) = extension.next()?;
            }
            if kind != OCTETS {
                return Err(Rejected);
            }
            let mut value = Der(value);
            match id {
                NAMES => self.names = value.expect(SEQUENCE)?,
                USAGE => self.signs = bits_set(value.expect(BITS)?, CERT_SIGN),
                BASIC => {
                    let mut basic = Der(value.expect(SEQUENCE)?);
                    if !basic.0.is_empty() && basic.expect(BOOLEAN)? != [0] {
                        self.below = Some(match basic.0 {
                            [] => u8::MAX,
                            _ => match basic.expect(INTEGER)? {
                                [n @ 0..0x80] => *n,
                                _ => return Err(Rejected),
                            },
                        });
                    }
                }
                PURPOSES => {
                    let mut purposes = Der(value.expect(SEQUENCE)?);
                    // Ends with an error when there is no such purpose.
                    while purposes.expect(OID)? != SERVER {}
                }
                // We do not read the limits, so we cannot respect them.
                LIMITED_NAMES => return Err(Rejected),
                _ if critical => return Err(Rejected),
                _ => (),
            }
        }
        Ok(())
    }

    fn is_for(&self, server: &str) -> Result<bool, Rejected> {
        let mut names = Der(self.names);
        while !names.0.is_empty() {
            let (kind, name, _) = names.next()?;
            if kind == DNS_NAME && matches(name, server) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn signed_by(&self, key: &[u8]) -> Signature {
        Signature { key: key.to_vec(), signed: self.signed.to_vec(), signature: self.signature.to_vec() }
    }
}

/// The first byte of a bit string comes after the number of unused bits.
fn bits_set(body: &[u8], mask: u8) -> bool {
    matches!(body, [_, first, ..] if first & mask != 0)
}

/// One calculation that still has to be done.
pub struct Signature {
    key: Vec<u8>,
    signed: Vec<u8>,
    signature: Vec<u8>,
}

impl Signature {
    pub fn check(&self) -> Result<(), Rejected> {
        verify(&self.key, &self.signed, &self.signature)
    }
}

pub struct Chain {
    /// Public key of the server, if all the signatures are right.
    pub key: Vec<u8>,
    /// Apart, because each takes long and the device has other things to do in between.
    pub signatures: Vec<Signature>,
}

/// Follows the certificates from the server, which comes first, up to an authority we know.
pub fn chain(list: &[&[u8]], trust: &Trust) -> Result<Chain, Rejected> {
    let (first, above) = list.split_first().ok_or(Rejected)?;
    let mut last = Certificate::read(first)?;
    if !last.is_for(trust.name)? {
        return Err(Rejected);
    }
    let mut chain = Chain { key: last.key.to_vec(), signatures: Vec::new() };
    let mut above = above.iter().take(MAX_BETWEEN).zip(0u8..);
    loop {
        let known = |a: &&Authority| last.issuer.windows(a.name.len()).any(|w| w == a.name.as_bytes());
        if let Some(authority) = trust.authorities.iter().find(known) {
            chain.signatures.push(last.signed_by(authority.key));
            return Ok(chain);
        }
        let (next, between) = above.next().ok_or(Rejected)?;
        let next = Certificate::read(next)?;
        // Anybody can get a certificate for a name of their own, and must not sign others with it.
        if next.subject != last.issuer || !next.signs || next.below.is_none_or(|most| most < between) {
            return Err(Rejected);
        }
        chain.signatures.push(last.signed_by(next.key));
        last = next;
    }
}

fn matches(pattern: &[u8], name: &str) -> bool {
    let name = match pattern.strip_prefix(b"*") {
        Some(_) => name.find('.').map_or("", |dot| &name[dot..]),
        None => name,
    };
    let pattern = pattern.strip_prefix(b"*").unwrap_or(pattern);
    !name.is_empty() && pattern.eq_ignore_ascii_case(name.as_bytes())
}
