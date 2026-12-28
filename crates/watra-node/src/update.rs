//! New firmware that comes through a session, see [`watra_proto::msg::update`].
//!
//! It does not matter who sends which piece, or over which link: the signature says what belongs
//! together. So there is no owner of a transfer, and somebody else may finish it.

use watra_proto::{
    codec::{Reader, Writer},
    crypto::{Hash, Rejected},
    msg::update::{self, PIECE, Refusal, Report},
};

use crate::{GOODBYE_MS, Node, Platform, release::Release};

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
    }

    fn step(&mut self, args: &mut Reader) -> Result<(), Refusal> {
        let wrong = |_: Rejected| Refusal::Unexpected;
        let step = args.u8().map_err(wrong)?;
        // Every step stops the device for a moment, and a relay must not stay on for longer. Before a
        // restart the new image is complete, or somebody has just decided to go back.
        if !self.pulses.is_empty() || self.reboot_at.is_some() {
            return Err(Refusal::Busy);
        }
        if step == update::CONFIRM {
            return self.confirm(args.u32().map_err(wrong)?);
        }
        if self.prove_until.is_some() {
            return Err(Refusal::OnTrial);
        }
        match step {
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
            update::INSTALL => self.install(args.u32().map_err(wrong)?),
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
        let complete = |t: &mut Transfer| t.release.number == number && t.received == t.release.size;
        let t = self.transfer.take_if(complete).ok_or(Refusal::Unexpected)?;
        if t.hash.finish() != t.release.hash {
            return Err(Refusal::Damaged);
        }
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
