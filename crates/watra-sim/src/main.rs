//! `watra-sim <socket> [name]`: USB is a Unix socket, Wi-Fi is UDP on this computer.
//!
//! Wi-Fi works after a network is set in the front end, like on a real device.

use std::{
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, UdpSocket},
    os::unix::net::{UnixListener, UnixStream},
    thread,
    time::Duration,
};
use watra_proto::{Link, MAX_PACKET, UDP_PORT, cobs};
use watra_sim::Sim;

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: watra-sim <socket> [name]");
    let mut node = Sim::node(&args.next().unwrap_or_default());
    let _ = std::fs::remove_file(&path);
    let usb = UnixListener::bind(&path)?;
    usb.set_nonblocking(true)?;
    let udp = UdpSocket::bind(("127.0.0.1", UDP_PORT))?;
    udp.set_nonblocking(true)?;
    let mut cable: Option<UnixStream> = None;
    let mut hub: Option<SocketAddr> = None;
    let mut decoder = cobs::Decoder::default();
    loop {
        if let Ok((s, _)) = usb.accept() {
            s.set_nonblocking(true)?;
            cable = Some(s);
        }
        let mut buf = [0; 4096];
        if let Some(s) = &mut cable {
            match s.read(&mut buf) {
                Ok(0) => cable = None,
                Ok(n) => {
                    for b in &buf[..n] {
                        if let Some(p) = decoder.feed(*b) {
                            node.receive(Link::Usb, p);
                        }
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => (),
                Err(_) => cable = None,
            }
        }
        let online = node.platform.net.ip != [0; 4];
        while let Ok((n, from)) = udp.recv_from(&mut buf[..MAX_PACKET]) {
            let before = node.platform.out.len();
            if online && node.receive(Link::Wifi, &mut buf[..n]) {
                hub = Some(from);
            } else {
                node.platform.out.truncate(before);
            }
        }
        node.poll();
        for (link, packet) in std::mem::take(&mut node.platform.out) {
            match (link, &mut cable, hub) {
                (Link::Usb, Some(s), _) => {
                    let mut frame = Vec::new();
                    cobs::encode(&packet, |b| frame.push(b));
                    let _ = s.write_all(&frame);
                }
                (Link::Wifi, _, Some(to)) if online => {
                    let _ = udp.send_to(&packet, to);
                }
                _ => (),
            }
        }
        if node.platform.rebooted {
            return Ok(());
        }
        if let Some(seconds) = node.platform.asleep {
            println!("asleep for {seconds} s");
            (cable, hub) = (None, None);
            thread::sleep(Duration::from_secs(seconds.into()));
            node = Sim::start(node.platform.saved.expect("a device always has settings"));
        }
        thread::sleep(Duration::from_millis(2));
    }
}
