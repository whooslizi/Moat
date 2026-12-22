//! Local DNS server: answers every query sent to :53 on any IP, applies the rules, forwards the rest.

pub mod bypass;
pub mod upstream;

use crate::activity::{self, DNS_BLOCKED, DNS_QUERIES};
use crate::config::Dns;
use crate::engine::State;
use crate::netstack::ChanStream;
use crate::tailscale;
use hickory_proto::op::{Message, MessageType, OpCode, ResponseCode};
use hickory_proto::rr::RData;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{LazyLock, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const NAME_CACHE: usize = 8192;
static NAMES: LazyLock<Mutex<HashMap<IpAddr, String>>> = LazyLock::new(Default::default);

/// Domain last resolved to `ip`, for the activity log.
pub fn name_of(ip: IpAddr) -> String {
    NAMES.lock().unwrap().get(&ip).cloned().unwrap_or_default()
}

fn remember(name: &str, answer: &Message) {
    let mut m = NAMES.lock().unwrap();
    if m.len() > NAME_CACHE {
        m.clear(); // shortcut: wipe instead of LRU, fine for a log hint
    }
    for r in &answer.answers {
        match &r.data {
            RData::A(a) => m.insert(IpAddr::V4(a.0), name.to_string()),
            RData::AAAA(a) => m.insert(IpAddr::V6(a.0), name.to_string()),
            _ => None,
        };
    }
}

fn first_ip(answer: &Message) -> Option<IpAddr> {
    answer.answers.iter().find_map(|r| match &r.data {
        RData::A(a) => Some(IpAddr::V4(a.0)),
        RData::AAAA(a) => Some(IpAddr::V6(a.0)),
        _ => None,
    })
}

/// A reply with no records and the given code, echoing the question.
pub fn reply(q: &Message, code: ResponseCode) -> Option<Vec<u8>> {
    let mut r = Message::new(q.metadata.id, MessageType::Response, OpCode::Query);
    r.metadata.recursion_desired = q.metadata.recursion_desired;
    r.metadata.recursion_available = true;
    r.metadata.response_code = code;
    r.queries = q.queries.clone();
    r.to_vec().ok()
}

/// Empty answer with TC set: the client retries over TCP.
pub fn truncated(q: &[u8]) -> Option<Vec<u8>> {
    let msg = Message::from_vec(q).ok()?;
    let mut r = Message::from_vec(&reply(&msg, ResponseCode::NoError)?).ok()?;
    r.metadata.truncation = true;
    r.to_vec().ok()
}

/// Answer one DNS query. `uid` is only for the log (-1 when unknown).
pub async fn answer(st: &State, q: &[u8], uid: i32) -> Option<Vec<u8>> {
    let msg = Message::from_vec(q).ok()?;
    let name = msg.queries.first()?.name().to_ascii().trim_end_matches('.').to_ascii_lowercase();
    DNS_QUERIES.fetch_add(1, Relaxed);
    if let Dns::Block(reason) = st.rules.dns(&name) {
        DNS_BLOCKED.fetch_add(1, Relaxed);
        activity::record(uid, "dns", &name, None, 53, true, reason);
        return reply(&msg, ResponseCode::NXDomain);
    }
    let mut resp = None;
    // MagicDNS names always ask Tailscale, and its answer is final so they never leak to the provider.
    let tailnet = st.rules.tailnet_name(&name);
    if (tailnet || st.rules.cfg.dns_mode == "tailscale") && tailscale::running() {
        if let Ok(a) = tailscale::dns_query(q.to_vec()).await {
            let good = Message::from_vec(&a).is_ok_and(|m| m.metadata.response_code == ResponseCode::NoError && !m.answers.is_empty());
            if good || tailnet {
                resp = Some((a, "tailscale"));
            }
        }
    }
    if resp.is_none() {
        match st.resolver.query(q).await {
            Ok(a) => resp = Some((a, "")),
            Err(e) => {
                log::debug!("dns {name}: {e}");
                activity::record(uid, "dns", &name, None, 53, true, "upstream failed");
                return reply(&msg, ResponseCode::ServFail);
            }
        }
    }
    let (mut a, via) = resp?;
    if a.len() >= 2 {
        a[..2].copy_from_slice(&q[..2]);
    }
    if let Ok(m) = Message::from_vec(&a) {
        remember(&name, &m);
        activity::record(uid, "dns", &name, first_ip(&m), 53, false, via);
    }
    Some(a)
}

/// DNS over TCP to :53: length-prefixed queries on one connection.
pub async fn serve_tcp(st: std::sync::Arc<State>, mut s: ChanStream, uid: i32) {
    loop {
        let mut l = [0u8; 2];
        if s.read_exact(&mut l).await.is_err() {
            return;
        }
        let mut q = vec![0u8; u16::from_be_bytes(l) as usize];
        if s.read_exact(&mut q).await.is_err() {
            return;
        }
        let Some(a) = answer(&st, &q, uid).await else { return };
        let mut out = (a.len() as u16).to_be_bytes().to_vec();
        out.extend(a);
        if s.write_all(&out).await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use hickory_proto::rr::{Name, RecordType};
    use hickory_proto::op::Query;
    use std::str::FromStr;

    pub fn query(name: &str) -> Vec<u8> {
        let mut m = Message::new(0x1234, MessageType::Query, OpCode::Query);
        m.metadata.recursion_desired = true;
        m.add_query(Query::query(Name::from_str(name).unwrap(), RecordType::A));
        m.to_vec().unwrap()
    }

    #[tokio::test]
    async fn blocked_gets_nxdomain() {
        let _g = crate::activity::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let st = State::for_test(r#"{"block_domains":["ads.test"]}"#);
        let a = answer(&st, &query("x.ads.test."), -1).await.unwrap();
        let m = Message::from_vec(&a).unwrap();
        assert_eq!(m.metadata.id, 0x1234);
        assert_eq!(m.metadata.message_type, MessageType::Response);
        assert_eq!(m.metadata.response_code, ResponseCode::NXDomain);
        assert_eq!(m.queries.len(), 1);
        assert!(answer(&st, b"junk", -1).await.is_none());
    }
}

#[cfg(test)]
mod net_tests {
    use super::*;

    /// Needs internet: `cargo test --lib -- --ignored live_`.
    #[tokio::test]
    #[ignore]
    async fn live_resolvers() {
        for proto in ["doh", "dot", "doq"] {
            let host = if proto == "doq" { "dns.adguard-dns.com" } else { "cloudflare-dns.com" };
            let st = State::for_test(&format!(r#"{{"dns":{{"proto":"{proto}","host":"{host}","path":"/dns-query","ips":[]}}}}"#));
            if let Err(e) = st.resolver.query(&tests::query("example.com.")).await {
                panic!("{proto}: {e}");
            }
            let a = answer(&st, &tests::query("example.com."), -1).await.expect(proto);
            let m = Message::from_vec(&a).unwrap();
            assert_eq!(m.metadata.response_code, ResponseCode::NoError, "{proto}");
            assert!(!m.answers.is_empty(), "{proto}");
        }
    }
}
