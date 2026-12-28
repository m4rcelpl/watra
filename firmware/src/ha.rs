//! The station alone accepts Home Assistant. The setup AP and tunnel never see these records.
use crate::Esp;
use alloc::vec::Vec;
use watra_node::{
    Node,
    ha::{Client, Server, record},
};

#[derive(Default)]
pub struct HomeAssistant {
    server: Server,
    clients: Vec<(u32, u64, Client)>,
}
impl HomeAssistant {
    pub fn poll(&mut self, node: &mut Node<Esp>, now: u64) {
        if self.server.changed(node) {
            self.clients.clear();
            let stack = node.platform.wifi.home_stack();
            stack.set_ha(false);
            stack.set_ha(self.server.enabled());
        }
        if !self.server.enabled() {
            return;
        }
        let tcp = &mut node.platform.wifi.home_stack().ha;
        self.clients.retain(|(id, _, _)| tcp.connection(*id).is_some());
        for c in tcp.connections() {
            if c.is_open() && !self.clients.iter().any(|v| v.0 == c.id()) {
                self.clients.push((c.id(), now, Client::default()));
            }
        }
        for (id, last, client) in &mut self.clients {
            let Some(c) = node.platform.wifi.home_stack().ha.connection(*id) else { continue };
            if client.closed {
                continue;
            }
            if c.peer_done() || now.saturating_sub(*last) > 30000 {
                c.close();
                client.closed = true;
                continue;
            }
            if c.waiting() > 2048 {
                continue;
            }
            let input = match record(c.input()) {
                Ok(Some(body)) => {
                    let data = body.to_vec();
                    c.consume(3 + data.len());
                    *last = now;
                    Some(data)
                }
                Ok(None) => None,
                Err(_) => {
                    // Manual setup probes with a cleartext hello. Advertise the required framing, never parse it.
                    if c.input().first() == Some(&0) {
                        c.send(&b"\x01\x00\x01\x01"[..]);
                    }
                    c.close();
                    client.closed = true;
                    continue;
                }
            };
            let answer = self.server.poll(node, client, input);
            if let Some(c) = node.platform.wifi.home_stack().ha.connection(*id) {
                match answer {
                    Ok(data) => c.send(data),
                    Err(_) => client.closed = true,
                }
                if client.closed {
                    c.close();
                }
            }
        }
    }
}
