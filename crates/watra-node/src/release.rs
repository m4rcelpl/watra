//! A file with firmware for an update without the cable.
//!
//! `[MAGIC][model, filled up with zeros][number][size of the image][SHA-256 of the image][signature][image]`
//!
//! The signature covers everything before it, and through the hash the image too. So the device knows
//! after the first [`HEAD`] bytes whether it wants the rest. A session alone is not enough for an
//! update: whoever steals a PIN may switch the lamp, but must not bring firmware of their own.

use p256::ecdsa::{Signature, VerifyingKey, signature::hazmat::PrehashVerifier};

use watra_proto::{
    codec::{Reader, Writer},
    crypto::{Key, Rejected, sha256},
};

/// Belongs to the key that tools/release.sh signs with. Every device takes only what that key signed,
/// so with another key here the next update needs the cable.
pub const KEY: &[u8; 65] = include_bytes!("release.pub");
/// Also keeps a signature from being good for anything else.
const MAGIC: [u8; 8] = *b"WATRAFW1";
const MODEL: usize = 16;
pub const SIGNED: usize = MAGIC.len() + MODEL + 4 + 4 + 32;
pub const HEAD: usize = SIGNED + 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refusal {
    /// Damaged, or not from the owner of the key.
    NotSigned,
    OtherModel,
    /// Not newer than what runs. Old firmware may have holes that are known by now.
    Old,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Release {
    /// Grows with every release.
    pub number: u32,
    pub size: u32,
    pub hash: Key,
}

impl Release {
    pub fn new(number: u32, image: &[u8]) -> Result<Self, Rejected> {
        Ok(Self { number, size: image.len().try_into().map_err(|_| Rejected)?, hash: sha256(&[image]) })
    }

    /// What the signature covers.
    pub fn encode(&self, model: &str) -> Result<[u8; SIGNED], Rejected> {
        let mut name = [0; MODEL];
        name.get_mut(..model.len()).ok_or(Rejected)?.copy_from_slice(model.as_bytes());
        let mut out = [0; SIGNED];
        let mut w = Writer::new(&mut out);
        w.raw(&MAGIC).raw(&name).u32(self.number).u32(self.size).raw(&self.hash);
        w.finish()?;
        Ok(out)
    }

    /// Reads the beginning of a file for a device of this model. `running` is the number of the release
    /// that it has now, or 0 for one that was built without a number.
    pub fn open(head: &[u8; HEAD], key: &[u8], model: &str, running: u32) -> Result<Self, Refusal> {
        let release = Self::verify(head, key).map_err(|_| Refusal::NotSigned)?;
        if release.encode(model).ok().as_ref() != head.first_chunk() {
            return Err(Refusal::OtherModel);
        }
        if release.number <= running { Err(Refusal::Old) } else { Ok(release) }
    }

    fn verify(head: &[u8; HEAD], key: &[u8]) -> Result<Self, Rejected> {
        let (signed, signature) = head.split_at(SIGNED);
        let key = VerifyingKey::from_sec1_bytes(key).map_err(|_| Rejected)?;
        let signature = Signature::from_slice(signature).map_err(|_| Rejected)?;
        key.verify_prehash(&sha256(&[signed]), &signature).map_err(|_| Rejected)?;
        let mut r = Reader(signed);
        if r.array()? != MAGIC {
            return Err(Rejected);
        }
        r.take(MODEL)?;
        Ok(Self { number: r.u32()?, size: r.u32()?, hash: r.array()? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    use p256::ecdsa::{SigningKey, signature::hazmat::PrehashSigner};

    const MODEL: &str = "ESP32-C6";

    fn key(n: u8) -> (SigningKey, Vec<u8>) {
        let key = SigningKey::from_slice(&[n; 32]).unwrap();
        let public = key.verifying_key().to_sec1_point(false).as_bytes().to_vec();
        (key, public)
    }

    fn sign(key: &SigningKey, signed: &[u8]) -> [u8; HEAD] {
        let signature: Signature = key.sign_prehash(&sha256(&[signed])).unwrap();
        [signed, &signature.to_bytes()].concat().try_into().unwrap()
    }

    #[test]
    fn takes_only_newer_releases_for_this_model() {
        let (secret, public) = key(7);
        let release = Release::new(5, b"image").unwrap();
        let head = sign(&secret, &release.encode(MODEL).unwrap());
        assert_eq!(Release::open(&head, &public, MODEL, 0), Ok(release));
        assert_eq!(Release::open(&head, &public, MODEL, 4), Ok(release));
        for running in [5, 6, u32::MAX] {
            assert_eq!(Release::open(&head, &public, MODEL, running), Err(Refusal::Old));
        }
        for model in ["ESP32-C", "ESP32-C61", "ESP32-S3", "", "a name longer than its place"] {
            assert_eq!(Release::open(&head, &public, model, 0), Err(Refusal::OtherModel));
        }
        assert!(release.encode("a name longer than its place").is_err());
    }

    #[test]
    fn refuses_what_the_owner_did_not_sign() {
        let (secret, public) = key(7);
        let signed = Release::new(5, b"image").unwrap().encode(MODEL).unwrap();
        let head = sign(&secret, &signed);
        for bit in 0..HEAD * 8 {
            let mut changed = head;
            changed[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(Release::open(&changed, &public, MODEL, 0), Err(Refusal::NotSigned), "{bit}");
        }
        assert_eq!(Release::open(&head, &key(8).1, MODEL, 0), Err(Refusal::NotSigned));
        // Zeros pass for any message in careless implementations.
        let mut zeros = head;
        zeros[SIGNED..].fill(0);
        assert_eq!(Release::open(&zeros, &public, MODEL, 0), Err(Refusal::NotSigned));
        // Signed with the right key, but for another purpose.
        let mut other = signed;
        other[0] ^= 1;
        assert_eq!(Release::open(&sign(&secret, &other), &public, MODEL, 0), Err(Refusal::NotSigned));
    }

    #[test]
    fn our_key_is_a_key() {
        assert!(VerifyingKey::from_sec1_bytes(KEY).is_ok());
    }
}
