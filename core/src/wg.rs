//! Userspace WireGuard: boringtun for the tunnel, a client-side smoltcp stack for TCP, raw packets for UDP.

use crate::netstack::{self, ChanStream, Flow, Stack};
use crate::packet;
use base64::Engine as _;
use boringtun::noise::{Tunn, TunnResult};
use boringtun::x25519::{PublicKey, StaticSecret};
use smoltcp::wire::IpCidr;
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering::Relaxed};
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::{Notify, mpsc, oneshot};

#[derive(Debug, PartialEq)]
pub struct WgConf {
    pub key: [u8; 32],
    pub peer: [u8; 32],
    pub psk: Option<[u8; 32]>,
    pub endpoint: String,
    pub addrs: Vec<(IpAddr, u8)>,
    pub keepalive: Option<u16>,
    pub mtu: usize,
}

fn key32(s: &str) -> Result<[u8; 32], String> {
    base64::engine::general_purpose::STANDARD
        .decode(s.trim())
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| "bad key".to_string())
}

/// Parse a wg-quick config. One peer; AllowedIPs is ignored (everything routed here goes in the tunnel).
// shortcut: single peer only, add multi-peer routing by AllowedIPs if someone needs it
pub fn parse(text: &str) -> Result<WgConf, String> {
    let (mut key, mut peer, mut psk, mut endpoint, mut keepalive, mut mtu) = (None, None, None, None, None, 1420);
    let mut addrs = vec![];
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        match k.as_str() {
            "privatekey" => key = Some(key32(v)?),
            "publickey" => peer = Some(key32(v)?),
            "presharedkey" => psk = Some(key32(v)?),
            "endpoint" => endpoint = Some(v.to_string()),
            "persistentkeepalive" => keepalive = v.parse().ok().filter(|&k: &u16| k > 0),
            "mtu" => mtu = v.parse().map_err(|_| "bad MTU")?,
            "address" => {
                for a in v.split(',') {
                    addrs.push(crate::ipset::parse_cidr(a).ok_or_else(|| format!("bad Address {a}"))?);
                }
            }
            _ => {}
        }
    }
    Ok(WgConf {
        key: key.ok_or("missing PrivateKey")?,
        peer: peer.ok_or("missing PublicKey")?,
        psk,
        endpoint: endpoint.ok_or("missing Endpoint")?,
        addrs: if addrs.is_empty() { return Err("missing Address".into()) } else { addrs },
        keepalive,
        mtu,
    })
}

enum Cmd {
    Tcp { remote: SocketAddr, local: SocketAddr, flow: Flow, ready: oneshot::Sender<bool> },
    UdpOpen { port: u16, tx: mpsc::Sender<Vec<u8>> },
    UdpSend { src: SocketAddr, dst: SocketAddr, payload: Vec<u8> },
    UdpClose { port: u16 },
}

pub struct Wg {
    /// Config text, compared on reconfigure to decide whether to keep this tunnel.
    pub text: String,
    cmd: mpsc::UnboundedSender<Cmd>,
    notify: Arc<Notify>,
    stop: Arc<Notify>,
    addrs: Vec<IpAddr>,
    port: AtomicU16,
}

impl Drop for Wg {
    fn drop(&mut self) {
        self.stop.notify_one();
    }
}

pub struct UdpFlow {
    src: SocketAddr,
    dst: SocketAddr,
    cmd: mpsc::UnboundedSender<Cmd>,
    rx: mpsc::Receiver<Vec<u8>>,
}

impl UdpFlow {
    pub fn send(&self, payload: &[u8]) -> io::Result<()> {
        self.cmd
            .send(Cmd::UdpSend { src: self.src, dst: self.dst, payload: payload.to_vec() })
            .map_err(|_| io::Error::from(io::ErrorKind::NotConnected))
    }

    pub async fn recv(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let p = self.rx.recv().await.ok_or(io::ErrorKind::NotConnected)?;
        let n = p.len().min(buf.len());
        buf[..n].copy_from_slice(&p[..n]);
        Ok(n)
    }
}

impl Drop for UdpFlow {
    fn drop(&mut self) {
        let _ = self.cmd.send(Cmd::UdpClose { port: self.src.port() });
    }
}

impl Wg {
    /// Parse and start. The endpoint is resolved inside the task (with retries), so being offline isn't an error.
    pub fn start(text: &str) -> Result<Arc<Wg>, String> {
        let conf = parse(text)?;
        let (cmd, cmd_rx) = mpsc::unbounded_channel();
        let stop = Arc::new(Notify::new());
        let cidrs: Vec<IpCidr> = conf.addrs.iter().map(|&(a, p)| IpCidr::new(a.into(), p)).collect();
        let stack = Stack::new(&cidrs, conf.mtu);
        let wg = Arc::new(Wg {
            text: text.to_string(),
            cmd,
            notify: stack.notify.clone(),
            stop: stop.clone(),
            addrs: conf.addrs.iter().map(|a| a.0).collect(),
            port: AtomicU16::new(40000),
        });
        tokio::spawn(async move {
            tokio::select! {
                r = run(conf, stack, cmd_rx) => if let Err(e) = r { log::warn!("wireguard: {e}") },
                _ = stop.notified() => {}
            }
        });
        Ok(wg)
    }

    fn local(&self, dst: IpAddr) -> io::Result<SocketAddr> {
        let ip = self.addrs.iter().find(|a| a.is_ipv4() == dst.is_ipv4()).ok_or(io::ErrorKind::AddrNotAvailable)?;
        let p = self.port.fetch_add(1, Relaxed);
        if p >= 65000 {
            self.port.store(40000, Relaxed);
        }
        Ok(SocketAddr::new(*ip, p))
    }

