//! Proves that both sides know the same password: SPAKE2 over P-256, RFC 9382.
//!
//! A short password must never be the key itself, because whoever records one exchange could try
//! all of them at home. Here every guess needs an exchange with the device, and the device counts
//! them. The result is a one-time key, which the phone uses once to hand over a long random key of
//! its own. That one opens every later session.
//!
//! ```text
//! phone                                   device
//! LOGIN        x*G + w*M          ->
//!                                 <-      y*G + w*N          LOGIN_ANSWER
//! LOGIN_PROOF  proof, phone's key ->      checks the proof first
//!                                 <-      proof, device's key  LOGIN_DONE
//! ```

use p256::{
    FieldBytes, ProjectivePoint, PublicKey, Scalar, Sec1Point,
    elliptic_curve::{
        Group,
        ops::{LinearCombination, Reduce},
    },
};

use crate::crypto::{Key, Rejected, TAG, ct_eq, hmac, open, seal, sha256};

/// Points that nobody knows the logarithm of, from the RFC.
const M: [u8; 33] = [
    0x02, 0x88, 0x6e, 0x2f, 0x97, 0xac, 0xe4, 0x6e, 0x55, 0xba, 0x9d, 0xd7, 0x24, 0x25, 0x79, 0xf2, 0x99, 0x3b, 0x64,
    0xe1, 0x6e, 0xf3, 0xdc, 0xab, 0x95, 0xaf, 0xd4, 0x97, 0x33, 0x3d, 0x8f, 0xa1, 0x2f,
];
const N: [u8; 33] = [
    0x03, 0xd8, 0xbb, 0xd6, 0xc6, 0x39, 0xc6, 0x29, 0x37, 0xb0, 0x4d, 0x99, 0x7f, 0x38, 0xc3, 0x77, 0x07, 0x19, 0xc6,
    0x29, 0xd7, 0x01, 0x4d, 0x49, 0xa2, 0x4b, 0x4f, 0x98, 0xba, 0xa1, 0x29, 0x2b, 0x49,
];
const PHONE: &[u8] = b"watra phone";
const DEVICE: &[u8] = b"watra device";

/// An uncompressed point.
pub const POINT: usize = 65;
pub type Point = [u8; POINT];
/// A proof and a sealed key.
pub const PROOF: usize = 32 + 32 + TAG;
pub type Proof = [u8; PROOF];

/// What a device keeps instead of the password.
pub fn verifier(password: &str) -> Key {
    sha256(&[b"watra password", password.as_bytes()])
}

fn scalar(bytes: &Key) -> Scalar {
    Scalar::reduce(&FieldBytes::from(*bytes))
}

/// Only on the curve, and only in the one form that both sides hash.
fn check_point(p: &Point) -> Result<ProjectivePoint, Rejected> {
    if p[0] == 4 { point(p) } else { Err(Rejected) }
}

fn point(bytes: &[u8]) -> Result<ProjectivePoint, Rejected> {
    Ok(PublicKey::from_sec1_bytes(bytes).map_err(|_| Rejected)?.to_projective())
}

/// The neutral element would make the result predictable.
fn encode(p: ProjectivePoint) -> Result<Point, Rejected> {
    if bool::from(p.is_identity()) {
        return Err(Rejected);
    }
    Sec1Point::from(p.to_affine()).as_bytes().try_into().map_err(|_| Rejected)
}

/// `secret*G + w*mask`
fn blind(secret: &Scalar, w: &Scalar, mask: &[u8]) -> Result<Point, Rejected> {
    encode(ProjectivePoint::lincomb(&[(ProjectivePoint::GENERATOR, *secret), (point(mask)?, *w)]))
}

/// `secret*(theirs - w*mask)`
fn unblind(secret: &Scalar, w: &Scalar, theirs: &Point, mask: &[u8]) -> Result<Point, Rejected> {
    encode(ProjectivePoint::lincomb(&[(check_point(theirs)?, *secret), (point(mask)?, -(*secret * w))]))
}

