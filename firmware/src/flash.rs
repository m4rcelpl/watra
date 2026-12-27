//! The two settings sectors, at `watra_cfg` in partitions.csv.

use alloc::{vec, vec::Vec};
use esp_hal::{
    Blocking,
    flash::{Config, Flash},
    peripherals::FLASH,
};
use watra_node::config::{self, SECTOR};

const START: u32 = 0x9000;

pub struct Sectors(Flash<'static, Blocking>);

impl Sectors {
    pub fn new(flash: FLASH<'static>) -> Self {
        Self(Flash::new(flash, Config::default()).expect("flash size is known"))
    }
}

fn address(sector: usize) -> u32 {
    START + (sector * SECTOR) as u32
}

impl config::Flash for Sectors {
    fn read(&mut self, sector: usize, buf: &mut [u8]) {
        let mut words = vec![0u32; buf.len().div_ceil(4)];
        // On an error the buffer stays zero, which is not valid settings.
        let _ = self.0.read(address(sector), &mut words);
        for (chunk, word) in buf.chunks_mut(4).zip(words) {
            chunk.copy_from_slice(&word.to_le_bytes()[..chunk.len()]);
        }
    }

    fn erase(&mut self, sector: usize) {
        let start = address(sector);
        // Safety: the range is inside `watra_cfg`, which holds no code and is not memory mapped.
        unsafe { self.0.erase(start, start + SECTOR as u32) }.expect("sector is in range");
    }

    fn write(&mut self, sector: usize, data: &[u8]) {
        let words: Vec<u32> = data.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect();
        assert!(data.len() <= SECTOR);
        // Safety: as in `erase`.
        unsafe { self.0.write(address(sector), &words) }.expect("sector is erased and in range");
    }
}

// watra_log follows both application slots. Never address it through the settings API.
const LOG: u32 = 0x3f0000;
impl watra_node::history::Storage for Sectors {
    fn load(&mut self, sector: u32, word: usize, data: &mut [u32]) -> bool {
        sector < 16
            && word + data.len() <= SECTOR / 4
            && self.0.read(LOG + sector * SECTOR as u32 + word as u32 * 4, data).is_ok()
    }
    fn put(&mut self, sector: u32, word: usize, data: &[u32]) -> bool {
        if sector >= 16 || word + data.len() > SECTOR / 4 {
            return false;
        }
        // Safety: the checked range lies entirely in the unmapped history partition.
        unsafe { self.0.write(LOG + sector * SECTOR as u32 + word as u32 * 4, data) }.is_ok()
    }
    fn clear(&mut self, sector: u32) -> bool {
        if sector >= 16 {
            return false;
        }
        let start = LOG + sector * SECTOR as u32;
        // Safety: only a complete sector of the unmapped history partition is erased.
        unsafe { self.0.erase(start, start + SECTOR as u32) }.is_ok()
    }
}
