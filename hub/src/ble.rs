//! Bluetooth, through a small helper program.
//!
//! macOS gives Bluetooth only to applications that the user allowed, so the helper is an
//! application of its own (hub/bridge/macos). It carries pieces of packets that are already
//! encrypted and knows nothing about them.
//!
//! Frames on the socket, both ways: `[length u16][type u8][peer 16][data]`.

use crate::core::{BleCommand, BleId, Hub, Path};
use std::{
    collections::HashMap,
    fs,
    io::{self, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path as FsPath, PathBuf},
    process::Command,
    sync::{Arc, mpsc::channel},
    thread,
    time::Duration,
};
use watra_proto::frag::{Joiner, split};

mod up {
    pub const STATE: u8 = 1;
    pub const FOUND: u8 = 2;
    /// `[largest write u16]`
    pub const READY: u8 = 3;
    pub const DATA: u8 = 4;
    pub const GONE: u8 = 5;
}
mod down {
    pub const CONNECT: u8 = 1;
    pub const DATA: u8 = 2;
    pub const DISCONNECT: u8 = 3;
}

pub fn run(hub: Arc<Hub>, socket: PathBuf, app: PathBuf) -> io::Result<()> {
    if !app.exists() {
        hub.set_ble(None, "not_built");
        return Ok(());
    }
    let _ = fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    let started = Command::new("/usr/bin/open")
        .arg("-g")
        .arg("-n")
        .arg(&app)
        .arg("--args")
        .arg(fs::canonicalize(&socket)?)
        .status()?;
    if !started.success() {
        hub.set_ble(None, "failed");
        return Ok(());
    }
    hub.set_ble(None, "starting");
    // The directory of the socket is private, so whoever connects is this user.
    let (stream, _) = listener.accept()?;
    let result = serve(&hub, stream);
    hub.set_ble(None, "stopped");
    let _ = fs::remove_file(FsPath::new(&socket));
    result
}

fn frame(kind: u8, peer: &BleId, data: &[u8]) -> Vec<u8> {
    let mut f = ((17 + data.len()) as u16).to_le_bytes().to_vec();
    f.push(kind);
    f.extend(peer);
    f.extend(data);
    f
}

fn serve(hub: &Hub, mut stream: UnixStream) -> io::Result<()> {
    let (tx, rx) = channel();
    hub.set_ble(Some(tx), "starting");
    let sizes: Arc<std::sync::Mutex<HashMap<BleId, usize>>> = Arc::default();

    let (mut out, writer_sizes) = (stream.try_clone()?, sizes.clone());
    thread::spawn(move || {
        while let Ok(command) = rx.recv() {
            let bytes = match command {
                BleCommand::Connect(id) => frame(down::CONNECT, &id, &[]),
                BleCommand::Disconnect(id) => frame(down::DISCONNECT, &id, &[]),
                BleCommand::Send(id, packet) => {
                    let size = writer_sizes.lock().unwrap_or_else(|e| e.into_inner()).get(&id).copied().unwrap_or(20);
                    let mut all = Vec::new();
                    split(&packet, size, |head, data| all.extend(frame(down::DATA, &id, &[&[head], data].concat())));
                    all
                }
            };
            if out.write_all(&bytes).is_err() {
                break;
            }
        }
    });

    let mut joiners: HashMap<BleId, Joiner> = HashMap::new();
    loop {
        let mut len = [0; 2];
        stream.read_exact(&mut len)?;
        let mut body = vec![0; u16::from_le_bytes(len) as usize];
        stream.read_exact(&mut body)?;
        let Some((&[kind, ref peer @ ..], data)) = body.split_first_chunk::<17>() else { continue };
        let peer: BleId = *peer;
        match kind {
            up::STATE => hub.set_ble_state(match data.first() {
                Some(1) => "on",
                Some(2) => "unauthorized",
                Some(3) => "off",
                Some(4) => "unsupported",
                _ => "starting",
            }),
            up::FOUND => hub.ble_found(peer, &String::from_utf8_lossy(data)),
            up::READY => {
                let size = data.first_chunk().map_or(20, |b| u16::from_le_bytes(*b) as usize);
                // The device offers an MTU of 247, which leaves 244 bytes for one write.
                sizes.lock().unwrap_or_else(|e| e.into_inner()).insert(peer, size.clamp(20, 244));
                joiners.insert(peer, Joiner::default());
                hub.ble_ready(peer);
            }
            up::DATA => {
                if let Some(packet) = joiners.entry(peer).or_default().feed(data) {
                    hub.receive(Path::Ble(peer), packet);
                }
            }
            up::GONE => {
                joiners.remove(&peer);
                hub.ble_gone(peer);
            }
            _ => (),
        }
    }
}

/// Starts the helper again if it ends, for example after the user closed it.
pub fn keep_running(hub: Arc<Hub>, socket: PathBuf, app: PathBuf) {
    loop {
        if let Err(e) = run(hub.clone(), socket.clone(), app.clone())
            && e.kind() != io::ErrorKind::UnexpectedEof
        {
            eprintln!("[bluetooth] {e}");
        }
        thread::sleep(Duration::from_secs(10));
    }
}
