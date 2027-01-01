//! Keeps the count of wrong passwords while the device sleeps or restarts.
//!
//! A device that saves power starts anew every few minutes, and a count that starts with it would give
//! everybody a few free guesses each time. So it stays in memory that survives this. Only without power it
//! is lost, and for that somebody has to be at the device.

/// Ways in that have a password: [`crate::Place::Home`], `Internet` and `Bluetooth`.
pub const WAYS: usize = 3;

/// What the platform keeps: a word for each way, and one to check them.
pub type Kept = [u32; WAYS + 1];

/// Wrong passwords in a row, and how long the way in stays closed from now on.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Tries {
    pub failures: u32,
    pub pause_ms: u64,
}

fn check(words: &[u32]) -> u32 {
    !words.iter().fold(0x5761_7472, |sum: u32, w| sum.rotate_left(5) ^ w)
}

/// Reads what [`keep`] returned. Anything else counts as no failure, because other firmware may have used
/// the same memory.
pub fn load(kept: Kept) -> [Tries; WAYS] {
    let [words @ .., last] = kept;
    if last != check(&words) {
        return Default::default();
    }
    words.map(|w| Tries { failures: w >> 16, pause_ms: u64::from(w & 0xffff) * 1000 })
}

pub fn keep(tries: [Tries; WAYS]) -> Kept {
    let mut kept = [0; WAYS + 1];
    for (word, t) in kept.iter_mut().zip(tries) {
        *word = t.failures.min(0xffff) << 16 | t.pause_ms.div_ceil(1000).min(0xffff) as u32;
    }
    kept[WAYS] = check(&kept[..WAYS]);
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_kept_comes_back() {
        let t = |failures, pause_ms| Tries { failures, pause_ms };
        let tries = [t(0, 0), t(7, 3_600_000), t(5, 1)];
        assert_eq!(load(keep(tries)), [t(0, 0), t(7, 3_600_000), t(5, 1000)]);
        assert_eq!(load(keep([t(u32::MAX, u64::MAX); 3])), [t(0xffff, 0xffff * 1000); 3]);
        for bit in 0..128 {
            let mut other = keep(tries);
            other[bit / 32] ^= 1 << (bit % 32);
            assert_eq!(load(other), [Tries::default(); 3]);
        }
        assert_eq!((load([0; 4]), load([u32::MAX; 4])), Default::default());
    }
}
