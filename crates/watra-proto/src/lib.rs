//! Watra wire protocol, shared by the firmware and the hub.
//!
//! Layers, bottom up:
//! - [`cobs`] and [`frag`] turn a byte stream (USB) or small writes (BLE) into packets,
//! - [`packet`] is the outer packet: pairing, handshake, sealed data,
//! - [`login`] turns a password into a key for a new phone,
//! - [`noise`] is the `Noise_KK_25519_ChaChaPoly_SHA256` handshake,
//! - [`session`] seals and opens packets after the handshake, with replay protection,
//! - [`msg`] is the plaintext inside a sealed packet.
#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

pub mod cobs;
pub mod codec;
pub mod crypto;
pub mod frag;
pub mod login;
pub mod msg;
pub mod noise;
pub mod packet;
pub mod session;

/// Largest outer packet on any link. Fits one unfragmented UDP datagram.
pub const MAX_PACKET: usize = 1200;
/// Largest plaintext message.
pub const MAX_PLAIN: usize = MAX_PACKET - session::OVERHEAD;
/// Binds the handshake of a phone that talks to the device without a hub.
pub const PHONE_PROLOGUE: [u8; 8] = *b"watra3/h";
/// UDP port the device listens on.
pub const UDP_PORT: u16 = 40404;

/// A physical path between the hub and a device, in order of preference.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Link {
    Usb = 0,
    Wifi = 1,
    Ble = 2,
}

impl Link {
    pub const ALL: [Link; 3] = [Link::Usb, Link::Wifi, Link::Ble];

    pub fn name(self) -> &'static str {
        match self {
            Link::Usb => "usb",
            Link::Wifi => "wifi",
            Link::Ble => "ble",
        }
    }

    /// The handshake is bound to the link, so a recorded one cannot be replayed on another.
    pub fn prologue(self) -> [u8; 8] {
        *match self {
            Link::Usb => b"watra1/u",
            Link::Wifi => b"watra1/w",
            Link::Ble => b"watra1/b",
        }
    }
}
