//! Outer packets: what is visible on the wire before anything is decrypted.

use crate::codec::Reader;
use crate::crypto::{Key, Rejected};

/// Hub to device: `[session u32][noise message 1 with a u64 timestamp]`.
pub const HELLO: u8 = 1;
/// Device to hub: `[session u32][noise message 2]`.
pub const ANSWER: u8 = 2;
/// Both ways, see [`crate::session`].
pub const DATA: u8 = 3;

// A phone or a browser, without a hub. Every packet gets at most one answer.
/// `[session u32][device_id of the phone's key 4][noise message 1]`, answered with [`ANSWER`].
pub const PHONE_HELLO: u8 = 4;
/// `[number u32][point]`, see [`crate::login`]. The number only connects the two exchanges.
pub const LOGIN: u8 = 5;
/// `[number u32][point]`
pub const LOGIN_ANSWER: u8 = 6;
/// `[number u32][proof]`
pub const LOGIN_PROOF: u8 = 7;
/// `[number u32][proof]`
pub const LOGIN_DONE: u8 = 8;
/// `[seconds u32]`: wrong password, and no new try before this time.
pub const LOGIN_REFUSED: u8 = 9;
/// No arguments: a phone asks whom it talks to.
pub const ASK: u8 = 10;
/// `[device_id 4][new u8]`. A new device takes an empty password and waits for its setup.
pub const ABOUT: u8 = 11;

// Pairing. The device accepts and sends these on the USB cable only.
pub const PAIR_QUERY: u8 = 16;
/// `[public key 32][paired u8][new u8]`
pub const PAIR_INFO: u8 = 17;
/// `[hub public key 32]`. Ignored by a device that is already paired.
pub const PAIR_SET: u8 = 18;
/// `[RESET_MAGIC]`. Erases every setting.
pub const FACTORY_RESET: u8 = 19;
/// Device to hub: a line of text for the log.
pub const LOG: u8 = 20;

pub const RESET_MAGIC: &[u8] = b"watra-factory-reset";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PairInfo {
    pub public: Key,
    pub paired: bool,
    /// Nobody has set it up yet.
    pub new: bool,
}

impl PairInfo {
    pub fn encode(&self) -> [u8; 35] {
        let mut out = [0; 35];
        out[0] = PAIR_INFO;
        out[1..33].copy_from_slice(&self.public);
        out[33] = self.paired as u8;
        out[34] = self.new as u8;
        out
    }
    /// Parses the body after the type byte.
    pub fn decode(body: &[u8]) -> Result<Self, Rejected> {
        let mut r = Reader(body);
        // Older firmware ends after two of them.
        Ok(Self { public: r.array()?, paired: r.u8()? != 0, new: r.u8().unwrap_or(0) != 0 })
    }
}
