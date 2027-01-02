//! Writes the flash of an ESP32-C6 through the loader that every chip has in its ROM.
//!
//! <https://docs.espressif.com/projects/esptool/en/latest/esp32c6/advanced-topics/serial-protocol.html>

use crate::image::{full, md5};
use serialport::SerialPort;
use std::{
    io::{ErrorKind, Read, Write},
    thread::sleep,
    time::{Duration, Instant},
};

const SYNC: u8 = 0x08;
const WRITE_REGISTER: u8 = 0x09;
const READ_REGISTER: u8 = 0x0a;
const SET_FLASH: u8 = 0x0b;
const ATTACH_FLASH: u8 = 0x0d;
const BEGIN: u8 = 0x02;
const DATA: u8 = 0x03;
const SUM: u8 = 0x13;
const ABOUT: u8 = 0x14;

const CHIP: u32 = 13;
const BLOCK: usize = 1024;
const PIECE: usize = 0x10000;
/// Longer than any answer.
const LIMIT: usize = 1024;
const QUICK: Duration = Duration::from_secs(3);
/// Erasing one piece, or reading the whole program.
const SLOW: Duration = Duration::from_secs(20);

/// Shows a step, and how much of it is done if that is known.
pub type Stage<'a> = &'a dyn Fn(&'static str, Option<usize>);
type Bad = &'static str;

fn words(list: &[u32]) -> Vec<u8> {
    list.iter().flat_map(|w| w.to_le_bytes()).collect()
}

struct Rom<P> {
    port: P,
    frame: Vec<u8>,
}

impl<P: Read + Write> Rom<P> {
    fn send(&mut self, command: u8, checksum: u8, data: &[u8]) -> Option<()> {
        let mut out = vec![0xc0];
        let head = [&[0, command][..], &(data.len() as u16).to_le_bytes(), &[checksum, 0, 0, 0]].concat();
        for b in head.iter().chain(data) {
            match b {
                0xc0 => out.extend([0xdb, 0xdc]),
                0xdb => out.extend([0xdb, 0xdd]),
                b => out.push(*b),
            }
        }
        out.push(0xc0);
        let (start, mut left) = (Instant::now(), &out[..]);
        while !left.is_empty() {
            match self.port.write(left) {
                Ok(n) => left = left.get(n..)?,
                Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => (),
                Err(_) => return None,
            }
            if start.elapsed() > QUICK {
                return None;
            }
        }
        Some(())
    }

    /// The value and the data of the answer to this command. Anything else on the cable is passed over.
    fn answer(&mut self, command: u8, limit: Duration) -> Option<(u32, Vec<u8>)> {
        let start = Instant::now();
        let mut byte = [0; 256];
        loop {
            while let Some(end) = self.frame.iter().position(|b| *b == 0xc0) {
                let mut packet = Vec::new();
                let mut raw = self.frame.drain(..=end);
                while let Some(b) = raw.next().filter(|b| *b != 0xc0) {
                    packet.push(match b {
                        0xdb if raw.next() == Some(0xdc) => 0xc0,
                        b => b,
                    });
                }
                drop(raw);
                if packet.len() < 12 || packet[..2] != [1, command] {
                    continue;
                }
                let value = u32::from_le_bytes(packet[4..8].try_into().ok()?);
                let state = packet.split_off(packet.len() - 4);
                return (state[0] == 0).then(|| (value, packet.split_off(8)));
            }
            if start.elapsed() > limit {
                return None;
            }
            match self.port.read(&mut byte) {
                Ok(0) => return None,
                Ok(n) => self.frame.extend(&byte[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => (),
                Err(_) => return None,
            }
            if self.frame.len() > LIMIT && !self.frame.contains(&0xc0) {
                self.frame.clear();
            }
        }
    }

    fn ask(&mut self, command: u8, data: &[u8], limit: Duration) -> Option<(u32, Vec<u8>)> {
        self.send(command, 0, data)?;
        self.answer(command, limit)
    }

    fn sync(&mut self) -> Option<()> {
        let mut hello = vec![7, 7, 0x12, 0x20];
        hello.resize(36, 0x55);
        (0..5).find_map(|_| self.ask(SYNC, &hello, Duration::from_millis(200))).map(|_| ())
    }

    fn read(&mut self, register: u32) -> Option<u32> {
        Some(self.ask(READ_REGISTER, &words(&[register]), QUICK)?.0)
    }

    fn write(&mut self, register: u32, value: u32) -> Option<()> {
        self.ask(WRITE_REGISTER, &words(&[register, value, u32::MAX, 0]), QUICK).map(|_| ())
    }

    /// The watchdogs would restart the chip in the middle of a long write.
    fn calm(&mut self) -> Option<()> {
        const BASE: u32 = 0x600b_1c00;
        const KEY: u32 = 0x50d8_3aa1;
        self.write(BASE + 0x18, KEY)?;
        self.write(BASE, 0)?;
        self.write(BASE + 0x18, 0)?;
        self.write(BASE + 0x20, KEY)?;
        let feeds_itself = self.read(BASE + 0x1c)? | 1 << 18;
        self.write(BASE + 0x1c, feeds_itself)?;
        self.write(BASE + 0x20, 0)
    }

    /// Asks the flash itself how large it is: the power of two, in bytes.
    fn capacity(&mut self) -> Option<u8> {
        const SPI: u32 = 0x6000_3000;
        const START: u32 = 1 << 18;
        let (user, user2) = (self.read(SPI + 0x18)?, self.read(SPI + 0x20)?);
        // A command of eight bits, 0x9f, and 24 bits of the answer.
        self.write(SPI + 0x18, 1 << 31 | 1 << 28)?;
        self.write(SPI + 0x20, 7 << 28 | 0x9f)?;
        self.write(SPI + 0x28, 23)?;
        self.write(SPI + 0x58, 0)?;
        self.write(SPI, START)?;
        let mut done = false;
        for _ in 0..10 {
            done = self.read(SPI)? & START == 0;
            if done {
                break;
            }
            sleep(Duration::from_millis(1));
        }
        let id = self.read(SPI + 0x58)?;
        self.write(SPI + 0x18, user)?;
        self.write(SPI + 0x20, user2)?;
        done.then_some((id >> 16) as u8)
    }

    /// The code of the flash size, for a chip that can run Watra.
    fn prepare(&mut self) -> Option<u8> {
        let (_, about) = self.ask(ABOUT, &[], QUICK)?;
        if about.get(12..16)? != CHIP.to_le_bytes() {
            return None;
        }
        self.calm()?;
        self.ask(ATTACH_FLASH, &[0; 8], QUICK)?;
        // Some makers add 0x20 to the number. Watra needs 4 MB, and the chip can use 16 MB.
        let power = match self.capacity()? {
            0 | 0xff | 0x10..=0x15 | 0x30..=0x35 => return None,
            n @ (0x36..=0x38) => n - 0x20,
            n @ (0x16..=0x18) => n,
            // Larger, or a maker who counts in another way.
            _ => 0x16,
        };
        self.ask(SET_FLASH, &words(&[0, 1 << power, 0x10000, 0x1000, 0x100, 0xffff]), QUICK)?;
        Some(power - 20)
    }

    fn matches(&mut self, address: u32, data: &[u8]) -> Option<bool> {
        let (_, sum) = self.ask(SUM, &words(&[address, data.len() as u32, 0, 0]), SLOW)?;
        Some(sum == watra_flash::store::hex(&md5(data)).as_bytes())
    }

    fn save(&mut self, address: u32, data: &[u8], mut step: impl FnMut(usize)) -> Option<()> {
        // In pieces, because the chip erases before it writes and says nothing for that long.
        for (piece, address) in data.chunks(PIECE).zip((address..).step_by(PIECE)) {
            let blocks = piece.len().div_ceil(BLOCK) as u32;
            let size = piece.len().next_multiple_of(4096) as u32;
            self.ask(BEGIN, &words(&[size, blocks, BLOCK as u32, address, 0]), SLOW)?;
            for (i, part) in piece.chunks(BLOCK).enumerate() {
                let mut block = words(&[BLOCK as u32, i as u32, 0, 0]);
                block.extend(part);
                block.resize(16 + BLOCK, 0xff);
                self.send(DATA, block[16..].iter().fold(0xef, |sum, b| sum ^ b), &block)?;
                self.answer(DATA, SLOW)?;
                step(part.len());
            }
        }
        Some(())
    }

    fn install(&mut self, elf: &[u8], model: &str, stage: Stage) -> Result<(), Bad> {
        let size = self.prepare().ok_or("chip")?;
        let mut changed = Vec::new();
        // What is already there stays. Above all the bootloader, which a broken cable must not leave half written.
        for part in full(elf, model, size)? {
            if !self.matches(part.0, &part.1).ok_or("failed_write")? {
                changed.push(part);
            }
        }
        let all: usize = changed.iter().map(|p| p.1.len()).sum();
        let mut done = 0;
        for (address, data) in &changed {
            self.save(*address, data, |n| {
                done += n;
                stage("write", Some(100 * done / all));
            })
            .ok_or("failed_write")?;
        }
        stage("verify", None);
        for (address, data) in &changed {
            if self.matches(*address, data) != Some(true) {
                return Err("failed_write");
            }
        }
        Ok(())
    }
}

/// The USB port of the chip restarts it when these two lines change in the right order.
fn lines(port: &mut dyn SerialPort, steps: &[(bool, bool)]) -> Option<()> {
    for (dtr, rts) in steps {
        port.write_data_terminal_ready(*dtr).ok()?;
        // Windows passes on the first line only together with the second.
        port.write_request_to_send(*rts).ok()?;
        sleep(Duration::from_millis(100));
    }
    Some(())
}

pub fn install(name: &str, model: &str, elf: &[u8], stage: Stage) -> Result<(), Bad> {
    // A wrong file should not even restart the board.
    full(elf, model, 2)?;
    let port = serialport::new(name, 115200).timeout(Duration::from_millis(500)).open().map_err(|_| "port")?;
    let mut rom = Rom { port, frame: Vec::new() };
    let connected = (0..4).any(|_| {
        // Into the loader: first ask for it, then restart without passing through both lines off.
        lines(&mut *rom.port, &[(false, false), (true, false), (true, true), (false, true), (false, false)]).is_some()
            && rom.sync().is_some()
    });
    let result = if connected { rom.install(elf, model, stage) } else { Err("chip") };
    // Whatever happened, let the board start what it has.
    let restarted = lines(&mut *rom.port, &[(false, false), (false, true), (false, false)]);
    result.and(restarted.ok_or("port"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::tests::program;
    use std::{cell::RefCell, collections::VecDeque, io};

    /// The loader in the ROM, with a flash behind it.
    struct Chip {
        id: u32,
        capacity: u32,
        flash: Vec<u8>,
        at: usize,
        input: Vec<u8>,
        output: VecDeque<u8>,
        written: Vec<u32>,
        /// Forgets one bit of every block.
        faulty: bool,
    }

    impl Chip {
        fn new() -> Self {
            Chip {
                id: CHIP,
                capacity: 0x16_0000,
                flash: vec![0x5a; 0x400000],
                at: 0,
                input: Vec::new(),
                // What the firmware had been saying before the restart.
                output: b"\xc0boot: \xdb\xc0\x01\x08".iter().copied().collect(),
                written: Vec::new(),
                faulty: false,
            }
        }

        fn run(&mut self, packet: &[u8]) {
            let (head, data) = packet.split_at(8);
            assert_eq!(usize::from(u16::from_le_bytes([head[2], head[3]])), data.len());
            let word = |i: usize| u32::from_le_bytes(data[4 * i..][..4].try_into().unwrap());
            let (mut value, mut answer) = (0, Vec::new());
            match head[1] {
                SYNC => {
                    for _ in 0..7 {
                        self.reply(SYNC, 0, &[]);
                    }
                }
                READ_REGISTER if word(0) == 0x6000_3058 => value = self.capacity,
                READ_REGISTER | WRITE_REGISTER | SET_FLASH | ATTACH_FLASH => (),
                ABOUT => answer = words(&[0, 0, 0, self.id, 0]),
                BEGIN => {
                    self.at = word(3) as usize;
                    assert_eq!((self.at % 4096, word(0) % 4096), (0, 0));
                    self.flash[self.at..][..word(0) as usize].fill(0xff);
                    self.written.push(word(3));
                }
                DATA => {
                    let block = &data[16..];
                    assert_eq!(head[4], block.iter().fold(0xef, |sum, b| sum ^ b));
                    self.flash[self.at..][..block.len()].copy_from_slice(block);
                    if self.faulty {
                        self.flash[self.at] ^= 1;
                    }
                    self.at += block.len();
                }
                SUM => {
                    let sum = md5(&self.flash[word(0) as usize..][..word(1) as usize]);
                    answer = watra_flash::store::hex(&sum).into_bytes();
                }
                other => panic!("unexpected command {other}"),
            }
            self.reply(head[1], value, &answer);
        }

        fn reply(&mut self, command: u8, value: u32, data: &[u8]) {
            let mut packet = vec![1, command, data.len() as u8 + 4, 0];
            packet.extend(value.to_le_bytes());
            packet.extend(data);
            packet.extend([0; 4]);
            self.output.push_back(0xc0);
            for b in packet {
                match b {
                    0xc0 => self.output.extend([0xdb, 0xdc]),
                    0xdb => self.output.extend([0xdb, 0xdd]),
                    b => self.output.push_back(b),
                }
            }
            self.output.push_back(0xc0);
        }
    }

    impl Read for Chip {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.output.is_empty() {
                return Err(ErrorKind::TimedOut.into());
            }
            // The cable cuts packets anywhere.
            let n = self.output.len().min(buf.len()).min(5);
            buf[..n].fill_with(|| self.output.pop_front().unwrap());
            Ok(n)
        }
    }

    impl Write for Chip {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let n = buf.len().min(61);
            for b in &buf[..n] {
                match (self.input.last(), b) {
                    (None, 0xc0) => (),
                    (Some(_), 0xc0) => {
                        let packet = std::mem::take(&mut self.input);
                        self.run(&packet);
                    }
                    (Some(0xdb), 0xdc) => *self.input.last_mut().unwrap() = 0xc0,
                    (Some(0xdb), 0xdd) => *self.input.last_mut().unwrap() = 0xdb,
                    (_, b) => self.input.push(*b),
                }
            }
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn rom(chip: Chip) -> Rom<Chip> {
        Rom { port: chip, frame: Vec::new() }
    }

    #[test]
    fn installs_everything_and_leaves_the_settings() {
        let mut rom = rom(Chip::new());
        rom.sync().unwrap();
        let seen = RefCell::new(Vec::new());
        rom.install(&program("Model"), "Model", &|stage, part| seen.borrow_mut().push((stage, part))).unwrap();
        for (address, data) in full(&program("Model"), "Model", 2).unwrap() {
            assert!(rom.port.flash[address as usize..][..data.len()] == data);
        }
        // The owner's settings are right after the partition table, and the other slot and the log further on.
        assert!(rom.port.flash[0x9000..0xd000].iter().all(|b| *b == 0x5a));
        assert!(rom.port.flash[0x200000..].iter().all(|b| *b == 0x5a));
        let seen = seen.into_inner();
        assert_eq!(seen[seen.len() - 2..], [("write", Some(100)), ("verify", None)]);
        assert!(seen.is_sorted_by_key(|s| s.1.unwrap_or(101)));

        // The second time only the damaged part is written.
        rom.port.written.clear();
        rom.port.flash[0x10100] ^= 1;
        rom.install(&program("Model"), "Model", &|_, _| ()).unwrap();
        assert!(!rom.port.written.is_empty() && rom.port.written.iter().all(|a| *a >= 0x10000));
    }

    #[test]
    fn writes_nothing_to_a_wrong_chip_or_from_a_wrong_file() {
        for (id, capacity, model, error) in [
            (5, 0x16_0000, "Model", "chip"),
            (CHIP, 0x15_0000, "Model", "chip"),
            (CHIP, 0xff_ffff, "Model", "chip"),
            (CHIP, 0x37_0000, "Other", "model"),
        ] {
            let mut rom = rom(Chip { id, capacity, ..Chip::new() });
            rom.sync().unwrap();
            assert_eq!(rom.install(&program("Model"), model, &|_, _| ()), Err(error));
            assert!(rom.port.written.is_empty());
        }
    }

    #[test]
    fn notices_a_faulty_flash() {
        let mut rom = rom(Chip { faulty: true, ..Chip::new() });
        rom.sync().unwrap();
        assert_eq!(rom.install(&program("Model"), "Model", &|_, _| ()), Err("failed_write"));
    }
}
