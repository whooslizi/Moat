//! Picks the upstream for each flow and dials it: tailnet first, then the route mode.

use crate::engine::State;
use crate::{proxy, tailscale, wg};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{UdpSocket, UnixDatagram};

const DIAL_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Via {
    Direct,
    Proxy,
    Wg,
    Tailnet,
    Exit,
}

impl Via {
    pub fn name(self) -> &'static str {
        match self {
            Via::Direct => "direct",
            Via::Proxy => "proxy",
            Via::Wg => "wireguard",
            Via::Tailnet => "tailnet",
            Via::Exit => "exit node",
        }
    }
}

pub trait Conn: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Conn for T {}

pub fn is_tailnet(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => u32::from(a) & 0xffc0_0000 == 0x6440_0000, // 100.64.0.0/10
        IpAddr::V6(a) => a.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0], // fd7a:115c:a1e0::/48
    }
}

pub fn pick(st: &State, uid: i32, dst: SocketAddr, udp: bool) -> Via {
    let r = &st.rules;
    if r.cfg.tailscale.enabled && is_tailnet(dst.ip()) {
        return Via::Tailnet;
    }
    // DNS "off": queries go to the network's own resolver (often a LAN address), which no tunnel can reach.
    if dst.port() == 53 || !r.routed(uid) {
        return Via::Direct;
    }
    match r.cfg.route.mode.as_str() {
        // shortcut: proxies carry TCP only, so UDP from proxied apps goes direct; add SOCKS5 UDP ASSOCIATE if needed
        "proxy" if !udp => Via::Proxy,
        "wireguard" => Via::Wg,
        "exit_node" => Via::Exit,
        _ => Via::Direct,
    }
}

fn no_wg() -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, "wireguard not configured")
}

pub async fn dial_tcp(st: &State, via: Via, dst: SocketAddr) -> io::Result<Box<dyn Conn>> {
    let fut = async {
        Ok::<Box<dyn Conn>, io::Error>(match via {
            Via::Direct => {
                let s = tokio::net::TcpStream::connect(dst).await?;
                s.set_nodelay(true)?; // lets desync's split writes leave as separate segments
                Box::new(s)
            }
            Via::Proxy => Box::new(proxy::connect(&st.rules.cfg.route.proxy, dst).await?),
            Via::Wg => Box::new(st.wg.as_ref().ok_or_else(no_wg)?.dial_tcp(dst).await?),
            Via::Tailnet => Box::new(tailscale::dial_tcp(dst, false).await?),
            Via::Exit => Box::new(tailscale::dial_tcp(dst, true).await?),
        })
    };
    tokio::time::timeout(DIAL_TIMEOUT, fut).await.unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
}

pub enum UdpUp {
    Sock(UdpSocket),
    Unix(UnixDatagram),
    Wg(wg::UdpFlow),
}

impl UdpUp {
    pub async fn send(&self, b: &[u8]) -> io::Result<()> {
        match self {
            UdpUp::Sock(s) => s.send(b).await.map(|_| ()),
            UdpUp::Unix(s) => s.send(b).await.map(|_| ()),
            UdpUp::Wg(f) => f.send(b),
        }
    }

    pub async fn recv(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            UdpUp::Sock(s) => s.recv(buf).await,
            UdpUp::Unix(s) => s.recv(buf).await,
            UdpUp::Wg(f) => f.recv(buf).await,
        }
    }
}

pub async fn dial_udp(st: &State, via: Via, dst: SocketAddr) -> io::Result<UdpUp> {
    Ok(match via {
        Via::Direct | Via::Proxy => {
            let s = UdpSocket::bind(if dst.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).await?;
            s.connect(dst).await?;
            UdpUp::Sock(s)
        }
        Via::Wg => UdpUp::Wg(st.wg.as_ref().ok_or_else(no_wg)?.udp(dst)?),
        Via::Tailnet => UdpUp::Unix(tailscale::dial_udp(dst, false).await?),
        Via::Exit => UdpUp::Unix(tailscale::dial_udp(dst, true).await?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routing() {
        assert!(is_tailnet("100.64.0.1".parse().unwrap()));
        assert!(is_tailnet("100.127.255.255".parse().unwrap()));
        assert!(!is_tailnet("100.128.0.1".parse().unwrap()));
        assert!(is_tailnet("fd7a:115c:a1e0::1".parse().unwrap()));
        assert!(!is_tailnet("fd7a:115c:a1e1::1".parse().unwrap()));

        let st = State::for_test(r#"{"tailscale":{"enabled":true},"route":{"mode":"exit_node","apps":[5]}}"#);
        let ip = |s: &str| s.parse::<SocketAddr>().unwrap();
        assert_eq!(pick(&st, 1, ip("100.100.1.1:80"), false), Via::Tailnet); // tailnet first, even for unselected apps
        assert_eq!(pick(&st, 1, ip("100.100.100.100:53"), true), Via::Tailnet); // MagicDNS resolver in DNS "off" mode
        assert_eq!(pick(&st, 1, ip("1.1.1.1:80"), false), Via::Direct);
        assert_eq!(pick(&st, 5, ip("1.1.1.1:80"), true), Via::Exit);
        assert_eq!(pick(&st, 5, ip("192.168.1.1:53"), true), Via::Direct); // network DNS never tunnelled

        let st = State::for_test(r#"{"route":{"mode":"proxy"}}"#);
        assert_eq!(pick(&st, 1, ip("100.100.1.1:80"), false), Via::Proxy); // tailscale off: no tailnet route
        assert_eq!(pick(&st, 1, ip("1.1.1.1:80"), true), Via::Direct);
    }
}
