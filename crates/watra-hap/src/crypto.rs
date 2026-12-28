//! What Apple demands on top of `watra_proto::crypto`: SHA-512, HKDF with it, and Ed25519.

use alloc::{format, string::String, vec::Vec};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha512};
use watra_proto::crypto::{self, Key, Rejected, TAG, hmac};

pub type Hash = [u8; 64];

pub fn sha512(parts: &[&[u8]]) -> Hash {
    let mut h = Sha512::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

/// The key is a salt or a hash here, never longer than a block.
fn hmac512(key: &[u8], parts: &[&[u8]]) -> Hash {
    let mut pad = [0u8; 128];
    pad[..key.len()].copy_from_slice(key);
    let mut inner = Sha512::new();
    inner.update(pad.map(|b| b ^ 0x36));
    for p in parts {
        inner.update(p);
    }
    let inner: Hash = inner.finalize().into();
    sha512(&[&pad.map(|b| b ^ 0x5c), &inner])
}

/// HKDF-SHA-512, RFC 5869, the first 32 bytes. Apple gives a text for the salt and the info.
pub fn derive(secret: &[u8], salt: &str, info: &str) -> Key {
    let out = hmac512(&hmac512(salt.as_bytes(), &[secret]), &[info.as_bytes(), &[1]]);
    *out.first_chunk().expect("a hash is 64 bytes")
}

/// Apple names the message that a key is used for, where others count.
fn nonce(message: &[u8; 8]) -> u64 {
    u64::from_le_bytes(*message)
}

pub fn seal(key: &Key, message: &[u8; 8], mut data: Vec<u8>) -> Vec<u8> {
    let tag = crypto::seal(key, nonce(message), &[], &mut data);
    data.extend(tag);
    data
}

pub fn open(key: &Key, message: &[u8; 8], data: &[u8]) -> Result<Vec<u8>, Rejected> {
    let (body, tag) = data.split_last_chunk::<TAG>().ok_or(Rejected)?;
    let mut body = body.to_vec();
    crypto::open(key, nonce(message), &[], &mut body, tag)?;
    Ok(body)
}

/// Refuses weak keys and every signature that is not in its only correct form.
pub fn verify(public: &Key, message: &[&[u8]], signature: &[u8; 64]) -> Result<(), Rejected> {
    let key = VerifyingKey::from_bytes(public).map_err(|_| Rejected)?;
    key.verify_strict(&message.concat(), &Signature::from_bytes(signature)).map_err(|_| Rejected)
}

/// Who the device is for Apple Home. Comes from the secret of the device, so a reset changes it, and
/// there is nothing more to keep.
pub struct Identity {
    key: SigningKey,
    /// Looks like a MAC address, but is none.
    pub id: String,
    /// Finds the device that belongs to a QR code.
    pub setup: String,
}

impl Identity {
    pub fn new(device: &Key) -> Self {
        let key = SigningKey::from_bytes(&hmac(device, &[b"watra apple home key"]));
        let [a, b, c, d, e, f, rest @ ..] = sha512(&[b"watra apple home id", key.verifying_key().as_bytes()]);
        // 32 letters and digits that nobody mixes up, so every one is equally likely.
        let letter = |b: &u8| char::from(b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789"[usize::from(b % 32)]);
        Self {
            key,
            id: format!("{a:02X}:{b:02X}:{c:02X}:{d:02X}:{e:02X}:{f:02X}"),
            setup: rest[..4].iter().map(letter).collect(),
        }
    }

    pub fn public(&self) -> Key {
        self.key.verifying_key().to_bytes()
    }

    pub fn sign(&self, message: &[&[u8]]) -> [u8; 64] {
        self.key.sign(&message.concat()).to_bytes()
    }
}
