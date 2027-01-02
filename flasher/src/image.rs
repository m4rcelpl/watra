//! Turns the ELF file of the firmware into what goes into the flash of an ESP32-C6.
//!
//! The result is the same, byte for byte, as `espflash` makes, because that is what the boards run.

use watra_proto::crypto::sha256;

/// What one application slot holds.
pub const SLOT: usize = 0x1f0000;
/// The flash is mapped into memory in pages of this size.
const PAGE: usize = 0x10000;
/// Built by Espressif from ESP-IDF and distributed with espflash. See THIRD_PARTY.md.
const BOOTLOADER: &[u8] = include_bytes!("../bootloader.bin");
const HEADER: usize = 24;

type Bad = &'static str;

fn u16_at(data: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(data.get(at..at.checked_add(2)?)?.try_into().ok()?).into())
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn in_flash(address: u32) -> bool {
    (0x4200_0000..0x4300_0000).contains(&address)
}

struct Segment {
    address: u32,
    data: Vec<u8>,
}

/// The sections with code and data, at the addresses where the bootloader should put them.
fn sections(elf: &[u8]) -> Option<Vec<Segment>> {
    // A 32-bit little-endian program for RISC-V.
    if elf.get(..6)? != b"\x7fELF\x01\x01" || u16_at(elf, 18)? != 243 {
        return None;
    }
    let table = |offset, size, count| {
        let (start, size) = (u32_at(elf, offset)? as usize, u16_at(elf, size)?);
        Some((0..u16_at(elf, count)?).map(move |i| start.saturating_add(i * size)))
    };
    let mut programs = Vec::new();
    for at in table(28, 42, 44)? {
        if u32_at(elf, at)? == 1 {
            programs.push((u32_at(elf, at + 8)?, u32_at(elf, at + 12)?, u32_at(elf, at + 20)?));
        }
    }
    let mut found = Vec::new();
    for at in table(32, 46, 48)? {
        let [kind, flags, address, offset, size] = [4, 8, 12, 16, 20].map(|field| u32_at(elf, at + field));
        let (address, offset, size) = (address?, offset? as usize, size? as usize);
        // Contents, or the list of constructors.
        if !matches!(kind?, 1 | 14) || [flags? as usize, address as usize, offset, size].contains(&0) {
            continue;
        }
        let data = elf.get(offset..offset.checked_add(size)?)?.to_vec();
        // Data that the program copies out of the flash itself stays at the address where it runs.
        let load = programs
            .iter()
            .find_map(|&(run, load, size)| Some(address.checked_sub(run)?).filter(|i| *i < size)?.checked_add(load));
        let address = load.filter(|a| !in_flash(*a)).unwrap_or(address);
        // The end, filled up to a whole word, must still be an address.
        address.checked_add(u32::try_from(size).ok()?)?.checked_add(4)?;
        found.push(Segment { address, data });
    }
    Some(found)
}

/// Joins neighbours and fills every part up to whole words, as the bootloader requires.
fn merge(mut parts: Vec<Segment>) -> Option<Vec<Segment>> {
    parts.sort_by_key(|s| s.address);
    let mut merged: Vec<Segment> = Vec::new();
    for part in parts {
        if let Some(last) = merged.last_mut() {
            let gap = (part.address - last.address) as usize;
            if gap <= last.data.len().next_multiple_of(4) {
                // Two parts in the same place cannot both be right.
                if gap < last.data.len() {
                    return None;
                }
                last.data.resize(gap, 0);
                last.data.extend(part.data);
                continue;
            }
        }
        merged.push(part);
    }
    for part in &mut merged {
        part.data.resize(part.data.len().next_multiple_of(4), 0);
    }
    Some(merged)
}

