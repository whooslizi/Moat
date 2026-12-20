//! IPv4/IPv6 CIDR set. Linear scan: user rule lists are small.

use std::net::IpAddr;

#[derive(Default, Clone)]
pub struct IpSet {
    v4: Vec<(u32, u8)>,
    v6: Vec<(u128, u8)>,
}

fn mask4(p: u8) -> u32 {
    if p == 0 { 0 } else { u32::MAX << (32 - p) }
}

fn mask6(p: u8) -> u128 {
    if p == 0 { 0 } else { u128::MAX << (128 - p) }
}

/// Parse "1.2.3.4", "1.2.3.0/24", "fd00::/8".
pub fn parse_cidr(s: &str) -> Option<(IpAddr, u8)> {
    let (ip, p) = match s.trim().split_once('/') {
        Some((ip, p)) => (ip.parse::<IpAddr>().ok()?, p.parse::<u8>().ok()?),
        None => {
            let ip = s.trim().parse::<IpAddr>().ok()?;
            (ip, if ip.is_ipv4() { 32 } else { 128 })
        }
    };
    let max = if ip.is_ipv4() { 32 } else { 128 };
    (p <= max).then_some((ip, p))
}

impl IpSet {
    pub fn insert(&mut self, cidr: &str) -> bool {
        match parse_cidr(cidr) {
            Some((IpAddr::V4(a), p)) => self.v4.push((u32::from(a) & mask4(p), p)),
            Some((IpAddr::V6(a), p)) => self.v6.push((u128::from(a) & mask6(p), p)),
            None => return false,
        }
        true
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(a) => {
                let a = u32::from(a);
                self.v4.iter().any(|&(n, p)| a & mask4(p) == n)
            }
            IpAddr::V6(a) => {
                if let Some(v4) = a.to_ipv4_mapped() {
                    return self.contains(IpAddr::V4(v4));
                }
                let a = u128::from(a);
                self.v6.iter().any(|&(n, p)| a & mask6(p) == n)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cidrs() {
        let mut s = IpSet::default();
        assert!(s.insert("10.1.2.3/8"));
        assert!(s.insert("1.1.1.1"));
        assert!(s.insert("fd7a:115c:a1e0::/48"));
        assert!(!s.insert("1.2.3.4/33"));
        assert!(!s.insert("nope"));
        assert!(s.contains("10.200.0.1".parse().unwrap()));
        assert!(!s.contains("11.0.0.1".parse().unwrap()));
        assert!(s.contains("1.1.1.1".parse().unwrap()));
        assert!(!s.contains("1.1.1.2".parse().unwrap()));
        assert!(s.contains("fd7a:115c:a1e0:ab::1".parse().unwrap()));
        assert!(!s.contains("fd7a:115c:a1e1::1".parse().unwrap()));
        assert!(s.contains("::ffff:10.0.0.1".parse().unwrap()));
        let mut all = IpSet::default();
        all.insert("0.0.0.0/0");
        assert!(all.contains("8.8.8.8".parse().unwrap()));
    }
}
