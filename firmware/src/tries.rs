//! Where the count of wrong passwords stays during a sleep and a restart, see [`watra_node::tries`].

use esp_hal::ram;
use watra_node::tries::Kept;

/// Zero after the power was off.
#[ram(unstable(rtc_fast, persistent))]
static mut KEPT: Kept = [0; 4];

pub fn load() -> Kept {
    // Safety: only this and `keep` access KEPT, both on the main thread.
    unsafe { (&raw const KEPT).read_volatile() }
}

pub fn keep(tries: Kept) {
    // Safety: as in `load`. Volatile, because only the next start reads it.
    unsafe { (&raw mut KEPT).write_volatile(tries) };
}
