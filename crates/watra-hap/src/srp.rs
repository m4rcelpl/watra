//! SRP-6a, RFC 5054, the way Apple uses it: the phone proves that it knows the setup code, and nobody
//! who listens or answers in our place can try codes later.
//!
//! The arithmetic is from `crypto-bigint`. Four powers of numbers with 3072 bits take seconds on a
//! microcontroller, so they are computed bit by bit, and the main loop goes on in between.

use alloc::{boxed::Box, vec::Vec};
use crypto_bigint::{U3072, const_monty_params, modular::ConstMontyForm};
use watra_proto::crypto::{Rejected, ct_eq};

use crate::crypto::{Hash, sha512};

/// Bytes of a number.
pub const SIZE: usize = 384;
const USER: &[u8] = b"Pair-Setup";
const GENERATOR: u8 = 5;

/// Group 15 of RFC 3526, a prime.
const PRIME: &str = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DD\
     EF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED\
     EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF0598DA48361C55D39A69163FA8FD24CF5F\
     83655D23DCA3AD961C62F356208552BB9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3B\
     E39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF6955817183995497CEA956AE515D2261898FA0510\
     15728E5A8AAAC42DAD33170D04507A33A85521ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7\
     ABF5AE8CDB0933D71E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864D87602733EC86A64521F2B18177B200C\
     BBE117577A615D6C770988C0BAD946E208E24FA074E5AB3143DB5BFCE0FD108E4B82D120A93AD2CAFFFFFFFFFFFFFFFF";
const_monty_params!(Prime, U3072, PRIME, "The group of all computations here");
pub type Number = ConstMontyForm<Prime, { U3072::LIMBS }>;

fn small(n: u8) -> Number {
    Number::new(&U3072::from_u8(n))
}

pub fn bytes(n: &Number) -> [u8; SIZE] {
    let mut out = [0; SIZE];
    out.copy_from_slice(n.retrieve().to_be_bytes().as_ref());
    out
}

/// Refuses zero and everything that is not smaller than the prime. With such a number for its key a
/// phone would know the result without the code.
pub fn number(data: &[u8]) -> Result<Number, Rejected> {
    let mut full = [0; SIZE];
    let start = SIZE.checked_sub(data.len()).ok_or(Rejected)?;
    full[start..].copy_from_slice(data);
    // All of the same length, so this compares the numbers.
    if full == [0; SIZE] || full >= bytes_of_prime() {
        return Err(Rejected);
    }
    Ok(Number::new(&U3072::from_be_slice(&full)))
}

fn bytes_of_prime() -> [u8; SIZE] {
    let mut out = [0; SIZE];
    out.copy_from_slice(U3072::from_be_hex(PRIME).to_be_bytes().as_ref());
    out
}

/// A power that is computed one bit at a time. Every bit costs the same, whatever it is.
pub struct Power {
    factors: Box<[Number; 2]>,
    exponent: Vec<u8>,
    bit: usize,
    result: Number,
}

impl Power {
    pub fn new(base: Number, exponent: &[u8]) -> Self {
        Self { factors: Box::new([Number::ONE, base]), exponent: exponent.to_vec(), bit: 0, result: Number::ONE }
    }

    /// Returns the result when it is ready.
    pub fn step(&mut self) -> Option<Number> {
        if let Some(byte) = self.exponent.get(self.bit / 8) {
            let bit = usize::from(byte >> (7 - self.bit % 8) & 1);
            self.result = self.result.square() * self.factors[bit];
            self.bit += 1;
        }
        (self.bit >= self.exponent.len() * 8).then_some(self.result)
    }
}

pub fn power_of_generator(exponent: &[u8]) -> Power {
    Power::new(small(GENERATOR), exponent)
}

/// The secret exponent that belongs to a code.
pub fn exponent(code: &str, salt: &[u8; 16]) -> Hash {
    sha512(&[salt, &sha512(&[USER, b":", code.as_bytes()])])
}

fn multiplier() -> Number {
    let mut g = [0; SIZE];
    g[SIZE - 1] = GENERATOR;
    let k = sha512(&[&bytes_of_prime(), &g]);
    Number::new(&U3072::from_be_slice(&[&[0; SIZE - 64][..], &k].concat()))
}

/// What we send, from `verifier` = g^x and `random` = g^b.
pub fn public(verifier: &Number, random: &Number) -> Number {
    multiplier() * verifier + random
}

/// Mixes both public numbers, so that nobody can choose one after seeing the other.
pub fn scramble(phone: &Number, device: &Number) -> Hash {
    sha512(&[&bytes(phone), &bytes(device)])
}

/// What both sides know now, and nobody else.
pub struct Agreed {
    pub key: Hash,
    phone: Number,
    /// The proof that the phone has to send.
    pub expected: Hash,
}

impl Agreed {
    pub fn new(salt: &[u8; 16], phone: Number, device: &Number, secret: &Number) -> Self {
        let key = sha512(&[&bytes(secret)]);
        let mut group = sha512(&[&bytes_of_prime()]);
        for (a, b) in group.iter_mut().zip(sha512(&[&[GENERATOR]])) {
            *a ^= b;
        }
        let expected = sha512(&[&group, &sha512(&[USER]), salt, &bytes(&phone), &bytes(device), &key]);
        Self { key, phone, expected }
    }

    /// Checks the proof of the phone and returns ours.
    pub fn prove(&self, proof: &[u8]) -> Result<Hash, Rejected> {
        if !ct_eq(proof, &self.expected) {
            return Err(Rejected);
        }
        Ok(sha512(&[&bytes(&self.phone), &self.expected, &self.key]))
    }
}
