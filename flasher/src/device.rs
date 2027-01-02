use crate::{
    image,
    rom::{self, Stage},
};
use serialport::{SerialPortType, UsbPortInfo};
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::sync_channel,
    },
    thread,
    time::{Duration, Instant},
};
use watra_flash::{
    core::{self, Hub},
    flash,
    store::{Saved, Store, hex},
    update,
};
use watra_json::Json;
use watra_node::release::{KEY, Release};
use watra_proto::{
    MAX_PACKET, UDP_PORT, cobs,
    crypto::device_id,
    msg::{
        is_good_password,
        update::{HEAD, Refusal},
    },
};

#[derive(Clone, PartialEq, Eq)]
pub struct Port {
    pub name: String,
    pub info: UsbPortInfo,
}

pub fn ports() -> Result<Vec<Port>, String> {
    let mut found = Vec::new();
    for p in serialport::available_ports().map_err(|_| "scan")? {
        if let SerialPortType::UsbPort(info) = p.port_type
            && (info.vid, info.pid) == (0x303a, 0x1001)
            && !p.port_name.starts_with("/dev/tty.")
        {
            found.push(Port { name: p.port_name, info });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

pub enum Job {
    Usb { port: Box<Port>, board: &'static str, file: PathBuf, update: bool, fields: [String; 5] },
    Network { address: String, file: PathBuf },
}

fn release(bytes: &[u8], model: &str) -> Result<u32, String> {
    let (head, program) = bytes.split_first_chunk::<HEAD>().ok_or("file")?;
    let signed = Release::open(head, KEY, model, 0)
        .map_err(|e| if e == Refusal::OtherModel { "other_model" } else { "signature" })?;
    if program.is_empty()
        || program.len() > image::SLOT
        || Release::new(signed.number, program).map_err(|_| "file")? != signed
    {
        return Err("file".into());
    }
    Ok(signed.number)
}

fn pump(hub: &Hub, port: &Port, stop: &AtomicBool) {
    while !stop.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(200));
        if !ports().is_ok_and(|list| list.contains(port)) {
            continue;
        }
        let Ok(mut io) = serialport::new(&port.name, 115200).timeout(Duration::from_millis(20)).open() else {
            continue;
        };
        let (tx, rx) = sync_channel::<Vec<u8>>(64);
        let id = hub.port_opened(&port.name, tx);
        let mut decoder = cobs::Decoder::default();
        let mut buf = [0; 4096];
        'link: while !stop.load(Ordering::Relaxed) {
            hub.tick();
            for packet in rx.try_iter() {
                let mut frame = Vec::new();
                cobs::encode(&packet, |b| frame.push(b));
                if io.write_all(&frame).is_err() {
                    break 'link;
                }
            }
            match io.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    for b in &buf[..n] {
                        if let Some(packet) = decoder.feed(*b) {
                            hub.receive(core::Path::Usb(id), packet)
                        }
                    }
                }
                Err(e) if e.kind() == ErrorKind::TimedOut => (),
                Err(_) => break,
            }
        }
        // Closing waits until the device has read everything, and one without our firmware never does.
        let _ = io.clear(serialport::ClearBuffer::Output);
        hub.port_closed(id);
    }
}

/// Carries packets for as long as the work takes.
fn connected<T>(carry: impl FnOnce(&AtomicBool) + Send, work: impl FnOnce() -> T) -> T {
    struct Stop<'a>(&'a AtomicBool);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed)
        }
    }
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| carry(&stop));
        let _guard = Stop(&stop);
        work()
    })
}

fn devices(hub: &Hub) -> Vec<Json> {
    let state = hub.wait(0, Duration::ZERO).and_then(|(_, state)| Json::parse(&state));
    state.map(|s| s.get("devices").list().to_vec()).unwrap_or_default()
}

fn percent(part: &Json) -> Option<usize> {
    match part {
        Json::Num(part) => Some((100. * part) as usize),
        _ => None,
    }
}

/// Brings a release and shows how much of it is there.
fn bring(hub: &Hub, id: &str, number: u32, bytes: &[u8], stage: Stage) -> Result<(), String> {
    hub.start_job(id, number, bytes.len() - HEAD)?;
    thread::scope(|scope| {
        let work = scope.spawn(|| update::bring(hub, id, number, bytes));
        while !work.is_finished() {
            let devices = devices(hub);
            let job = devices.iter().find(|d| d.get("id").str() == Some(id)).map(|d| d.get("update").get("job"));
            match job {
                Some(j) if j.get("step").str() == Some("send") => stage("update", percent(j.get("part"))),
                Some(j) if j.get("step").str() == Some("check") => stage("trial", None),
                _ => (),
            }
            thread::sleep(Duration::from_millis(200));
        }
        work.join().unwrap_or_else(|_| Err("failure".into()))
    })
}