    pub async fn dial_tcp(&self, dst: SocketAddr) -> io::Result<ChanStream> {
        let (app, flow) = netstack::pair(self.notify.clone());
        let (ready, ok) = oneshot::channel();
        self.cmd
            .send(Cmd::Tcp { remote: dst, local: self.local(dst.ip())?, flow, ready })
            .map_err(|_| io::Error::from(io::ErrorKind::NotConnected))?;
        self.notify.notify_one();
        match ok.await {
            Ok(true) => Ok(app),
            _ => Err(io::ErrorKind::ConnectionRefused.into()),
        }
    }

    pub fn udp(&self, dst: SocketAddr) -> io::Result<UdpFlow> {
        let src = self.local(dst.ip())?;
        let (tx, rx) = mpsc::channel(64);
        self.cmd.send(Cmd::UdpOpen { port: src.port(), tx }).map_err(|_| io::Error::from(io::ErrorKind::NotConnected))?;
        Ok(UdpFlow { src, dst, cmd: self.cmd.clone(), rx })
    }
}

async fn send_net(sock: &UdpSocket, r: TunnResult<'_>) {
    if let TunnResult::WriteToNetwork(p) = r {
        let _ = sock.send(p).await;
    }
}

async fn run(conf: WgConf, mut stack: Stack, mut cmd_rx: mpsc::UnboundedReceiver<Cmd>) -> io::Result<()> {
    let ep = loop {
        match tokio::net::lookup_host(&conf.endpoint).await.map(|mut a| a.next()) {
            Ok(Some(a)) => break a,
            _ => tokio::time::sleep(Duration::from_secs(5)).await,
        }
    };
    let sock = UdpSocket::bind(if ep.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).await?;
    sock.connect(ep).await?;
    let mut tunn = Tunn::new(StaticSecret::from(conf.key), PublicKey::from(conf.peer), conf.psk, conf.keepalive, rand_index(), None);
    let mut udp: HashMap<u16, mpsc::Sender<Vec<u8>>> = HashMap::new();
    let (mut out, mut inb) = (vec![0u8; 65536], vec![0u8; 65536]);
    let mut timers = tokio::time::interval(Duration::from_millis(250));
    send_net(&sock, tunn.format_handshake_initiation(&mut out, false)).await;
    let notify = stack.notify.clone();
    loop {
        let delay = stack.delay();
        let mut inbound = vec![];
        tokio::select! {
            r = sock.recv(&mut inb) => {
                let n = r?;
                let mut res = tunn.decapsulate(None, &inb[..n], &mut out);
                loop {
                    match res {
                        TunnResult::WriteToNetwork(p) => {
                            let _ = sock.send(p).await;
                            res = tunn.decapsulate(None, &[], &mut out);
                        }
                        TunnResult::WriteToTunnelV4(p, _) | TunnResult::WriteToTunnelV6(p, _) => {
                            inbound.push(p.to_vec());
                            break;
                        }
                        _ => break,
                    }
                }
            }
            c = cmd_rx.recv() => match c {
                None => return Ok(()),
                Some(Cmd::Tcp { remote, local, flow, ready }) => stack.connect(remote, local, flow, ready),
                Some(Cmd::UdpOpen { port, tx }) => { udp.insert(port, tx); }
                Some(Cmd::UdpClose { port }) => { udp.remove(&port); }
                Some(Cmd::UdpSend { src, dst, payload }) => {
                    if let Some(p) = packet::udp(src, dst, &payload) {
                        send_net(&sock, tunn.encapsulate(&p, &mut out)).await;
                    }
                }
            },
            _ = notify.notified() => {}
            _ = timers.tick() => send_net(&sock, tunn.update_timers(&mut out)).await,
            _ = tokio::time::sleep(delay) => {}
        }
        for p in inbound {
            match packet::parse(&p) {
                Some(x) if x.proto == packet::UDP => {
                    if let Some(tx) = udp.get(&x.dst.port()) {
                        let _ = tx.try_send(p[x.payload].to_vec());
                    }
                }
                _ => stack.input(p),
            }
        }
        stack.poll();
        let outgoing: Vec<Vec<u8>> = stack.dev.tx.drain(..).collect();
        for p in outgoing {
            send_net(&sock, tunn.encapsulate(&p, &mut out)).await;
        }
    }
}

fn rand_index() -> u32 {
    use std::hash::BuildHasher;
    (std::collections::hash_map::RandomState::new().hash_one(0u8) as u32) >> 8
}

#[cfg(test)]
mod tests {
    use super::*;

    const K: &str = "YAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=";

    #[test]
    fn parse_wg_quick() {
        let c = parse(&format!(
            "[Interface]\nPrivateKey = {K}\nAddress = 10.2.0.2/32, fd00::2/128\nDNS = 1.1.1.1\nMTU=1380\n\n[Peer]\n\
             PublicKey={K}\nAllowedIPs = 0.0.0.0/0\nEndpoint = vpn.example.com:51820 # home\nPersistentKeepalive = 25\n"
        ))
        .unwrap();
        assert_eq!(c.endpoint, "vpn.example.com:51820");
        assert_eq!(c.addrs, vec![("10.2.0.2".parse().unwrap(), 32), ("fd00::2".parse().unwrap(), 128)]);
        assert_eq!((c.keepalive, c.mtu, c.psk), (Some(25), 1380, None));
        assert!(parse("[Interface]\nPrivateKey = short\n").is_err());
        assert_eq!(parse(&format!("PrivateKey={K}\nPublicKey={K}\nEndpoint=a:1\n")), Err("missing Address".into()));
    }
}
