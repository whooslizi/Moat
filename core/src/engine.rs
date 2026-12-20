//! The tun loop: read packets, dispatch new flows to tasks, run the smoltcp stack, write packets back.

use crate::config::Rules;
use crate::dns::{self, upstream::Resolver};
use crate::netstack::{Flow, Key, Stack};
use crate::packet::{self, TCP, UDP};
use crate::wg::Wg;
use crate::{Platform, activity, tcp, udp};
use arc_swap::ArcSwap;
use smoltcp::wire::IpCidr;
use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use tokio::sync::mpsc::{self, error::TrySendError};

pub const MTU: usize = 1500;
/// smoltcp's own address. Android's side of the tun is 10.111.0.1 / fd00:6d6f:6174::1 (set in MoatVpnService.kt).
const STACK_V4: Ipv4Addr = Ipv4Addr::new(10, 111, 0, 2);
const STACK_V6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0x6d6f, 0x6174, 0, 0, 0, 0, 2);
/// Larger DNS answers get TC set so the client retries over TCP; we don't fragment.
const MAX_UDP_DNS: usize = 1400;

/// Everything a flow needs, immutable. Swapped whole on reconfigure; flows keep the one they started with.
pub struct State {
    pub rules: Rules,
    pub resolver: Arc<Resolver>,
    pub wg: Option<Arc<Wg>>,
    pub platform: Option<Arc<dyn Platform>>,
}

impl State {
    /// Must run inside the runtime (a new WireGuard tunnel spawns its task).
    pub fn build(rules: Rules, old: Option<&State>, platform: Option<Arc<dyn Platform>>) -> Result<State, String> {
        let resolver = match old {
            Some(o) if o.resolver.cfg == rules.cfg.dns => o.resolver.clone(),
            _ => Resolver::new(rules.cfg.dns.clone()),
        };
        let text = &rules.cfg.route.wg;
        let wg = if rules.cfg.route.mode == "wireguard" && !text.trim().is_empty() {
            // Same config text → same tunnel, so unrelated toggles don't drop connections.
            match old.and_then(|o| o.wg.clone()).filter(|w| &w.text == text) {
                Some(w) => Some(w),
                None => Some(Wg::start(text).map_err(|e| format!("WireGuard: {e}"))?),
            }
        } else {
            None
        };
        Ok(State { rules, resolver, wg, platform })
    }

    pub fn uid(&self, proto: u8, src: SocketAddr, dst: SocketAddr) -> i32 {
        self.platform
            .as_ref()
            .map_or(-1, |p| p.uid(proto, src.ip().to_string(), src.port(), dst.ip().to_string(), dst.port()))
    }

    #[cfg(test)]
    pub fn for_test(json: &str) -> State {
        State { rules: Rules::parse(json).unwrap(), resolver: Resolver::new(Default::default()), wg: None, platform: None }
    }
}

pub struct Tun {
    fd: AsyncFd<OwnedFd>,
}

impl Tun {
    pub fn new(fd: OwnedFd) -> io::Result<Tun> {
        // SAFETY: plain fcntl on an fd we own.
        unsafe {
            let fl = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
            libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, fl | libc::O_NONBLOCK);
        }
        // SAFETY: we own the fd and it lives exactly as long as this AsyncFd.
        let fd = unsafe { AsyncFd::register_with_interest(fd, tokio::io::Interest::READABLE) }.map_err(io::Error::from)?;
        Ok(Tun { fd })
    }

    /// One packet per write; safe from any thread.
    // shortcut: a packet is dropped if the tun queue is full (EAGAIN), TCP retransmits; add a queue if UDP loss shows up
    pub fn write(&self, p: &[u8]) {
        // SAFETY: writes p.len() bytes from a valid slice.
        unsafe { libc::write(self.fd.as_raw_fd(), p.as_ptr().cast(), p.len()) };
    }

    async fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let mut g = self.fd.readable().await?;
            let r = g.try_io(|f| {
                // SAFETY: reads at most buf.len() bytes into buf.
                let n = unsafe { libc::read(f.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
                if n < 0 { Err(io::Error::last_os_error()) } else { Ok(n as usize) }
            });
            if let Ok(r) = r {
                return r;
            }
        }
    }
}

