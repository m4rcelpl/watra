//! `watra-sim <socket> [name]`: USB is a Unix socket, Wi-Fi is UDP on this computer.
//!
//! Wi-Fi works after a network is set in the front end, like on a real device. The web panel
//! is at `http://127.0.0.1:8480`, over the TCP of this computer.

use std::{
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream, UdpSocket},
    os::unix::net::{UnixListener, UnixStream},
    sync::mpsc::{Sender, channel},
    thread,
    time::Duration,
};
use watra_panel::http::{Content, Request, Response, parse};
use watra_proto::{Link, MAX_PACKET, UDP_PORT, cobs};
use watra_sim::Sim;

const PANEL_PORT: u16 = 8480;

/// A packet from a browser, and where the answer goes.
type FromWeb = (Vec<u8>, Sender<Option<Vec<u8>>>);

fn serve(mut stream: TcpStream, node: &Sender<FromWeb>) -> std::io::Result<()> {
    let mut input = Vec::new();
    loop {
        let Some(Request { content, len, keep }) = parse(&input) else {
            let mut buf = [0; 4096];
            match stream.read(&mut buf)? {
                0 => return Ok(()),
                n => input.extend(&buf[..n]),
            }
            continue;
        };
        let response = match content {
            Content::File(f) => Response::file(f),
            Content::Refused(status) => Response::refusal(status),
            Content::Packet(p) => {
                let (tx, rx) = channel();
                let _ = node.send((p.to_vec(), tx));
                Response::packet(rx.recv().ok().flatten())
            }
        };
        stream.write_all(response.head(keep).as_bytes())?;
        stream.write_all(&response.body)?;
        if !keep {
            return Ok(());
        }
        input.drain(..len);
    }
}

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: watra-sim <socket> [name]");
    let mut node = Sim::node(&args.next().unwrap_or_default());
    let _ = std::fs::remove_file(&path);
    let usb = UnixListener::bind(&path)?;
    usb.set_nonblocking(true)?;
    let udp = UdpSocket::bind(("127.0.0.1", UDP_PORT))?;
    udp.set_nonblocking(true)?;
    let web = TcpListener::bind(("127.0.0.1", PANEL_PORT))?;
    let (web_tx, web_rx) = channel::<FromWeb>();
    thread::spawn(move || {
        for stream in web.incoming().flatten() {
            let tx = web_tx.clone();
            thread::spawn(move || serve(stream, &tx));
        }
    });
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
        while let Ok((mut packet, answer)) = web_rx.try_recv() {
            let _ = answer.send(if online { node.receive_web(&mut packet) } else { None });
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
