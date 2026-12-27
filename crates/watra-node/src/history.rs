//! One word per powered minute. The address supplies the timestamp, so a torn
//! write can be detected without spending another word on a checksum.
use watra_proto::codec::Writer;

pub const WEEK: u32 = 7 * 24 * 60;
pub const PAGE: u32 = 480;
const BLOCK: u32 = 960;
const SECTORS: u32 = 16;
const HEADER: usize = 4;
const MAGIC: u32 = 0x57415431;

/// Count startup time after a timer wake, but never let a recalibration of
/// all RTC ticks since power-on move the log back or skip minutes.
pub fn wake_time(target: u64, alarm: u64, now: u64) -> u64 {
    let late = now.saturating_sub(alarm);
    target + if late < 5000 { late } else { 0 }
}

pub trait Storage {
    fn load(&mut self, sector: u32, word: usize, data: &mut [u32]) -> bool;
    fn put(&mut self, sector: u32, word: usize, data: &[u32]) -> bool;
    fn clear(&mut self, sector: u32) -> bool;
}

fn header(owner: u32, block: u32) -> [u32; HEADER] {
    [MAGIC, owner, block, !block]
}

// After a loss of power the length of the outage is unknown.
pub fn resume(s: &mut impl Storage, owner: u32) -> Option<u32> {
    let mut latest = None;
    for sector in 0..SECTORS {
        let mut h = [0; HEADER];
        if !s.load(sector, 0, &mut h) {
            return None;
        }
        let b = h[2];
        if b % SECTORS == sector && h == header(owner, b) && b < u32::MAX / BLOCK {
            latest = Some(latest.map_or(b, |old: u32| old.max(b)));
        }
    }
    let Some(b) = latest else { return Some(0) };
    let mut words = [0; 64];
    for i in (0..BLOCK as usize).step_by(words.len()).rev() {
        if !s.load(b % SECTORS, HEADER + i, &mut words) {
            return None;
        }
        if let Some(j) = words.iter().rposition(|w| *w != u32::MAX) {
            return Some(b * BLOCK + (i + j + 1) as u32);
        }
    }
    Some(b * BLOCK)
}

pub fn record(s: &mut impl Storage, owner: u32, minute: u32, temp: i32, cold: bool) -> bool {
    if !(-10000..=20000).contains(&temp) {
        return false;
    }
    let b = minute / BLOCK;
    let sector = b % SECTORS;
    let mut h = [0; HEADER];
    if !s.load(sector, 0, &mut h) {
        return false;
    }
    if h != header(owner, b) && (!s.clear(sector) || !s.put(sector, 0, &header(owner, b))) {
        return false;
    }
    let pos = HEADER + (minute % BLOCK) as usize;
    let mut prev = [0];
    if !s.load(sector, pos, &mut prev) {
        return false;
    }
    if prev[0] != u32::MAX {
        return true;
    }
    let v = (temp + 10000) as u32 | ((cold as u32) << 15);
    s.put(sector, pos, &[v | (!v << 16)])
}

// The cursor is an exclusive upper bound. Zero starts a new snapshot.
pub fn page(s: &mut impl Storage, owner: u32, minute: u32, cursor: u32, out: &mut Writer) -> bool {
    let end = if cursor == 0 { minute.saturating_add(1) } else { cursor };
    let oldest = minute.saturating_add(1).saturating_sub(WEEK);
    if end == oldest && end > 0 {
        out.u32(end).u32(0);
        return true;
    }
    if end < oldest || end > minute.saturating_add(1) {
        return false;
    }
    let start = (end - 1) / PAGE * PAGE;
    let b = start / BLOCK;
    let mut h = [0; HEADER];
    let mut words = [u32::MAX; PAGE as usize];
    if !s.load(b % SECTORS, 0, &mut h)
        || (h == header(owner, b) && !s.load(b % SECTORS, HEADER + (start % BLOCK) as usize, &mut words))
    {
        return false;
    }
    out.u32(end).u32(if start <= oldest { 0 } else { start });
    for i in (start.max(oldest)..end).rev() {
        let w = words[(i - start) as usize];
        let v = if w >> 16 == (!w & 0xffff) { w as u16 } else { u16::MAX };
        out.raw(&v.to_le_bytes());
    }
    true
}

/// RAM-backed sectors for the simulator and host tests.
pub struct Memory(alloc::vec::Vec<[u32; 1024]>);
impl Storage for Memory {
    fn load(&mut self, s: u32, p: usize, d: &mut [u32]) -> bool {
        d.copy_from_slice(&self.0[s as usize][p..p + d.len()]);
        true
    }
    fn put(&mut self, s: u32, p: usize, d: &[u32]) -> bool {
        let dest = &mut self.0[s as usize][p..p + d.len()];
        assert!(dest.iter().all(|w| *w == u32::MAX));
        dest.copy_from_slice(d);
        true
    }
    fn clear(&mut self, s: u32) -> bool {
        self.0[s as usize].fill(u32::MAX);
        true
    }
}

impl Default for Memory {
    fn default() -> Self {
        Self(alloc::vec![[u32::MAX;1024];SECTORS as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock_changes_do_not_retime_old_samples() {
        let t = 7 * 86400000;
        assert_eq!(wake_time(t, t, t + 130), t + 130);
        assert_eq!(wake_time(t, t, 0), t);
        assert_eq!(wake_time(t, t, t + 600000), t);
        assert_eq!(wake_time(t, t, t - 600000), t);
    }

    #[test]
    fn expired_last_page_ends_the_snapshot() {
        let mut s = Memory::default();
        let mut buf = [0; 8];
        let mut w = Writer::new(&mut buf);
        assert!(page(&mut s, 1, WEEK, 1, &mut w));
        assert_eq!(buf, [1, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn wraps_recovers_and_isolates_owners() {
        let mut s = Memory::default();
        let now = 35000;
        for i in 0..=now {
            assert!(record(&mut s, 7, i, (i % 10000) as i32, false))
        }
        assert_eq!(resume(&mut s, 7), Some(now + 1));
        assert_eq!(resume(&mut s, 8), Some(0));
        assert!(record(&mut s, 7, now, 0, false));
        let mut cursor = 0;
        let mut expected = now + 1;
        loop {
            let mut buf = [0; 1000];
            let mut w = Writer::new(&mut buf);
            assert!(page(&mut s, 7, now, cursor, &mut w));
            let n = w.finish().unwrap();
            let mut r = watra_proto::codec::Reader(&buf[..n]);
            assert_eq!(r.u32().unwrap(), expected);
            cursor = r.u32().unwrap();
            while !r.0.is_empty() {
                expected -= 1;
                assert_eq!(u16::from_le_bytes(r.array().unwrap()) as u32, 10000 + expected % 10000)
            }
            if cursor == 0 {
                break;
            }
        }
        assert_eq!(expected, now + 1 - WEEK);
        let mut buf = [0; 1000];
        let mut w = Writer::new(&mut buf);
        assert!(!page(&mut s, 7, now, expected - 1, &mut w));
        assert!(!page(&mut s, 7, now, u32::MAX, &mut w));
        s.0[((now / BLOCK) % 16) as usize][HEADER + (now % BLOCK) as usize] |= 1 << 15;
        assert!(page(&mut s, 7, now, 0, &mut w));
        assert_eq!(&buf[8..10], &[255, 255]);
    }
}
