//! Built-in lists for blocking DNS bypasses: public DoH hostnames and well-known resolver IPs.

use crate::domainset::DomainSet;
use crate::ipset::IpSet;
use std::sync::LazyLock;

// shortcut: hand-picked list of the big public resolvers, load a maintained list if bypasses get through
const DOH_HOSTS: &[&str] = &[
    "use-application-dns.net", // Firefox canary: NXDOMAIN turns its built-in DoH off
    "dns.google",
    "dns.google.com",
    "cloudflare-dns.com",
    "one.one.one.one",
    "1dot1dot1dot1.cloudflare-dns.com",
    "dns.quad9.net",
    "dns9.quad9.net",
    "dns10.quad9.net",
    "dns11.quad9.net",
    "dns.adguard.com",
    "dns.adguard-dns.com",
    "dns-unfiltered.adguard.com",
    "doh.opendns.com",
    "dns.opendns.com",
    "dns.nextdns.io",
    "doh.cleanbrowsing.org",
    "doh.mullvad.net",
    "dns.mullvad.net",
    "dns.controld.com",
    "freedns.controld.com",
    "doh.dns.sb",
    "dns.alidns.com",
    "doh.pub",
    "dns.twnic.tw",
];

const RESOLVER_IPS: &[&str] = &[
    "1.1.1.1", "1.0.0.1", "1.1.1.2", "1.0.0.2", "1.1.1.3", "1.0.0.3",
    "8.8.8.8", "8.8.4.4",
    "9.9.9.9", "149.112.112.112", "9.9.9.10", "149.112.112.10", "9.9.9.11", "149.112.112.11",
    "94.140.14.14", "94.140.15.15", "94.140.14.140", "94.140.14.141",
    "208.67.222.222", "208.67.220.220",
    "45.90.28.0/24", "45.90.30.0/24",
    "76.76.2.0/24", "76.76.10.0/24",
    "185.228.168.0/24", "194.242.2.0/24",
    "223.5.5.5", "223.6.6.6", "1.12.12.12", "120.53.53.53",
    "2606:4700:4700::1111", "2606:4700:4700::1001",
    "2001:4860:4860::8888", "2001:4860:4860::8844",
    "2620:fe::fe", "2620:fe::9", "2620:fe::10", "2620:fe::11",
    "2a10:50c0::ad1:ff", "2a10:50c0::ad2:ff",
    "2620:119:35::35", "2620:119:53::53",
];

pub static DOH: LazyLock<DomainSet> = LazyLock::new(|| {
    let mut s = DomainSet::default();
    DOH_HOSTS.iter().for_each(|d| s.insert(d));
    s
});

pub static IPS: LazyLock<IpSet> = LazyLock::new(|| {
    let mut s = IpSet::default();
    RESOLVER_IPS.iter().for_each(|c| assert!(s.insert(c), "bad bypass cidr {c}"));
    s
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_parse() {
        assert!(DOH.matches("dns.google"));
        assert!(DOH.matches("abc.dns.nextdns.io"));
        assert!(!DOH.matches("google.com"));
        assert!(IPS.contains("8.8.8.8".parse().unwrap()));
        assert!(IPS.contains("45.90.28.7".parse().unwrap()));
        assert!(!IPS.contains("8.8.8.9".parse().unwrap()));
    }
}
