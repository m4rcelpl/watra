//! Server side of HTTP/2, RFC 9113. Cloudflare is the client, although we opened the connection.

use alloc::{borrow::Cow, collections::VecDeque, string::String, vec::Vec};

use crate::{Failure, hpack};

const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
const HEAD: usize = 9;
/// The longest frame that a peer may send without asking.
const MAX_FRAME: usize = 1 << 14;
/// Longest body of a request, a little more than a packet. The peer may not send more on one
/// stream, so nobody on the internet can fill the memory.
pub const MAX_BODY: usize = 1536;
/// Headers of one request, as we ask for them. Also the most that waits on the control stream.
const MAX_BLOCK: usize = 16 * 1024;
const MAX_STREAMS: usize = 32;
/// Requests that still wait for their end. Only they hold data of strangers, so this and the two
/// limits around it are what the internet can take from the memory.
const MAX_UNFINISHED: usize = 8;
/// Longest header that we read. No name of a file or of a version is longer, so a longer one
/// means nothing to us.
const MAX_VALUE: usize = 128;
/// Data in one frame. Small enough that a short answer does not wait long behind a file.
const PIECE: usize = 2048;

const DATA: u8 = 0;
const HEADERS: u8 = 1;
const RST_STREAM: u8 = 3;
const SETTINGS: u8 = 4;
const PUSH_PROMISE: u8 = 5;
const PING: u8 = 6;
const GOAWAY: u8 = 7;
const WINDOW_UPDATE: u8 = 8;
const CONTINUATION: u8 = 9;

const END_STREAM: u8 = 1;
const ACK: u8 = 1;
const END_HEADERS: u8 = 4;
const PADDED: u8 = 8;
const PRIORITY: u8 = 32;

const REFUSED_STREAM: u32 = 7;
const CANCEL: u32 = 8;

#[derive(Default)]
pub struct Request {
    pub stream: u32,
    pub method: String,
    pub path: String,
    /// Versions that the browser has, from `if-none-match`.
    pub known: String,
    /// What Cloudflare itself wants. None for a request from the internet.
    pub upgrade: Option<String>,
    pub body: Vec<u8>,
    /// There is more, and this is only the beginning of the body.
    pub cut: bool,
}

struct Stream {
    id: u32,
    /// Until it is complete and handed over.
    request: Option<Request>,
    /// What arrived for a stream that stays open in both directions.
    raw: Option<Vec<u8>>,
    out: VecDeque<Cow<'static, [u8]>>,
    /// Sent part of the first piece.
    head: usize,
    window: i64,
    /// Nothing comes after `out`.
    last: bool,
    /// The peer would like to send more, and must learn that nobody listens.
    cut: bool,
}

/// Headers of which a part is still missing.
struct Unfinished {
    /// The request ends with them.
    end: bool,
    request: Request,
    block: hpack::Block,
}

pub struct Http2 {
    input: Vec<u8>,
    greeted: bool,
    headers: hpack::Decoder,
    /// Headers that continue in the next frame.
    block: Option<Unfinished>,
    streams: Vec<Stream>,
    newest: u32,
    /// What the peer has room for: on the connection, and at first on every stream.
    window: i64,
    initial: i64,
    out: Vec<u8>,
}

fn word(b: &[u8]) -> Result<u32, Failure> {
    Ok(u32::from_be_bytes(b.try_into().map_err(|_| "Http2Frame")?))
}

/// Removes the padding.
fn content(flags: u8, body: &[u8]) -> Result<&[u8], Failure> {
    if flags & PADDED == 0 {
        return Ok(body);
    }
    let (pad, body) = body.split_first().ok_or("Http2Frame")?;
    let len = body.len().checked_sub(usize::from(*pad)).ok_or("Http2Frame")?;
    Ok(&body[..len])
}

