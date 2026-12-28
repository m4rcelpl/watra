//! Wi-Fi: datagrams on the local network.

use crate::core::{Hub, Path};
use std::{io, net::UdpSocket, thread, time::Duration};
use watra_proto::MAX_PACKET;

/// Tries again after a failure, because the cable and Bluetooth work without the network.
pub fn keep_running(hub: &Hub) {
    loop {
        if let Err(e) = run(hub) {
            eprintln!("[wifi] {e}");
        }
        thread::sleep(Duration::from_secs(10));
    }
}

/// Returns only when there is no socket.
fn run(hub: &Hub) -> io::Result<()> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.set_broadcast(true)?;
    hub.set_udp(socket.try_clone()?);
    let mut buf = [0; MAX_PACKET + 1];
    loop {
        match socket.recv_from(&mut buf) {
            Ok((n, from)) if n <= MAX_PACKET => hub.receive(Path::Udp(from), &mut buf[..n]),
            Ok(_) => (),
            // For example "port unreachable" from a device that is restarting.
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
}
