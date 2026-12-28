//! `Noise_KK_25519_ChaChaPoly_SHA256`.
//!
//! Both static keys are exchanged once over the USB cable during pairing, so every later
//! handshake is mutually authenticated and forward secret:
//!
//! ```text
//! -> s
//! <- s
//! ...
//! -> e, es, ss
//! <- e, ee, se
//! ```

use crate::crypto::{Key, Rejected, TAG, dh, hkdf2, open, public_key, seal, sha256};

const NAME: &[u8] = b"Noise_KK_25519_ChaChaPoly_SHA256";
/// Bytes a handshake message adds to its payload.
pub const OVERHEAD: usize = 32 + TAG;

#[derive(Clone)]
pub struct Keypair {
    pub secret: Key,
    pub public: Key,
}

impl Keypair {
    pub fn from_secret(secret: Key) -> Self {
        Self { public: public_key(&secret), secret }
    }
}

/// Transport keys, named from the point of view of the side that holds them.
pub struct Keys {
    pub send: Key,
    pub recv: Key,
    pub hash: Key,
}

struct Symmetric {
    ck: Key,
    h: Key,
    k: Key,
    n: u64,
}

impl Symmetric {
    fn new(prologue: &[u8], initiator: &Key, responder: &Key) -> Self {
        // The protocol name is exactly 32 bytes, so it is the initial hash as it stands.
        let mut h = [0; 32];
        h.copy_from_slice(NAME);
        let mut s = Self { ck: h, h, k: [0; 32], n: 0 };
        s.mix_hash(prologue);
        s.mix_hash(initiator);
        s.mix_hash(responder);
        s
    }

    fn mix_hash(&mut self, data: &[u8]) {
        self.h = sha256(&[&self.h, data]);
    }

    fn mix_key(&mut self, ikm: &Key) {
        (self.ck, self.k) = hkdf2(&self.ck, ikm);
        self.n = 0;
    }

    fn write(&mut self, e: &Key, payload: &[u8], out: &mut [u8]) -> usize {
        let len = OVERHEAD + payload.len();
        out[..32].copy_from_slice(e);
        let (body, tag) = out[32..len].split_at_mut(payload.len());
        body.copy_from_slice(payload);
        tag.copy_from_slice(&seal(&self.k, self.n, &self.h, body));
        self.n += 1;
        self.h = sha256(&[&self.h, body, tag]);
        len
    }

    fn read<'a>(&mut self, sealed: &'a mut [u8]) -> Result<&'a [u8], Rejected> {
        let next = sha256(&[&self.h, sealed]);
        let (body, tag) = sealed.split_last_chunk_mut::<TAG>().ok_or(Rejected)?;
        open(&self.k, self.n, &self.h, body, tag)?;
        self.n += 1;
        self.h = next;
        Ok(body)
    }

    /// Returns (initiator to responder, responder to initiator).
    fn split(&self) -> (Key, Key) {
        hkdf2(&self.ck, &[])
    }
}

/// ESPHome uses Noise_NNpsk0_25519_ChaChaPoly_SHA256 with empty payloads.
/// Both ephemeral keys also enter MixKey in every Noise PSK pattern.
fn psk_start(psk: &Key, initiator: &Key) -> Symmetric {
    use crate::crypto::hmac;
    let h = sha256(&[b"Noise_NNpsk0_25519_ChaChaPoly_SHA256"]);
    let mut s = Symmetric { ck: h, h, k: [0; 32], n: 0 };
    s.mix_hash(b"NoiseAPIInit\0\0");
    // MixKeyAndHash takes three HKDF outputs instead of two.
    let temp = hmac(&s.ck, &[psk]);
    s.ck = hmac(&temp, &[&[1]]);
    let hash = hmac(&temp, &[&s.ck, &[2]]);
    s.mix_hash(&hash);
    s.k = hmac(&temp, &[&hash, &[3]]);
    s.mix_hash(initiator);
    s.mix_key(initiator);
    s
}

/// The caller must supply a fresh random secret even for a repeated first message.
pub fn esphome_answer(
    psk: &Key,
    ephemeral: Key,
    first: &mut [u8; OVERHEAD],
) -> Result<(Keys, [u8; OVERHEAD]), Rejected> {
    let (remote, tag) = first.split_first_chunk_mut::<32>().ok_or(Rejected)?;
    let mut s = psk_start(psk, remote);
    s.read(tag)?;
    let e = Keypair::from_secret(ephemeral);
    s.mix_hash(&e.public);
    s.mix_key(&e.public);
    s.mix_key(&dh(&ephemeral, remote)?);
    let mut answer = [0; OVERHEAD];
    s.write(&e.public, &[], &mut answer);
    let (recv, send) = s.split();
    Ok((Keys { send, recv, hash: s.h }, answer))
}

