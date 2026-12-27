//! The device as the center of a small network of its own, for the first setup.
//!
//! It gives out addresses (DHCP, RFC 2131) and says that every name in the world is here. That is
//! how a phone finds the page by itself: it asks for a known address to see whether there is
//! internet, gets something else, and offers to open it.

use alloc::vec::Vec;

use crate::dhcp::{ACK, COOKIE, DISCOVER, NAK, OFFER, OPTIONS, REQUEST};
use crate::dns;
use crate::wire::{be16, udp};
use crate::{Endpoint, Ip, Mac, Transmit};

pub const IP: Ip = [192, 168, 4, 1];
const MASK: Ip = [255, 255, 255, 0];
/// Short, because this network does not live long.
const LEASE_S: u32 = 600;
const CLIENTS: usize = 100;

#[derive(Default)]
pub struct Host {
    /// The place in this list is the address.
    clients: Vec<Mac>,
}

impl Host {
    fn address(&mut self, mac: Mac) -> Option<Ip> {
        let at = self.clients.iter().position(|c| *c == mac).or_else(|| {
            (self.clients.len() < CLIENTS).then(|| {
                self.clients.push(mac);
                self.clients.len() - 1
            })
        })?;
        Some([IP[0], IP[1], IP[2], 2 + at as u8])
    }

    pub fn dhcp(&mut self, us: Mac, m: &[u8], tx: &mut impl Transmit) -> Option<()> {
        let (head, mut rest) = m.split_first_chunk::<OPTIONS>()?;
        if head[..3] != [1, 1, 6] || head[236..] != COOKIE {
            return None;
        }
        let mac: Mac = head[28..34].try_into().ok()?;
        let current: Ip = head[12..16].try_into().ok()?;
        let (mut kind, mut wanted) = (0, current);
        while let [code, tail @ ..] = rest {
            match code {
                0 => {
                    rest = tail;
                    continue;
                }
                255 => break,
                _ => (),
            }
            let (len, tail) = tail.split_first()?;
            let (data, tail) = tail.split_at_checked(usize::from(*len))?;
            rest = tail;
            match (code, data) {
                (53, [k]) => kind = *k,
                (50, ip) => wanted = ip.try_into().ok()?,
                // Meant for another server.
                (54, server) if server != IP => return None,
                _ => (),
            }
        }
        let ip = self.address(mac)?;
        let answer = match kind {
            DISCOVER => OFFER,
            REQUEST if wanted == ip => ACK,
            REQUEST => NAK,
            _ => return None,
        };
        let mut out = [0u8; 300];
        out[..4].copy_from_slice(&[2, 1, 6, 0]);
        // The number of the exchange, the flags, and the address of the client.
        out[4..8].copy_from_slice(&head[4..8]);
        out[10..12].copy_from_slice(&head[10..12]);
        out[28..34].copy_from_slice(&mac);
        out[236..240].copy_from_slice(&COOKIE);
        let mut options = [&[53, 1, answer, 54, 4][..], &IP].concat();
        if answer != NAK {
            out[16..20].copy_from_slice(&ip);
            for (code, data) in [(1, MASK), (3, IP), (6, IP), (51, LEASE_S.to_be_bytes())] {
                options.extend([code, 4]);
                options.extend(data);
            }
        }
        options.push(255);
        out[OPTIONS..OPTIONS + options.len()].copy_from_slice(&options);
        // To everybody: the client has no address yet, and some cannot hear their future one.
        let to = Endpoint { mac: [0xff; 6], ip: [255; 4], port: 68 };
        udp(us, IP, 67, to, &out, tx);
        Some(())
    }
}

/// Answers every question for an address with ours, and any other one with "there is nothing".
pub fn dns(question: &[u8]) -> Option<Vec<u8>> {
    // A single normal question.
    if question.len() < 12 || question.len() > 300 || question[2] & 0xf8 != 0 || be16(question, 4)? != 1 {
        return None;
    }
    let end = dns::name_end(question, 12)?;
    let address = (be16(question, end)?, be16(question, end + 2)?) == (dns::A, dns::IN);
    let mut out = question.get(..end + 4)?.to_vec();
    out[2..4].copy_from_slice(&[0x84 | question[2] & 1, 0]);
    out[6..12].copy_from_slice(&[0, address as u8, 0, 0, 0, 0]);
    if address {
        // The same name, and forget it soon: at home it means something else.
        out.extend([0xc0, 12, 0, dns::A as u8, 0, dns::IN as u8, 0, 0, 0, 1, 0, 4]);
        out.extend(IP);
    }
    Some(out)
}