/// The address as people copy it from the browser, or a name that the network knows.
fn resolve(address: &str) -> Option<Ipv4Addr> {
    let host = address.trim().trim_start_matches("http://").trim_end_matches('/');
    // Windows resolves an empty host to the local machine.
    if host.is_empty() || host.contains([':', '/']) {
        return None;
    }
    (host, UDP_PORT).to_socket_addrs().ok()?.find_map(|a| match a {
        SocketAddr::V4(a) => Some(*a.ip()),
        SocketAddr::V6(_) => None,
    })
}

fn store() -> Result<Store, String> {
    let home = std::env::home_dir().ok_or("store")?;
    Store::open(&home.join(".watra")).map_err(|_| "store".into())
}

/// Only an update: a board without working Watra firmware has nobody to talk to in the network.
fn network(address: &str, bytes: &[u8], stage: Stage) -> Result<(), String> {
    stage("connect", None);
    let ip = resolve(address).ok_or("address")?;
    let mut paired = store()?.devices().map_err(|_| "store")?;
    if paired.is_empty() {
        return Err("unpaired".into());
    }
    // Only one of them is at this address, most likely the one that was there before. A device hears
    // one greeting at a time and only understands its own, so try them in turn.
    paired.sort_by_key(|d| d.ip != Some(ip.octets()));
    let start = Instant::now();
    loop {
        for one in &paired {
            // Nothing here saves these changed hints.
            let hint = |d: &Saved| Saved { ip: (d.public == one.public).then_some(ip.octets()), ..d.clone() };
            let hub = Hub::with_devices(store()?, paired.iter().map(hint).collect()).map_err(|_| "store")?;
            if let Some(result) = update_at(&hub, bytes, stage)? {
                return result;
            }
        }
        if start.elapsed() > Duration::from_secs(12) {
            return Err("address".into());
        }
    }
}

/// None when the device does not answer.
fn update_at(hub: &Hub, bytes: &[u8], stage: Stage) -> Result<Option<Result<(), String>>, String> {
    // Without the right to broadcast, packets reach the chosen address and no other device.
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|_| "address")?;
    socket.set_read_timeout(Some(Duration::from_millis(20))).map_err(|_| "address")?;
    hub.set_udp(socket.try_clone().map_err(|_| "address")?);
    let carry = |stop: &AtomicBool| {
        let mut buf = [0; MAX_PACKET + 1];
        while !stop.load(Ordering::Relaxed) {
            hub.tick();
            match socket.recv_from(&mut buf) {
                Ok((n @ ..=MAX_PACKET, from)) => hub.receive(core::Path::Udp(from), &mut buf[..n]),
                Ok(_) => (),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => (),
                // Windows says at once that nobody listens at the address.
                Err(_) => thread::sleep(Duration::from_millis(20)),
            }
        }
    };
    let work = || {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            // The model comes a moment after the connection.
            let found = devices(hub).iter().find_map(|d| {
                let model = d.get("model").str().filter(|m| !m.is_empty())?;
                Some((d.get("id").str()?.to_string(), model.to_string()))
            });
            if let Some((id, model)) = found {
                return Some(release(bytes, &model).and_then(|number| bring(hub, &id, number, bytes, stage)));
            }
            thread::sleep(Duration::from_millis(50));
        }
        None
    };
    Ok(connected(carry, work))
}

/// Whether the first settings can be used: the name, the network with its password, the PIN and the Bluetooth password.
pub fn check(fields: &[String; 5]) -> Result<(), &'static str> {
    let [name, ssid, password, pin, bluetooth] = fields;
    if name.trim().len() > 48
        || ssid.len() > 32
        || !matches!(password.len(), 0 | 8..=63)
        || (ssid.is_empty() && !password.is_empty())
    {
        return Err("settings");
    }
    if [pin, bluetooth].iter().any(|v| !v.is_empty() && !is_good_password(v)) {
        return Err("weak");
    }
    Ok(())
}

fn usb(port: &Port, board: &str, update: bool, fields: &[String; 5], bytes: &[u8], stage: Stage) -> Result<(), String> {
    let model = flash::boards().find(|b| b.0 == board).ok_or("model")?.1;
    check(fields)?;
    let [name, ssid, password, pin, bluetooth] = fields;
    let number = if update { Some(release(bytes, model)?) } else { None };
    let hub = Hub::new(store()?).map_err(|_| "store")?;
    if !ports()?.contains(port) {
        return Err("port".into());
    }
    if !update {
        stage("write", None);
        rom::install(&port.name, model, bytes, stage)?;
    }
    stage("boot", None);
    connected(
        |stop| pump(&hub, port, stop),
        || {
            let (number_of_port, info) = hub.answers(&port.name, Duration::from_secs(20)).ok_or("port")?;
            if info.paired && !update && fields.iter().all(String::is_empty) {
                return Ok(());
            }
            if !info.paired {
                hub.pair(number_of_port).map_err(|_| "pair")?
            }
            let id = hex(&device_id(&info.public));
            flash::connected(&hub, &id).map_err(|_| "pair")?;
            if let Some(n) = number {
                bring(&hub, &id, n, bytes, stage)?;
            }
            stage("setup", None);
            let settings = flash::Settings { board, name: name.trim(), ssid, password, pin, bluetooth };
            if flash::configure(&hub, &port.name, &id, &settings).map_err(|_| "failed_setup")?.is_some() {
                return Err("wifi".into());
            }
            Ok(())
        },
    )
}