impl Http2 {
    pub fn new() -> Self {
        let mut h2 = Self {
            input: Vec::new(),
            greeted: false,
            headers: Default::default(),
            block: None,
            streams: Vec::new(),
            newest: 0,
            window: 65_535,
            initial: 65_535,
            out: Vec::new(),
        };
        // Streams at the same time, data on a new stream, and headers together.
        let settings = [(3u16, MAX_STREAMS), (4, MAX_BODY), (6, MAX_BLOCK)];
        let body = settings.map(|(name, value)| u64::from(name) << 32 | value as u64);
        h2.frame(
            SETTINGS,
            0,
            0,
            &body.map(|s| s.to_be_bytes()).iter().flat_map(|s| s[2..].to_vec()).collect::<Vec<_>>(),
        );
        h2
    }

    fn frame(&mut self, kind: u8, flags: u8, stream: u32, body: &[u8]) {
        self.out.extend(&(body.len() as u32).to_be_bytes()[1..]);
        self.out.extend([kind, flags]);
        self.out.extend(stream.to_be_bytes());
        self.out.extend(body);
    }

    /// Bytes of answers that nobody took with [`Http2::output`] yet.
    pub fn waiting(&self) -> usize {
        self.out.len()
    }

    pub fn ping(&mut self) {
        self.frame(PING, 0, 0, b"watra-up");
    }

    fn stream(&mut self, id: u32) -> Option<&mut Stream> {
        self.streams.iter_mut().find(|s| s.id == id)
    }

    /// Takes data of the connection and returns the requests that are complete.
    pub fn receive(&mut self, data: &[u8]) -> Result<Vec<Request>, Failure> {
        self.input.extend(data);
        let mut requests = Vec::new();
        if !self.greeted {
            if self.input.len() < PREFACE.len() {
                return Ok(requests);
            }
            if !self.input.starts_with(PREFACE) {
                return Err("Http2Preface".into());
            }
            self.input.drain(..PREFACE.len());
            self.greeted = true;
        }
        let input = core::mem::take(&mut self.input);
        let mut rest = &input[..];
        while let Some((head, tail)) = rest.split_first_chunk::<HEAD>() {
            let len = word(&[0, head[0], head[1], head[2]])? as usize;
            if len > MAX_FRAME {
                return Err("Http2Frame".into());
            }
            let Some((body, tail)) = tail.split_at_checked(len) else { break };
            rest = tail;
            let stream = word(&head[5..])? & 0x7fff_ffff;
            requests.extend(self.handle(head[3], head[4], stream, body)?);
            if head[3] == RST_STREAM {
                // Nobody waits for the answer, and there may be hundreds of them in one piece.
                requests.retain(|r| r.stream != stream);
            }
        }
        self.input = rest.to_vec();
        Ok(requests)
    }

    fn handle(&mut self, kind: u8, flags: u8, id: u32, body: &[u8]) -> Result<Option<Request>, Failure> {
        if self.block.is_some() != (kind == CONTINUATION) {
            return Err("Http2Headers".into());
        }
        match kind {
            HEADERS => {
                let mut part = content(flags, body)?;
                if flags & PRIORITY != 0 {
                    part = part.get(5..).ok_or("Http2Frame")?;
                }
                let request = Request { stream: id, ..Default::default() };
                let end = flags & END_STREAM != 0;
                self.block = Some(Unfinished { end, request, block: Default::default() });
                return self.headers(flags, part);
            }
            CONTINUATION => {
                if self.block.as_ref().is_none_or(|b| b.request.stream != id) {
                    return Err("Http2Headers".into());
                }
                return self.headers(flags, body);
            }
            DATA => return self.data(flags, id, body),
            RST_STREAM if self.stream(id).is_some_and(|s| s.raw.is_some()) => return Err("ControlStream".into()),
            RST_STREAM => self.streams.retain(|s| s.id != id),
            SETTINGS if flags & ACK == 0 => {
                for s in body.chunks(6) {
                    let [a, b, value @ ..] = s else { return Err("Http2Frame".into()) };
                    // Only the first window of a stream matters to us.
                    if [*a, *b] == [0, 4] {
                        let initial = i64::from(word(value)? & 0x7fff_ffff);
                        self.streams.iter_mut().for_each(|s| s.window += initial - self.initial);
                        self.initial = initial;
                    }
                }
                self.frame(SETTINGS, ACK, 0, &[]);
            }
            PING if flags & ACK == 0 && body.len() == 8 => self.frame(PING, ACK, 0, body),
            WINDOW_UPDATE => {
                let more = i64::from(word(body)? & 0x7fff_ffff);
                match self.stream(id) {
                    Some(s) => s.window += more,
                    None if id == 0 => self.window += more,
                    // The stream has ended in the meantime.
                    None => (),
                }
            }
            GOAWAY => return Err("Http2GoAway".into()),
            PUSH_PROMISE => return Err("Http2Frame".into()),
            // Also the answer to a ping: any data shows that the connection lives.
            _ => (),
        }
        Ok(None)
    }

