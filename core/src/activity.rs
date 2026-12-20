//! Activity log (in-memory ring, off by default) and counters for the Home summary.

use std::collections::VecDeque;
use std::net::IpAddr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{SystemTime, UNIX_EPOCH};

const CAP: usize = 2000;

#[derive(uniffi::Record, Clone, Debug)]
pub struct Event {
    pub seq: u64,
    pub time_ms: u64,
    pub uid: i32,
    /// "dns", "tcp" or "udp".
    pub proto: String,
    pub domain: String,
    pub ip: String,
    pub port: u16,
    pub blocked: bool,
    /// Why: "allow rule", "rule", "adlist", "bypass", "app", "ip rule", "quic", "exit node offline", "dial failed", or a route name.
    pub reason: String,
}

#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct Stats {
    pub dns_queries: u64,
    pub dns_blocked: u64,
    pub flows: u64,
    pub flows_blocked: u64,
}

static ON: AtomicBool = AtomicBool::new(false);
// Never reset within the process, so Kotlin's after_seq cursor stays valid across restarts of the engine.
static SEQ: AtomicU64 = AtomicU64::new(0);
static RING: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());

pub static DNS_QUERIES: AtomicU64 = AtomicU64::new(0);
pub static DNS_BLOCKED: AtomicU64 = AtomicU64::new(0);
pub static FLOWS: AtomicU64 = AtomicU64::new(0);
pub static FLOWS_BLOCKED: AtomicU64 = AtomicU64::new(0);

pub fn on() -> bool {
    ON.load(Relaxed)
}

pub fn set_on(v: bool) {
    ON.store(v, Relaxed);
    if !v {
        RING.lock().unwrap().clear();
    }
}

#[allow(clippy::too_many_arguments)]
pub fn record(uid: i32, proto: &str, domain: &str, ip: Option<IpAddr>, port: u16, blocked: bool, reason: &str) {
    if !on() {
        return;
    }
    let e = Event {
        seq: SEQ.fetch_add(1, Relaxed) + 1,
        time_ms: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64),
        uid,
        proto: proto.into(),
        domain: domain.into(),
        ip: ip.map(|i| i.to_string()).unwrap_or_default(),
        port,
        blocked,
        reason: reason.into(),
    };
    let mut r = RING.lock().unwrap();
    if r.len() == CAP {
        r.pop_front();
    }
    r.push_back(e);
}

pub fn after(seq: u64) -> Vec<Event> {
    RING.lock().unwrap().iter().filter(|e| e.seq > seq).cloned().collect()
}

pub fn stats() -> Stats {
    Stats {
        dns_queries: DNS_QUERIES.load(Relaxed),
        dns_blocked: DNS_BLOCKED.load(Relaxed),
        flows: FLOWS.load(Relaxed),
        flows_blocked: FLOWS_BLOCKED.load(Relaxed),
    }
}

/// Tests that touch the global log take this, so they don't see each other's events.
#[cfg(test)]
pub static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        record(1, "dns", "a", None, 0, false, "");
        assert!(after(0).is_empty());
        set_on(true);
        for i in 0..CAP + 5 {
            record(1, "tcp", "a", None, i as u16, true, "app");
        }
        let all = after(0);
        assert_eq!(all.len(), CAP);
        let last = all.last().unwrap().seq;
        assert_eq!(after(last - 2).len(), 2);
        set_on(false);
        assert!(after(0).is_empty());
        set_on(true);
        record(1, "udp", "b", None, 1, false, "");
        assert_eq!(after(0)[0].seq, last + 1);
        set_on(false);
    }
}
