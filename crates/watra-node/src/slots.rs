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
    let (at, entry) = match on_trial(flash, running) {
        Ok(Some(entry)) => entry,
        Ok(None) => return Start::Proven,
        // Not knowing is no proof. Proven firmware only restarts once more, and new firmware must not
        // stay just because of this.
        Err(Unread) => return Start::Trial,
    };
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
    let at = match on_trial(flash, running) {
        Ok(Some((at, _))) => at,
        Ok(None) => return true,
        Err(Unread) => return false,
    };
    flash.write(at, STATE, VALID) && flash.read(at).is_some_and(|e| e[STATE] == VALID)
}

/// Makes sure that the running image is the selected one. Call before the other place changes: after a
/// damaged image an entry may still point there, and whatever comes next would start without a trial.
pub fn hold(flash: &mut impl Flash, running: usize) -> bool {
    match newest(flash) {
        Err(Unread) => false,
        Ok(Some((_, e))) if slot(e[NUMBER]) == running => e[STATE] == VALID,
        Ok(other) => {
            let (at, number) = other.map_or((1, 0), |(at, e)| (at, e[NUMBER]));
            put(flash, at ^ 1, number, running, VALID)
        }
    }
}

/// Selects the image in the other place, on trial. The entry of the running one stays, as the way back.
pub fn select(flash: &mut impl Flash, running: usize) -> bool {
    match newest(flash) {
        Ok(Some((at, e))) if slot(e[NUMBER]) == running && e[STATE] == VALID => {
            put(flash, at ^ 1, e[NUMBER], running ^ 1, EMPTY)
        }
        _ => false,
    }
}

/// Writes an entry that is newer than `number`.
fn put(flash: &mut impl Flash, at: usize, number: u32, to: usize, state: u32) -> bool {
    // Two in a row belong to different places. The last number of all means that the entry is empty.
    let mut next = [1, 2].into_iter().filter_map(|n| number.checked_add(n));
    let Some(number) = next.find(|n| slot(*n) == to && *n != EMPTY) else { return false };
    let mut entry = [EMPTY; 8];
    (entry[NUMBER], entry[STATE], entry[CRC]) = (number, state, crc(number));
    // The CRC comes last, because nobody follows an entry without it.
    flash.erase(at)
        && [STATE, NUMBER, CRC].into_iter().all(|w| entry[w] == EMPTY || flash.write(at, w, entry[w]))
        && flash.read(at) == Some(entry)
}

fn slot(number: u32) -> usize {
    number.wrapping_sub(1) as usize % 2
}

/// The entry of the running image, if that is still on trial. After a damaged image the boot loader
/// starts the other one and leaves the entry alone, and then it says nothing about us.
fn on_trial(flash: &mut impl Flash, running: usize) -> Result<Option<(usize, Entry)>, Unread> {
    Ok(newest(flash)?.filter(|(_, e)| slot(e[NUMBER]) == running && e[STATE] != VALID))
}

/// An entry that could not be read may say anything.
struct Unread;

/// The entry that the boot loader follows, by its own rules.
fn newest(flash: &mut impl Flash) -> Result<Option<(usize, Entry)>, Unread> {
    let valid = |e: &Entry| e[NUMBER] != EMPTY && !matches!(e[STATE], INVALID | ABORTED) && e[CRC] == crc(e[NUMBER]);
    let entries = [(0, flash.read(0).ok_or(Unread)?), (1, flash.read(1).ok_or(Unread)?)];
    Ok(entries.into_iter().filter(|(_, e)| valid(e)).max_by_key(|(_, e)| e[NUMBER]))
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
        /// This entry cannot be read.
        unread: Option<usize>,
        /// The power goes out after this many changes.
        power: usize,
    }

    impl Flash for Chip {
        fn read(&mut self, entry: usize) -> Option<Entry> {
            (self.unread != Some(entry)).then(|| self.entries[entry])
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
            Self { entries, intact: [true; 2], worn: false, unread: None, power: usize::MAX }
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
            let slot = newest(self).ok().flatten().map_or(0, |(_, e)| slot(e[NUMBER]));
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

    /// Writes a new image to the other place, as an update does.
    fn update(c: &mut Chip, running: usize) -> bool {
        if !hold(c, running) {
            return false;
        }
        c.intact[running ^ 1] = true;
        select(c, running)
    }

    #[test]
    fn an_update_starts_on_trial_and_leaves_a_way_back() {
        for running in [0, 1] {
            let mut proven = Chip::updated(running);
            assert!(start(&mut proven, running) == Start::Trial && confirm(&mut proven, running));
            // Only one place was ever used, or the entry points to an image that is damaged.
            let mut empty = proven.clone();
            empty.entries = [[EMPTY; 8]; 2];
            let mut damaged = Chip::updated(running ^ 1);
            confirm(&mut damaged, running ^ 1);
            for mut before in [proven, empty, damaged] {
                before.intact[running ^ 1] = false;
                assert_eq!((before.boot(), start(&mut before, running)), (running, Start::Proven));
                // With a power cut after every single change.
                for power in 0..12 {
                    let mut c = before.clone();
                    c.power = power;
                    let done = update(&mut c, running);
                    let new = c.boot();
                    assert!(new != running || !done, "{power}");
                    if new != running {
                        assert_eq!(start(&mut c, new), Start::Trial, "{power}");
                        assert_eq!((c.boot(), start(&mut c, new)), (new, Start::Back));
                    }
                    assert_eq!((c.boot(), start(&mut c, running)), (running, Start::Proven));
                    // And it still can be updated.
                    assert!(update(&mut c, running) && c.boot() == running ^ 1);
                }
            }
        }
    }

    #[test]
    fn an_image_on_trial_keeps_its_way_back() {
        let mut c = Chip::updated(1);
        start(&mut c, 1);
        let before = c.entries;
        assert!(!hold(&mut c, 1) && !select(&mut c, 1));
        assert_eq!(c.entries, before);
        c.entries = [entry(u32::MAX - 1, VALID), [EMPTY; 8]];
        assert!(!select(&mut c, slot(u32::MAX - 1)));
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
    fn an_entry_that_cannot_be_read_proves_nothing() {
        for entry in [0, 1] {
            let mut c = Chip::updated(1);
            c.unread = Some(entry);
            let before = c.entries;
            assert_eq!(start(&mut c, 1), Start::Trial);
            assert!(!confirm(&mut c, 1) && !hold(&mut c, 0) && !select(&mut c, 0));
            assert_eq!(c.entries, before);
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
