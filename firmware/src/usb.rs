//! The cable: packets as COBS frames over the built-in USB serial device.

use alloc::{boxed::Box, collections::VecDeque};
use core::fmt::{self, Write};
use esp_hal::{
    Blocking,
    peripherals::{GPIO12, GPIO13, USB_DEVICE},
    usb::usb_serial_jtag::{Config, UsbSerialJtag},
};
use watra_proto::{cobs, packet};

/// Without a host that reads, output stops here and old frames are thrown away.
const BUFFER: usize = 8 * 1024;

pub struct Usb {
    port: UsbSerialJtag<'static, Blocking>,
    decoder: Box<cobs::Decoder>,
    out: VecDeque<u8>,
}

impl Usb {
    pub fn new(device: USB_DEVICE<'static>, dm: GPIO12<'static>, dp: GPIO13<'static>) -> Self {
        let port = UsbSerialJtag::new(device, dp, dm, Config::default()).expect("GPIO12 and GPIO13 are the USB pins");
        Self { port, decoder: Box::default(), out: VecDeque::with_capacity(BUFFER) }
    }

    pub fn send(&mut self, packet: &[u8]) {
        // COBS adds one byte per 254 and the delimiters.
        if self.out.len() + packet.len() + packet.len() / 254 + 3 > BUFFER {
            self.out.clear();
        }
        cobs::encode(packet, |b| self.out.push_back(b));
    }

    /// A line for the log of the hub. Never put secrets here.
    pub fn log(&mut self, line: &str) {
        let mut p = alloc::vec![packet::LOG];
        p.extend(&line.as_bytes()[..line.len().min(200)]);
        self.send(&p);
    }

    pub fn poll(&mut self, received: &mut dyn FnMut(&[u8])) {
        let mut buf = [0; 64];
        for _ in 0..16 {
            let n = self.port.read_buffered(&mut buf).unwrap_or(0);
            if n == 0 {
                break;
            }
            for b in &buf[..n] {
                if let Some(p) = self.decoder.feed(*b) {
                    received(p);
                }
            }
        }
        // Never wait for the host: it may not be there.
        while !self.out.is_empty() && self.port.write_ready() {
            let (head, _) = self.out.as_slices();
            let n = self.port.write(head).unwrap_or(0);
            if n == 0 {
                break;
            }
            self.out.drain(..n);
        }
        if self.out.is_empty() {
            self.port.try_flush();
        }
    }
}

/// Sends a last LOG frame.
///
/// # Safety
/// The caller must not return to code that uses [`Usb`].
pub unsafe fn panic_message(text: fmt::Arguments) {
    let (device, dm, dp) = unsafe { (USB_DEVICE::steal(), GPIO12::steal(), GPIO13::steal()) };
    let Ok(mut port) = UsbSerialJtag::new(device, dp, dm, Config::default()) else { return };
    struct Line([u8; 200], usize);
    impl Write for Line {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            for b in s.bytes() {
                if let Some(slot) = self.0.get_mut(self.1) {
                    *slot = b;
                    self.1 += 1;
                }
            }
            Ok(())
        }
    }
    let mut line = Line([0; 200], 0);
    let _ = write!(line, "{}panic: {text}", packet::LOG as char);
    cobs::encode(&line.0[..line.1], |b| {
        // Give up when nobody reads.
        let start = esp_hal::time::Instant::now();
        while !port.write_ready() && start.elapsed().as_millis() < 20 {}
        if port.write_ready() {
            let _ = port.write(&[b]);
        }
    });
    let start = esp_hal::time::Instant::now();
    while start.elapsed().as_millis() < 100 {
        port.try_flush();
    }
}
