//! Writes our firmware to a board on the cable, and the first settings with it.
//!
//! The work is done by `espflash`, the same tool that tools/flash.sh uses.

use crate::{core::Hub, json::Json, map, store::hex};
use std::{
    io::{BufRead, BufReader, ErrorKind},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use watra_proto::{crypto::device_id, msg::Op};

const IMAGE: &str = "riscv32imac-unknown-none-elf/release/watra-esp32c6";

/// The boards that there is firmware for: how the panel and the tools call each, and its model.
pub fn boards() -> impl Iterator<Item = (&'static str, &'static str)> {
    include_str!("../../firmware/boards.txt").lines().filter_map(|line| line.split_once(' '))
}

/// Only for a name from the list, because it becomes a part of a path.
fn image(firmware: &Path, board: &str) -> Result<PathBuf, String> {
    let (id, _) = boards().find(|(id, _)| *id == board).ok_or("bad_request")?;
    Ok(firmware.join("target").join(id).join(IMAGE))
}

struct Hardware {
    chip: String,
    mb: u32,
}

impl Hardware {
    fn parse(text: &str) -> Option<Self> {
        let field = |key| text.lines().find_map(|line| line.trim().strip_prefix(key).map(str::trim));
        let chip = field("Chip type:")?.split_whitespace().next()?.to_ascii_lowercase();
        let mb = field("Flash size:")?.strip_suffix("MB")?.trim().parse().ok()?;
        Some(Self { chip, mb })
    }

    fn compatible(&self) -> bool {
        self.chip == "esp32c6" && self.mb >= 4
    }
}

// A hub started by launchd often has no Cargo bin directory in PATH.
fn espflash<T>(args: &[&str], files: &[&Path], run: impl Fn(&mut Command) -> std::io::Result<T>) -> std::io::Result<T> {
    match run(Command::new("espflash").args(args).args(files)) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let cargo = std::env::var_os("CARGO_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".cargo")));
            run(Command::new(cargo.ok_or(e)?.join("bin/espflash")).args(args).args(files))
        }
        result => result,
    }
}

fn timed_probe(command: &mut Command, limit: Duration) -> std::io::Result<std::process::Output> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let start = Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            return child.wait_with_output();
        }
        if start.elapsed() >= limit {
            let _ = child.kill();
            // macOS may hold the dying process until the cable is disconnected.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Err(ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn probe(port: &str) -> Result<Hardware, &'static str> {
    std::thread::sleep(Duration::from_millis(300));
    let args = ["board-info", "--no-stub", "--non-interactive", "--port", &format!("/dev/{port}")];
    let out = espflash(&args, &[], |command| timed_probe(command, Duration::from_secs(15)))
        .map_err(|e| if e.kind() == ErrorKind::NotFound { "no_tool" } else { "probe_failed" })?;
    if out.status.success()
        && let Some(info) = Hardware::parse(&String::from_utf8_lossy(&out.stdout))
    {
        return Ok(info);
    }
    Err("probe_failed")
}

pub fn inspect(port: &str) -> Json {
    match probe(port) {
        Ok(info) => {
            println!("[usb] {port} {} {} MB", info.chip, info.mb);
            map! { "compatible": info.compatible(), "chip": info.chip, "mb": info.mb }
        }
        Err(error) => map! { "error": error },
    }
}

/// Initial settings are optional.
pub struct Settings<'a> {
    pub board: &'a str,
    pub name: &'a str,
    pub ssid: &'a str,
    pub password: &'a str,
    pub pin: &'a str,
    pub bluetooth: &'a str,
}

/// Returns the device if it was set up, and why its network does not work, if it does not.
pub fn run(hub: &Hub, port: u64, firmware: &Path, settings: &Settings) -> Result<Json, String> {
    let (image, partitions) = (image(firmware, settings.board)?, firmware.join("partitions.csv"));
    if !image.is_file() || !partitions.is_file() {
        return Err("no_firmware".into());
    }
    let name = hub.lend_port(port)?;
    hub.flash_failed(&name, None);
    hub.flash_stage(&name, "check", None);
    let result = install(hub, &name, &image, &partitions, settings);
    if let Err(e) = &result {
        hub.flash_failed(&name, Some(e));
    }
    hub.take_port_back(&name);
    result
}

