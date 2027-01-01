//! Header compression of HTTP/2, RFC 7541. We read all of it and write the simplest form.

use alloc::{collections::VecDeque, string::String, vec::Vec};
use watra_proto::crypto::Rejected;

/// What the peer may remember, by default.
const TABLE: usize = 4096;
/// All headers of one request together, unpacked. A request with more is refused.
const MAX_HEADERS: usize = 64 * 1024;
/// One byte can stand for a whole table entry, so without a limit a short block would keep the
/// device busy for long. Nobody on the internet gets this much through Cloudflare.
const MAX_WORK: usize = 1024 * 1024;
/// The longest packed text that we keep until it is complete. The shortest code has 5 bits and
/// the longest 30, so unpacked a longer one never fits into the table, and we need not read it.
const MAX_TEXT: usize = 16 * 1024;

#[rustfmt::skip]
static STATIC: [(&str, &str); 61] = [
    (":authority", ""), (":method", "GET"), (":method", "POST"), (":path", "/"), (":path", "/index.html"),
    (":scheme", "http"), (":scheme", "https"), (":status", "200"), (":status", "204"), (":status", "206"),
    (":status", "304"), (":status", "400"), (":status", "404"), (":status", "500"), ("accept-charset", ""),
    ("accept-encoding", "gzip, deflate"), ("accept-language", ""), ("accept-ranges", ""), ("accept", ""),
    ("access-control-allow-origin", ""), ("age", ""), ("allow", ""), ("authorization", ""),
    ("cache-control", ""), ("content-disposition", ""), ("content-encoding", ""), ("content-language", ""),
    ("content-length", ""), ("content-location", ""), ("content-range", ""), ("content-type", ""),
    ("cookie", ""), ("date", ""), ("etag", ""), ("expect", ""), ("expires", ""), ("from", ""), ("host", ""),
    ("if-match", ""), ("if-modified-since", ""), ("if-none-match", ""), ("if-range", ""),
    ("if-unmodified-since", ""), ("last-modified", ""), ("link", ""), ("location", ""),
    ("max-forwards", ""), ("proxy-authenticate", ""), ("proxy-authorization", ""), ("range", ""),
    ("referer", ""), ("refresh", ""), ("retry-after", ""), ("server", ""), ("set-cookie", ""),
    ("strict-transport-security", ""), ("transfer-encoding", ""), ("user-agent", ""), ("vary", ""),
    ("via", ""), ("www-authenticate", ""),
];

/// Length of the code of every byte. Codes of one length follow each other, so the lengths
/// say everything.
#[rustfmt::skip]
static LENGTHS: [u8; 256] = [
    13, 23, 28, 28, 28, 28, 28, 28, 28, 24, 30, 28, 28, 30, 28, 28, 28, 28, 28, 28, 28, 28, 30, 28, 28, 28,
    28, 28, 28, 28, 28, 28, 6, 10, 10, 12, 13, 6, 8, 11, 10, 10, 8, 11, 8, 6, 6, 6, 5, 5, 5, 6, 6, 6, 6, 6,
    6, 6, 7, 8, 15, 6, 12, 10, 13, 6, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 8,
    7, 8, 13, 19, 13, 14, 6, 15, 5, 6, 5, 6, 5, 6, 6, 6, 5, 7, 7, 6, 6, 6, 5, 6, 7, 6, 5, 5, 6, 7, 7, 7, 7,
    7, 15, 11, 14, 13, 28, 20, 22, 20, 20, 22, 22, 22, 23, 22, 23, 23, 23, 23, 23, 24, 23, 24, 24, 22, 23,
    24, 23, 23, 23, 23, 21, 22, 23, 22, 23, 23, 24, 22, 21, 20, 22, 22, 23, 23, 21, 23, 22, 22, 24, 21, 22,
    23, 23, 21, 21, 22, 21, 23, 22, 23, 23, 20, 22, 22, 22, 23, 22, 22, 23, 26, 26, 20, 19, 22, 23, 22, 25,
    26, 26, 26, 27, 27, 26, 24, 25, 19, 21, 26, 27, 27, 26, 27, 24, 21, 21, 26, 26, 28, 27, 27, 27, 20, 24,
    20, 21, 22, 21, 21, 23, 22, 22, 25, 25, 24, 24, 26, 23, 26, 27, 26, 26, 27, 27, 27, 27, 27, 28, 27, 27,
    27, 27, 27, 26,
];

