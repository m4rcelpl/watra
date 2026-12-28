//! How a phone gets to know the device (once, with the setup code), and how it proves later who it is.

use alloc::{string::String, vec, vec::Vec};
use watra_proto::crypto::{Key, Rejected, dh, public_key};

use crate::{
    Device, Pairing,
    crypto::{Identity, derive, open, seal, verify},
    srp::{self, Agreed, Number, Power},
    tlv::{self, Tlv},
};

/// Apple asks for at least this many. Every person in the home and every home hub is one.
pub const PAIRINGS: usize = 16;
/// Longest name of a phone. Apple uses the 36 letters of a UUID.
const ID: usize = 36;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Error {
    Unknown = 1,
    Authentication = 2,
    MaxPeers = 4,
    MaxTries = 5,
    Unavailable = 6,
    Busy = 7,
}

/// `state` is the number of our message.
pub fn failure(state: u8, error: Error) -> Vec<u8> {
    tlv::encode(&[(tlv::STATE, &[state]), (tlv::ERROR, &[error as u8])])
}

/// The first pairing in progress.
pub struct Setup {
    salt: [u8; 16],
    random: Key,
    stage: Stage,
}

#[allow(clippy::large_enum_variant)] // the whole setup is in a box
enum Stage {
    Verifier(Power),
    Public(Number, Power),
    /// The phone has our number, and we wait for its proof.
    Offered {
        verifier: Number,
        public: Number,
    },
    /// Two powers in a row: first v^u, then (A * v^u)^b.
    Secret {
        public: Number,
        phone: Number,
        proof: Vec<u8>,
        power: Power,
        last: bool,
    },
    Agreed(Agreed),
    Over,
}

/// The phone does not know the code.
pub struct WrongCode;

impl Setup {
    pub fn new(code: &str, random: [Key; 2]) -> Self {
        let [salt, random] = random;
        let salt = *salt.first_chunk().expect("a key is 32 bytes");
        let stage = Stage::Verifier(srp::power_of_generator(&srp::exponent(code, &salt)));
        Self { salt, random, stage }
    }

    /// Computes a little. Returns the answer to the phone when it is ready.
    pub fn step(&mut self) -> Option<Result<Vec<u8>, WrongCode>> {
        let next = match &mut self.stage {
            Stage::Verifier(power) => Stage::Public(power.step()?, srp::power_of_generator(&self.random)),
            Stage::Public(verifier, power) => {
                let public = srp::public(verifier, &power.step()?);
                self.stage = Stage::Offered { verifier: *verifier, public };
                let public = srp::bytes(&public);
                let items = [(tlv::STATE, &[2][..]), (tlv::PUBLIC_KEY, &public), (tlv::SALT, &self.salt)];
                return Some(Ok(tlv::encode(&items)));
            }
            Stage::Secret { public, phone, proof, power, last: false } => {
                let power = Power::new(*phone * power.step()?, &self.random);
                Stage::Secret { public: *public, phone: *phone, proof: core::mem::take(proof), power, last: true }
            }
            Stage::Secret { public, phone, proof, power, last: true } => {
                let agreed = Agreed::new(&self.salt, *phone, public, &power.step()?);
                let Ok(ours) = agreed.prove(proof) else {
                    self.stage = Stage::Over;
                    return Some(Err(WrongCode));
                };
                self.stage = Stage::Agreed(agreed);
                return Some(Ok(tlv::encode(&[(tlv::STATE, &[4]), (tlv::PROOF, &ours)])));
            }
            _ => return None,
        };
        self.stage = next;
        None
    }

    /// The number of the phone and its proof. The answer comes from [`Setup::step`].
    pub fn proof(&mut self, request: &Tlv) -> Result<(), Rejected> {
        let Stage::Offered { verifier, public } = &self.stage else { return Err(Rejected) };
        let phone = srp::number(request.get(tlv::PUBLIC_KEY)?)?;
        let proof = request.get(tlv::PROOF)?.to_vec();
        let power = Power::new(*verifier, &srp::scramble(&phone, public));
        self.stage = Stage::Secret { public: *public, phone, proof, power, last: false };
        Ok(())
    }

    /// The names and keys of both sides. The phone that did this is the owner.
    pub fn finish(&mut self, request: &Tlv, identity: &Identity, device: &mut impl Device) -> Result<Vec<u8>, Error> {
        let Stage::Agreed(agreed) = core::mem::replace(&mut self.stage, Stage::Over) else {
            return Err(Error::Unknown);
        };
        let sealed = |r: &Tlv| -> Result<Pairing, Rejected> {
            let key = derive(&agreed.key, "Pair-Setup-Encrypt-Salt", "Pair-Setup-Encrypt-Info");
            let inner = Tlv::parse(&open(&key, b"PS-Msg05", r.get(tlv::ENCRYPTED)?)?)?;
            let phone = pairing(&inner, true)?;
            let x = derive(&agreed.key, "Pair-Setup-Controller-Sign-Salt", "Pair-Setup-Controller-Sign-Info");
            verify(&phone.key, &[&x, phone.id.as_bytes(), &phone.key], &inner.array(tlv::SIGNATURE)?)?;
            Ok(phone)
        };
        let phone = sealed(request).map_err(|_| Error::Authentication)?;
        if !device.save(vec![phone]) {
            return Err(Error::Unknown);
        }
        let x = derive(&agreed.key, "Pair-Setup-Accessory-Sign-Salt", "Pair-Setup-Accessory-Sign-Info");
        let (id, public) = (identity.id.as_bytes(), identity.public());
        let signature = identity.sign(&[&x, id, &public]);
        let inner = [(tlv::IDENTIFIER, id), (tlv::PUBLIC_KEY, &public), (tlv::SIGNATURE, &signature)];
        let key = derive(&agreed.key, "Pair-Setup-Encrypt-Salt", "Pair-Setup-Encrypt-Info");
        let inner = seal(&key, b"PS-Msg06", tlv::encode(&inner));
        Ok(tlv::encode(&[(tlv::STATE, &[6]), (tlv::ENCRYPTED, &inner)]))
    }
}

