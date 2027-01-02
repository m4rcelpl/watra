//! New firmware that comes through a session, see [`watra_proto::msg::update`].
//!
//! It does not matter who sends which piece, or over which link: the signature says what belongs
//! together. So there is no owner of a transfer, and somebody else may finish it.

use watra_proto::{
    codec::{Reader, Writer},
    crypto::{Hash, Rejected},
    msg::update::{self, PIECE, Refusal, Report},
};

use crate::{GOODBYE_MS, NoDownload, Node, Platform, release::Release};

/// The flash erases no less than this.
const SECTOR: u32 = 4096;

pub(crate) struct Transfer {
    release: Release,
    received: u32,
    hash: Hash,
    /// The first bytes of the image. They stay here until the rest has proven to be right, because
    /// without them the boot loader never starts it, not even when the other image is damaged.
    first: [u8; 4],
}

impl<P: Platform> Node<P> {
    /// The number of the release that runs, or 0 for firmware that was built without one.
    fn release(&self) -> u32 {
        self.platform.firmware().parse().unwrap_or(0)
    }

    pub(crate) fn update(&mut self, args: &mut Reader, out: &mut Writer) {
        let result = if args.0.is_empty() { Ok(()) } else { self.step(args) };
        let now = self.platform.now_ms();
        let (coming, received) = self.transfer.as_ref().map_or((0, 0), |t| (t.release.number, t.received));
        let report = Report {
            refusal: result.err().map_or(0, |r| r as u8),
            left: self.prove_until.map_or(0, |at| at.saturating_sub(now).div_ceil(1000) as u16),
            running: self.release(),
            coming,
            received,
        };
        report.write(out);
        if P::ONLINE_UPDATES {
            let (number, size) = self.online.offer.map_or((0, 0), |r| (r.number, r.size));
            out.u8(self.config.daily as u8).u8(self.online.state as u8).u32(number).u32(size);
        }
    }

    fn step(&mut self, args: &mut Reader) -> Result<(), Refusal> {
        let wrong = |_: Rejected| Refusal::Unexpected;
        let step = args.u8().map_err(wrong)?;
        // Every step stops the device for a moment, and a relay must not stay on for longer. Before a
        // restart the new image is complete, or somebody has just decided to go back.
        if self.is_pulsing() || self.reboot_at.is_some() {
            return Err(Refusal::Busy);
        }
        if step == update::CONFIRM {
            return self.confirm(args.u32().map_err(wrong)?);
        }
        if self.prove_until.is_some() {
            return Err(Refusal::OnTrial);
        }
        if self.online.active() {
            return Err(Refusal::Busy);
        }
        match step {
            update::CHECK if P::ONLINE_UPDATES && args.0.is_empty() => {
                self.online.state = State::Checking;
                Ok(())
            }
            update::DAILY if P::ONLINE_UPDATES => {
                let daily = match args.0 {
                    [0] => false,
                    [1] => true,
                    _ => return Err(Refusal::Unexpected),
                };
                let mut config = self.config.clone();
                config.daily = daily;
                if self.adopt(config, false) != crate::Status::Ok {
                    return Err(Refusal::Failed);
                }
                self.online.next = 0;
                Ok(())
            }
            update::DOWNLOAD if P::ONLINE_UPDATES && args.0.len() == 4 => {
                let n = args.u32().map_err(wrong)?;
                if self.online.offer.is_none_or(|r| r.number != n) {
                    return Err(Refusal::Unexpected);
                }
                self.online.state = State::Starting;
                Ok(())
            }
            update::BEGIN => {
                let head = args.array().map_err(wrong)?;
                let release = Release::open(&head, P::KEY, P::MODEL, self.release())?;
                if release.size == 0 || release.size > P::IMAGE_SIZE || !release.size.is_multiple_of(4) {
                    return Err(Refusal::TooBig);
                }
                if self.transfer.as_ref().is_none_or(|t| t.release != release) {
                    self.transfer = Some(Transfer { release, received: 0, hash: Hash::default(), first: [0; 4] });
                }
                Ok(())
            }
            update::WRITE => {
                let (number, offset) = (args.u32().map_err(wrong)?, args.u32().map_err(wrong)?);
                self.write_piece(number, offset, args.0)
            }
            update::VERIFY | update::INSTALL => {
                let number = args.u32().map_err(wrong)?;
                let expected = args.0;
                let t = self.transfer.as_ref().ok_or(Refusal::Unexpected)?;
                // Another sender may replace the file while the user decides whether to install it.
                if t.release.number != number
                    || t.received != t.release.size
                    || ((step == update::VERIFY || !expected.is_empty()) && expected != t.release.hash)
                {
                    return Err(Refusal::Unexpected);
                }
                if t.hash.clone().finish() != t.release.hash {
                    self.transfer = None;
                    return Err(Refusal::Damaged);
                }
                if step == update::VERIFY {
                    return Ok(());
                }
                self.install(number)
            }
            _ => Err(Refusal::Unexpected),
        }
    }

