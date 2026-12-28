//! The two places for firmware, from partitions.csv. The rules are in [`watra_node::slots`].

use esp_hal::{
    Blocking,
    flash::{Config, Flash, flash_mmu_entry_offset},
    peripherals::FLASH,
};
use watra_node::slots::{self, Entry, Start};

const OTADATA: u32 = 0xd000;
const SECTOR: u32 = 4096;
const SLOTS: [u32; 2] = [0x1_0000, 0x20_0000];
const SLOT_SIZE: u32 = 0x1f_0000;
/// Where the chip shows the flash to the processor, and in pieces of what size.
const MAPPED: u32 = 0x4200_0000;
const PAGE: u32 = 0x1_0000;

struct Entries(Flash<'static, Blocking>);

fn address(entry: usize) -> u32 {
    OTADATA + (entry as u32 & 1) * SECTOR
}

impl slots::Flash for Entries {
    fn read(&mut self, entry: usize) -> Option<Entry> {
        let mut words = [0; 8];
        self.0.read(address(entry), &mut words).ok().map(|()| words)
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
    SLOTS.iter().position(|s| (*s..*s + SLOT_SIZE).contains(&offset))
}

/// Goes back to the older firmware if this one had its chance. Returns whether it has it now.
///
/// # Safety
/// Nothing else may use the flash meanwhile.
pub unsafe fn start() -> bool {
    // Safety: the caller promises that this is the only user.
    let flash = Flash::new(unsafe { FLASH::steal() }, Config::default());
    let (Ok(flash), Some(running)) = (flash, running()) else { return false };
    match slots::start(&mut Entries(flash), running) {
        Start::Proven => false,
        Start::Trial => true,
        Start::Back => esp_hal::system::software_reset(),
    }
}
