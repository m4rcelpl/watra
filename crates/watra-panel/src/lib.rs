//! The web panel that a device serves by itself.
//!
//! Over HTTP goes only the page, which is no secret, and sealed packets, which HTTP cannot
//! read. There are no cookies, and the PIN never leaves the browser. A foreign page in the same browser may not
//! send packets, or it could use up the tries for the PIN. What a packet may do is decided by `watra-node`.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod apple;
pub mod http;
pub mod tunnel;

use alloc::vec::Vec;
use http::{Content, Request, Response};
use watra_net::tcp::{Connection, Tcp, WINDOW};

pub const PORT: u16 = 80;

/// A sealed packet from a browser.
pub struct Packet {
    pub data: Vec<u8>,
    connection: u32,
    keep: bool,
    more: bool,
}

impl Packet {
    /// None means that the device refused the packet.
    pub fn answer(&self, tcp: &mut Tcp, answer: Option<Vec<u8>>) {
        if let Some(c) = tcp.connection(self.connection) {
            // The final sealed report acknowledges the entire contiguous prefix.
            if !self.more {
                send(c, Response::packet(answer), self.keep);
            } else if answer.is_none() {
                c.close();
            }
        }
    }
}

fn send(c: &mut Connection, r: Response, keep: bool) {
    c.send(r.head(keep).into_bytes());
    c.send(r.body);
    if !keep {
        c.close();
    }
}

#[derive(Default)]
pub struct Panel {
    batches: Vec<(u32, http::Batch)>,
}

impl Panel {
    /// Answers what it can and returns the packets for the device, which must answer each of them
    /// before the next call. `portal` means the network of the device itself. Call often.
    pub fn poll(&mut self, tcp: &mut Tcp, portal: bool) -> Vec<Packet> {
        let mut packets = Vec::new();
        self.batches.retain(|(id, _)| tcp.connection(*id).is_some());
        // One request at a time: the next one waits until the previous answer has arrived.
        for c in tcp.connections().filter(|c| c.is_idle() && !c.is_closing()) {
            let at = self.batches.iter().position(|(id, _)| *id == c.id());
            let request = match at {
                Some(i) => self.batches[i].1.read(c.input()),
                None => http::parse(c.input(), portal),
            };
            let Some(Request { content, len, keep, next }) = request else {
                if c.input().len() == WINDOW {
                    send(c, Response::refusal("413 Content Too Large"), false);
                } else if c.peer_done() {
                    // The rest of the request will never come.
                    c.close();
                }
                continue;
            };
            if let Some(i) = at {
                self.batches.swap_remove(i);
            }
            if let Some(batch) = next {
                self.batches.push((c.id(), batch));
            }
            match content {
                Content::File(f, k) => send(c, Response::file(f, k), keep),
                Content::Known(f, k) => send(c, Response::known(f, k), keep),
                Content::Elsewhere => send(c, Response::elsewhere(), keep),
                Content::Refused(status) => send(c, Response::refusal(status), keep),
                Content::Packet(data) => {
                    packets.push(Packet { data: data.to_vec(), connection: c.id(), keep, more: next.is_some() });
                }
            }
            c.consume(len);
        }
        packets
    }
}

#[cfg(test)]
mod tests;
