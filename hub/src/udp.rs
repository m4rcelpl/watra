//! Wi-Fi: datagrams on the local network.

use crate::core::{Hub, Path};
use std::{io, net::UdpSocket, sync::Arc, thread, time::Duration};
use watra_proto::MAX_PACKET;

pub fn start(hub: &Arc<Hub>) -> io::Result<()> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.set_broadcast(true)?;
    hub.set_udp(socket.try_clone()?);
    let hub = hub.clone();
    thread::spawn(move || {
        let mut buf = [0; MAX_PACKET + 1];
        loop {
            match socket.recv_from(&mut buf) {
                Ok((n, from)) if n <= MAX_PACKET => hub.receive(Path::Udp(from), &mut buf[..n]),
                Ok(_) => (),
                // For example "port unreachable" from a device that is restarting.
                Err(_) => thread::sleep(Duration::from_millis(100)),
            }
        }
    });
    Ok(())
}