pub enum Cmd {
    /// Dial worked: listen, take the held SYN, bridge to `flow`.
    Accept { key: Key, syn: Vec<u8>, flow: Flow },
    /// Blocked or dial failed: feed the SYN to the stack with no listener, which answers RST.
    Reject { key: Key, syn: Vec<u8> },
}

pub async fn run(tun: Arc<Tun>, state: Arc<ArcSwap<State>>) {
    let mut stack = Stack::new(&[IpCidr::new(STACK_V4.into(), 24), IpCidr::new(STACK_V6.into(), 64)], MTU);
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
    let mut pending: HashSet<Key> = HashSet::new();
    let mut udp_flows: HashMap<Key, mpsc::Sender<Vec<u8>>> = HashMap::new();
    let mut buf = vec![0u8; 65536];
    let mut sweep = tokio::time::interval(Duration::from_secs(30));
    let notify = stack.notify.clone();
    loop {
        let delay = stack.delay();
        tokio::select! {
            r = tun.read(&mut buf) => match r {
                Ok(n) => {
                    let st = state.load_full();
                    let pkt = &buf[..n];
                    let Some(p) = packet::parse(pkt) else { continue };
                    let key = (p.src, p.dst);
                    if p.proto == TCP {
                        if !p.syn || stack.has(&key) {
                            stack.input(pkt.to_vec());
                        } else if pending.insert(key) {
                            tokio::spawn(tcp::handle(st, key, pkt.to_vec(), cmd_tx.clone(), notify.clone()));
                        } // else: SYN retransmit while we dial
                    } else if p.proto == UDP {
                        let payload = pkt[p.payload.clone()].to_vec();
                        if p.dst.port() == 53 && st.rules.answers_dns() {
                            tokio::spawn(answer_udp(st, tun.clone(), p.src, p.dst, payload));
                            continue;
                        }
                        let payload = match udp_flows.get(&key).map(|tx| tx.try_send(payload)) {
                            Some(Ok(())) | Some(Err(TrySendError::Full(_))) => continue,
                            Some(Err(TrySendError::Closed(p))) => p,
                            None => pkt[p.payload].to_vec(),
                        };
                        let (tx, rx) = mpsc::channel(64);
                        let _ = tx.try_send(payload);
                        udp_flows.insert(key, tx);
                        tokio::spawn(udp::run(st, tun.clone(), key.0, key.1, rx));
                    }
                }
                Err(e) => {
                    log::error!("tun read: {e}");
                    return;
                }
            },
            Some(c) = cmd_rx.recv() => match c {
                Cmd::Accept { key, syn, flow } => {
                    pending.remove(&key);
                    stack.accept(key, syn, flow);
                }
                Cmd::Reject { key, syn } => {
                    pending.remove(&key);
                    stack.input(syn);
                }
            },
            _ = notify.notified() => {}
            _ = tokio::time::sleep(delay) => {}
            _ = sweep.tick() => udp_flows.retain(|_, tx| !tx.is_closed()),
        }
        stack.poll();
        for p in stack.dev.tx.drain(..) {
            tun.write(&p);
        }
    }
}

async fn answer_udp(st: Arc<State>, tun: Arc<Tun>, src: SocketAddr, dst: SocketAddr, q: Vec<u8>) {
    let uid = if activity::on() { st.uid(UDP, src, dst) } else { -1 };
    let Some(mut a) = dns::answer(&st, &q, uid).await else { return };
    if a.len() > MAX_UDP_DNS {
        match dns::truncated(&q) {
            Some(t) => a = t,
            None => return,
        }
    }
    if let Some(p) = packet::udp(dst, src, &a) {
        tun.write(&p);
    }
}
