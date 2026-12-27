//! Little-endian reader and writer over byte slices. No panics on short input.

use crate::crypto::Rejected;

pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn take(&mut self, n: usize) -> Result<&'a [u8], Rejected> {
        let (head, tail) = self.0.split_at_checked(n).ok_or(Rejected)?;
        self.0 = tail;
        Ok(head)
    }
    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], Rejected> {
        let (head, tail) = self.0.split_first_chunk::<N>().ok_or(Rejected)?;
        self.0 = tail;
        Ok(*head)
    }
    pub fn u8(&mut self) -> Result<u8, Rejected> {
        Ok(self.array::<1>()?[0])
    }
    pub fn u32(&mut self) -> Result<u32, Rejected> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    pub fn i32(&mut self) -> Result<i32, Rejected> {
        Ok(i32::from_le_bytes(self.array()?))
    }
    pub fn u64(&mut self) -> Result<u64, Rejected> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    pub fn bytes(&mut self) -> Result<&'a [u8], Rejected> {
        let n = self.u8()? as usize;
        self.take(n)
    }
    pub fn str(&mut self) -> Result<&'a str, Rejected> {
        core::str::from_utf8(self.bytes()?).map_err(|_| Rejected)
    }
}

/// Appends to a fixed buffer. Overflow is remembered and reported by [`Writer::finish`].
pub struct Writer<'a> {
    buf: &'a mut [u8],
    len: usize,
    overflow: bool,
}

impl<'a> Writer<'a> {
    pub fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, len: 0, overflow: false }
    }
    pub fn raw(&mut self, data: &[u8]) -> &mut Self {
        match self.buf.get_mut(self.len..self.len + data.len()) {
            Some(slot) => {
                slot.copy_from_slice(data);
                self.len += data.len();
            }
            None => self.overflow = true,
        }
        self
    }
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.raw(&[v])
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.raw(&v.to_le_bytes())
    }
    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.raw(&v.to_le_bytes())
    }
    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.raw(&v.to_le_bytes())
    }
    /// A length byte and at most 255 bytes.
    pub fn bytes(&mut self, v: &[u8]) -> &mut Self {
        if v.len() > 255 {
            self.overflow = true;
            return self;
        }
        self.u8(v.len() as u8).raw(v)
    }
    pub fn finish(&self) -> Result<usize, Rejected> {
        if self.overflow { Err(Rejected) } else { Ok(self.len) }
    }
}
