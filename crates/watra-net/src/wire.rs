use crate::{Endpoint, HEADERS, Ip, MAX_DATAGRAM, MAX_FRAME, Mac, Transmit};

pub const ARP: u16 = 0x0806;
pub const IPV4: u16 = 0x0800;
pub const TCP: u8 = 6;
pub const UDP: u8 = 17;

pub fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

pub fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn sum(mut acc: u32, data: &[u8]) -> u32 {
    for pair in data.chunks(2) {
        acc += u32::from(pair[0]) << 8 | u32::from(*pair.get(1).unwrap_or(&0));
    }
    acc
}

/// Internet checksum. Over data that already contains a valid one it gives zero.
pub fn checksum(start: u32, data: &[u8]) -> u16 {
    let mut s = sum(start, data);
    while s > 0xffff {
        s = (s & 0xffff) + (s >> 16);
    }
    !(s as u16)
}

pub fn pseudo_sum(src: Ip, dst: Ip, protocol: u8, len: usize) -> u32 {
    sum(sum(u32::from(protocol) + len as u32, &src), &dst)
}

/// Writes the Ethernet and IPv4 headers for `len` bytes of payload.
pub fn headers(f: &mut [u8], src: Mac, dst: Mac, src_ip: Ip, dst_ip: Ip, protocol: u8, len: usize) {
    f[..6].copy_from_slice(&dst);
    f[6..12].copy_from_slice(&src);
    f[12..14].copy_from_slice(&IPV4.to_be_bytes());
    let ip = &mut f[14..34];
    ip.fill(0);
    ip[0] = 0x45;
    ip[2..4].copy_from_slice(&(20 + len as u16).to_be_bytes());
    ip[6] = 0x40; // do not fragment
    // Multicast DNS must not come from another network, and this proves that it does not.
    ip[8] = if dst_ip[0] == 224 { 255 } else { 64 };
    ip[9] = protocol;
    ip[12..16].copy_from_slice(&src_ip);
    ip[16..20].copy_from_slice(&dst_ip);
    let sum = checksum(0, ip);
    ip[10..12].copy_from_slice(&sum.to_be_bytes());
}

pub fn udp(mac: Mac, ip: Ip, port: u16, to: Endpoint, data: &[u8], tx: &mut impl Transmit) {
    if data.len() > MAX_DATAGRAM {
        return;
    }
    let mut f = [0u8; MAX_FRAME];
    let len = 8 + data.len();
    headers(&mut f, mac, to.mac, ip, to.ip, UDP, len);
    let u = &mut f[34..34 + len];
    u[..2].copy_from_slice(&port.to_be_bytes());
    u[2..4].copy_from_slice(&to.port.to_be_bytes());
    u[4..6].copy_from_slice(&(len as u16).to_be_bytes());
    u[8..].copy_from_slice(data);
    // Zero means "no checksum" in UDP, so a computed zero is sent as all ones.
    let sum = match checksum(pseudo_sum(ip, to.ip, UDP, len), u) {
        0 => 0xffff,
        s => s,
    };
    u[6..8].copy_from_slice(&sum.to_be_bytes());
    tx.transmit(&f[..HEADERS + data.len()]);
}