struct Shared {
    /// For the two keys that change hands.
    key: Key,
    phone: Key,
    device: Key,
}

fn shared(names: [&[u8]; 2], x: &Point, y: &Point, k: &Point, w: &Scalar) -> Shared {
    let w = w.to_bytes();
    let len = |part: &[u8]| (part.len() as u64).to_le_bytes();
    let [a, b] = names;
    let parts: [&[u8]; 12] = [&len(a), a, &len(b), b, &len(x), x, &len(y), y, &len(k), k, &len(&w), &w];
    let hash = sha256(&parts);
    let (ke, ka) = hash.split_at(16);
    let confirmation = hmac(&hmac(&[], &[ka]), &[b"ConfirmationKeys", &[1]]);
    let (phone, device) = confirmation.split_at(16);
    Shared { key: hmac(ke, &[b"watra login"]), phone: hmac(phone, &parts), device: hmac(device, &parts) }
}

fn proof(proof: &Key, key: &Key, n: u64, ours: &Key) -> Proof {
    let mut out = [0; PROOF];
    out[..32].copy_from_slice(proof);
    out[32..64].copy_from_slice(ours);
    let tag = seal(key, n, proof, &mut out[32..64]);
    out[64..].copy_from_slice(&tag);
    out
}

fn check(got: &Proof, expected: &Key, key: &Key, n: u64) -> Result<Key, Rejected> {
    let (proof, sealed) = got.split_at(32);
    if !ct_eq(proof, expected) {
        return Err(Rejected);
    }
    let (body, tag) = sealed.split_last_chunk::<TAG>().ok_or(Rejected)?;
    let mut theirs: Key = body.try_into().map_err(|_| Rejected)?;
    open(key, n, proof, &mut theirs, tag)?;
    Ok(theirs)
}

pub struct Phone {
    x: Scalar,
    w: Scalar,
    ours: Point,
}

impl Phone {
    /// `random` must be fresh every time.
    pub fn start(password: &str, random: &Key) -> Result<Self, Rejected> {
        let (x, w) = (scalar(random), scalar(&verifier(password)));
        Ok(Self { ours: blind(&x, &w, &M)?, x, w })
    }

    pub fn point(&self) -> &Point {
        &self.ours
    }

    /// Returns the proof with our public key, and what is needed to read the last answer.
    pub fn prove(self, theirs: &Point, public: &Key) -> Result<(Proof, Waiting), Rejected> {
        let k = unblind(&self.x, &self.w, theirs, &N)?;
        let s = shared([PHONE, DEVICE], &self.ours, theirs, &k, &self.w);
        Ok((proof(&s.phone, &s.key, 0, public), Waiting(s)))
    }
}

pub struct Waiting(Shared);

impl Waiting {
    /// Returns the public key of the device, which has proven that it knows the password too.
    pub fn finish(self, done: &Proof) -> Result<Key, Rejected> {
        check(done, &self.0.device, &self.0.key, 1)
    }
}

pub struct Device {
    y: Scalar,
    w: Scalar,
    theirs: Point,
    ours: Point,
}

impl Device {
    pub fn answer(verifier: &Key, random: &Key, theirs: &Point) -> Result<Self, Rejected> {
        check_point(theirs)?;
        let (y, w) = (scalar(random), scalar(verifier));
        Ok(Self { ours: blind(&y, &w, &N)?, y, w, theirs: *theirs })
    }

    pub fn point(&self) -> &Point {
        &self.ours
    }