fn install(hub: &Hub, port_name: &str, image: &Path, partitions: &Path, settings: &Settings) -> Result<Json, String> {
    // The board may have changed since discovery. Never rely on the browser's description.
    if !probe(port_name)?.compatible() {
        return Err("wrong_chip".into());
    }
    hub.flash_stage(port_name, "write", None);
    write(hub, port_name, image, partitions)?;
    hub.flash_stage(port_name, "restart", None);
    let (port, info) = hub.answers(port_name, Duration::from_secs(20)).ok_or("boot_failed")?;
    if info.paired {
        return Ok(map! { "ok": true });
    }
    hub.flash_stage(port_name, "setup", None);
    hub.pair(port)?;
    let id = hex(&device_id(&info.public));
    connected(hub, &id)?;
    let failed = configure(hub, port_name, &id, settings)?;
    Ok(map! { "ok": true, "id": id, "failed": failed })
}

pub fn configure(hub: &Hub, port_name: &str, id: &str, settings: &Settings) -> Result<Option<String>, String> {
    let Settings { name, ssid, password, pin, bluetooth, .. } = *settings;
    for (op, text) in [(Op::Pin, pin), (Op::Bluetooth, bluetooth)] {
        if !text.is_empty() {
            hub.texts(id, op, &[text])?;
        }
    }
    if !name.is_empty() {
        hub.rename(id, name)?;
    }
    let failed = if ssid.is_empty() {
        None
    } else {
        hub.flash_stage(port_name, "wifi", None);
        hub.try_wifi(id, ssid, password)?
    };
    Ok(failed)
}

