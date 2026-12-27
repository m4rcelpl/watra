//! Outer packets: what is visible on the wire before anything is decrypted.

use crate::codec::Reader;
use crate::crypto::{Key, Rejected};

/// Hub to device: `[session u32][noise message 1 with a u64 timestamp]`.
pub const HELLO: u8 = 1;
/// Device to hub: `[session u32][noise message 2]`.
pub const ANSWER: u8 = 2;
/// Both ways, see [`crate::session`].
pub const DATA: u8 = 3;

// Pairing. The device accepts and sends these on the USB cable only.
pub const PAIR_QUERY: u8 = 16;
/// `[public key 32][paired u8]`
pub const PAIR_INFO: u8 = 17;
/// `[hub public key 32]`. Ignored by a device that is already paired.
pub const PAIR_SET: u8 = 18;
/// `[RESET_MAGIC]`. Erases the keys, the Wi-Fi password and the name.
pub const FACTORY_RESET: u8 = 19;
/// Device to hub: a line of text for the log.
pub const LOG: u8 = 20;

pub const RESET_MAGIC: &[u8] = b"watra-factory-reset";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PairInfo {
    pub public: Key,
    pub paired: bool,
}

impl PairInfo {
    pub fn encode(&self) -> [u8; 34] {
        let mut out = [0; 34];
        out[0] = PAIR_INFO;
        out[1..33].copy_from_slice(&self.public);
        out[33] = self.paired as u8;
        out
    }
    /// Parses the body after the type byte.
    pub fn decode(body: &[u8]) -> Result<Self, Rejected> {
        let mut r = Reader(body);
        Ok(Self { public: r.array()?, paired: r.u8()? != 0 })
    }
}
