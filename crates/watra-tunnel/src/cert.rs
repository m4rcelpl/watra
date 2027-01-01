//! Checks the certificate of the server: signed by the one authority we know, for one name.
//!
//! The device has no clock, so it cannot check the dates. Cloudflare uses the same authority
//! for certificates of its customers, therefore the name matters as much as the signature.

use watra_proto::crypto::{Rejected, sha256};

use crate::crypto::verify;

/// Whom to believe.
pub struct Trust {
    /// Public key of the authority, an uncompressed P-256 or P-384 point.
    pub authority: &'static [u8],
    pub name: &'static str,
}

impl Trust {
    pub(crate) fn p384(&self) -> bool {
        self.authority.len() == 97
    }
}

const P384_KEY: &[u8] = &[6, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1, 6, 5, 0x2b, 0x81, 4, 0, 0x22];
const SEQUENCE: u8 = 0x30;
const BITS: u8 = 0x03;
const OCTETS: u8 = 0x04;
const OID: u8 = 0x06;
const EXTENSIONS: u8 = 0xa3;
const DNS_NAME: u8 = 0x82;
/// `subjectAltName`
const NAMES: &[u8] = &[0x55, 0x1d, 0x11];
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

/// Returns the public key of the server.
pub fn check<'a>(certificate: &'a [u8], trust: &Trust) -> Result<&'a [u8], Rejected> {
    let mut all = Der(Der(certificate).expect(SEQUENCE)?);
    let (kind, body, signed) = all.next()?;
    if kind != SEQUENCE {
        return Err(Rejected);
    }
    all.expect(SEQUENCE)?;
    let signature = bits(all.expect(BITS)?)?;
    if trust.p384() {
        crate::crypto::verify384(trust.authority, signed, signature)?;
    } else {
        verify(trust.authority, &sha256(&[signed]), signature)?;
    }

    // Version, serial number, algorithm, issuer, dates and subject.
    let mut fields = Der(body);
    for _ in 0..6 {
        fields.next()?;
    }
    let mut key = Der(fields.expect(SEQUENCE)?);
    if key.expect(SEQUENCE)? != if trust.p384() { P384_KEY } else { P256_KEY } {
        return Err(Rejected);
    }
    let key = bits(key.expect(BITS)?)?;

    let extensions = loop {
        let (kind, body, _) = fields.next()?;
        if kind == EXTENSIONS {
            break Der(body).expect(SEQUENCE)?;
        }
    };
    let mut extensions = Der(extensions);
    while !extensions.0.is_empty() {
        let mut extension = Der(extensions.expect(SEQUENCE)?);
        if extension.expect(OID)? != NAMES {
            continue;
        }
        let mut value = extension.next()?;
        // An optional "critical" comes first.
        if value.0 != OCTETS {
            value = extension.next()?;
        }
        let mut names = Der(Der(value.1).expect(SEQUENCE)?);
        while !names.0.is_empty() {
            let (kind, name, _) = names.next()?;
            if kind == DNS_NAME && matches(name, trust.name) {
                return Ok(key);
            }
        }
    }
    Err(Rejected)
}

fn matches(pattern: &[u8], name: &str) -> bool {
    let name = match pattern.strip_prefix(b"*") {
        Some(_) => name.find('.').map_or("", |dot| &name[dot..]),
        None => name,
    };
    let pattern = pattern.strip_prefix(b"*").unwrap_or(pattern);
    !name.is_empty() && pattern.eq_ignore_ascii_case(name.as_bytes())
}
