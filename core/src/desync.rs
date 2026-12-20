//! Anti-censorship byte functions: find SNI, split TLS records inside it, mangle HTTP Host.

fn u16_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize)
}

/// Offset and length of the SNI host name inside a buffer that starts with a TLS ClientHello record.
pub fn find_sni(b: &[u8]) -> Option<(usize, usize)> {
    if b.first()? != &0x16 || b.get(5)? != &0x01 {
        return None;
    }
    let rec_end = (5 + u16_at(b, 3)?).min(b.len());
    let mut p = 5 + 4 + 2 + 32; // record hdr, handshake hdr, version, random
    p += 1 + *b.get(p)? as usize; // session id
    p += 2 + u16_at(b, p)?; // cipher suites
    p += 1 + *b.get(p)? as usize; // compression
    let ext_end = (p + 2 + u16_at(b, p)?).min(rec_end);
    p += 2;
    while p + 4 <= ext_end {
        let (ty, len) = (u16_at(b, p)?, u16_at(b, p + 2)?);
        if ty == 0 {
            // server_name: list len (2), name type (1), name len (2), name
            let name_len = u16_at(b, p + 4 + 3)?;
            let start = p + 4 + 5;
            return (start + name_len <= rec_end).then_some((start, name_len));
        }
        p += 4 + len;
    }
    None
}

/// Where to cut a ClientHello: the middle of the SNI host name.
pub fn split_point(b: &[u8]) -> Option<usize> {
    let (off, len) = find_sni(b)?;
    Some(off + (len / 2).max(1))
}

/// Split the first TLS record into two records at absolute offset `at`.
/// The first new record ends at `at` in the output too, so the same offset works as a TCP split.
pub fn fragment_records(b: &[u8], at: usize) -> Option<Vec<u8>> {
    let end = 5 + u16_at(b, 3)?;
    if end > b.len() || at <= 5 || at >= end {
        return None;
    }
    let mut out = Vec::with_capacity(b.len() + 5);
    out.extend_from_slice(&b[..3]);
    out.extend_from_slice(&((at - 5) as u16).to_be_bytes());
    out.extend_from_slice(&b[5..at]);
    out.extend_from_slice(&b[..3]);
    out.extend_from_slice(&((end - at) as u16).to_be_bytes());
    out.extend_from_slice(&b[at..]);
    Some(out)
}

/// "\r\nHost: x" → "\r\nhoSt:x". Servers accept it; naive DPI misses it.
pub fn mangle_host(req: &[u8]) -> Option<Vec<u8>> {
    const PAT: &[u8] = b"\r\nHost: ";
    let i = req.windows(PAT.len()).position(|w| w == PAT)?;
    let mut out = Vec::with_capacity(req.len());
    out.extend_from_slice(&req[..i]);
    out.extend_from_slice(b"\r\nhoSt:");
    out.extend_from_slice(&req[i + PAT.len()..]);
    Some(out)
}

#[cfg(test)]
pub fn client_hello(host: &str) -> Vec<u8> {
    let name = host.as_bytes();
    let mut sni = vec![0, 0]; // ext type server_name
    sni.extend(((name.len() + 5) as u16).to_be_bytes());
    sni.extend(((name.len() + 3) as u16).to_be_bytes());
    sni.push(0);
    sni.extend((name.len() as u16).to_be_bytes());
    sni.extend(name);
    let other = [0x00, 0x0b, 0x00, 0x02, 0x01, 0x00]; // ec_point_formats, before SNI
    let mut body = vec![3, 3];
    body.extend([7u8; 32]);
    body.push(0); // session id
    body.extend([0, 2, 0x13, 0x01]);
    body.extend([1, 0]);
    body.extend(((other.len() + sni.len()) as u16).to_be_bytes());
    body.extend(other);
    body.extend(sni);
    let mut hs = vec![1];
    hs.extend(&(body.len() as u32).to_be_bytes()[1..]);
    hs.extend(body);
    let mut rec = vec![0x16, 3, 1];
    rec.extend((hs.len() as u16).to_be_bytes());
    rec.extend(hs);
    rec
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sni_found_and_split() {
        let h = client_hello("blocked.example");
        let (off, len) = find_sni(&h).unwrap();
        assert_eq!(&h[off..off + len], b"blocked.example");
        let at = split_point(&h).unwrap();
        assert!(at > off && at < off + len);
    }

    #[test]
    fn not_a_hello() {
        assert_eq!(find_sni(b"GET / HTTP/1.1\r\n"), None);
        assert_eq!(find_sni(&[0x16, 3, 1, 0, 50, 1, 0]), None);
        let h = client_hello("x.y");
        assert_eq!(find_sni(&h[..h.len() - 2]), None); // truncated name
    }

    #[test]
    fn fragment() {
        let h = client_hello("blocked.example");
        let at = split_point(&h).unwrap();
        let f = fragment_records(&h, at).unwrap();
        assert_eq!(f.len(), h.len() + 5);
        let l1 = u16::from_be_bytes([f[3], f[4]]) as usize;
        assert_eq!(5 + l1, at);
        let l2 = u16::from_be_bytes([f[at + 3], f[at + 4]]) as usize;
        assert_eq!(at + 5 + l2, f.len());
        let mut joined = f[5..at].to_vec();
        joined.extend(&f[at + 5..]);
        assert_eq!(joined, h[5..]);
        assert_eq!(fragment_records(&h, 3), None);
    }

    #[test]
    fn host() {
        let r = b"GET / HTTP/1.1\r\nHost: a.b\r\n\r\n";
        assert_eq!(mangle_host(r).unwrap(), b"GET / HTTP/1.1\r\nhoSt:a.b\r\n\r\n");
        assert_eq!(mangle_host(b"GET /"), None);
    }
}