/// How many codes there are of every length.
static COUNTS: [u32; 31] = {
    let (mut counts, mut i) = ([0; 31], 0);
    while i < LENGTHS.len() {
        counts[LENGTHS[i] as usize] += 1;
        i += 1;
    }
    counts
};

type Header = (String, String);

#[derive(Default)]
pub struct Decoder {
    /// The newest first.
    recent: VecDeque<Header>,
    size: usize,
    limit: Option<usize>,
}

/// Headers of one request, which may come in many parts.
#[derive(Default)]
pub struct Block {
    /// The beginning of a header that is not complete yet.
    rest: Vec<u8>,
    /// How much of a long value still comes.
    skip: usize,
    total: usize,
}

impl Block {
    pub fn is_complete(&self) -> bool {
        self.rest.is_empty() && self.skip == 0
    }

    /// Then not all of them were handed over.
    pub fn is_too_large(&self) -> bool {
        self.total > MAX_HEADERS
    }
}

enum Bad {
    /// The rest is not here yet.
    Cut,
    Wrong,
}

impl From<Rejected> for Bad {
    fn from(_: Rejected) -> Self {
        Bad::Wrong
    }
}

/// What one step of reading found.
enum Found {
    Limit(usize),
    Header {
        header: Header,
        keep: bool,
    },
    /// A value of this length, too long for everybody.
    Long {
        len: usize,
        keep: bool,
    },
}

fn weight(h: &Header) -> usize {
    h.0.len() + h.1.len() + 32
}

/// A number that starts in the low `bits` of the first byte.
fn number(input: &mut &[u8], bits: u32) -> Result<usize, Bad> {
    let mut next = || {
        let (first, rest) = input.split_first().ok_or(Bad::Cut)?;
        *input = rest;
        Ok::<_, Bad>(usize::from(*first))
    };
    let mask = (1 << bits) - 1;
    let mut n = next()? & mask;
    if n == mask {
        for shift in [0, 7, 14] {
            let b = next()?;
            n += (b & 0x7f) << shift;
            if b < 0x80 {
                return Ok(n);
            }
        }
        return Err(Bad::Wrong);
    }
    Ok(n)
}

fn text(input: &mut &[u8]) -> Result<String, Bad> {
    let packed = input.first().is_some_and(|b| b & 0x80 != 0);
    let len = number(input, 7)?;
    if len > MAX_TEXT {
        return Err(Bad::Wrong);
    }
    let (raw, rest) = input.split_at_checked(len).ok_or(Bad::Cut)?;
    *input = rest;
    let raw = if packed { unpack(raw)? } else { raw.to_vec() };
    // Other bytes are allowed in values, but in none that we look at.
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

fn unpack(input: &[u8]) -> Result<Vec<u8>, Rejected> {
    let mut out = Vec::new();
    // Candidates with the current length: the first code, and how many shorter ones there are.
    let (mut code, mut len, mut first) = (0u32, 0u8, 0u32);
    for bit in input.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1)) {
        (code, len) = (code << 1 | u32::from(bit), len + 1);
        first <<= 1;
        let count = *COUNTS.get(usize::from(len)).ok_or(Rejected)?;
        if code < first + count {
            let nth = (code - first) as usize;
            let byte = LENGTHS.iter().enumerate().filter(|(_, l)| **l == len).nth(nth).ok_or(Rejected)?;
            out.push(byte.0 as u8);
            (code, len, first) = (0, 0, 0);
        } else {
            first += count;
        }
    }
    // The rest of the last byte is filled with ones.
    if len < 8 && code + 1 == 1 << len { Ok(out) } else { Err(Rejected) }
}

