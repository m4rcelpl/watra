//! `watra-sim <socket> [name]`: USB is a Unix socket, Wi-Fi is UDP on this computer.
//!
//! Wi-Fi works after a network is set in the front end, like on a real device: "Symulowana" takes
//! only the password "symulacja". The web panel is at `http://127.0.0.1:8480`, over the TCP of this
//! computer, also for the first setup. The tunnel to Cloudflare is the real one.

use std::{
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket},
    os::unix::net::{UnixListener, UnixStream},
    sync::mpsc::{Receiver, Sender, TryRecvError, channel},
    thread,
    time::{Duration, Instant},
};
use watra_node::Place;
use watra_panel::http::{Content, Request, Response, parse};
use watra_proto::{Link, MAX_PACKET, UDP_PORT, cobs, crypto::Key};
use watra_sim::Sim;
use watra_tunnel::{Carrier, Client, Credentials, Wire};

const PANEL_PORT: u16 = 8480;
/// Longer than any request that a browser sends us.
const MAX_REQUEST: usize = 16 * 1024;

/// A packet from a browser, and where the answer goes.
type FromWeb = (Vec<u8>, Sender<Option<Vec<u8>>>);

fn serve(mut stream: TcpStream, node: &Sender<FromWeb>) -> std::io::Result<()> {
    let mut input = Vec::new();
    let mut batch: Option<watra_panel::http::Batch> = None;
    loop {
        let request = match batch {
            Some(b) => b.read(&input),
            None => parse(&input, false),
        };
        let Some(Request { content, len, keep, next }) = request else {
            if input.len() > MAX_REQUEST {
                return Ok(());
            }
            let mut buf = [0; 4096];
            match stream.read(&mut buf)? {
                0 => return Ok(()),
                n => input.extend(&buf[..n]),
            }
            continue;
        };
        let response = match content {
            Content::File(f, keep) => Response::file(f, keep),
            Content::Known(f, keep) => Response::known(f, keep),
            Content::Elsewhere => Response::elsewhere(),
            Content::Refused(status) => Response::refusal(status),
            Content::Packet(p) => {
                let (tx, rx) = channel();
                let _ = node.send((p.to_vec(), tx));
                let answer = rx.recv().ok().flatten();
                if next.is_some() {
                    if answer.is_none() {
                        return Ok(());
                    }
                    batch = next;
                    input.drain(..len);
                    continue;
                }
                batch = None;
                Response::packet(answer)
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

/// The way to Cloudflare, over the TCP of this computer.
#[derive(Default)]
struct Internet {
    /// Connecting takes a while, so another thread does it.
    opening: Option<Receiver<Option<TcpStream>>>,
    stream: Option<TcpStream>,
    /// Written, but the other side has no room for it yet.
    out: Vec<u8>,
}

impl Internet {
    fn flush(&mut self) {
        while let Some(s) = self.stream.as_mut().filter(|_| !self.out.is_empty()) {
            match s.write(&self.out) {
                Ok(n) if n > 0 => drop(self.out.drain(..n)),
                Err(e) if e.kind() == ErrorKind::WouldBlock => return,
                _ => self.stream = None,
            }
        }
    }
}

impl Carrier for Internet {
    fn open(&mut self, host: &str, port: u16, _: Key) {
        let (tx, rx) = channel();
        let host = host.to_string();
        thread::spawn(move || {
            let to = (host, port).to_socket_addrs().ok().and_then(|mut list| list.find(|a| a.is_ipv4()));
            let stream = to.and_then(|to| TcpStream::connect_timeout(&to, Duration::from_secs(5)).ok());
            let _ = tx.send(stream.filter(|s| s.set_nonblocking(true).is_ok()));
        });
        *self = Self { opening: Some(rx), ..Self::default() };
    }

    fn wire(&mut self) -> Wire {
        match self.opening.as_ref().map(|o| o.try_recv()) {
            Some(Err(TryRecvError::Empty)) => return Wire::Opening,
            Some(done) => (self.opening, self.stream) = (None, done.ok().flatten()),
            None => self.flush(),
        }
        if self.stream.is_some() { Wire::Open } else { Wire::Closed }
    }

    fn read(&mut self) -> Vec<u8> {
        let mut buf = vec![0; 4096];
        let n = match self.stream.as_mut().map(|s| s.read(&mut buf)) {
            Some(Ok(n)) if n > 0 => n,
            Some(Err(e)) if e.kind() == ErrorKind::WouldBlock => 0,
            _ => {
                self.stream = None;
                0
            }
        };
        buf.truncate(n);
        buf
    }

    fn waiting(&mut self) -> usize {
        self.out.len()
    }

    fn write(&mut self, data: Vec<u8>) {
        self.out.extend(data);
        self.flush();
    }

    fn close(&mut self) {
        *self = Self::default();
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
    let (mut tunnel, mut internet, start) = (Client::default(), Internet::default(), Instant::now());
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
                // The answer to a hello goes only to whoever sent it.
                for (_, packet) in node.platform.out.split_off(before) {
                    let _ = udp.send_to(&packet, from);
                }
            }
        }
        while let Ok((packet, answer)) = web_rx.try_recv() {
            // One address stands for both networks here, the one of the device and the one at home.
            let mut answers = [(Place::Setup, node.wants_setup_network()), (Place::Home, online)].into_iter();
            let found = answers.find_map(|(place, on)| on.then(|| node.receive_web(place, &mut packet.clone()))?);
            let _ = answer.send(found);
        }
        let (settings, changed) = &mut node.platform.tunnel;
        if std::mem::take(changed) || !online {
            tunnel.stop(&mut internet);
        }
        if let Some(t) = settings.clone().filter(|_| online && node.serves(Place::Internet)) {
            let credentials = Credentials { account: &t.account, secret: &t.secret, id: &t.id };
            let now = start.elapsed().as_millis() as u64;
            for (stream, mut packet) in
                watra_panel::tunnel::poll(&mut tunnel, now, credentials, &mut watra_sim::random, &mut internet)
            {
                let answer = node.receive_web(Place::Internet, &mut packet);
                watra_panel::tunnel::answer(&mut tunnel, stream, answer);
            }
        } else {
            tunnel.stop(&mut internet);
        }
        node.platform.net.tunnel = tunnel.state();
        node.platform.net.tunnel_detail = tunnel.failure.to_string();
        node.platform.sample();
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
        let restart = node.platform.rebooted.then_some(1);
        if let Some(seconds) = node.platform.asleep.or(restart) {
            println!("off for {seconds} s");
            (cable, hub) = (None, None);
            thread::sleep(Duration::from_secs(seconds.into()));
            node = node.platform.restart();
        }
        thread::sleep(Duration::from_millis(2));
    }
}
