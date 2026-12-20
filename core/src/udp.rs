//! One task per UDP flow (src, dst): decide, open the upstream, relay until idle.

use crate::activity::{self, FLOWS, FLOWS_BLOCKED};
use crate::dns;
use crate::engine::{State, Tun};
use crate::packet::{self, UDP};
use crate::route;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;
use tokio::sync::mpsc;

const IDLE: Duration = Duration::from_secs(60);

async fn drain(rx: &mut mpsc::Receiver<Vec<u8>>) {
    while let Ok(Some(_)) = tokio::time::timeout(IDLE, rx.recv()).await {}
}

pub async fn run(st: Arc<State>, tun: Arc<Tun>, src: SocketAddr, dst: SocketAddr, mut rx: mpsc::Receiver<Vec<u8>>) {
    let uid = st.uid(UDP, src, dst);
    let log = |blocked: bool, reason: &str| {
        if activity::on() {
            activity::record(uid, "udp", &dns::name_of(dst.ip()), Some(dst.ip()), dst.port(), blocked, reason);
        }
    };
    if let Some(reason) = st.rules.flow(UDP, uid, dst) {
        FLOWS_BLOCKED.fetch_add(1, Relaxed);
        log(true, reason);
        // Stay in the flow table and swallow packets, so a blocked flow costs one decision, not one per packet.
        return drain(&mut rx).await;
    }
    FLOWS.fetch_add(1, Relaxed);
    let via = route::pick(&st, uid, dst.ip(), true);
    let mut up = match route::dial_udp(&st, via, dst).await {
        Ok(u) => u,
        Err(e) => {
            log::debug!("udp {dst} via {}: {e}", via.name());
            FLOWS_BLOCKED.fetch_add(1, Relaxed);
            log(true, if via == route::Via::Exit { "exit node offline" } else { "dial failed" });
            return drain(&mut rx).await;
        }
    };
    log(false, via.name());
    let mut buf = vec![0u8; 65535];
    loop {
        tokio::select! {
            m = tokio::time::timeout(IDLE, rx.recv()) => match m {
                Ok(Some(p)) => { let _ = up.send(&p).await; }
                _ => return,
            },
            r = up.recv(&mut buf) => match r {
                Ok(n) => {
                    // shortcut: replies bigger than the tun MTU are dropped (no IP fragmentation)
                    if let Some(p) = packet::udp(dst, src, &buf[..n]) {
                        tun.write(&p);
                    }
                }
                Err(_) => return,
            },
        }
    }
}