    /// Returns the public key of the phone and the last answer. An error means a wrong password.
    pub fn finish(self, got: &Proof, public: &Key) -> Result<(Key, Proof), Rejected> {
        let k = unblind(&self.y, &self.w, &self.theirs, &M)?;
        let s = shared([PHONE, DEVICE], &self.theirs, &self.ours, &k, &self.w);
        let phone = check(got, &s.phone, &s.key, 0)?;
        Ok((phone, proof(&s.device, &s.key, 1, public)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn hex<const L: usize>(s: &str) -> [u8; L] {
        let v: Vec<u8> = (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect();
        v.try_into().unwrap()
    }

    /// The first vector of RFC 9382, appendix B.
    #[test]
    fn rfc9382_vector() {
        let w = scalar(&hex("2ee57912099d31560b3a44b1184b9b4866e904c49d12ac5042c97dca461b1a5f"));
        let x = scalar(&hex("43dd0fd7215bdcb482879fca3220c6a968e66d70b1356cac18bb26c84a78d729"));
        let y = scalar(&hex("dcb60106f276b02606d8ef0a328c02e4b629f84f89786af5befb0bc75b6e66be"));
        let pa = blind(&x, &w, &M).unwrap();
        let pb = blind(&y, &w, &N).unwrap();
        assert_eq!(
            pa,
            hex(
                "04a56fa807caaa53a4d28dbb9853b9815c61a411118a6fe516a8798434751470f9010153ac33d0d5f2047ffdb1a3e42c9b4e6be662766e1eeb4116988ede5f912c"
            )
        );
        assert_eq!(
            pb,
            hex(
                "0406557e482bd03097ad0cbaa5df82115460d951e3451962f1eaf4367a420676d09857ccbc522686c83d1852abfa8ed6e4a1155cf8f1543ceca528afb591a1e0b7"
            )
        );
        let k = unblind(&x, &w, &pb, &N).unwrap();
        assert_eq!(k, unblind(&y, &w, &pa, &M).unwrap());
        let s = shared([b"server", b"client"], &pa, &pb, &k, &w);
        assert_eq!(s.phone, hex("58ad4aa88e0b60d5061eb6b5dd93e80d9c4f00d127c65b3b35b1b5281fee38f0"));
        assert_eq!(s.device, hex("d3e2e547f1ae04f2dbdbf0fc4b79f8ecff2dff314b5d32fe9fcef2fb26dc459b"));
    }

    fn run(typed: &str, real: &str, tamper: impl Fn(&mut Point, &mut Proof)) -> Result<(Key, Key), Rejected> {
        let phone = Phone::start(typed, &[1; 32])?;
        let device = Device::answer(&verifier(real), &[2; 32], phone.point())?;
        let mut answer = *device.point();
        let mut unchanged = [0; PROOF];
        tamper(&mut answer, &mut unchanged);
        let (mut sent, waiting) = phone.prove(&answer, &[7; 32])?;
        tamper(&mut [0; POINT], &mut sent);
        let (theirs, done) = device.finish(&sent, &[8; 32])?;
        Ok((theirs, waiting.finish(&done)?))
    }

    #[test]
    fn only_the_right_password_exchanges_keys() {
        assert_eq!(run("tajne1", "tajne1", |_, _| ()), Ok(([7; 32], [8; 32])));
        assert_eq!(run("tajne2", "tajne1", |_, _| ()), Err(Rejected));
        assert_eq!(run("", "tajne1", |_, _| ()), Err(Rejected));
        // A changed proof, a changed key inside, and a point that is not on the curve.
        assert_eq!(run("tajne1", "tajne1", |_, p| p[0] ^= 1), Err(Rejected));
        assert_eq!(run("tajne1", "tajne1", |_, p| p[40] ^= 1), Err(Rejected));
        assert_eq!(run("tajne1", "tajne1", |a, _| a[64] ^= 1), Err(Rejected));
        assert_eq!(run("tajne1", "tajne1", |a, _| *a = [0; POINT]), Err(Rejected));
    }

    /// Whoever sends the masks themselves must not get a key that they can predict.
    #[test]
    fn refuses_points_without_a_secret() {
        let w = verifier("tajne1");
        let masked = encode(point(&M).unwrap() * scalar(&w)).unwrap();
        let device = Device::answer(&w, &[2; 32], &masked).unwrap();
        assert!(device.finish(&[0; PROOF], &[8; 32]).is_err());
    }
}
