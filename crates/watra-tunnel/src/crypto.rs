//! Thin wrappers over the primitives that TLS needs, plus its key derivation from RFC 8446.

use aes_gcm::{
    Aes128Gcm, KeyInit,
    aead::{AeadInOut, inout::InOutBuf},
};
use alloc::vec::Vec;
use p256::{
    PublicKey, Sec1Point, SecretKey,
    ecdsa::{Signature, VerifyingKey, signature::hazmat::PrehashVerifier},
};
use watra_proto::crypto::{Key, Rejected, hmac};

pub const TAG: usize = 16;

/// None for the few numbers that are no valid secret.
pub fn secret(random: &Key) -> Option<SecretKey> {
    SecretKey::from_slice(random).ok()
}

/// The point as TLS writes it, 65 bytes.
pub fn public(secret: &SecretKey) -> Sec1Point {
    secret.public_key().into()
}

pub fn agree(secret: &SecretKey, peer: &[u8]) -> Result<Key, Rejected> {
    let peer = PublicKey::from_sec1_bytes(peer).map_err(|_| Rejected)?;
    Ok((*secret.diffie_hellman(&peer).raw_secret_bytes()).into())
}

pub fn verify(public: &[u8], hash: &Key, signature: &[u8]) -> Result<(), Rejected> {
    let key = VerifyingKey::from_sec1_bytes(public).map_err(|_| Rejected)?;
    let signature = Signature::from_der(signature).map_err(|_| Rejected)?;
    key.verify_prehash(hash, &signature).map_err(|_| Rejected)
}

pub fn verify384(public: &[u8], message: &[u8], signature: &[u8]) -> Result<(), Rejected> {
    use p384::ecdsa::{Signature, VerifyingKey, signature::Verifier};
    let key = VerifyingKey::from_sec1_bytes(public).map_err(|_| Rejected)?;
    let signature = Signature::from_der(signature).map_err(|_| Rejected)?;
    key.verify(message, &signature).map_err(|_| Rejected)
}

/// `HKDF-Expand-Label`. No output of TLS with SHA-256 is longer than 32 bytes.
pub fn expand(secret: &Key, label: &str, context: &[u8], len: u8) -> Key {
    let label_len = 6 + label.len() as u8;
    hmac(secret, &[&[0, len, label_len], b"tls13 ", label.as_bytes(), &[context.len() as u8], context, &[1]])
}

/// Protects the records of one direction.
pub struct Cipher {
    secret: Key,
    aes: Aes128Gcm,
    iv: [u8; 12],
    count: u64,
}

impl Cipher {
    pub fn new(secret: Key) -> Self {
        let key = expand(&secret, "key", &[], 16);
        let (key, _) = key.split_first_chunk::<16>().expect("a key is 32 bytes");
        let iv = expand(&secret, "iv", &[], 12);
        let (iv, _) = iv.split_first_chunk().expect("a key is 32 bytes");
        Self { secret, aes: Aes128Gcm::new(key.into()), iv: *iv, count: 0 }
    }

    /// The same direction after a key update.
    pub fn next(&self) -> Self {
        Self::new(expand(&self.secret, "traffic upd", &[], 32))
    }

    fn nonce(&mut self) -> [u8; 12] {
        let mut nonce = self.iv;
        for (n, c) in nonce[4..].iter_mut().zip(self.count.to_be_bytes()) {
            *n ^= c;
        }
        self.count += 1;
        nonce
    }

    /// Encrypts in place and appends the tag.
    pub fn seal(&mut self, head: &[u8], data: &mut Vec<u8>) {
        let nonce = self.nonce();
        let tag = self
            .aes
            .encrypt_inout_detached(&nonce.into(), head, InOutBuf::from(&mut data[..]))
            .expect("a record is far below the length limit");
        data.extend(&tag[..]);
    }

    /// Decrypts in place and removes the tag.
    pub fn open(&mut self, head: &[u8], data: &mut Vec<u8>) -> Result<(), Rejected> {
        let nonce = self.nonce();
        let len = data.len().checked_sub(TAG).ok_or(Rejected)?;
        let (body, tag) = data.split_at_mut(len);
        let tag: [u8; TAG] = (*tag).try_into().map_err(|_| Rejected)?;
        self.aes
            .decrypt_inout_detached(&nonce.into(), head, InOutBuf::from(body), &tag.into())
            .map_err(|_| Rejected)?;
        data.truncate(len);
        Ok(())
    }
}