/// The hub's side, waiting for the answer to its first message.
pub struct Initiator {
    sym: Symmetric,
    s: Key,
    e: Key,
}

impl Initiator {
    /// Writes the first message to `out`. `ephemeral` must be fresh random bytes every time.
    pub fn start(
        s: &Keypair,
        remote: &Key,
        ephemeral: Key,
        prologue: &[u8],
        payload: &[u8],
        out: &mut [u8],
    ) -> Result<(Self, usize), Rejected> {
        let e = Keypair::from_secret(ephemeral);
        let mut sym = Symmetric::new(prologue, &s.public, remote);
        sym.mix_hash(&e.public);
        sym.mix_key(&dh(&e.secret, remote)?);
        sym.mix_key(&dh(&s.secret, remote)?);
        let len = sym.write(&e.public, payload, out);
        Ok((Self { sym, s: s.secret, e: e.secret }, len))
    }

    /// Reads the answer in place and returns the keys and its payload.
    pub fn finish(mut self, answer: &mut [u8]) -> Result<(Keys, &[u8]), Rejected> {
        let (re, sealed) = answer.split_first_chunk_mut::<32>().ok_or(Rejected)?;
        self.sym.mix_hash(re);
        self.sym.mix_key(&dh(&self.e, re)?);
        self.sym.mix_key(&dh(&self.s, re)?);
        let payload = self.sym.read(sealed)?;
        let (send, recv) = self.sym.split();
        Ok((Keys { send, recv, hash: self.sym.h }, payload))
    }
}

/// The device's side after it authenticated the first message.
pub struct Responder {
    sym: Symmetric,
    re: Key,
    rs: Key,
}

