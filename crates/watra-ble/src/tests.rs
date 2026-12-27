use super::*;
use alloc::vec;

struct Rig {
    p: Peripheral,
    sent: Vec<Vec<u8>>,
    written: Vec<Vec<u8>>,
}

impl Rig {
    fn new() -> Self {
        let mut r = Rig { p: Peripheral::new("Watra-01020304"), sent: vec![], written: vec![] };
        r.p.start(&mut |x: &[u8]| r.sent.push(x.to_vec()));
        for op in INIT {
            let c = r.sent.pop().unwrap();
            assert_eq!(c[1..3], op.to_le_bytes());
            assert_eq!(c.len(), 4 + c[3] as usize);
            let [a, b] = op.to_le_bytes();
            let mut e = vec![4, 0x0e, 0, 1, a, b, 0];
            if op == op::LE_READ_BUFFER_SIZE {
                e.extend([251, 0, 2]);
            }
            r.feed(0, &e);
        }
        assert!(r.sent.is_empty());
        r
    }
    fn connected() -> Self {
        let mut r = Self::new();
        r.feed(0, &[4, 0x3e, 19, 1, 0, 0x40, 0, 1, 0, 1, 2, 3, 4, 5, 6, 0, 0, 0, 0, 0, 0, 0]);
        assert!(r.p.is_connected(0x40));
        // Others may come too.
        assert_eq!(r.sent.pop().unwrap(), [1, 0x0a, 0x20, 1, 1]);
        r
    }
    fn feed(&mut self, now: u64, x: &[u8]) {
        self.p.receive(now, x, &mut |x: &[u8]| self.sent.push(x.to_vec()), &mut |_, x: &[u8]| {
            self.written.push(x.to_vec())
        });
    }
    fn acl(&mut self, flags: u16, data: &[u8]) {
        let mut p = vec![2];
        p.extend((0x40 | flags << 12).to_le_bytes());
        p.extend((data.len() as u16).to_le_bytes());
        p.extend(data);
        self.feed(0, &p);
    }
    fn att(&mut self, pdu: &[u8]) -> Vec<u8> {
        let mut l = (pdu.len() as u16).to_le_bytes().to_vec();
        l.extend([4, 0]);
        l.extend(pdu);
        self.acl(2, &l);
        self.done(1);
        self.sent.pop().map(|p| p[9..].to_vec()).unwrap_or_default()
    }
    fn done(&mut self, n: u8) {
        self.feed(0, &[4, 0x13, 5, 1, 0x40, 0, n, 0]);
    }
}

#[test]
fn discovery_like_a_real_central() {
    let mut r = Rig::connected();
    assert_eq!(r.att(&[2, 0xb9, 0]), [3, 247, 0]);
    // Services: the 16 bit one first, the 128 bit one in a second round.
    assert_eq!(r.att(&[0x10, 1, 0, 255, 255, 0, 0x28]), [0x11, 6, 1, 0, 3, 0, 0, 0x18]);
    let s = r.att(&[0x10, 4, 0, 255, 255, 0, 0x28]);
    assert_eq!((&s[..6], &s[6..]), (&[0x11, 20, 4, 0, 9, 0][..], &SERVICE[..]));
    assert_eq!(r.att(&[0x10, 10, 0, 255, 255, 0, 0x28]), [1, 0x10, 10, 0, 0x0a]);
    // Service by UUID.
    let mut find = vec![6, 1, 0, 255, 255, 0, 0x28];
    find.extend(SERVICE);
    assert_eq!(r.att(&find), [7, 4, 0, 9, 0]);
    // Characteristics and the descriptor.
    let c = r.att(&[8, 4, 0, 9, 0, 3, 0x28]);
    assert_eq!((c[1], c.len()), (21, 2 + 42));
    assert_eq!(r.att(&[4, 9, 0, 9, 0]), [5, 1, 9, 0, 2, 0x29]);
    // Name, also with a long read.
    assert_eq!(r.att(&[0x0a, 3, 0]), b"\x0bWatra-01020304");
    assert_eq!(r.att(&[0x0c, 3, 0, 6, 0]), b"\x0d01020304");
    // Unknown and malformed requests get errors, never a panic.
    assert_eq!(r.att(&[0x16, 6, 0, 0, 0]), [1, 0x16, 0, 0, 6]);
    assert_eq!(r.att(&[8, 9, 0, 1, 0, 3, 0x28])[4], 1);
    for op in 0..=255u8 {
        for len in 0..6 {
            r.att(&[&[op][..], &vec![1; len]].concat());
        }
    }
}

#[test]
fn pipe_with_flow_control_and_reassembly() {
    let mut r = Rig::connected();
    assert_eq!(r.p.piece_len(0x40), None);
    r.att(&[2, 247, 0]);
    assert_eq!(r.att(&[0x12, 9, 0, 1, 0]), [0x13]);
    assert_eq!(r.p.piece_len(0x40), Some(244));
    // One write split in two ACL fragments.
    r.acl(2, &[5, 0, 4, 0, 0x52, 6]);
    r.acl(1, &[0, 0xaa, 0xbb]);
    assert_eq!(r.written, [[0xaa, 0xbb]]);
    // Two buffers in the controller, so the third notification waits.
    for i in 0..3 {
        r.p.notify(0x40, i, &[9; 243], &mut |x: &[u8]| r.sent.push(x.to_vec()));
    }
    assert_eq!(r.sent.len(), 2);
    assert_eq!(r.sent[0][5..13], [247, 0, 4, 0, 0x1b, 8, 0, 0]);
    r.done(1);
    assert_eq!(r.sent.len(), 3);
}

