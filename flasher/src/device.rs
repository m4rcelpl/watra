use espflash::{
    connection::Connection,
    flasher::{FlashData, FlashSettings, Flasher},
    image_format::{ImageFormat, idf::IdfBootloaderFormat},
    target::{Chip, ProgressCallbacks},
};
use serialport::{SerialPortType, UsbPortInfo};
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::sync_channel,
    },
    thread,
    time::{Duration, Instant},
};
use watra_flash::{
    core::{Hub, Path},
    flash,
    store::{Saved, Store, hex, random},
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

type Stage<'a> = &'a dyn Fn(&'static str, Option<usize>);

fn release(bytes: &[u8], model: &str) -> Result<u32, String> {
    let (head, image) = bytes.split_first_chunk::<HEAD>().ok_or("file")?;
    let signed = Release::open(head, KEY, model, 0)
        .map_err(|e| if e == Refusal::OtherModel { "other_model" } else { "signature" })?;
    if image.is_empty() || image.len() > 0x1f0000 || Release::new(signed.number, image).map_err(|_| "file")? != signed {
        return Err("file".into());
    }
    Ok(signed.number)
}

fn prepare<'a>(bytes: &'a [u8], model: &str, data: &FlashData) -> Result<ImageFormat<'a>, String> {
    // espflash accepts the partition table only by path.
    let path = std::env::temp_dir().join(format!("watra-{}.csv", hex(&random())));
    let mut table = fs::File::create_new(&path).map_err(|_| "file")?;
    let result = (|| {
        table.write_all(include_bytes!("../../firmware/partitions.csv")).map_err(|_| "file")?;
        drop(table);
        IdfBootloaderFormat::new(bytes, data, Some(&path), None, None, Some("ota_0")).map_err(|_| "file")
    })();
    let _ = fs::remove_file(path);
    let image = ImageFormat::EspIdf(result?);
    let app = image.clone().ota_segments();
    let descriptor = app.first().and_then(|s| s.data().get(0x50..0x70)).ok_or("file")?;
    if descriptor.split(|b| *b == 0).next() != Some(model.as_bytes()) {
        return Err("model".into());
    }
    Ok(image)
}

struct Progress<'a> {
    stage: Stage<'a>,
    blocks: usize,
}

impl ProgressCallbacks for Progress<'_> {
    fn init(&mut self, address: u32, blocks: usize) {
        self.blocks = if address == 0x10000 { blocks } else { 0 };
    }
    fn update(&mut self, current: usize) {
        if let Some(percent) = (100 * current).checked_div(self.blocks) {
            (self.stage)("write", Some(percent));
        }
    }
    fn verifying(&mut self) {
        if self.blocks > 0 {
            (self.stage)("verify", None);
        }
    }
    fn finish(&mut self, _: bool) {}
}

fn install(port: &Port, model: &str, bytes: &[u8], stage: Stage) -> Result<(), String> {
    if !bytes.starts_with(b"\x7fELF") {
        return Err("file".into());
    }
    let serial = serialport::new(&port.name, 115200).open_native().map_err(|_| "port")?;
    let connection = Connection::new(serial, port.info.clone(), Default::default(), Default::default(), 115200);
    let mut writer = Flasher::connect(connection, true, true, false, Some(Chip::Esp32c6), None).map_err(|_| "chip")?;
    let info = writer.device_info().map_err(|_| "chip")?;
    if info.flash_size.size() < 0x400000 {
        return Err("chip".into());
    }
    let settings = FlashSettings::new(None, Some(info.flash_size), None);
    let data = FlashData::new(settings, 0, None, info.chip, info.crystal_frequency);
    let image = prepare(bytes, model, &data).inspect_err(|_| {
        // Leave the previous firmware running when the chosen file is unsuitable.
        let _ = writer.connection().reset_after(true, info.chip);
    })?;
    // Clear the OTA selector, preserving the owner's configuration just like the hub.
    writer.erase_region(0xd000, 0x2000).map_err(|_| "failed_write")?;
    writer.load_image_to_flash(&mut Progress { stage, blocks: 0 }, image).map_err(|_| "failed_write".into())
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
                            hub.receive(Path::Usb(id), packet)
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
                Ok((n @ ..=MAX_PACKET, from)) => hub.receive(Path::Udp(from), &mut buf[..n]),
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

fn usb(port: &Port, board: &str, update: bool, fields: &[String; 5], bytes: &[u8], stage: Stage) -> Result<(), String> {
    let model = flash::boards().find(|b| b.0 == board).ok_or("model")?.1;
    let [name, ssid, password, pin, bluetooth] = fields;
    if name.trim().len() > 48
        || ssid.len() > 32
        || !matches!(password.len(), 0 | 8..=63)
        || (ssid.is_empty() && !password.is_empty())
    {
        return Err("settings".into());
    }
    if [pin, bluetooth].iter().any(|v| !v.is_empty() && !is_good_password(v)) {
        return Err("weak".into());
    }
    let number = if update { Some(release(bytes, model)?) } else { None };
    let hub = Hub::new(store()?).map_err(|_| "store")?;
    if !ports()?.contains(port) {
        return Err("port".into());
    }
    if !update {
        stage("write", None);
        install(port, model, bytes, stage)?;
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

impl Job {
    pub fn run(self, stage: impl Fn(&'static str, Option<usize>)) -> Result<(), String> {
        let (Job::Usb { file, .. } | Job::Network { file, .. }) = &self;
        let mut bytes = Vec::new();
        const LIMIT: u64 = 64 * 1024 * 1024;
        fs::File::open(file).and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes)).map_err(|_| "file")?;
        if bytes.len() as u64 > LIMIT {
            return Err("file".into());
        }
        match &self {
            Job::Usb { port, board, update, fields, .. } => usb(port, board, *update, fields, &bytes, &stage),
            Job::Network { address, .. } => network(address, &bytes, &stage),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use espflash::flasher::FlashSize;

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
    #[ignore = "requires local firmware builds"]
    fn checks_images_against_the_registry_before_writing() {
        let chip = Chip::Esp32c6;
        let settings = FlashSettings::new(None, Some(FlashSize::_4Mb), None);
        let data = FlashData::new(settings, 0, None, chip, chip.default_xtal_frequency());
        for (board, model) in flash::boards() {
            let bytes =
                fs::read(format!("../firmware/target/{board}/riscv32imac-unknown-none-elf/release/watra-esp32c6"))
                    .unwrap();
            let image = prepare(&bytes, model, &data).unwrap();
            assert_eq!(image.flash_segments().iter().map(|s| s.addr).collect::<Vec<_>>(), [0, 0x8000, 0x10000]);
            assert_eq!(prepare(&bytes, "wrong model", &data).unwrap_err(), "model");
        }
    }
}
