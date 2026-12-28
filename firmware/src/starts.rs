//! Starts the radios one by one. The rules are in [`watra_node::starts`].

use esp_hal::{ram, rtc_cntl::SocResetReason};
use watra_node::starts::{self, Radio};

/// Zero after the power was off.
#[ram(unstable(rtc_fast, persistent))]
static mut KEPT: [u32; 2] = [0; 2];

pub struct Starts(starts::Starts);

impl Starts {
    /// Only one of these may exist.
    pub fn open() -> Self {
        // After a sleep, or when somebody with a cable restarts the board, everything gets a new chance.
        let fresh = matches!(
            esp_hal::system::reset_reason(),
            Some(SocResetReason::CoreDeepSleep | SocResetReason::CoreUsbUart | SocResetReason::CoreUsbJtag)
        );
        // Safety: only this and `keep` access KEPT, both on the main thread.
        let kept = unsafe { (&raw const KEPT).read_volatile() };
        Self(if fresh { Default::default() } else { starts::Starts::load(kept) })
    }

    fn keep(&self) {
        // Safety: as in `open`. Volatile, because only the next start reads it.
        unsafe { (&raw mut KEPT).write_volatile(self.0.keep()) };
    }

    /// Starts the radio when its time has come. Returns whether it did. The device restarts when that
    /// fails, and then the other links work without this one. `proven` is false for new firmware on
    /// trial: it gives its place back after a crash, and the older one must not pay for that.
    pub fn run<D>(
        &mut self,
        radio: Radio,
        device: &mut Option<D>,
        now: u64,
        proven: bool,
        start: impl FnOnce(D),
    ) -> bool {
        let Some(device) = device.take_if(|_| now >= self.0.due_at(radio)) else { return false };
        self.0.attempt(radio);
        if proven {
            self.keep();
        }
        // Only tools/test-rollback.sh and tools/test-radio.sh build firmware that breaks on purpose.
        match (option_env!("WATRA_BROKEN"), radio) {
            (Some("wifi-hang"), Radio::Wifi) => loop {
                core::hint::spin_loop();
            },
            (Some("wifi"), Radio::Wifi) | (Some("bluetooth"), Radio::Bluetooth) => panic!("broken on purpose"),
            _ => start(device),
        }
        self.0.success(radio);
        self.keep();
        true
    }
}
