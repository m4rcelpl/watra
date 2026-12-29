//! USB: finds Espressif serial devices and speaks COBS frames with them.

use crate::core::{Hub, Path};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::{fs::OpenOptionsExt, net::UnixStream},
    path::Path as FsPath,
    process::{Command, Stdio},
    sync::{Arc, Mutex, mpsc::sync_channel},
    thread,
    time::{Duration, Instant},
};
use watra_proto::cobs;

/// Vendor and product of the built-in USB serial device of the ESP32 family.
const VENDOR: u32 = 0x303a;
const PRODUCT: u32 = 0x1001;
const O_NONBLOCK: i32 = if cfg!(target_os = "macos") { 0x4 } else { 0x800 };

/// Watches for devices forever.
pub fn run(hub: Arc<Hub>) {
    let open: Arc<Mutex<HashSet<String>>> = Arc::default();
    let mut names = Vec::new();
    let mut ours = Vec::new();
    loop {
        let now = candidates();
        if now != names {
            // Looking at vendor numbers is slow, so do it only when something was plugged in.
            ours = now.iter().filter(|n| is_espressif(n)).cloned().collect();
            names = now;
        }
        for name in ours.iter().filter(|n| !hub.is_flashing(n)) {
            // A running Watra answers first. Only reset a silent board, once per connection.
            if let Some(port) = hub.needs_probe(name) {
                let hub = hub.clone();
                thread::spawn(move || {
                    if let Ok(name) = hub.lend_port(port) {
                        let info = crate::flash::inspect(&name);
                        hub.detected(name, info);
                    }
                });
                continue;
            }
            let mut set = open.lock().unwrap_or_else(|e| e.into_inner());
            if set.insert(name.clone()) {
                let (hub, open, name) = (hub.clone(), open.clone(), name.clone());
                thread::spawn(move || {
                    if let Err(e) = serial(&hub, &name) {
                        eprintln!("[usb] {name}: {e}");
                    }
                    thread::sleep(Duration::from_secs(1));
                    open.lock().unwrap_or_else(|e| e.into_inner()).remove(&name);
                });
            }
        }
        thread::sleep(Duration::from_millis(500));
    }
}

fn candidates() -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir("/dev")
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("cu.usbmodem") || n.starts_with("ttyACM"))
        .collect();
    v.sort();
    v
}

/// Other serial devices must not be touched: opening a port can reset them.
fn is_espressif(name: &str) -> bool {
    if cfg!(target_os = "macos") {
        let out = Command::new("/usr/sbin/ioreg").args(["-r", "-c", "IOUSBHostDevice", "-l", "-w0"]).output();
        out.is_ok_and(|o| find_in_ioreg(&String::from_utf8_lossy(&o.stdout), name) == Some((VENDOR, PRODUCT)))
    } else {
        let read = |file: &str| {
            let text = fs::read_to_string(format!("/sys/class/tty/{name}/device/../{file}")).ok()?;
            u32::from_str_radix(text.trim(), 16).ok()
        };
        (read("idVendor"), read("idProduct")) == (Some(VENDOR), Some(PRODUCT))
    }
}

/// The properties of a device come before its serial port in the listing.
fn find_in_ioreg(text: &str, name: &str) -> Option<(u32, u32)> {
    let (mut vendor, mut product) = (0, 0);
    for line in text.lines() {
        let number = || line.rsplit("= ").next()?.trim().parse().ok();
        if line.contains("\"idVendor\" =") {
            vendor = number()?;
        } else if line.contains("\"idProduct\" =") {
            product = number()?;
        } else if line.contains("\"IOCalloutDevice\" =") && line.contains(&format!("\"/dev/{name}\"")) {
            return Some((vendor, product));
        }
    }
    None
}

fn serial(hub: &Hub, name: &str) -> io::Result<()> {
    let path = format!("/dev/{name}");
    let file = OpenOptions::new().read(true).write(true).open(&path)?;
    // The settings stay as long as the port is open, and it is open already.
    let flag = if cfg!(target_os = "macos") { "-f" } else { "-F" };
    let raw = Command::new("stty")
        .args([flag, &path, "raw", "-echo", "clocal", "-hupcl", "min", "0", "time", "5"])
        .stderr(Stdio::null())
        .status()?;
    if !raw.success() {
        return Err(io::Error::other("stty failed"));
    }
    let writer: File = file.try_clone()?;
    // Closing waits until the device has read everything, and one without our firmware never does.
    // This handle is closed last, and it does not wait.
    let _last = OpenOptions::new().read(true).write(true).custom_flags(O_NONBLOCK).open(&path)?;
    println!("[usb] {name} open");
    pump(hub, name, Port { file, hub, name }, writer);
    println!("[usb] {name} closed");
    Ok(())
}

/// Ends when the device is gone, or when somebody else needs the port.
struct Port<'a> {
    file: File,
    hub: &'a Hub,
    name: &'a str,
}

impl Read for Port<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while !self.hub.is_flashing(self.name) {
            let start = Instant::now();
            let n = self.file.read(buf)?;
            // With the settings above, nothing after half a second means silence, and nothing at
            // once means that the device is gone.
            if n > 0 || start.elapsed() < Duration::from_millis(100) {
                return Ok(n);
            }
        }
        Ok(0)
    }
}

/// Connects to a simulated device: the same frames over a Unix socket.
pub fn simulator(hub: &Hub, path: &FsPath) {
    loop {
        if let Ok(s) = UnixStream::connect(path)
            && let Ok(w) = s.try_clone()
        {
            pump(hub, "simulator", s, w);
        }
        thread::sleep(Duration::from_secs(1));
    }
}

fn pump(hub: &Hub, name: &str, mut from: impl Read, mut to: impl Write + Send + 'static) {
    // A device that does not read blocks only this thread.
    let (tx, rx) = sync_channel::<Vec<u8>>(64);
    let writer = thread::spawn(move || {
        while let Ok(packet) = rx.recv() {
            let mut frame = Vec::with_capacity(packet.len() + 8);
            cobs::encode(&packet, |b| frame.push(b));
            if to.write_all(&frame).and_then(|_| to.flush()).is_err() {
                break;
            }
        }
    });
    let id = hub.port_opened(name, tx);
    let mut decoder = cobs::Decoder::default();
    let mut buf = [0; 4096];
    while let Ok(n) = from.read(&mut buf)
        && n > 0
    {
        for b in &buf[..n] {
            if let Some(packet) = decoder.feed(*b) {
                hub.receive(Path::Usb(id), packet);
            }
        }
    }
    hub.port_closed(id); // drops the sender, which ends the writer
    let _ = writer.join();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_port_to_its_device() {
        let text = r#"
+-o Hub@1 <class IOUSBHostDevice>
  | "idVendor" = 1
  | "idProduct" = 2
  +-o Other@2 <class IOUSBHostDevice>
  |   "idVendor" = 9025
  |   "idProduct" = 67
  |     "IOCalloutDevice" = "/dev/cu.usbmodem11"
  +-o USB JTAG_serial debug unit@3
      "idProduct" = 4097
      "idVendor" = 12346
        "IOCalloutDevice" = "/dev/cu.usbmodem1"
"#;
        assert_eq!(find_in_ioreg(text, "cu.usbmodem1"), Some((VENDOR, PRODUCT)));
        assert_eq!(find_in_ioreg(text, "cu.usbmodem11"), Some((9025, 67)));
        assert_eq!(find_in_ioreg(text, "cu.usbmodem2"), None);
    }
}