    fn headers(&mut self, flags: u8, part: &[u8]) -> Result<Option<Request>, Failure> {
        let Some(Unfinished { end, mut request, mut block }) = self.block.take() else { return Ok(None) };
        let take = |name: String, value: String| {
            let value = if value.len() > MAX_VALUE { String::new() } else { value };
            match name.as_str() {
                ":method" => request.method = value,
                ":path" => request.path = value,
                "if-none-match" => request.known = value,
                "cf-cloudflared-proxy-connection-upgrade" => request.upgrade = Some(value),
                _ => (),
            }
        };
        self.headers.decode(&mut block, part, take).map_err(|_| "Http2Headers")?;
        if flags & END_HEADERS == 0 {
            self.block = Some(Unfinished { end, request, block });
            return Ok(None);
        }
        if !block.is_complete() {
            return Err("Http2Headers".into());
        }
        let id = request.stream;
        if let Some(s) = self.stream(id) {
            // Headers after the body. We do not need them, only the end that they bring.
            return Ok(s.request.take_if(|_| end));
        }
        if id % 2 == 0 {
            return Err("Http2Stream".into());
        }
        if id <= self.newest {
            // The stream has ended in the meantime, and these headers were already on the way.
            return Ok(None);
        }
        self.newest = id;
        if block.is_too_large() {
            // Only this one. Anybody on the internet can send it, and the others must go on.
            self.frame(RST_STREAM, 0, id, &CANCEL.to_be_bytes());
            return Ok(None);
        }
        let unfinished = self.streams.iter().filter(|s| s.request.is_some()).count();
        if self.streams.len() >= MAX_STREAMS || unfinished >= MAX_UNFINISHED {
            // Whoever starts requests and never ends them, or never takes the answers, must not
            // keep the others out.
            let idle = |s: &Stream| s.raw.is_none() && !s.out.is_empty() && s.window <= 0;
            let all = || self.streams.iter();
            let Some(stuck) = all().position(|s| s.request.is_some()).or_else(|| all().position(idle)) else {
                self.frame(RST_STREAM, 0, id, &REFUSED_STREAM.to_be_bytes());
                return Ok(None);
            };
            let stuck = self.streams.remove(stuck).id;
            self.frame(RST_STREAM, 0, stuck, &CANCEL.to_be_bytes());
        }
        // Both sides talk on such a stream, so it does not wait for an end.
        // There is one, and a second one would only collect data that nobody reads.
        let raw = request.upgrade.as_deref() == Some(crate::CONTROL) && self.streams.iter().all(|s| s.raw.is_none());
        // Others of this kind, like a WebSocket, have no end either. Only this one has a body.
        let whole = end || request.upgrade.as_deref().is_some_and(|u| u != crate::CONFIGURATION);
        self.streams.push(Stream {
            id,
            request: None,
            raw: raw.then(Vec::new),
            out: VecDeque::new(),
            head: 0,
            window: self.initial,
            last: false,
            cut: whole && !end,
        });
        if whole {
            return Ok(Some(request));
        }
        if let Some(s) = self.stream(id) {
            s.request = Some(request);
        }
        Ok(None)
    }

