//! `cargo run --release -p watra-hap --example apple-home -- <code> <file> [name] [pulse in ms]`
//!
//! A switch for Apple Home on this Mac, to try the pairing with a real iPhone and without a board.
//! Choose a code like `482-19-375`. The file keeps the keys, so that the phone still knows the switch
//! after a restart. It switches nothing but a line in the terminal.
//!
//! Unlike the simulator it listens in the whole local network, or the phone would not find it.

use std::{
    fs::File,
    io::{ErrorKind, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use watra_hap::{Device, Pairing, SERVICE, Server};
use watra_proto::{
    codec::{Reader, Writer},
    crypto::{Key, Rejected},
};

const PORT: u16 = 8481;

fn random() -> Key {
    let mut key = [0; 32];
    File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut key)).expect("the system has a random source");
    key
}

struct Lamp {
    file: PathBuf,
    secret: Key,
    pairings: Vec<Pairing>,
    name: String,
    on: bool,
    pulse: Option<Duration>,
    off_at: Option<Instant>,
}

impl Lamp {
    fn load(file: PathBuf, name: String, pulse: Option<Duration>) -> Self {
        let mut lamp = Self { file, secret: random(), pairings: Vec::new(), name, on: false, pulse, off_at: None };
        match std::fs::read(&lamp.file) {
            Ok(data) => lamp.decode(&data).expect("the file has settings of this program"),
            Err(_) => assert!(lamp.write(), "the file can be written"),
        }
        lamp
    }

    fn decode(&mut self, data: &[u8]) -> Result<(), Rejected> {
        let mut r = Reader(data);
        self.secret = r.array()?;
        while !r.0.is_empty() {
            self.pairings.push(Pairing { id: r.str()?.into(), key: r.array()?, admin: r.u8()? != 0 });
        }
        Ok(())
    }

    fn write(&self) -> bool {
        let mut buf = [0; 4096];
        let mut w = Writer::new(&mut buf);
        w.raw(&self.secret);
        for p in &self.pairings {
            w.bytes(p.id.as_bytes()).raw(&p.key).u8(p.admin as u8);
        }
        let Ok(len) = w.finish() else { return false };
        // Only for the owner: whoever has the keys can switch.
        let file = File::options().write(true).create(true).truncate(true).mode(0o600).open(&self.file);
        file.and_then(|mut f| f.write_all(&buf[..len])).is_ok()
    }

    fn set(&mut self, on: bool) {
        if self.on != on {
            self.on = on;
            println!("{}: {}", self.name, if on { "WŁĄCZONY" } else { "wyłączony" });
        }
    }

    fn poll(&mut self) {
        if self.off_at.take_if(|at| Instant::now() >= *at).is_some() {
            self.set(false);
        }
    }
}

impl Device for Lamp {
    fn random(&mut self) -> Key {
        random()
    }
    fn name(&self) -> String {
        self.name.clone()
    }
    fn model(&self) -> &str {
        "Symulator"
    }
    fn firmware(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }
    fn is_on(&mut self) -> bool {
        self.on
    }
    fn switch(&mut self, on: bool) -> bool {
        match self.pulse {
            None => self.set(on),
            // The device ends the pulse itself, and nothing makes it shorter or longer.
            Some(pulse) if on && self.off_at.is_none() => {
                self.off_at = Some(Instant::now() + pulse);
                self.set(true);
            }
            Some(_) => (),
        }
        true
    }
    fn identify(&mut self) {
        println!("* mignięcie *");
    }
    fn pairings(&self) -> &[Pairing] {
        &self.pairings
    }
    fn save(&mut self, pairings: Vec<Pairing>) -> bool {
        let old = std::mem::replace(&mut self.pairings, pairings);
        let saved = self.write();
        if !saved {
            self.pairings = old;
        }
        println!("Sparowanych urządzeń Apple: {}", self.pairings.len());
        saved
    }
}

/// The system answers the questions of the phones as long as this process runs.
struct Announcement(Child);

impl Announcement {
    fn new(name: &str, text: &[String]) -> Self {
        let port = PORT.to_string();
        let mut dns = Command::new("dns-sd");
        dns.args(["-R", name, SERVICE, "local", &port]).args(text).stdout(Stdio::null());
        Self(dns.spawn().expect("dns-sd is a part of macOS"))
    }
}

impl Drop for Announcement {
    fn drop(&mut self) {
        let _ = self.0.kill().and_then(|()| self.0.wait());
    }
}

/// Sends and receives what is there. Returns false when the connection is over.
fn exchange(server: &mut Server, id: u32, stream: &mut TcpStream) -> bool {
    let mut buf = [0; 2048];
    match stream.read(&mut buf) {
        Ok(0) => return false,
        Ok(n) => server.receive(id, &buf[..n]),
        Err(e) if e.kind() == ErrorKind::WouldBlock => (),
        Err(_) => return false,
    }
    // A few kilobytes always fit into the buffer of the system.
    server.output(id).is_some_and(|out| stream.write_all(&out).is_ok())
}

fn main() -> std::io::Result<()> {
    const USAGE: &str = "usage: apple-home <code> <file> [name] [pulse in ms]";
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (code, file) = (args.first().expect(USAGE), args.get(1).expect(USAGE));
    let name = args.get(2).map_or("Watra", |n| n);
    let pulse = args.get(3).map(|ms| Duration::from_millis(ms.parse().expect(USAGE)));
    let mut lamp = Lamp::load(file.into(), name.into(), pulse);
    let mut server = Server::new(code, &lamp.secret).expect("a code like 482-19-375, and not too simple");

    let listener = TcpListener::bind(("0.0.0.0", PORT))?;
    listener.set_nonblocking(true)?;
    let mut text = server.text(&lamp);
    let mut announcement = Announcement::new(name, &text);
    println!("Kod: {code}  QR: {}", server.link());
    println!("iPhone: Dom → + → Dodaj akcesorium → Więcej opcji → {name}");

    let start = Instant::now();
    let (mut streams, mut last): (Vec<(u32, TcpStream)>, u32) = (Vec::new(), 0);
    loop {
        let now = start.elapsed().as_millis() as u64;
        while let Ok((stream, _)) = listener.accept() {
            last += 1;
            if server.open(last, now) && stream.set_nonblocking(true).is_ok() {
                streams.push((last, stream));
            }
        }
        lamp.poll();
        server.poll(now, &mut lamp);
        streams.retain_mut(|(id, stream)| {
            let open = exchange(&mut server, *id, stream);
            if !open {
                server.close(*id);
            }
            open
        });
        // The phones see there whether the switch is still free.
        let new = server.text(&lamp);
        if new != text {
            drop(announcement);
            text = new;
            announcement = Announcement::new(name, &text);
        }
        thread::sleep(Duration::from_millis(1));
    }
}