/// The program as the bootloader reads it. `size` is the code of the flash size.
fn application(elf: &[u8], model: &str, size: u8) -> Result<Vec<u8>, Bad> {
    let (mut flash, mut ram): (Vec<_>, Vec<_>) =
        sections(elf).ok_or("file")?.into_iter().partition(|s| in_flash(s.address));
    (flash, ram) = (merge(flash).ok_or("file")?, merge(ram).ok_or("file")?);

    // The description of the program must come first.
    let described = flash.iter().position(|s| s.data.starts_with(&0xabcd_5432_u32.to_le_bytes())).ok_or("file")?;
    flash[..=described].rotate_right(1);
    let about = flash[0].data.get_mut(..256).ok_or("file")?;
    if about[48..80].split(|b| *b == 0).next() != Some(model.as_bytes()) {
        return Err("model");
    }
    // Zero means that the page size follows from the addresses.
    if !matches!(about[180], 0 | 16) {
        return Err("file");
    }
    about[144..176].copy_from_slice(&sha256(&[elf]));

    let mut out = BOOTLOADER[..HEADER].to_vec();
    out[3] = out[3] & 0x0f | size << 4;
    out[4..8].copy_from_slice(&u32_at(elf, 24).ok_or("file")?.to_le_bytes());
    let mut count = 0u32;
    let mut checksum = 0xef;
    let mut save = |out: &mut Vec<u8>, address: u32, data: &[u8]| {
        out.extend(address.to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        checksum = data.iter().fold(checksum, |sum, b| sum ^ b);
        count += 1;
        if out.len() > SLOT { Err("file") } else { Ok(()) }
    };
    let mut ram = ram.into_iter().peekable();
    for mut part in flash {
        // The offset in the file and the address must be the same within a page.
        loop {
            let gap = (part.address as usize - 8).wrapping_sub(out.len()) % PAGE;
            if gap == 0 {
                break;
            }
            let gap = if gap > 8 { gap - 8 } else { gap + PAGE - 8 };
            // Parts for the memory fill the gaps, so that the program takes less space.
            match ram.peek_mut().filter(|_| gap > 8) {
                Some(next) if next.data.len() > gap => {
                    let rest = next.data.split_off(gap);
                    save(&mut out, next.address, &next.data)?;
                    next.address += gap as u32;
                    next.data = rest;
                }
                Some(_) => {
                    let next = ram.next().ok_or("file")?;
                    save(&mut out, next.address, &next.data)?;
                }
                None => save(&mut out, 0, &vec![0; gap])?,
            }
        }
        // The bootloader does not map a last page that holds less than this.
        let last = (out.len() + 8 + part.data.len()) % PAGE;
        if last < 0x24 {
            part.data.resize(part.data.len() + 0x24 - last, 0);
        }
        save(&mut out, part.address, &part.data)?;
    }
    for part in ram {
        save(&mut out, part.address, &part.data)?;
    }
    out.resize(out.len() + 15 - out.len() % 16, 0);
    out.push(checksum);
    out[1] = u8::try_from(count).map_err(|_| "file")?;
    let hash = sha256(&[&out]);
    out.extend(hash);
    if out.len() > SLOT { Err("file") } else { Ok(out) }
}

fn bootloader(size: u8) -> Vec<u8> {
    let mut out = BOOTLOADER.to_vec();
    out[3] = out[3] & 0x0f | size << 4;
    // The header is a part of what the hash at the end covers.
    let end = out.len() - 32;
    let hash = sha256(&[&out[..end]]);
    out[end..].copy_from_slice(&hash);
    out
}

/// The same table that `tools/flash.sh` writes.
fn partitions() -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for line in include_str!("../../firmware/partitions.csv").lines().filter(|l| !l.starts_with('#')) {
        let mut fields = line.split(',').map(str::trim);
        let name = fields.next()?;
        let (kind, subtype) = match (fields.next()?, fields.next()?) {
            ("data", "ota") => (1, 0),
            ("data", "phy") => (1, 1),
            ("data", "undefined") => (1, 6),
            ("app", slot) => (0, 0x10 + slot.strip_prefix("ota_")?.parse::<u8>().ok()?),
            _ => return None,
        };
        out.extend([0xaa, 0x50, kind, subtype]);
        for _ in 0..2 {
            out.extend(u32::from_str_radix(fields.next()?.strip_prefix("0x")?, 16).ok()?.to_le_bytes());
        }
        out.extend(name.bytes().chain([0; 20]).take(20));
    }
    let hash = md5(&out);
    out.extend([0xeb, 0xeb]);
    out.extend([0xff; 14]);
    out.extend(hash);
    out.resize(0xc00, 0xff);
    Some(out)
}

/// Everything that a full installation writes, with the addresses. The owner's settings are not there.
pub fn full(elf: &[u8], model: &str, size: u8) -> Result<[(u32, Vec<u8>); 4], Bad> {
    Ok([
        // An empty choice of the slot means the first one.
        (0xd000, vec![0xff; 0x2000]),
        (0, bootloader(size)),
        (0x8000, partitions().ok_or("failure")?),
        (0x10000, application(elf, model, size)?),
    ])
}