impl Responder {
    /// Authenticates the first message in place and returns its payload.
    pub fn read<'a>(
        s: &Keypair,
        remote: &Key,
        prologue: &[u8],
        first: &'a mut [u8],
    ) -> Result<(Self, &'a [u8]), Rejected> {
        let (re, sealed) = first.split_first_chunk_mut::<32>().ok_or(Rejected)?;
        let mut sym = Symmetric::new(prologue, remote, &s.public);
        sym.mix_hash(re);
        sym.mix_key(&dh(&s.secret, re)?);
        sym.mix_key(&dh(&s.secret, remote)?);
        let payload = sym.read(sealed)?;
        Ok((Self { sym, re: *re, rs: *remote }, payload))
    }

    pub fn answer(mut self, ephemeral: Key, payload: &[u8], out: &mut [u8]) -> Result<(Keys, usize), Rejected> {
        let e = Keypair::from_secret(ephemeral);
        self.sym.mix_hash(&e.public);
        self.sym.mix_key(&dh(&e.secret, &self.re)?);
        self.sym.mix_key(&dh(&e.secret, &self.rs)?);
        let len = self.sym.write(&e.public, payload, out);
        let (recv, send) = self.sym.split();
        Ok((Keys { send, recv, hash: self.sym.h }, len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }
    fn key(s: &str) -> Key {
        hex(s).try_into().unwrap()
    }

    /// Official "cacophony" vector for this exact protocol.
    #[test]
    fn cacophony_vector() {
        let i = Keypair::from_secret(key("e61ef9919cde45dd5f82166404bd08e38bceb5dfdfded0a34c8df7ed542214d1"));
        let r = Keypair::from_secret(key("4a3acbfdb163dec651dfa3194dece676d437029c62a408b4c5ea9114246e4893"));
        assert_eq!(r.public, key("31e0303fd6418d2f8c0e78b91f22e8caed0fbe48656dcf4767e4834f701b8f62"));
        let prologue = hex("4a6f686e2047616c74");
        let (p1, p2) = (hex("4c756477696720766f6e204d69736573"), hex("4d757272617920526f746862617264"));

        let mut m1 = [0; 128];
        let (init, n1) = Initiator::start(
            &i,
            &r.public,
            key("893e28b9dc6ca8d611ab664754b8ceb7bac5117349a4439a6b0569da977c464a"),
            &prologue,
            &p1,
            &mut m1,
        )
        .unwrap();
        assert_eq!(
            m1[..n1],
            hex(
                "ca35def5ae56cec33dc2036731ab14896bc4c75dbb07a61f879f8e3afa4c79440177015efc1fe7a37c629af7120a96274e6ab7afcc9261901d0e09ae32a5bb96"
            )
        );

        let (resp, got) = Responder::read(&r, &i.public, &prologue, &mut m1[..n1]).unwrap();
        assert_eq!(got, p1);
        let mut m2 = [0; 128];
        let (rk, n2) =
            resp.answer(key("bbdb4cdbd309f1a1f2e1456967fe288cadd6f712d65dc7b7793d5e63da6b375b"), &p2, &mut m2).unwrap();
        assert_eq!(
            m2[..n2],
            hex(
                "95ebc60d2b1fa672c1f46a8aa265ef51bfe38e7ccb39ec5be34069f144808843b274d3429adc47ca093ba63ef90f8da89fda108db471dccfa4894aa7b00003"
            )
        );

        let (ik, got) = init.finish(&mut m2[..n2]).unwrap();
        assert_eq!(got, p2);
        assert_eq!(ik.hash, key("24c6b51ecb76277140ca018b5985bc9f03de321dae2d34dcae433dafef0131d9"));
        assert_eq!(rk.hash, ik.hash);
        assert_eq!((ik.send, ik.recv), (rk.recv, rk.send));

        for (keys, plain, sealed) in [
            (&ik, "462e20412e20486179656b", "966b05bc69ec01b8454d3160a214e6f24a3d884eb31ec2408af63f"),
            (&rk, "4361726c204d656e676572", "0ad887fba4f611bbb4afe44ba3556b8164332ca7d5934634d63d80"),
        ] {
            let mut buf = hex(plain);
            let tag = seal(&keys.send, 0, &[], &mut buf);
            buf.extend(tag);
            assert_eq!(buf, hex(sealed));
        }
    }

    /// Made with Python's `noiseprotocol` 0.3.1, the library ESPHome's own client uses, so a mistake
    /// shared by both of our sides cannot hide here. The two zero bytes are the length of the empty hello.
    #[test]
    fn esphome_vector() {
        let psk = key("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
        let ephemeral = key("bbdb4cdbd309f1a1f2e1456967fe288cadd6f712d65dc7b7793d5e63da6b375b");
        let mut first: [u8; OVERHEAD] =
            hex("ca35def5ae56cec33dc2036731ab14896bc4c75dbb07a61f879f8e3afa4c7944d00c03baeaaafe2457b12e29cb504957")
                .try_into()
                .unwrap();
        let (keys, answer) = esphome_answer(&psk, ephemeral, &mut first).unwrap();
        assert_eq!(
            answer[..],
            hex("95ebc60d2b1fa672c1f46a8aa265ef51bfe38e7ccb39ec5be34069f14480884398e1c3da85bd4a0a26c1c8a509f354a8")
        );
        assert_eq!(keys.hash, key("d391a76e7a35b1daa3157463d5353891a7e6bb17b13c631596971821ac552173"));
        for (k, plain, sealed) in [
            (&keys.recv, b"client", "31ef41ed17f72445fa0f86ce3e360b468379bdcd088d"),
            (&keys.send, b"device", "b235a2441b43c8b18be554d9143381afca528b6d4be1"),
        ] {
            let mut buf = plain.to_vec();
            let tag = seal(k, 0, &[], &mut buf);
            buf.extend(tag);
            assert_eq!(buf, hex(sealed));
        }
    }

    #[test]
    fn esphome_requires_psk_and_fresh_exchange() {
        let client = Keypair::from_secret([3; 32]);
        let mut s = psk_start(&[8; 32], &client.public);
        let mut first = [0; OVERHEAD];
        s.write(&client.public, &[], &mut first);
        assert!(esphome_answer(&[9; 32], [4; 32], &mut first.clone()).is_err());
        let (keys, mut answer) = esphome_answer(&[8; 32], [4; 32], &mut first.clone()).unwrap();
        let (other, _) = esphome_answer(&[8; 32], [5; 32], &mut first).unwrap();
        assert_ne!(keys.recv, other.recv);
        let (remote, tag) = answer.split_first_chunk_mut::<32>().unwrap();
        s.mix_hash(remote);
        s.mix_key(remote);
        s.mix_key(&dh(&client.secret, remote).unwrap());
        s.read(tag).unwrap();
        assert_eq!(s.split(), (keys.recv, keys.send));
    }

    #[test]
    fn stranger_is_rejected() {
        let (hub, dev, other) =
            (Keypair::from_secret([1; 32]), Keypair::from_secret([2; 32]), Keypair::from_secret([3; 32]));
        let mut m = [0; 64];
        let (_, n) = Initiator::start(&other, &dev.public, [9; 32], b"p", b"", &mut m).unwrap();
        assert!(Responder::read(&dev, &hub.public, b"p", &mut m[..n]).is_err());
        let (_, n) = Initiator::start(&hub, &dev.public, [9; 32], b"p", b"", &mut m).unwrap();
        assert!(Responder::read(&dev, &hub.public, b"q", &mut m[..n]).is_err());
    }
}