fn identifier(r: &Tlv) -> Result<String, Rejected> {
    let id = core::str::from_utf8(r.get(tlv::IDENTIFIER)?).map_err(|_| Rejected)?;
    if id.is_empty() || id.len() > ID { Err(Rejected) } else { Ok(id.into()) }
}

fn pairing(r: &Tlv, admin: bool) -> Result<Pairing, Rejected> {
    Ok(Pairing { id: identifier(r)?, key: r.array(tlv::PUBLIC_KEY)?, admin })
}

/// Half of a connection that will be encrypted.
pub struct Verify {
    phone: Key,
    ours: Key,
    shared: Key,
    key: Key,
}

impl Verify {
    /// Proves who we are, and returns the answer to the first message.
    pub fn start(request: &Tlv, identity: &Identity, secret: &Key) -> Result<(Self, Vec<u8>), Rejected> {
        let phone = request.array(tlv::PUBLIC_KEY)?;
        let (ours, shared) = (public_key(secret), dh(secret, &phone)?);
        let id = identity.id.as_bytes();
        let signature = identity.sign(&[&ours, id, &phone]);
        let key = derive(&shared, "Pair-Verify-Encrypt-Salt", "Pair-Verify-Encrypt-Info");
        let inner = tlv::encode(&[(tlv::IDENTIFIER, id), (tlv::SIGNATURE, &signature)]);
        let inner = seal(&key, b"PV-Msg02", inner);
        let answer = tlv::encode(&[(tlv::STATE, &[2]), (tlv::PUBLIC_KEY, &ours), (tlv::ENCRYPTED, &inner)]);
        Ok((Self { phone, ours, shared, key }, answer))
    }

    /// Checks who the phone is. Returns its name and the secret for the connection.
    pub fn finish(self, request: &Tlv, known: &[Pairing]) -> Result<(String, Key), Rejected> {
        let inner = Tlv::parse(&open(&self.key, b"PV-Msg03", request.get(tlv::ENCRYPTED)?)?)?;
        let id = identifier(&inner)?;
        let phone = known.iter().find(|p| p.id == id).ok_or(Rejected)?;
        verify(&phone.key, &[&self.phone, id.as_bytes(), &self.ours], &inner.array(tlv::SIGNATURE)?)?;
        Ok((id, self.shared))
    }
}

/// `POST /pairings`: the owner lets others in, or out. `who` is the phone that asks.
pub fn manage(request: &Tlv, who: &str, device: &mut impl Device) -> Result<Vec<u8>, Error> {
    let mut all = device.pairings().to_vec();
    if !all.iter().any(|p| p.id == who && p.admin) {
        return Err(Error::Authentication);
    }
    let bad = |_| Error::Unknown;
    if request.byte(tlv::STATE) != Ok(1) {
        return Err(Error::Unknown);
    }
    match request.byte(tlv::METHOD).map_err(bad)? {
        3 => {
            let admin = request.byte(tlv::PERMISSIONS).map_err(bad)? & 1 != 0;
            let new = pairing(request, admin).map_err(bad)?;
            let full = all.len() == PAIRINGS;
            match all.iter_mut().find(|p| p.id == new.id) {
                // Nobody may take over the name of somebody else.
                Some(old) if old.key != new.key => return Err(Error::Unknown),
                Some(old) => old.admin = admin,
                None if full => return Err(Error::MaxPeers),
                None => all.push(new),
            }
        }
        4 => {
            let id = identifier(request).map_err(bad)?;
            all.retain(|p| p.id != id);
        }
        5 => {
            let mut items: Vec<(u8, &[u8])> = vec![(tlv::STATE, &[2])];
            for (i, p) in all.iter().enumerate() {
                if i > 0 {
                    items.push((tlv::SEPARATOR, &[]));
                }
                let admin: &[u8] = if p.admin { &[1] } else { &[0] };
                items.extend([
                    (tlv::IDENTIFIER, p.id.as_bytes()),
                    (tlv::PUBLIC_KEY, &p.key[..]),
                    (tlv::PERMISSIONS, admin),
                ]);
            }
            return Ok(tlv::encode(&items));
        }
        _ => return Err(Error::Unknown),
    }
    // Without an owner nobody could let anybody in, so the device is free again.
    if !all.iter().any(|p| p.admin) {
        all.clear();
    }
    if all != device.pairings() && !device.save(all) {
        return Err(Error::Unknown);
    }
    Ok(tlv::encode(&[(tlv::STATE, &[2])]))
}