/// The chip can tell only this sum of what it has written. It finds mistakes and protects from nobody.
pub fn md5(data: &[u8]) -> [u8; 16] {
    const TURNS: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let constants: [u32; 64] = std::array::from_fn(|i| (((i + 1) as f64).sin().abs() * 4294967296.0) as u32);
    let mut state = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    let mut padded = data.to_vec();
    padded.push(0x80);
    padded.resize((padded.len() + 8).next_multiple_of(64) - 8, 0);
    padded.extend((data.len() as u64 * 8).to_le_bytes());
    for block in padded.as_chunks::<64>().0 {
        let [mut a, mut b, mut c, mut d] = state;
        for (i, constant) in constants.iter().enumerate() {
            let (mix, word) = match i / 16 {
                0 => (b & c | !b & d, i),
                1 => (d & b | !d & c, 5 * i + 1),
                2 => (b ^ c ^ d, 3 * i + 5),
                _ => (c ^ (b | !d), 7 * i),
            };
            let word = u32_at(block, word % 16 * 4).unwrap_or(0);
            let sum = a.wrapping_add(mix).wrapping_add(*constant).wrapping_add(word);
            (a, d, c, b) = (d, c, b, b.wrapping_add(sum.rotate_left(TURNS[i / 16][i % 4])));
        }
        for (total, new) in state.iter_mut().zip([a, b, c, d]) {
            *total = total.wrapping_add(new);
        }
    }
    let mut out = [0; 16];
    for (bytes, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *bytes = word.to_le_bytes();
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::{fs, process::Command};
    use watra_flash::{flash::boards, store::hex};

    /// A small program: its description, code in the flash and data for the memory.
    pub fn program(model: &str) -> Vec<u8> {
        let mut about = vec![0; 256];
        about[..4].copy_from_slice(&0xabcd_5432_u32.to_le_bytes());
        about[48..48 + model.len()].copy_from_slice(model.as_bytes());
        let parts = [(0x4200_0020u32, about), (0x4201_0100, vec![7; 999]), (0x4080_0000, vec![9; 70_001])];
        let mut elf = vec![0; 52];
        elf[..6].copy_from_slice(b"\x7fELF\x01\x01");
        elf[18] = 243;
        elf[24..28].copy_from_slice(&0x4200_0120u32.to_le_bytes());
        let mut table = Vec::new();
        for (address, data) in parts {
            for field in [0, 1, 2, address, elf.len() as u32, data.len() as u32, 0, 0, 0, 0] {
                table.extend(field.to_le_bytes());
            }
            elf.extend(data);
        }
        let start = elf.len() as u32;
        elf[32..36].copy_from_slice(&start.to_le_bytes());
        elf[46] = 40;
        elf[48] = 3;
        elf.extend(table);
        elf
    }

    #[test]
    fn sums_match_the_standard() {
        // RFC 1321, and lengths around the end of a block.
        for (text, sum) in [
            ("", "d41d8cd98f00b204e9800998ecf8427e"),
            ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
            (&"1234567890".repeat(8), "57edf4a22be3c955ac49da2e2107b67a"),
        ] {
            assert_eq!(hex(&md5(text.as_bytes())), sum);
        }
    }

    #[test]
    fn the_image_is_what_the_bootloader_expects() {
        let image = application(&program("Model"), "Model", 2).unwrap();
        let (body, hash) = image.split_at(image.len() - 32);
        assert_eq!(hash, sha256(&[body]));
        let (mut at, mut sum, mut memory) = (HEADER, 0xef, Vec::<u8>::new());
        for _ in 0..image[1] {
            let (address, size) = (u32_at(&image, at).unwrap(), u32_at(&image, at + 4).unwrap() as usize);
            at += 8;
            if in_flash(address) {
                assert_eq!(address as usize % PAGE, at % PAGE);
            } else if address != 0 {
                assert_eq!(address as usize, 0x4080_0000 + memory.len());
                memory.extend(&image[at..at + size]);
            }
            sum = image[at..at + size].iter().fold(sum, |sum, b| sum ^ b);
            at += size;
        }
        assert_eq!(memory[..70_001], [9; 70_001]);
        assert_eq!((at / 16 + 1) * 16, body.len());
        assert_eq!(*body.last().unwrap(), sum);
    }

    #[test]
    fn a_damaged_file_is_refused_and_never_breaks_the_program() {
        let good = program("Model");
        assert_eq!(full(&good, "Other", 2).unwrap_err(), "model");
        for len in (0..200).chain([good.len() - 41, good.len() - 120]) {
            assert!(full(&good[..len], "Model", 2).is_err());
        }
        // Any field of the header and of the tables may hold anything.
        for at in (0..52).chain(good.len() - 120..good.len()) {
            for value in [0, 1, 0x7f, 0x80, 0xff] {
                let mut bad = good.clone();
                bad[at] = value;
                let _ = full(&bad, "Model", 2);
                bad[at & !3..][..4].fill(value);
                let _ = full(&bad, "Model", 2);
            }
        }
    }

    #[test]
    #[ignore = "requires local firmware builds and espflash"]
    fn images_are_the_same_as_those_of_espflash() {
        for (board, model) in boards() {
            let elf = format!("../firmware/target/{board}/riscv32imac-unknown-none-elf/release/watra-esp32c6");
            let bytes = fs::read(&elf).unwrap();
            assert_eq!(full(&bytes, "wrong model", 2).unwrap_err(), "model");
            for (code, size) in [(2, "4mb"), (3, "8mb")] {
                let out = std::env::temp_dir().join(format!("watra-{board}-{size}.bin"));
                let status = Command::new("espflash")
                    .args(["save-image", "--chip", "esp32c6", "--merge", "--skip-padding", "--flash-size", size])
                    .args(["--partition-table", "../firmware/partitions.csv", "--target-app-partition", "ota_0", &elf])
                    .arg(&out)
                    .status();
                assert!(status.unwrap().success());
                let expected = fs::read(&out).unwrap();
                let _ = fs::remove_file(out);
                let [choice, parts @ ..] = full(&bytes, model, code).unwrap();
                assert_eq!(choice, (0xd000, vec![0xff; 0x2000]));
                for (address, data) in parts {
                    assert!(expected[address as usize..][..data.len()] == data, "{board} {size} {address:#x}");
                }
                assert_eq!(expected.len() % 16, 0);
            }
        }
    }
}
