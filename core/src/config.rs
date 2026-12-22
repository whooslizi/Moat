//! Config JSON → immutable rules. The engine wraps them in `State` and swaps it atomically.

use crate::dns::bypass;
use crate::domainset::DomainSet;
use crate::ipset::IpSet;
use crate::packet::UDP;
use serde::Deserialize;
use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct Config {
    /// "moat" (answer :53 with rules, forward encrypted), "tailscale" (same, Tailscale's resolver first),
    /// or "off" (don't touch DNS: :53 flows pass through to their destination like any UDP/TCP).
    pub dns_mode: String,
    pub dns: DnsCfg,
    /// Block :853, DoH to known resolver IPs, and lookups of public DoH hostnames.
    pub block_bypass: bool,
    pub blocked_uids: Vec<i32>,
    /// Paths of downloaded list files.
    pub adlists: Vec<String>,
    pub allow_domains: Vec<String>,
    pub block_domains: Vec<String>,
    pub block_ips: Vec<String>,
    pub log: bool,
    pub desync: Desync,
    pub route: RouteCfg,
    pub tailscale: TsCfg,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct DnsCfg {
    /// "doh", "dot" or "doq".
    pub proto: String,
    pub host: String,
    /// 0 = 443 for DoH, 853 for DoT/DoQ.
    pub port: u16,
    /// DoH path.
    pub path: String,
    /// Bootstrap addresses; empty = resolve `host` with the system resolver.
    pub ips: Vec<IpAddr>,
}

impl Default for DnsCfg {
    fn default() -> Self {
        DnsCfg {
            proto: "doh".into(),
            host: "cloudflare-dns.com".into(),
            port: 0,
            path: "/dns-query".into(),
            ips: vec!["1.1.1.1".parse().unwrap(), "1.0.0.1".parse().unwrap()],
        }
    }
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct Desync {
    pub sni_split: bool,
    pub tls_frag: bool,
    pub host_mangle: bool,
    pub block_quic: bool,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct RouteCfg {
    /// "direct", "proxy", "wireguard" or "exit_node".
    pub mode: String,
    /// UIDs that take the route; None = all apps.
    pub apps: Option<Vec<i32>>,
    pub proxy: ProxyCfg,
    /// Active WireGuard profile in wg-quick format.
    pub wg: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct ProxyCfg {
    /// "socks5" or "http".
    pub kind: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct TsCfg {
    pub enabled: bool,
    /// MagicDNS suffix (e.g. tail1234.ts.net). Names under it go to Tailscale's resolver in every answering DNS mode.
    pub magic_suffix: String,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Dns {
    Forward,
    Block(&'static str),
}

pub struct Rules {
    pub cfg: Config,
    pub allow: DomainSet,
    pub block: DomainSet,
    pub adlist: Arc<DomainSet>,
    pub block_ips: IpSet,
    pub blocked_uids: HashSet<i32>,
    pub route_apps: Option<HashSet<i32>>,
}

type ListKey = Vec<(String, Option<SystemTime>)>;
static ADLIST_CACHE: Mutex<Option<(ListKey, Arc<DomainSet>)>> = Mutex::new(None);

/// Parse list files, reusing the last result if the same files are unchanged.
fn load_adlists(paths: &[String]) -> Arc<DomainSet> {
    let key: ListKey = paths.iter().map(|p| (p.clone(), std::fs::metadata(p).and_then(|m| m.modified()).ok())).collect();
    let mut cache = ADLIST_CACHE.lock().unwrap();
    if let Some((k, set)) = cache.as_ref() {
        if *k == key {
            return set.clone();
        }
    }
    let mut set = DomainSet::default();
    for p in paths {
        match std::fs::read_to_string(p) {
            Ok(t) => set.add_list(&t),
            Err(e) => log::warn!("adlist {p}: {e}"),
        }
    }
    log::info!("adlists: {} domains", set.len());
    let set = Arc::new(set);
    *cache = Some((key, set.clone()));
    set
}

impl Rules {
    pub fn parse(json: &str) -> Result<Rules, String> {
        let cfg: Config = serde_json::from_str(json).map_err(|e| format!("config: {e}"))?;
        let mut allow = DomainSet::default();
        cfg.allow_domains.iter().for_each(|d| allow.insert(d));
        let mut block = DomainSet::default();
        cfg.block_domains.iter().for_each(|d| block.insert(d));
        let mut block_ips = IpSet::default();
        for c in &cfg.block_ips {
            if !block_ips.insert(c) {
                log::warn!("bad cidr {c}");
            }
        }
        Ok(Rules {
            adlist: load_adlists(&cfg.adlists),
            allow,
            block,
            block_ips,
            blocked_uids: cfg.blocked_uids.iter().copied().collect(),
            route_apps: cfg.route.apps.as_ref().map(|a| a.iter().copied().collect()),
            cfg,
        })
    }

    /// DNS decision order: user allow → user block → adlists → bypass list.
    pub fn dns(&self, name: &str) -> Dns {
        if self.allow.matches(name) {
            Dns::Forward
        } else if self.block.matches(name) {
            Dns::Block("rule")
        } else if self.adlist.matches(name) {
            Dns::Block("adlist")
        } else if self.cfg.block_bypass && bypass::DOH.matches(name) {
            Dns::Block("bypass")
        } else {
            Dns::Forward
        }
    }

    /// Block reason for a new flow, or None to let it through. Port 53 only gets here in DNS "off" mode.
    pub fn flow(&self, proto: u8, uid: i32, dst: SocketAddr) -> Option<&'static str> {
        let bypass = self.cfg.block_bypass;
        if bypass && (dst.port() == 853 || dst.port() == 443 && bypass::IPS.contains(dst.ip())) {
            Some("bypass")
        } else if self.blocked_uids.contains(&uid) {
            Some("app")
        } else if self.block_ips.contains(dst.ip()) {
            Some("ip rule")
        } else if proto == UDP && dst.port() == 443 && self.cfg.desync.block_quic {
            Some("quic")
        } else {
            None
        }
    }

    /// True if Moat answers DNS itself; false in "off" mode, where :53 is forwarded untouched.
    pub fn answers_dns(&self) -> bool {
        self.cfg.dns_mode != "off"
    }

    /// True if `name` belongs to the tailnet's MagicDNS domain.
    pub fn tailnet_name(&self, name: &str) -> bool {
        let sfx = self.cfg.tailscale.magic_suffix.trim_matches('.').to_ascii_lowercase();
        self.cfg.tailscale.enabled && !sfx.is_empty() && (name == sfx || name.ends_with(&format!(".{sfx}")))
    }

    pub fn routed(&self, uid: i32) -> bool {
        self.route_apps.as_ref().is_none_or(|a| a.contains(&uid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::TCP;

    #[test]
    fn dns_order() {
        let r = Rules::parse(r#"{"allow_domains":["ok.ads.com","dns.google"],"block_domains":["evil.com"],"block_bypass":true}"#).unwrap();
        let mut ad = DomainSet::default();
        ad.add_list("ads.com\nevil.com\n");
        let r = Rules { adlist: Arc::new(ad), ..r };
        assert_eq!(r.dns("x.ok.ads.com"), Dns::Forward);
        assert_eq!(r.dns("evil.com"), Dns::Block("rule"));
        assert_eq!(r.dns("tracker.ads.com"), Dns::Block("adlist"));
        assert_eq!(r.dns("dns.google"), Dns::Forward);
        assert_eq!(r.dns("cloudflare-dns.com"), Dns::Block("bypass"));
        assert_eq!(r.dns("example.org"), Dns::Forward);
    }

    #[test]
    fn flow_rules() {
        let r = Rules::parse(
            r#"{"blocked_uids":[10100],"block_ips":["203.0.113.0/24"],"block_bypass":true,"desync":{"block_quic":true},
                "route":{"apps":[10200]}}"#,
        )
        .unwrap();
        let a = |s: &str| s.parse::<SocketAddr>().unwrap();
        assert_eq!(r.flow(TCP, 1, a("1.2.3.4:853")), Some("bypass"));
        assert_eq!(r.flow(TCP, 1, a("8.8.8.8:443")), Some("bypass"));
        assert_eq!(r.flow(TCP, 1, a("8.8.8.8:80")), None);
        assert_eq!(r.flow(TCP, 10100, a("1.2.3.4:80")), Some("app"));
        assert_eq!(r.flow(TCP, 1, a("203.0.113.9:80")), Some("ip rule"));
        assert_eq!(r.flow(UDP, 1, a("1.2.3.4:443")), Some("quic"));
        assert_eq!(r.flow(TCP, 1, a("1.2.3.4:443")), None);
        assert!(r.routed(10200) && !r.routed(1));
        assert!(Rules::parse("{}").unwrap().routed(1));
        assert!(Rules::parse("{}").unwrap().answers_dns());
        assert!(!Rules::parse(r#"{"dns_mode":"off"}"#).unwrap().answers_dns());
        assert!(Rules::parse("nope").is_err());
        let t = Rules::parse(r#"{"tailscale":{"enabled":true,"magic_suffix":"tail12.ts.net"}}"#).unwrap();
        assert!(t.tailnet_name("laptop.tail12.ts.net") && !t.tailnet_name("eviltail12.ts.net") && !t.tailnet_name("example.com"));
        assert!(!Rules::parse(r#"{"tailscale":{"magic_suffix":"tail12.ts.net"}}"#).unwrap().tailnet_name("laptop.tail12.ts.net"));
    }

    #[test]
    fn bypass_off() {
        let r = Rules::parse("{}").unwrap();
        assert_eq!(r.dns("dns.google"), Dns::Forward);
        assert_eq!(r.flow(TCP, 1, "8.8.8.8:853".parse().unwrap()), None);
    }
}