fn load(file: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    const LIMIT: u64 = 64 * 1024 * 1024;
    fs::File::open(file).and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes)).map_err(|_| "file")?;
    if bytes.len() as u64 > LIMIT { Err("file".into()) } else { Ok(bytes) }
}

/// What a file is good for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Contents {
    Program,
    /// The number of the release and the model that it is for.
    Release(u32, &'static str),
}

/// Checks a file before anything touches the board. Without a model any of ours will do.
pub fn inspect(file: &Path, model: Option<&str>, update: bool) -> Result<Contents, String> {
    let bytes = load(file)?;
    if !update {
        image::full(&bytes, model.ok_or("model")?, 2)?;
        return Ok(Contents::Program);
    }
    let mut last = Err("model".into());
    for (_, known) in flash::boards().filter(|b| model.is_none_or(|m| m == b.1)) {
        last = release(&bytes, known).map(|number| Contents::Release(number, known));
        if last.is_ok() {
            break;
        }
    }
    last
}

/// The suitable files in the places where people keep them, the newest first.
pub fn files(places: &[PathBuf], model: Option<&str>, update: bool) -> Vec<(PathBuf, Contents)> {
    let extension = if update { "watra" } else { "elf" };
    let mut found = Vec::new();
    for entry in places.iter().filter_map(|p| fs::read_dir(p).ok()).flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(extension))
            && let Ok(about) = fs::metadata(&path)
            && about.is_file()
            && let Ok(path) = path.canonicalize()
            && !found.iter().any(|(_, old)| *old == path)
        {
            found.push((about.modified().ok(), path));
        }
    }
    found.sort_by(|a, b| b.cmp(a));
    // Each one has to be read whole, and a longer list would not help anybody.
    found
        .into_iter()
        .take(20)
        .filter_map(|(_, p)| Some((inspect(&p, model, update).ok()?, p)))
        .map(|(c, p)| (p, c))
        .take(5)
        .collect()
}

impl Job {
    pub fn run(self, stage: impl Fn(&'static str, Option<usize>)) -> Result<(), String> {
        let (Job::Usb { file, .. } | Job::Network { file, .. }) = &self;
        let bytes = load(file)?;
        match &self {
            Job::Usb { port, board, update, fields, .. } => usb(port, board, *update, fields, &bytes, &stage),
            Job::Network { address, .. } => network(address, &bytes, &stage),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use watra_flash::store::random;

    #[test]
    fn rejects_truncated_and_unsigned_updates() {
        let model = flash::boards().next().unwrap().1;
        for len in [0, 1, HEAD - 1, HEAD, HEAD + 1, 4096] {
            assert!(release(&vec![0; len], model).is_err());
        }
    }

    #[test]
    fn takes_an_address_as_the_browser_shows_it() {
        for text in ["192.168.1.20", " http://192.168.1.20/ "] {
            assert_eq!(resolve(text), Some(Ipv4Addr::new(192, 168, 1, 20)));
        }
        for text in ["", "  ", "http://", "http:///", "192.168.1.20:80", "fe80::1", "host/path"] {
            assert_eq!(resolve(text), None);
        }
    }

    #[test]
    fn lists_only_files_that_fit_the_board() {
        let place = std::env::temp_dir().join(format!("watra-{}", hex(&random())));
        fs::create_dir(&place).unwrap();
        for (name, model) in [("good.elf", "ESP32-C6"), ("other.elf", "Toaster"), ("good.bin", "ESP32-C6")] {
            fs::write(place.join(name), image::tests::program(model)).unwrap();
        }
        fs::write(place.join("broken.watra"), [0; 500]).unwrap();
        // The same place twice, as when the program is started in Downloads.
        let places = [place.clone(), place.clone(), place.join("missing")];
        let found = files(&places, Some("ESP32-C6"), false);
        assert_eq!(found.len(), 1);
        assert!(found[0].0.ends_with("good.elf"));
        assert!(files(&places, None, true).is_empty());
        fs::remove_dir_all(place).unwrap();
    }

    #[test]
    fn settings_are_checked_before_anything_is_written() {
        let with = |i: usize, text: &str| {
            let mut fields = <[String; 5]>::default();
            fields[i] = text.into();
            check(&fields)
        };
        assert_eq!(check(&Default::default()), Ok(()));
        assert_eq!(with(1, "Home"), Ok(()));
        assert_eq!(with(2, "password without a network"), Err("settings"));
        assert_eq!(with(0, &"x".repeat(49)), Err("settings"));
        assert_eq!(with(3, "123456"), Err("weak"));
    }
}