impl Decoder {
    fn get(&self, index: usize) -> Result<Header, Rejected> {
        let at = index.checked_sub(1).ok_or(Rejected)?;
        match STATIC.get(at) {
            Some((name, value)) => Ok(((*name).into(), (*value).into())),
            None => self.recent.get(at - STATIC.len()).cloned().ok_or(Rejected),
        }
    }

    fn shrink(&mut self, to: usize) {
        while self.size > to
            && let Some(old) = self.recent.pop_back()
        {
            self.size -= weight(&old);
        }
    }

    /// Reads one header, or a change of the table, and changes nothing yet.
    fn next(&self, input: &mut &[u8]) -> Result<Found, Bad> {
        let first = *input.first().ok_or(Bad::Cut)?;
        if first & 0xe0 == 0x20 {
            let limit = number(input, 5)?;
            return if limit > TABLE { Err(Bad::Wrong) } else { Ok(Found::Limit(limit)) };
        }
        let (bits, keep) = match first {
            0x80.. => (7, false),
            0x40.. => (6, true),
            _ => (4, false),
        };
        let index = number(input, bits)?;
        if first >= 0x80 {
            return Ok(Found::Header { header: self.get(index)?, keep });
        }
        let name = if index == 0 { text(input)? } else { self.get(index)?.0 };
        let mut value = *input;
        let len = number(&mut value, 7)?;
        if len > MAX_TEXT {
            *input = value;
            return Ok(Found::Long { len, keep });
        }
        Ok(Found::Header { header: (name, text(input)?), keep })
    }

    /// Every block must go through here, also of a refused request: later ones build on it.
    pub fn decode(
        &mut self,
        block: &mut Block,
        part: &[u8],
        mut take: impl FnMut(String, String),
    ) -> Result<(), Rejected> {
        let skipped = block.skip.min(part.len());
        block.skip -= skipped;
        block.rest.extend(&part[skipped..]);
        let data = core::mem::take(&mut block.rest);
        let mut input = &data[..];
        while !input.is_empty() {
            let mut after = input;
            let found = match self.next(&mut after) {
                Ok(found) => found,
                Err(Bad::Cut) => break,
                Err(Bad::Wrong) => return Err(Rejected),
            };
            input = after;
            match found {
                Found::Limit(limit) => {
                    self.limit = Some(limit);
                    self.shrink(limit);
                    block.total += 32;
                }
                Found::Long { len, keep } => {
                    // What does not fit pushes everything else out.
                    if keep {
                        self.shrink(0);
                    }
                    let here = len.min(input.len());
                    input = &input[here..];
                    block.skip = len - here;
                    block.total += len;
                }
                Found::Header { header, keep } => {
                    let weight = weight(&header);
                    if keep {
                        let limit = self.limit.unwrap_or(TABLE);
                        self.shrink(limit.saturating_sub(weight));
                        if weight <= limit {
                            self.size += weight;
                            self.recent.push_front(header.clone());
                        }
                    }
                    block.total += weight;
                    if !block.is_too_large() {
                        take(header.0, header.1);
                    }
                }
            }
            if block.total > MAX_WORK {
                return Err(Rejected);
            }
        }
        block.rest = input.to_vec();
        Ok(())
    }
}

