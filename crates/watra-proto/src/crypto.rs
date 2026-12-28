//! Thin wrappers over the primitives, plus HMAC and HKDF from RFC 2104 / the Noise spec.

use chacha20poly1305::{
    ChaCha20Poly1305, KeyInit,
    aead::{AeadInOut, inout::InOutBuf},
};
use sha2::{Digest, Sha256};

pub const TAG: usize = 16;
pub type Key = [u8; 32];

/// Authentication or parsing failed. Deliberately carries no detail.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rejected;

pub fn sha256(parts: &[&[u8]]) -> Key {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

/// The same for data that comes in pieces.
#[derive(Clone, Default)]
pub struct Hash(Sha256);

impl Hash {
    pub fn add(&mut self, piece: &[u8]) {
        self.0.update(piece);
    }
    pub fn finish(self) -> Key {
        self.0.finalize().into()
    }
}

pub fn hmac(key: &[u8], parts: &[&[u8]]) -> Key {
    let mut pad = [0u8; 64];
    if key.len() > 64 {
        pad[..32].copy_from_slice(&sha256(&[key]));
    } else {
        pad[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(pad.map(|b| b ^ 0x36));
    for p in parts {
        inner.update(p);
    }
    let inner: Key = inner.finalize().into();
    sha256(&[&pad.map(|b| b ^ 0x5c), &inner])
}

/// HKDF with two outputs, as defined by Noise.
pub fn hkdf2(chaining: &Key, ikm: &[u8]) -> (Key, Key) {
    let temp = hmac(chaining, &[ikm]);
    let a = hmac(&temp, &[&[1]]);
    let b = hmac(&temp, &[&a, &[2]]);
    (a, b)
}

/// Random keys from one secret seed. Knowing the present state or any of the keys does not reveal
/// earlier ones.
pub struct Random(Key);

impl Random {
    /// The seed must come from a true random source.
    pub fn new(seed: &[u8]) -> Self {
        Self(sha256(&[b"watra-random", seed]))
    }

    /// `more` may be worthless, but if it is random, the key is even when the seed has leaked.
    pub fn key(&mut self, more: &[u8]) -> Key {
        let (next, key) = hkdf2(&self.0, more);
        self.0 = next;
        key
    }
}

/// Compares without an early exit, for secrets such as tokens.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn public_key(secret: &Key) -> Key {
    x25519_dalek::x25519(*secret, x25519_dalek::X25519_BASEPOINT_BYTES)
}

/// Refuses low-order points, which would give a predictable all-zero secret.
pub fn dh(secret: &Key, public: &Key) -> Result<Key, Rejected> {
    let out = x25519_dalek::x25519(*secret, *public);
    if out.iter().fold(0, |acc, b| acc | b) == 0 { Err(Rejected) } else { Ok(out) }
}

fn nonce(n: u64) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[4..].copy_from_slice(&n.to_le_bytes());
    out
}

/// Encrypts `buf` in place and returns the tag.
pub fn seal(key: &Key, n: u64, aad: &[u8], buf: &mut [u8]) -> [u8; TAG] {
    ChaCha20Poly1305::new(key.into())
        .encrypt_inout_detached(&nonce(n).into(), aad, InOutBuf::from(buf))
        .expect("packets are far below the ChaCha20 length limit")
        .into()
}

/// Decrypts `buf` in place after checking the tag.
pub fn open(key: &Key, n: u64, aad: &[u8], buf: &mut [u8], tag: &[u8; TAG]) -> Result<(), Rejected> {
    ChaCha20Poly1305::new(key.into())
        .decrypt_inout_detached(&nonce(n).into(), aad, InOutBuf::from(buf), tag.into())
        .map_err(|_| Rejected)
}

/// Public identifier of a device: the first bytes of the hash of its static key.
pub fn device_id(public: &Key) -> [u8; 4] {
    let h = sha256(&[b"watra-device-id", public]);
    [h[0], h[1], h[2], h[3]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_rfc4231_case_2_and_6() {
        let out = hmac(b"Jefe", &[b"what do ya want ", b"for nothing?"]);
        assert_eq!(out[..8], [0x5b, 0xdc, 0xc1, 0x46, 0xbf, 0x60, 0x75, 0x4e]);
        let out = hmac(&[0xaa; 131], &[b"Test Using Larger Than Block-Size Key - Hash Key First"]);
        assert_eq!(out[..8], [0x60, 0xe4, 0x31, 0x59, 0x1e, 0xe0, 0xb6, 0x7f]);
    }

    #[test]
    fn random_keys_depend_on_the_seed_and_on_everything_added() {
        let keys = |seed: &[u8], more: [&[u8]; 3]| {
            let mut r = Random::new(seed);
            more.map(|m| r.key(m))
        };
        let same = keys(b"seed", [&[], &[], &[]]);
        assert_eq!(same, keys(b"seed", [&[], &[], &[]]));
        // Never the state itself, and never the same twice.
        let mut r = Random::new(b"seed");
        for (n, key) in same.iter().enumerate() {
            assert_eq!(*key, r.key(&[]));
            assert!(r.0 != *key && !same[..n].contains(key));
        }
        // One addition changes that key and all later ones.
        let other = keys(b"seed", [&[], b"x", &[]]);
        assert!(same[0] == other[0] && same[1] != other[1] && same[2] != other[2]);
        assert!(keys(b"tree", [&[], &[], &[]]).iter().all(|k| !same.contains(k)));
    }

    #[test]
    fn dh_rejects_low_order_point() {
        assert_eq!(dh(&[7; 32], &[0; 32]), Err(Rejected));
    }

    #[test]
    fn open_rejects_tampering() {
        let key = [3; 32];
        let mut buf = *b"hello";
        let tag = seal(&key, 1, b"aad", &mut buf);
        let mut bad = buf;
        bad[0] ^= 1;
        assert!(open(&key, 1, b"aad", &mut bad, &tag).is_err());
        assert!(open(&key, 2, b"aad", &mut buf.clone(), &tag).is_err());
        assert!(open(&key, 1, b"axd", &mut buf.clone(), &tag).is_err());
        assert!(open(&key, 1, b"aad", &mut buf, &tag).is_ok());
        assert_eq!(&buf, b"hello");
    }
}
