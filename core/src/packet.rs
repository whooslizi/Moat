//! Raw IP packet parsing (just what flow dispatch needs) and UDP packet building.

use smoltcp::phy::ChecksumCapabilities;
use smoltcp::wire::{IpAddress, IpProtocol, Ipv4Packet, Ipv4Repr, Ipv6Packet, Ipv6Repr, UdpPacket, UdpRepr};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::ops::Range;

pub const TCP: u8 = 6;
pub const UDP: u8 = 17;

#[derive(Debug, Clone, PartialEq)]
pub struct Pkt {
    pub proto: u8,
    pub src: SocketAddr,
    pub dst: SocketAddr,
    /// TCP SYN without ACK: a new connection.
    pub syn: bool,
    /// UDP payload range (empty for TCP).
    pub payload: Range<usize>,
}

fn port(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]))
}

/// Parse a TCP or UDP packet. Fragments, IPv6 extension headers and other protocols give None.
// shortcut: IP fragments and v6 extension headers are dropped, handle them if real traffic needs it
pub fn parse(b: &[u8]) -> Option<Pkt> {
    let (proto, src, dst, off, end): (u8, IpAddr, IpAddr, usize, usize) = match b.first()? >> 4 {
        4 => {
            let ihl = (b[0] & 0x0f) as usize * 4;
            let frag = u16::from_be_bytes([*b.get(6)?, *b.get(7)?]);
            if frag & 0x3fff != 0 || ihl < 20 {
                return None;
            }
            let s: [u8; 4] = b.get(12..16)?.try_into().ok()?;
            let d: [u8; 4] = b.get(16..20)?.try_into().ok()?;
            let total = (port(b, 2)? as usize).min(b.len());
            (b[9], Ipv4Addr::from(s).into(), Ipv4Addr::from(d).into(), ihl, total)
        }
        6 => {
            let s: [u8; 16] = b.get(8..24)?.try_into().ok()?;
            let d: [u8; 16] = b.get(24..40)?.try_into().ok()?;
            let end = (40 + port(b, 4)? as usize).min(b.len());
            (b[6], Ipv6Addr::from(s).into(), Ipv6Addr::from(d).into(), 40, end)
        }
        _ => return None,
    };
    let (sp, dp) = (port(b, off)?, port(b, off + 2)?);
    let (syn, payload) = match proto {
        TCP => {
            let flags = *b.get(off + 13)?;
            (flags & 0x02 != 0 && flags & 0x10 == 0, 0..0)
        }
        UDP => {
            let ulen = port(b, off + 4)? as usize;
            if ulen < 8 || off + ulen > end {
                return None;
            }
            (false, off + 8..off + ulen)
        }
        _ => return None,
    };
    Some(Pkt { proto, src: SocketAddr::new(src, sp), dst: SocketAddr::new(dst, dp), syn, payload })
}

/// Build an IP+UDP packet with valid checksums. Both addresses must be the same family.
pub fn udp(src: SocketAddr, dst: SocketAddr, payload: &[u8]) -> Option<Vec<u8>> {
    let caps = ChecksumCapabilities::default();
    let repr = UdpRepr { src_port: src.port(), dst_port: dst.port() };
    let l4 = 8 + payload.len();
    let (s, d): (IpAddress, IpAddress) = (src.ip().into(), dst.ip().into());
    let mut buf;
    let ip_payload: &mut [u8] = match (src.ip(), dst.ip()) {
        (IpAddr::V4(sa), IpAddr::V4(da)) => {
            let ip = Ipv4Repr { src_addr: sa, dst_addr: da, next_header: IpProtocol::Udp, payload_len: l4, hop_limit: 64 };
            buf = vec![0u8; ip.buffer_len() + l4];
            let mut p = Ipv4Packet::new_unchecked(&mut buf[..]);
            ip.emit(&mut p, &caps);
            &mut buf[20..]
        }
        (IpAddr::V6(sa), IpAddr::V6(da)) => {
            let ip = Ipv6Repr { src_addr: sa, dst_addr: da, next_header: IpProtocol::Udp, payload_len: l4, hop_limit: 64 };
            buf = vec![0u8; ip.buffer_len() + l4];
            let mut p = Ipv6Packet::new_unchecked(&mut buf[..]);
            ip.emit(&mut p);
            &mut buf[40..]
        }
        _ => return None,
    };
    let mut u = UdpPacket::new_unchecked(ip_payload);
    repr.emit(&mut u, &s, &d, payload.len(), |b| b.copy_from_slice(payload), &caps);
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn udp_roundtrip_v4_v6() {
        for (a, b) in [("10.0.0.1:1234", "8.8.8.8:53"), ("[fd00::1]:5", "[2001:db8::2]:443")] {
            let (a, b): (SocketAddr, SocketAddr) = (a.parse().unwrap(), b.parse().unwrap());
            let pkt = udp(a, b, b"hello").unwrap();
            let p = parse(&pkt).unwrap();
            assert_eq!((p.proto, p.src, p.dst, p.syn), (UDP, a, b, false));
            assert_eq!(&pkt[p.payload], b"hello");
            if a.is_ipv4() {
                let ip = Ipv4Packet::new_checked(&pkt[..]).unwrap();
                assert!(ip.verify_checksum());
                let u = UdpPacket::new_checked(ip.payload()).unwrap();
                assert!(u.verify_checksum(&a.ip().into(), &b.ip().into()));
            }
        }
        assert!(udp("1.1.1.1:1".parse().unwrap(), "[::1]:1".parse().unwrap(), b"").is_none());
    }

    #[test]
    fn tcp_syn_and_junk() {
        let mut p = vec![0x45, 0, 0, 40, 0, 0, 0x40, 0, 64, 6, 0, 0, 10, 0, 0, 1, 1, 1, 1, 1];
        p.extend([0x30, 0x39, 0x01, 0xbb, 0, 0, 0, 0, 0, 0, 0, 0, 0x50, 0x02, 0xff, 0xff, 0, 0, 0, 0]);
        let x = parse(&p).unwrap();
        assert!(x.syn && x.proto == TCP && x.dst.port() == 443 && x.src.port() == 12345);
        p[33] = 0x12; // SYN+ACK
        assert!(!parse(&p).unwrap().syn);
        p[6] = 0x20; // more fragments
        assert!(parse(&p).is_none());
        assert!(parse(&[0x45]).is_none());
        assert!(parse(&[]).is_none());
    }
}