/// Writes one header that nobody has to remember.
pub fn encode(out: &mut Vec<u8>, name: &str, value: &str) {
    out.push(0);
    for part in [name, value] {
        let len = part.len();
        if len < 127 {
            out.push(len as u8);
        } else {
            let rest = len - 127;
            out.extend([127, rest as u8 | 0x80, (rest >> 7) as u8 & 0x7f]);
        }
        out.extend(part.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    fn all(d: &mut Decoder, data: &[u8]) -> Result<Vec<Header>, Rejected> {
        let (mut list, mut block) = (Vec::new(), Block::default());
        d.decode(&mut block, data, |name, value| list.push((name, value)))?;
        if block.is_complete() { Ok(list) } else { Err(Rejected) }
    }

    /// The three requests of RFC 7541, C.4.
    #[test]
    fn reads_the_examples_of_the_standard() {
        let mut d = Decoder::default();
        let value = |h: &[Header], name: &str| h.iter().find(|h| h.0 == name).unwrap().1.clone();
        let one = all(&mut d, &hex("828684418cf1e3c2e5f23a6ba0ab90f4ff")).unwrap();
        assert_eq!((value(&one, ":method"), value(&one, ":authority")), ("GET".into(), "www.example.com".into()));
        let two = all(&mut d, &hex("828684be5886a8eb10649cbf")).unwrap();
        assert_eq!(
            (value(&two, ":authority"), value(&two, "cache-control")),
            ("www.example.com".into(), "no-cache".into())
        );
        let three = all(&mut d, &hex("828785bf408825a849e95ba97d7f8925a849e95bb8e8b4bf")).unwrap();
        assert_eq!(
            (value(&three, ":path"), value(&three, "custom-key")),
            ("/index.html".into(), "custom-value".into())
        );
        assert_eq!((d.recent.len(), d.size), (3, 164));
    }

    #[test]
    fn reads_what_it_writes() {
        let long = "x".repeat(300);
        let mut block = Vec::new();
        encode(&mut block, ":status", "200");
        encode(&mut block, "a", &long);
        assert_eq!(
            all(&mut Decoder::default(), &block).unwrap(),
            vec![(":status".into(), "200".into()), ("a".into(), long)]
        );
    }

    #[test]
    fn reads_headers_in_any_parts() {
        let data = hex("828684418cf1e3c2e5f23a6ba0ab90f4ff408825a849e95ba97d7f8925a849e95bb8e8b4bf3fe11f");
        let whole = all(&mut Decoder::default(), &data).unwrap();
        for size in 1..data.len() {
            let (mut d, mut block, mut list) = (Decoder::default(), Block::default(), Vec::new());
            for part in data.chunks(size) {
                d.decode(&mut block, part, |name, value| list.push((name, value))).unwrap();
            }
            assert!(block.is_complete() && list == whole && d.recent.len() == 2);
        }
    }

    #[test]
    fn a_very_long_value_is_not_kept() {
        for (kind, left) in [(0x40, 0), (0, 1)] {
            let mut d = Decoder::default();
            all(&mut d, &[0x40, 1, b'a', 1, b'b']).unwrap();
            // A value with 100000 bytes, and another header after it.
            let mut data = vec![kind, 1, b'c', 127, 0xa1, 0x8c, 0x06];
            data.extend([b'x'; 100_000]);
            data.push(0x82);
            let (mut block, mut list) = (Block::default(), Vec::new());
            for part in data.chunks(7000) {
                d.decode(&mut block, part, |name, _| list.push(name)).unwrap();
                assert!(block.rest.len() < 10);
            }
            assert!(block.is_complete() && block.is_too_large() && list.is_empty());
            assert_eq!(d.recent.len(), left);
        }
    }

    #[test]
    fn limits_and_garbage() {
        // An entry outside of the table, a table that is too large, a cut string, wrong padding.
        for bad in ["ff00", "3fe21f", "0005616263", "000181ff", "8080"] {
            assert!(all(&mut Decoder::default(), &hex(bad)).is_err(), "{bad}");
        }
        // A few bytes must not become a lot of memory.
        let mut bomb = vec![0x40, 1, b'a', 127, 0x81, 0x1e];
        bomb.extend([b'x'; 3968]);
        bomb.extend([0xbe; 100]);
        let (mut d, mut block, mut seen) = (Decoder::default(), Block::default(), 0);
        d.decode(&mut block, &bomb, |_, value| seen += value.len()).unwrap();
        assert!(block.is_too_large() && seen <= MAX_HEADERS);
        // Later requests still find what this one has put into the table.
        assert_eq!(all(&mut d, &[0xbe]).unwrap()[0].1.len(), 3968);
        bomb.extend([0xbe; 1000]);
        assert!(all(&mut Decoder::default(), &bomb).is_err());
        let mut random = 1u32;
        for _ in 0..50_000 {
            let mut next = || {
                random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (random >> 16) as u8
            };
            let input: Vec<u8> = (0..next() % 40).map(|_| next()).collect();
            let _ = all(&mut Decoder::default(), &input);
        }
    }
}
