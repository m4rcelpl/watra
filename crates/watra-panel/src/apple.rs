//! Carries the connections of Apple Home between the network and [`watra_hap`].

use alloc::{string::String, vec::Vec};
use watra_hap::{PORT, SERVICE, Server};
use watra_net::{Service, tcp::Tcp};

/// Whoever does not read the answers is not heard any more, and later thrown out.
const UNREAD: usize = 4096;

/// What the device tells the network, from its name there and the text.
pub fn service((name, text): (String, Vec<String>)) -> Service {
    Service { kind: SERVICE, name, port: PORT, text }
}

/// Moves what has arrived, and what has to go out. Never waits. Call often.
pub fn poll(tcp: &mut Tcp, server: &mut Server, now: u64) {
    server.retain(|id| tcp.connection(id).is_some());
    for c in tcp.connections().filter(|c| c.is_open() && !c.is_closing()) {
        let id = c.id();
        // Without room for it, the output below is none.
        if !server.knows(id) {
            server.open(id, now);
        }
        if c.waiting() < UNREAD {
            server.receive(id, c.input());
            c.consume(c.input().len());
        }
        match server.output(id) {
            Some(out) if !c.peer_done() && c.waiting() < 2 * UNREAD => c.send(out),
            _ => {
                server.close(id);
                c.close();
            }
        }
    }
}
