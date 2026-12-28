//! Which of the two firmware images starts, and the way back from a new one that does not work.
//!
//! The boot loader takes the image that the newest entry in `otadata` names. It notices a damaged
//! image, but not one that crashes later, so the firmware itself has to give up its place:
//! - a new entry is on trial, which leaves its state empty,
//! - the first start marks the entry as tried,
//! - whoever finds the new firmware working confirms it, and the state says so for good,
//! - a second start without that erases the entry. Then the older one counts again.
//!
//! Marks only clear bits, so they need no erase and a power cut never leaves half an entry.

/// `[number][20 bytes that the boot loader ignores][state][CRC of the number]`
pub type Entry = [u32; 8];
const NUMBER: usize = 0;
const TRIED: usize = 1;
const STATE: usize = 6;
const CRC: usize = 7;

const EMPTY: u32 = u32::MAX;
/// States as the boot loader knows them. It never starts the last two.
const VALID: u32 = 2;
const INVALID: u32 = 3;
const ABORTED: u32 = 4;

/// The two sectors of `otadata`, 0 and 1.
pub trait Flash {
    fn read(&mut self, entry: usize) -> Option<Entry>;
    /// Only clears bits.
    fn write(&mut self, entry: usize, word: usize, value: u32) -> bool;
    fn erase(&mut self, entry: usize) -> bool;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Start {
    Proven,
    /// The first start of a new image. The next one is its end, unless somebody confirms it.
    Trial,
    /// The older image is selected again, so restart at once.
    Back,
}

/// Call before anything that could go wrong. `running` is the slot of this image.
pub fn start(flash: &mut impl Flash, running: usize) -> Start {
    let Some((at, entry)) = on_trial(flash, running) else { return Start::Proven };
    // A start that leaves no mark could be repeated forever, so it does not count as the first.
    let first = entry[TRIED] == EMPTY && flash.write(at, TRIED, 0);
    if first && flash.read(at).is_some_and(|e| e[TRIED] == 0) {
        return Start::Trial;
    }
    // Without the erase a restart would only end up here again.
    if flash.erase(at) { Start::Back } else { Start::Trial }
}

/// Keeps the running image. Returns false when that is not certain.
pub fn confirm(flash: &mut impl Flash, running: usize) -> bool {
    let Some((at, _)) = on_trial(flash, running) else { return true };
    flash.write(at, STATE, VALID) && flash.read(at).is_some_and(|e| e[STATE] == VALID)
}

/// The entry of the running image, if that is still on trial. After a damaged image the boot loader
/// starts the other one and leaves the entry alone, and then it says nothing about us.
fn on_trial(flash: &mut impl Flash, running: usize) -> Option<(usize, Entry)> {
    let (at, entry) = newest(flash)?;
    let slot = entry[NUMBER].wrapping_sub(1) as usize % 2;
    (slot == running && entry[STATE] != VALID).then_some((at, entry))
}

/// The entry that the boot loader follows, by its own rules.
fn newest(flash: &mut impl Flash) -> Option<(usize, Entry)> {
    let valid = |e: &Entry| e[NUMBER] != EMPTY && !matches!(e[STATE], INVALID | ABORTED) && e[CRC] == crc(e[NUMBER]);
    let entries = [0, 1].map(|at| flash.read(at).filter(valid).map(|e| (at, e)));
    entries.into_iter().flatten().max_by_key(|(_, e)| e[NUMBER])
}

/// CRC-32 of the four bytes, but starting from zero.
fn crc(number: u32) -> u32 {
    !(0..32).fold(number, |c, _| c >> 1 ^ if c & 1 == 1 { 0xedb8_8320 } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `otadata` and what the boot loader does with it.
    #[derive(Clone)]
    struct Chip {
        entries: [Entry; 2],
        /// Images that pass the check of the boot loader.
        intact: [bool; 2],
        worn: bool,
        /// The power goes out after this many changes.
        power: usize,
    }

    impl Flash for Chip {
        fn read(&mut self, entry: usize) -> Option<Entry> {
            Some(self.entries[entry])
        }
        fn write(&mut self, entry: usize, word: usize, value: u32) -> bool {
            self.change(|c| c.entries[entry][word] &= value)
        }
        fn erase(&mut self, entry: usize) -> bool {
            self.change(|c| c.entries[entry] = [EMPTY; 8])
        }
    }

    impl Chip {
        /// The old image in one slot, and a new one on trial in the other.
        fn updated(new: usize) -> Self {
            let old = new as u32 ^ 1;
            let mut entries = [entry(old + 1, VALID), entry(old + 2, EMPTY)];
            entries.rotate_left(new);
            Self { entries, intact: [true; 2], worn: false, power: usize::MAX }
        }
        fn change(&mut self, f: impl FnOnce(&mut Self)) -> bool {
            if self.worn || self.power == 0 {
                return false;
            }
            self.power -= 1;
            f(self);
            true
        }
        /// The slot that starts.
        fn boot(&mut self) -> usize {
            self.power = usize::MAX;
            let slot = newest(self).map_or(0, |(_, e)| (e[NUMBER] as usize - 1) % 2);
            if self.intact[slot] { slot } else { slot ^ 1 }
        }
    }

    fn entry(number: u32, state: u32) -> Entry {
        [number, EMPTY, EMPTY, EMPTY, EMPTY, EMPTY, state, crc(number)]
    }

    #[test]
    fn crc_is_the_one_of_the_boot_loader() {
        // From the entries that the tools of Espressif write.
        assert_eq!([1, 2, 3, 4].map(crc), [0x4743_989a, 0x55f6_3774, 0xed4a_5011, 0x709d_68a8]);
    }

    #[test]
    fn a_new_image_gets_one_start() {
        for new in [0, 1] {
            let mut c = Chip::updated(new);
            assert_eq!((c.boot(), start(&mut c, new)), (new, Start::Trial));
            assert_eq!((c.boot(), start(&mut c, new)), (new, Start::Back));
            assert_eq!((c.boot(), start(&mut c, new ^ 1)), (new ^ 1, Start::Proven));
        }
    }

    #[test]
    fn a_confirmed_image_stays() {
        for new in [0, 1] {
            let mut c = Chip::updated(new);
            assert_eq!(start(&mut c, new), Start::Trial);
            assert!(confirm(&mut c, new));
            for _ in 0..3 {
                assert_eq!((c.boot(), start(&mut c, new)), (new, Start::Proven));
            }
            assert!(confirm(&mut c, new));
        }
    }

    #[test]
    fn a_power_cut_never_gives_a_second_chance() {
        for power in 0..3 {
            let mut c = Chip::updated(1);
            // Whatever this start wanted to write, only some of it got there.
            c.power = power;
            start(&mut c, 1);
            for _ in 0..2 {
                if c.boot() == 1 {
                    start(&mut c, 1);
                }
            }
            assert_eq!(c.boot(), 0, "{power}");
        }
    }

    #[test]
    fn an_image_judges_only_itself() {
        let mut c = Chip::updated(1);
        // The new image is damaged, so the old one runs although it is not selected.
        c.intact[1] = false;
        let before = c.entries;
        assert_eq!((c.boot(), start(&mut c, 0)), (0, Start::Proven));
        assert!(confirm(&mut c, 0));
        assert_eq!(c.entries, before);
    }

    #[test]
    fn a_board_from_the_cable_is_proven() {
        let mut c = Chip::updated(1);
        for entries in [[[EMPTY; 8]; 2], [entry(1, VALID), [EMPTY; 8]], [[0; 8]; 2]] {
            c.entries = entries;
            assert_eq!(start(&mut c, 0), Start::Proven);
            assert_eq!(c.entries, entries);
        }
    }

    #[test]
    fn worn_flash_does_not_restart_forever() {
        let mut c = Chip::updated(1);
        c.worn = true;
        assert_eq!(start(&mut c, 1), Start::Trial);
        assert!(!confirm(&mut c, 1));
    }
}
