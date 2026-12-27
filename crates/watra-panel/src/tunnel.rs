//! The same panel, for people who come from the internet through Cloudflare Tunnel.

use alloc::vec::Vec;
use watra_net::{Stack, Transmit};
use watra_proto::crypto::Key;
use watra_tunnel::{Carrier, Client, Credentials, Wire};

use crate::http::{Content, Response, route};

/// A browser that once came with HTTPS must not be led to a copy of the page without it.
const ONLY_HTTPS: (&str, &str) = ("Strict-Transport-Security", "max-age=31536000");

/// Keeps the tunnel working and answers what it can. Returns the sealed packets for the device,
/// each with the number that [`answer`] needs.
pub fn poll(
    client: &mut Client,
    now: u64,
    credentials: Credentials,
    random: &mut dyn FnMut() -> Key,
    carrier: &mut impl Carrier,
) -> Vec<(u32, Vec<u8>)> {
    let mut packets = Vec::new();
    for r in client.poll(now, credentials, random, carrier) {
        let response = match route(&r.method, &r.path, &r.known, &r.body) {
            Content::Packet(_) if r.cut => Response::refusal("413 Content Too Large"),
            Content::Packet(_) => {
                packets.push((r.stream, r.body));
                continue;
            }
            Content::File(f, keep) => Response::file(f, keep),
            Content::Known(f, keep) => Response::known(f, keep),
            // Only on the network of the device.
            Content::Elsewhere => Response::refusal("404 Not Found"),
            Content::Refused(status) => Response::refusal(status),
        };
        respond(client, r.stream, response);
    }
    packets
}

/// None means that the device refused the packet.
pub fn answer(client: &mut Client, stream: u32, answer: Option<Vec<u8>>) {
    respond(client, stream, Response::packet(answer));
}

fn respond(client: &mut Client, stream: u32, r: Response) {
    let headers: Vec<_> = r.headers().chain([ONLY_HTTPS]).collect();
    // Only the number of the status, HTTP/2 has no text for it.
    client.respond(stream, r.status.get(..3).unwrap_or("500"), &headers, r.body);
}

/// The connection of the device itself, over its own TCP.
pub struct Line<'a, T> {
    pub stack: &'a mut Stack,
    pub now: u64,
    pub tx: T,
}

impl<T: Transmit> Carrier for Line<'_, T> {
    fn open(&mut self, host: &str, port: u16, random: Key) {
        self.stack.dial.start(self.now, host, port, [random[0], random[1], random[2], random[3]]);
    }

    fn wire(&mut self) -> Wire {
        if self.stack.dial.is_looking() {
            return Wire::Opening;
        }
        match self.stack.dial.connection(&mut self.stack.tcp) {
            Some(c) if c.is_open() && (!c.peer_done() || !c.input().is_empty()) => Wire::Open,
            Some(c) if !c.is_open() => Wire::Opening,
            _ => Wire::Closed,
        }
    }

    fn read(&mut self) -> Vec<u8> {
        let Some(c) = self.stack.dial.connection(&mut self.stack.tcp) else { return Vec::new() };
        let data = c.input().to_vec();
        c.consume(data.len());
        data
    }

    fn waiting(&mut self) -> usize {
        self.stack.dial.connection(&mut self.stack.tcp).map_or(0, |c| c.waiting())
    }

    fn write(&mut self, data: Vec<u8>) {
        if let Some(c) = self.stack.dial.connection(&mut self.stack.tcp) {
            c.send(data);
        }
    }

    fn close(&mut self) {
        self.stack.dial.stop(&mut self.stack.tcp, &mut self.tx);
    }
}
