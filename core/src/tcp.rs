//! One task per new TCP flow: decide, dial the destination before accepting, then pump.

use crate::activity::{self, FLOWS, FLOWS_BLOCKED};
use crate::config::Desync;
use crate::desync;
use crate::dns;
use crate::engine::{Cmd, State};
use crate::netstack::{self, ChanStream, Key};
use crate::packet::TCP;
use crate::route::{self, Conn, Via};
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Notify, mpsc};

pub async fn handle(st: Arc<State>, key: Key, syn: Vec<u8>, cmd: mpsc::UnboundedSender<Cmd>, notify: Arc<Notify>) {
    let (src, dst) = key;
    let uid = st.uid(TCP, src, dst);
    let log = |blocked: bool, reason: &str| {
        if activity::on() {
            activity::record(uid, "tcp", &dns::name_of(dst.ip()), Some(dst.ip()), dst.port(), blocked, reason);
        }
    };
    if dst.port() == 53 && st.rules.answers_dns() {
        let (app, flow) = netstack::pair(notify);
        let _ = cmd.send(Cmd::Accept { key, syn, flow });
        dns::serve_tcp(st, app, uid).await;
        return;
    }
    if let Some(reason) = st.rules.flow(TCP, uid, dst) {
        FLOWS_BLOCKED.fetch_add(1, Relaxed);
        log(true, reason);
        let _ = cmd.send(Cmd::Reject { key, syn });
        return;
    }
    FLOWS.fetch_add(1, Relaxed);
    let via = route::pick(&st, uid, dst, false);
    let mut up = match route::dial_tcp(&st, via, dst).await {
        Ok(u) => u,
        Err(e) => {
            log::debug!("dial {dst} via {}: {e}", via.name());
            FLOWS_BLOCKED.fetch_add(1, Relaxed);
            log(true, if via == Via::Exit { "exit node offline" } else { "dial failed" });
            let _ = cmd.send(Cmd::Reject { key, syn }); // the app gets a clean RST
            return;
        }
    };
    log(false, via.name());
    let (mut app, flow) = netstack::pair(notify);
    if cmd.send(Cmd::Accept { key, syn, flow }).is_err() {
        return;
    }
    if desync_first(&st.rules.cfg.desync, dst, &mut app, &mut up).await.is_ok() {
        let _ = tokio::io::copy_bidirectional(&mut app, &mut up).await;
    }
}

/// Apply anti-censorship tricks to the client's first bytes (ClientHello on :443, request on :80).
async fn desync_first(d: &Desync, dst: SocketAddr, app: &mut ChanStream, up: &mut Box<dyn Conn>) -> io::Result<()> {
    let tls = dst.port() == 443 && (d.sni_split || d.tls_frag);
    let http = dst.port() == 80 && d.host_mangle;
    if !tls && !http {
        return Ok(());
    }
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    loop {
        match tokio::time::timeout(Duration::from_millis(500), app.read(&mut tmp)).await {
            Ok(Ok(n)) if n > 0 => buf.extend_from_slice(&tmp[..n]),
            _ => break,
        }
        // A large (post-quantum) ClientHello spans segments: wait for the whole record.
        let whole = buf.len() >= 5 && (buf[0] != 0x16 || buf.len() >= 5 + u16::from_be_bytes([buf[3], buf[4]]) as usize);
        if http || whole {
            break;
        }
    }
    if buf.is_empty() {
        return Ok(());
    }
    if http {
        let out = desync::mangle_host(&buf).unwrap_or(buf);
        return up.write_all(&out).await;
    }
    let Some(at) = desync::split_point(&buf) else { return up.write_all(&buf).await };
    let data = if d.tls_frag { desync::fragment_records(&buf, at).unwrap_or(buf) } else { buf };
    if d.sni_split {
        up.write_all(&data[..at]).await?;
        up.flush().await?;
        tokio::time::sleep(Duration::from_millis(5)).await;
        up.write_all(&data[at..]).await
    } else {
        up.write_all(&data).await
    }
}
