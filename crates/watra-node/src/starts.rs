//! Keeps a radio that crashes the device at its start from taking the other links with it.
//!
//! The driver panics or hangs when a radio does not start, and nobody can catch that: the device
//! restarts. So it counts the attempt before it makes it, in memory that survives the restart, and
//! forgets it once the radio runs. An attempt that is still counted after a restart has failed. Then
//! that radio waits while everything else works, longer after every failure.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Radio {
    Wifi,
    Bluetooth,
}

/// The first wait. Every attempt that fails costs a restart, which turns all outputs off.
const WAIT_MS: u64 = 60_000;
/// Doubles this often at most, up to 17 hours.
const LONGEST: u8 = 10;

/// Failed attempts in a row, for each [`Radio`].
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Starts([u8; 2]);

impl Starts {
    /// Reads what [`Starts::keep`] returned. Anything else counts as no failure, because other
    /// firmware may have used the same memory.
    pub fn load([word, check]: [u32; 2]) -> Self {
        let [wifi, bluetooth, rest @ ..] = word.to_le_bytes();
        if check == !word && rest == [0; 2] { Self([wifi, bluetooth]) } else { Self::default() }
    }

    pub fn keep(self) -> [u32; 2] {
        let word = u32::from_le_bytes([self.0[0], self.0[1], 0, 0]);
        [word, !word]
    }

    /// When the radio may start, in milliseconds since the start of the device.
    pub fn due_at(self, radio: Radio) -> u64 {
        match self.0[radio as usize] {
            0 => 0,
            n => WAIT_MS << (n - 1).min(LONGEST),
        }
    }

    pub fn attempt(&mut self, radio: Radio) {
        let failed = &mut self.0[radio as usize];
        *failed = failed.saturating_add(1);
    }

    pub fn success(&mut self, radio: Radio) {
        self.0[radio as usize] = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::{Radio::*, *};

    /// Restarts in the middle of an attempt.
    fn crash(mut s: Starts, radio: Radio) -> Starts {
        s.attempt(radio);
        Starts::load(s.keep())
    }

    #[test]
    fn only_the_radio_that_failed_waits() {
        let s = crash(Starts::default(), Wifi);
        assert_eq!((s.due_at(Wifi), s.due_at(Bluetooth)), (WAIT_MS, 0));
        let s = crash(s, Bluetooth);
        assert_eq!((s.due_at(Wifi), s.due_at(Bluetooth)), (WAIT_MS, WAIT_MS));
    }

    #[test]
    fn every_failure_makes_the_wait_longer_up_to_a_limit() {
        let mut s = Starts::default();
        let mut last = 0;
        for _ in 0..=LONGEST {
            s = crash(s, Bluetooth);
            assert!(s.due_at(Bluetooth) > last);
            last = s.due_at(Bluetooth);
        }
        for _ in 0..300 {
            s = crash(s, Bluetooth);
            assert_eq!(s.due_at(Bluetooth), last);
        }
        assert_eq!(s.due_at(Wifi), 0);
    }

    #[test]
    fn a_radio_that_runs_is_forgiven() {
        let mut s = crash(crash(Starts::default(), Wifi), Bluetooth);
        s.attempt(Wifi);
        s.success(Wifi);
        let s = Starts::load(s.keep());
        assert_eq!((s.due_at(Wifi), s.due_at(Bluetooth)), (0, WAIT_MS));
    }

    #[test]
    fn foreign_memory_blocks_nothing() {
        let kept = crash(Starts::default(), Wifi).keep();
        for words in [[0; 2], [u32::MAX; 2], [1, 1], [kept[0] ^ 2, kept[1]], [0x0100_0001, !0x0100_0001]] {
            assert_eq!(Starts::load(words), Starts::default(), "{words:x?}");
        }
    }
}
