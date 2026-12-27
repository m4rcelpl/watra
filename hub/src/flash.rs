//! Writes our firmware to a board on the cable, and the first settings with it.
//!
//! The work is done by `espflash`, the same tool that tools/flash.sh uses.

use crate::{core::Hub, json::Json, map, store::hex};
use std::{io::ErrorKind, path::Path, process::Command, time::Duration};
use watra_proto::{crypto::device_id, msg::Op};

const IMAGE: &str = "target/riscv32imac-unknown-none-elf/release/watra-esp32c6";

/// Each of them may be empty.
pub struct Settings<'a> {
    pub name: &'a str,
    pub ssid: &'a str,
    pub password: &'a str,
    pub pin: &'a str,
    pub bluetooth: &'a str,
}

/// Returns the device if it was set up, and why its network does not work, if it does not.
pub fn run(hub: &Hub, port: u64, firmware: &Path, settings: &Settings) -> Result<Json, String> {
    let (image, partitions) = (firmware.join(IMAGE), firmware.join("partitions.csv"));
    if !image.is_file() {
        return Err("no_firmware".into());
    }
    let name = hub.lend_port(port)?;
    // The other side has just closed it.
    std::thread::sleep(Duration::from_millis(300));
    let written = write(&name, &image, &partitions);
    hub.take_port_back(&name);
    written?;
    let (port, info) = hub.answers(&name, Duration::from_secs(20)).ok_or("flash_failed")?;
    let Settings { name, ssid, password, pin, bluetooth } = *settings;
    if info.paired || [name, ssid, pin, bluetooth].iter().all(|s| s.is_empty()) {
        return Ok(map! { "ok": true });
    }
    // The settings are secret, so they need the session that comes with pairing.
    hub.pair(port)?;
    let id = hex(&device_id(&info.public));
    connected(hub, &id)?;
    for (op, text) in [(Op::Pin, pin), (Op::Bluetooth, bluetooth)] {
        if !text.is_empty() {
            hub.texts(&id, op, &[text])?;
        }
    }
    if !name.is_empty() {
        hub.rename(&id, name)?;
    }
    let failed = if ssid.is_empty() { None } else { hub.try_wifi(&id, ssid, password)? };
    Ok(map! { "ok": true, "id": id, "failed": failed })
}

/// The first session after pairing needs a moment.
fn connected(hub: &Hub, id: &str) -> Result<(), String> {
    let mut last = Err("offline".into());
    for _ in 0..50 {
        last = hub.request(id, Op::Identify, Vec::new()).map(|_| ());
        if last != Err("offline".into()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    last
}

fn write(port: &str, image: &Path, partitions: &Path) -> Result<(), String> {
    println!("[flash] {port}");
    let out = Command::new("espflash")
        .args(["flash", "--non-interactive", "--chip", "esp32c6", "--target-app-partition", "ota_0"])
        .args(["--erase-parts", "otadata", "--port", &format!("/dev/{port}"), "--partition-table"])
        .args([partitions, image])
        .output();
    match out {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => {
            eprintln!("[flash] {}", String::from_utf8_lossy(&o.stderr).trim());
            Err("flash_failed".into())
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Err("no_tool".into()),
        Err(e) => Err(format!("espflash: {e}")),
    }
}