    fn write_piece(&mut self, number: u32, offset: u32, piece: &[u8]) -> Result<(), Refusal> {
        let t = self.transfer.as_mut().filter(|t| t.release.number == number).ok_or(Refusal::Unexpected)?;
        let expected = PIECE.min((t.release.size - t.received) as usize);
        if offset != t.received || piece.is_empty() || piece.len() != expected {
            return Err(Refusal::Unexpected);
        }
        let mut data = piece.to_vec();
        if offset == 0
            && let Some(first) = data.first_chunk_mut()
        {
            t.first = core::mem::replace(first, [0xff; 4]);
        }
        let erased = !offset.is_multiple_of(SECTOR) || self.platform.image_erase(offset);
        if !erased || !self.platform.image_write(offset, &data) {
            return Err(Refusal::Failed);
        }
        t.hash.add(piece);
        t.received += piece.len() as u32;
        Ok(())
    }

    fn install(&mut self, number: u32) -> Result<(), Refusal> {
        let t = self.transfer.take().ok_or(Refusal::Unexpected)?;
        if !self.platform.image_write(0, &t.first) || !self.platform.image_select(number) {
            return Err(Refusal::Failed);
        }
        self.reboot_at = Some(self.platform.now_ms() + GOODBYE_MS);
        Ok(())
    }

