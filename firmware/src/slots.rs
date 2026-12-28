//! The two places for firmware, from partitions.csv. The rules are in [`watra_node::slots`].

use alloc::{vec, vec::Vec};
use esp_hal::{
    Blocking,
    flash::{Config, Flash, flash_mmu_entry_offset},
    peripherals::FLASH,
};
use watra_node::slots::{self, Entry, Start};

const OTADATA: u32 = 0xd000;
const SECTOR: u32 = 4096;
const SLOTS: [u32; 2] = [0x1_0000, 0x20_0000];
pub const SIZE: u32 = 0x1f_0000;
/// Where the chip shows the flash to the processor, and in pieces of what size.
const MAPPED: u32 = 0x4200_0000;
const PAGE: u32 = 0x1_0000;

type Chip = Flash<'static, Blocking>;
struct Entries<'a>(&'a mut Chip);

fn address(entry: usize) -> u32 {
    OTADATA + (entry as u32 & 1) * SECTOR
}

impl slots::Flash for Entries<'_> {
    fn read(&mut self, entry: usize) -> Option<Entry> {
        let mut words = [0; 8];
        // One bad moment would cost a restart, because not knowing counts as a trial.
        (0..3).any(|_| self.0.read(address(entry), &mut words).is_ok()).then_some(words)
    }
    fn write(&mut self, entry: usize, word: usize, value: u32) -> bool {
        // Safety: `otadata` holds no code and is not memory mapped.
        unsafe { self.0.write(address(entry) + word as u32 % 8 * 4, &[value]) }.is_ok()
    }
    fn erase(&mut self, entry: usize) -> bool {
        let start = address(entry);
        // Safety: as in `write`, and it is exactly one sector.
        unsafe { self.0.erase(start, start + SECTOR) }.is_ok()
    }
}

/// The place that this code runs from. Not what `otadata` says: after a damaged image that is wrong.
fn running() -> Option<usize> {
    let here = start as *const () as u32;
    let offset = flash_mmu_entry_offset(here.checked_sub(MAPPED)? / PAGE)?;
    SLOTS.iter().position(|s| (*s..*s + SIZE).contains(&offset))
}

/// Goes back to the older firmware if this one had its chance. Returns whether it has it now.
///
/// # Safety
/// Nothing else may use the flash meanwhile.
pub unsafe fn start() -> bool {
    // Safety: the caller promises that this is the only user.
    let flash = Flash::new(unsafe { FLASH::steal() }, Config::default());
    let (Ok(mut flash), Some(running)) = (flash, running()) else { return false };
    match slots::start(&mut Entries(&mut flash), running) {
        Start::Proven => false,
        Start::Trial => true,
        Start::Back => esp_hal::system::software_reset(),
    }
}

/// The address of `size` bytes in the place that does not run.
fn other(offset: u32, size: u32) -> Option<u32> {
    let slot = SLOTS[running()? ^ 1];
    offset.checked_add(size).is_some_and(|end| end <= SIZE).then(|| slot + offset)
}

pub fn erase(flash: &mut Chip, offset: u32) -> bool {
    let Some(running) = running() else { return false };
    if offset == 0 && !slots::hold(&mut Entries(flash), running) {
        return false;
    }
    let Some(start) = other(offset, SECTOR) else { return false };
    // Safety: nothing runs from the other place, and the boot loader maps only the one that runs.
    unsafe { flash.erase(start, start + SECTOR) }.is_ok()
}

pub fn write(flash: &mut Chip, offset: u32, data: &[u8]) -> bool {
    let Some(start) = other(offset, data.len() as u32) else { return false };
    let words: Vec<u32> = data.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect();
    let mut written = vec![0; words.len()];
    // Safety: as in `erase`.
    unsafe { flash.write(start, &words) }.is_ok() && flash.read(start, &mut written).is_ok() && written == words
}

pub fn select(flash: &mut Chip) -> bool {
    running().is_some_and(|running| slots::select(&mut Entries(flash), running))
}

pub fn confirm(flash: &mut Chip) -> bool {
    running().is_some_and(|running| slots::confirm(&mut Entries(flash), running))
}