#[test]
fn questions_without_end_do_not_fill_the_memory() {
    let mut r = Rig::connected();
    r.att(&[2, 247, 0]);
    r.att(&[0x12, 9, 0, 1, 0]);
    // The controller never says that anything was sent.
    for i in 0..100 {
        r.p.notify(0x40, i, &[9; 243], &mut |x: &[u8]| r.sent.push(x.to_vec()));
    }
    assert_eq!(r.p.queue.len(), QUEUE - ANSWERS);
    assert!(!r.p.fits(0x40, 1));
    for _ in 0..100 {
        r.acl(2, &[3, 0, 4, 0, 0x0a, 3, 0]);
        r.acl(2, &[2, 0, 5, 0, 0x12, 1]);
        r.acl(2, &[1, 0, 6, 0, 1]);
    }
    assert_eq!(r.p.queue.len(), QUEUE);

    // A controller with small buffers cuts one notification into ten.
    let mut r = Rig::connected();
    r.att(&[2, 247, 0]);
    r.att(&[0x12, 9, 0, 1, 0]);
    (r.p.acl_len, r.p.acl_total) = (27, 0);
    // The last piece counts only for what it is.
    assert!(r.p.fits(0x40, 2 * 243 + 100) && !r.p.fits(0x40, 2 * 243 + 101));
    for i in 0..3 {
        r.p.notify(0x40, i, &[9; 243], &mut |x: &[u8]| r.sent.push(x.to_vec()));
    }
    assert_eq!(r.p.queue.len(), 20);
}

#[test]
fn drops_strangers_and_advertises_again() {
    let mut r = Rig::connected();
    r.p.trust(0x40, 1);
    r.p.poll(15_001, &mut |x: &[u8]| r.sent.push(x.to_vec()));
    assert!(r.sent.is_empty());
    r.p.poll(15_002, &mut |x: &[u8]| r.sent.push(x.to_vec()));
    assert_eq!(r.sent.pop().unwrap(), [1, 6, 4, 3, 0x40, 0, 0x13]);
    r.feed(0, &[4, 5, 4, 0, 0x40, 0, 0x16]);
    assert!(!r.p.is_connected(0x40));
    assert_eq!(r.sent.pop().unwrap(), [1, 0x0a, 0x20, 1, 1]);
}

#[test]
fn silent_after_it_is_turned_off() {
    let mut r = Rig::connected();
    r.p.stop(&mut |x: &[u8]| r.sent.push(x.to_vec()));
    let [a, b] = op::RESET.to_le_bytes();
    assert_eq!(r.sent.pop().unwrap(), [1, a, b, 0]);
    r.feed(0, &[4, 0x0e, 4, 1, a, b, 0]);
    assert!(r.sent.is_empty() && !r.p.is_started());
    r.p.start(&mut |x: &[u8]| r.sent.push(x.to_vec()));
    r.sent.clear();
    r.feed(0, &[4, 0x0e, 4, 1, a, b, 0]);
    assert_eq!(r.sent.len(), 1);
}

#[test]
fn several_connections_do_not_mix() {
    let mut r = Rig::connected();
    let connect =
        |r: &mut Rig, n: u8| r.feed(0, &[4, 0x3e, 19, 1, 0, n, 0, 1, 0, 1, 2, 3, 4, 5, 6, 0, 0, 0, 0, 0, 0, 0]);
    connect(&mut r, 0x41);
    assert_eq!(r.sent.len(), 1, "there is room for one more");
    connect(&mut r, 0x42);
    assert_eq!(r.sent.len(), 1, "and now there is none");
    r.sent.clear();
    // Only the first one subscribes.
    r.att(&[2, 247, 0]);
    r.att(&[0x12, 9, 0, 1, 0]);
    assert_eq!((r.p.piece_len(0x40), r.p.piece_len(0x41)), (Some(244), None));
    let notify = |r: &mut Rig, conn| r.p.notify(conn, 0, &[9; 10], &mut |x: &[u8]| r.sent.push(x.to_vec()));
    notify(&mut r, 0x41);
    assert!(r.sent.is_empty());
    for _ in 0..3 {
        notify(&mut r, 0x40);
    }
    // Two are in the controller. When their connection ends, their buffers are free again.
    assert_eq!(r.sent.len(), 2);
    r.feed(0, &[4, 5, 4, 0, 0x40, 0, 0x16]);
    assert!(r.p.is_connected(0x41) && r.p.queue.is_empty());
    r.sent.clear();
    r.p.stop(&mut |x: &[u8]| r.sent.push(x.to_vec()));
    assert_eq!(r.sent, [[1, 3, 12, 0]]);
    assert!(!r.p.is_started() && !r.p.is_connected(0x41));
}
