//! Keep the radio asleep between reports. Only the RTC and a few words of
//! retained RAM need to survive the short wakes for temperature sampling.
use crate::{
    board::{Board, TEMPERATURE},
    flash::Sectors,
};
use esp_hal::{
    ram,
    rtc_cntl::{
        Rtc, RwdtStage, SocResetReason,
        sleep::{LowPower, RtcSleepConfig},
    },
    time::{Duration, Instant},
};
use watra_node::history;

#[ram(unstable(rtc_fast, persistent))]
static mut CLOCK: [u64; 5] = [0; 5];

pub struct Log {
    pub rtc: Rtc<'static>,
    owner: u32,
    base: u64,
    start: Instant,
    retry_at: u64,
    cold: bool,
    last: Option<u32>,
    deadline: u64,
    enabled: bool,
}

impl Log {
    pub fn open(rtc: Rtc<'static>, flash: &mut Sectors, owner: u32) -> Self {
        // Safety: the main thread alone accesses CLOCK, before entering the poll loop.
        let [tag, target, alarm, deadline, check] = unsafe { CLOCK };
        let wake = esp_hal::system::reset_reason() == Some(SocResetReason::CoreDeepSleep);
        // Only a timer wake resumes the old schedule. Watchdog and brownout resets
        // may leave retained RAM intact while resetting the clock.
        let valid = wake
            && tag == owner as u64
            && check == !(tag ^ target ^ alarm ^ deadline)
            && target <= deadline
            && deadline - target <= 300_000
            && deadline < u32::MAX as u64 * 60_000;
        let base = if valid {
            Some(history::wake_time(target, alarm, rtc.current_time_us() / 1000))
        } else {
            history::resume(flash, owner).map(|m| u64::from(m) * 60_000)
        };
        Self {
            rtc,
            owner,
            base: base.unwrap_or(0),
            start: Instant::now(),
            retry_at: 0,
            cold: !valid,
            last: None,
            deadline: if valid { deadline } else { 0 },
            enabled: base.is_some(),
        }
    }

    fn ms(&self) -> u64 {
        self.base + self.start.elapsed().as_millis()
    }

    fn minute(&self) -> u32 {
        (self.ms() / 60_000) as u32
    }

    pub fn sample(&mut self, board: &mut Board, flash: &mut Sectors) {
        let m = self.minute();
        if !self.enabled || self.last == Some(m) || self.ms() < self.retry_at {
            return;
        }
        if history::record(flash, self.owner, m, board.read(TEMPERATURE), self.cold) {
            self.last = Some(m);
            self.cold = false;
        } else {
            self.retry_at = self.ms() + 15_000;
        }
    }
    pub fn page(&self, flash: &mut Sectors, cursor: u32, out: &mut watra_proto::codec::Writer) -> bool {
        self.enabled && history::page(flash, self.owner, self.minute(), cursor, out)
    }
    pub fn sleep(&mut self, power: &mut LowPower<'static>, seconds: u32) {
        self.deadline = self.ms() + seconds as u64 * 1000;
        self.continue_sleep(power);
    }
    pub fn continue_sleep(&mut self, power: &mut LowPower<'static>) {
        let now = self.ms();
        let left = self.deadline.saturating_sub(now);
        if left < 500 {
            return;
        }
        let delay = left.min(60000 - now % 60000 + 50);
        let tag = u64::from(self.owner);
        let target = now + delay;
        let alarm = self.rtc.current_time_us() / 1000 + delay;
        let deadline = self.deadline;
        // Safety: the main thread alone writes CLOCK, immediately before sleeping.
        unsafe {
            CLOCK =
                if self.enabled { [tag, target, alarm, deadline, !(tag ^ target ^ alarm ^ deadline)] } else { [0; 5] }
        };
        self.rtc.rwdt.set_timeout(RwdtStage::Stage0, Duration::from_secs(125));
        self.rtc.rwdt.feed();
        power.set_wakeup_deadline(Instant::now() + Duration::from_millis(delay));
        power.sleep_deep(RtcSleepConfig::deep())
    }
}