/// The first session after pairing needs a moment.
pub fn connected(hub: &Hub, id: &str) -> Result<(), String> {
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

/// Follows a write in the log of `espflash`. Its progress bar only exists in a terminal, but the log
/// names every command to the chip. When a later version words it differently, only the
/// percentage goes missing.
#[derive(Default)]
struct Progress {
    blocks: u32,
    sent: u32,
}

impl Progress {
    /// Our program, as in partitions.csv. The bootloader and the table are over in a moment.
    const PROGRAM: &str = "offset: 10000,";

    /// The step and how much of it is done, if this line changes that.
    fn line(&mut self, line: &str) -> Option<(&'static str, Option<f64>)> {
        let command = line.split_once("Writing command: ")?.1;
        if command.starts_with("FlashDeflBegin") || command.starts_with("FlashBegin") {
            let blocks = command.split_once("blocks: ").and_then(|b| b.1.split(',').next());
            let blocks = blocks.filter(|_| command.contains(Self::PROGRAM));
            *self = Self { blocks: blocks.and_then(|b| u32::from_str_radix(b, 16).ok()).unwrap_or(0), sent: 0 };
        } else if command.starts_with("FlashDeflData") || command.starts_with("FlashData") {
            // The line comes before the block is written.
            let done = self.sent;
            self.sent += 1;
            return (done < self.blocks).then(|| ("write", Some(f64::from(done) / f64::from(self.blocks))));
        } else if command.starts_with("FlashMd5") && self.sent > 0 && self.sent == self.blocks {
            return Some(("verify", None));
        }
        None
    }
}

/// Runs a write to its end, never on a timer: an interrupted one leaves the board without a program.
/// Returns whether it worked, and what the tool said.
fn follow(command: &mut Command, mut step: impl FnMut(&'static str, Option<f64>)) -> std::io::Result<(bool, String)> {
    let mut child = command
        .env("RUST_LOG", "warn,espflash::connection=debug")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let (mut progress, mut said, mut line) = (Progress::default(), String::new(), Vec::new());
    if let Some(log) = child.stderr.take() {
        let mut log = BufReader::new(log);
        while log.read_until(b'\n', &mut line).unwrap_or(0) > 0 {
            let text = String::from_utf8_lossy(&line);
            if let Some((stage, part)) = progress.line(&text) {
                step(stage, part);
            } else if !text.contains(" DEBUG") {
                said.push_str(&text);
            }
            line.clear();
        }
    }
    Ok((child.wait()?.success(), said))
}

fn write(hub: &Hub, port: &str, image: &Path, partitions: &Path) -> Result<(), String> {
    println!("[flash] {port}");
    let out = espflash(
        &[
            "flash",
            "--non-interactive",
            "--chip",
            "esp32c6",
            "--target-app-partition",
            "ota_0",
            "--erase-parts",
            "otadata",
            "--port",
            &format!("/dev/{port}"),
            "--partition-table",
        ],
        &[partitions, image],
        |command| follow(command, |stage, part| hub.flash_stage(port, stage, part)),
    );
    match out {
        Ok((true, _)) => Ok(()),
        Ok((false, said)) => {
            eprintln!("[flash] {}", said.trim());
            Err("flash_failed".into())
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Err("no_tool".into()),
        Err(e) => Err(format!("espflash: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalled_probe_does_not_hold_the_installation() {
        let err = timed_probe(Command::new("sleep").arg("30"), Duration::from_millis(50)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::TimedOut);
        let out = timed_probe(Command::new("echo").arg("ok"), Duration::from_secs(2)).unwrap();
        assert_eq!(out.stdout, b"ok\n");
    }

    #[test]
    fn follows_the_program_and_not_the_small_parts() {
        let mut p = Progress::default();
        let mut line = |command: &str| p.line(&format!("[2026-12-29T18:00:00Z DEBUG] Writing command: {command}"));
        let data = "FlashDeflData { data: [78, da], pad_to: 00, pad_byte: ff, sequence: 00 }";
        let md5 = "FlashMd5 { offset: 10000, size: 1c0000 }";
        assert_eq!(
            line("FlashDeflBegin { size: 5000, blocks: 01, block_size: 4000, offset: 00, supports_encryption: false }"),
            None
        );
        assert_eq!((line(data), line(md5)), (None, None));
        // Before a write the tool asks whether the same program is there already.
        assert_eq!(line(md5), None);
        // Hexadecimal: 16 blocks.
        assert_eq!(
            line(
                "FlashDeflBegin { size: 1c0000, blocks: 10, block_size: 4000, offset: 10000, supports_encryption: false }"
            ),
            None
        );
        assert_eq!(line(data), Some(("write", Some(0.0))));
        for _ in 0..14 {
            line(data);
        }
        assert_eq!(line(md5), None);
        assert_eq!(line(data), Some(("write", Some(15.0 / 16.0))));
        assert_eq!(line(md5), Some(("verify", None)));
        // More than was announced, or something else entirely.
        assert_eq!((line(data), line("FlashDeflBegin"), line(data)), (None, None, None));
        assert_eq!(p.line("Error: no such port"), None);
    }

    #[test]
    fn keeps_what_the_tool_said_when_it_fails() {
        let script = "echo '[x DEBUG] Writing command: Sync' >&2; echo 'Error: broken' >&2; exit 1";
        let (ok, said) = follow(Command::new("sh").args(["-c", script]), |_, _| panic!("nothing was written")).unwrap();
        assert!(!ok);
        assert_eq!(said, "Error: broken\n");
    }

    #[test]
    fn every_board_has_an_image_a_feature_and_a_name_of_its_own() {
        let boards: Vec<_> = boards().collect();
        let features = include_str!("../../firmware/Cargo.toml").split("[features]\n").nth(1).unwrap();
        let features: Vec<_> =
            features.lines().take_while(|l| !l.is_empty()).filter_map(|l| l.strip_suffix(" = []")).collect();
        assert_eq!(boards.iter().map(|b| b.0).collect::<Vec<_>>(), features);
        for (i, (id, model)) in boards.iter().enumerate() {
            assert!(image(Path::new("f"), id).unwrap().starts_with(Path::new("f/target").join(id)));
            // Releases are made for a model, and it has to fit into their head.
            assert!(watra_node::release::Release::new(1, b"image").unwrap().encode(model).is_ok(), "{model}");
            assert!(boards[..i].iter().all(|b| b.0 != *id && b.1 != *model));
        }
        for board in ["", "../nanoc6", "esp32s3"] {
            assert!(image(Path::new("f"), board).is_err());
        }
    }

    #[test]
    fn requires_a_c6_and_space_for_both_slots() {
        for (chip, size, expected) in [
            ("esp32c6", 4, true),
            ("esp32c6", 8, true),
            ("esp32c6", 2, false),
            ("esp32c61", 4, false),
            ("esp32s3", 8, false),
        ] {
            let text = format!("Chip type:         {chip} (revision v0.2)\nFlash size:        {size}MB\n");
            assert_eq!(Hardware::parse(&text).unwrap().compatible(), expected);
        }
        assert!(Hardware::parse("Chip type: esp32c6").is_none());
        assert!(Hardware::parse("Chip type: esp32c6\nFlash size: 512KB").is_none());
    }
}