    fn data(&mut self, flags: u8, id: u32, body: &[u8]) -> Result<Option<Request>, Failure> {
        let more = (body.len() as u32).to_be_bytes();
        if !body.is_empty() {
            self.frame(WINDOW_UPDATE, 0, 0, &more);
        }
        let body_part = content(flags, body)?;
        let end = flags & END_STREAM != 0;
        // The stream has ended in the meantime.
        let Some(s) = self.stream(id) else { return Ok(None) };
        if let Some(raw) = &mut s.raw {
            if end || raw.len() + body_part.len() > MAX_BLOCK {
                return Err("ControlStream".into());
            }
            raw.extend(body_part);
            if !body.is_empty() {
                self.frame(WINDOW_UPDATE, 0, id, &more);
            }
        } else if let Some(r) = &mut s.request {
            let room = MAX_BODY - r.body.len();
            r.body.extend(&body_part[..body_part.len().min(room)]);
            // Everything that the window allows is here, and still no end.
            (r.cut, s.cut) = (!end && r.body.len() == MAX_BODY || body_part.len() > room, !end);
            if end || r.cut {
                return Ok(s.request.take());
            }
        }
        Ok(None)
    }

    /// What arrived on a stream that stays open.
    pub fn take(&mut self, stream: u32) -> Vec<u8> {
        self.stream(stream).and_then(|s| s.raw.as_mut()).map(core::mem::take).unwrap_or_default()
    }

    pub fn respond(&mut self, stream: u32, headers: &[(&str, &str)]) {
        if self.stream(stream).is_some() {
            let mut block = Vec::new();
            headers.iter().for_each(|(name, value)| hpack::encode(&mut block, name, value));
            self.frame(HEADERS, END_HEADERS, stream, &block);
        }
    }

    pub fn send(&mut self, stream: u32, data: impl Into<Cow<'static, [u8]>>, last: bool) {
        // Nothing happens if the browser gave up in the meantime.
        if let Some(s) = self.stream(stream) {
            let data = data.into();
            if !data.is_empty() {
                s.out.push_back(data);
            }
            s.last |= last;
        }
    }

    /// The next bytes to send, at most one frame with data. Empty when there is nothing to do.
    pub fn output(&mut self) -> Vec<u8> {
        if self.out.is_empty() {
            self.next_data();
        }
        core::mem::take(&mut self.out)
    }

    fn next_data(&mut self) {
        let room = self.window;
        let ready = |s: &Stream| match s.out.front() {
            Some(_) => s.window.min(room) > 0,
            None => s.last,
        };
        let Some(at) = self.streams.iter().position(ready) else { return };
        // The others come first next time.
        let mut s = self.streams.remove(at);
        let mut piece: &[u8] = &[];
        if let Some(first) = s.out.front() {
            piece = &first[s.head..];
            piece = &piece[..piece.len().min(PIECE).min(s.window.min(room) as usize)];
        }
        let len = piece.len();
        let ends = s.out.front().is_none_or(|first| s.head + len == first.len());
        let end = s.last && ends && s.out.len() <= 1;
        self.out.extend(&(len as u32).to_be_bytes()[1..]);
        self.out.extend([DATA, if end { END_STREAM } else { 0 }]);
        self.out.extend(s.id.to_be_bytes());
        self.out.extend(piece);
        self.window -= len as i64;
        s.window -= len as i64;
        s.head += len;
        if ends {
            s.out.pop_front();
            s.head = 0;
        }
        if !end {
            self.streams.push(s);
        } else if s.cut {
            self.frame(RST_STREAM, 0, s.id, &[0; 4]);
        }
    }
}