    /// The number is there for somebody who does not know yet that the older firmware is back.
    fn confirm(&mut self, number: u32) -> Result<(), Refusal> {
        if number != self.release() {
            return Err(Refusal::Unexpected);
        }
        if self.prove_until.is_some() {
            if !self.platform.image_confirm() {
                return Err(Refusal::Failed);
            }
            self.prove_until = None;
            // Phones that logged in meanwhile. If this fails, they have to do it again.
            let config = self.config.clone();
            self.save(&config, false);
        }
        Ok(())
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum State {
    #[default]
    Idle,
    Checking,
    Current,
    Offered,
    Starting,
    Receiving,
    Ready,
    Failed,
    /// Nobody has published a release for this model yet.
    Nothing,
    NoMemory,
}

#[derive(Default)]
pub(crate) struct Online {
    state: State,
    offer: Option<Release>,
    next: u64,
    retry: Option<Retry>,
}

struct Retry {
    // watra.cc can return the whole file even for a range request. After checking
    // the signed header again, skip the prefix already written and hashed.
    skip: u32,
    wifi_until: u64,
}

impl Online {
    pub fn active(&self) -> bool {
        matches!(self.state, State::Checking | State::Starting | State::Receiving)
    }
}

impl<P: Platform> Node<P> {
    pub(crate) fn poll_download(&mut self, now: u64) {
        if !P::ONLINE_UPDATES || self.reboot_at.is_some() || self.prove_until.is_some() || self.is_pulsing() {
            return;
        }
        if self.config.daily && self.online.next == 0 {
            self.online.next = now + 60_000 + u64::from(self.platform.random()[0]) * 1000;
        }
        if self.config.daily && now >= self.online.next && !self.online.active() && self.transfer.is_none() {
            self.online.state = State::Checking;
        }
        if !self.online.active() {
            return;
        }
        let checking = self.online.state == State::Checking;
        if let Some(retry) = &mut self.online.retry
            && retry.wifi_until != 0
        {
            if now < retry.wifi_until && self.platform.net().state != crate::NetState::Online {
                return;
            }
            retry.wifi_until = 0;
        }
        if self.download_step(now).is_err() {
            self.fail_download(State::Failed);
        }
        if checking && !self.online.active() {
            self.online.next = now + 86_400_000 + u64::from(self.platform.random()[0]) * 1000;
        }
    }

    fn fail_download(&mut self, state: State) {
        let _ = self.platform.download(None);
        if self.online.state == State::Checking {
            self.online.offer = None;
        }
        let retrying = self.online.retry.take().is_some();
        if self.online.state == State::Receiving || retrying {
            self.transfer = None;
        }
        self.online.state = state;
    }

    fn download_step(&mut self, now: u64) -> Result<(), Refusal> {
        let target = if self.online.state == State::Checking {
            (0, 0)
        } else {
            let r = self.online.offer.ok_or(Refusal::Unexpected)?;
            (r.number, r.size)
        };
        let bytes = match self.platform.download(Some(target)) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Ok(()),
            Err(NoDownload::Memory) => {
                self.fail_download(State::NoMemory);
                return Ok(());
            }
            Err(NoDownload::Missing) if self.online.state == State::Checking => {
                self.online.offer = None;
                self.online.state = State::Nothing;
                return Ok(());
            }
            Err(NoDownload::Failed) if self.online.state == State::Receiving && self.online.retry.is_none() => {
                let received = self.transfer.as_ref().ok_or(Refusal::Unexpected)?.received;
                let _ = self.platform.download(None);
                self.online.retry = Some(Retry { skip: received, wifi_until: now + 30_000 });
                self.online.state = State::Starting;
                return Ok(());
            }
            Err(_) => return Err(Refusal::Failed),
        };
        if self.online.state == State::Receiving {
            let at = self.transfer.as_ref().ok_or(Refusal::Unexpected)?.received;
            if let Some(Retry { skip, .. }) = &mut self.online.retry
                && *skip > 0
            {
                if bytes.len() != PIECE {
                    return Err(Refusal::Damaged);
                }
                *skip = skip.checked_sub(PIECE as u32).ok_or(Refusal::Damaged)?;
                return Ok(());
            }
            self.write_piece(target.0, at, &bytes)?;
            // Only the owner session may request INSTALL, even after the last byte.
            if self.transfer.as_ref().is_some_and(|t| t.received == target.1) {
                self.online.retry = None;
                self.online.state = State::Ready;
            }
            return Ok(());
        }
        let head = bytes.as_slice().try_into().map_err(|_| Refusal::Damaged)?;
        let release = match Release::open(head, P::KEY, P::MODEL, self.release()) {
            Err(Refusal::Old) if self.online.state == State::Checking => {
                self.online.offer = None;
                self.online.state = State::Current;
                return Ok(());
            }
            other => other?,
        };
        if release.size == 0 || release.size > P::IMAGE_SIZE || !release.size.is_multiple_of(4) {
            return Err(Refusal::TooBig);
        }
        if self.online.state == State::Checking {
            self.online.offer = Some(release);
            self.online.state = State::Offered;
        } else {
            if Some(release) != self.online.offer {
                return Err(Refusal::Damaged);
            }
            if self.online.retry.is_none() {
                self.transfer = Some(Transfer { release, received: 0, hash: Hash::default(), first: [0; 4] });
            }
            self.online.state = State::Receiving;
        }
        Ok(())
    }
}
