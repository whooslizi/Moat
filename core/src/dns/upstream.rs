//! Encrypted DNS clients: DoH (HTTP/2), DoT and DoQ. Connections are kept and reused.

use crate::config::DnsCfg;
use bytes::Bytes;
use rustls::pki_types::ServerName;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

const QUERY_TIMEOUT: Duration = Duration::from_secs(5);
const DOT_POOL: usize = 4;

pub fn err<E: std::fmt::Display>(e: E) -> io::Error {
    io::Error::other(e.to_string())
}

// ring, not aws-lc-rs: aws-lc needs cmake in the NDK build. ring has no post-quantum key exchange.
#[allow(deprecated)]
fn tls_config(alpn: &[u8]) -> Arc<rustls::ClientConfig> {
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let mut c = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("ring supports default versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    if !alpn.is_empty() {
        c.alpn_protocols = vec![alpn.to_vec()];
    }
    Arc::new(c)
}

pub struct Resolver {
    pub cfg: DnsCfg,
    tls: Arc<rustls::ClientConfig>,
    doh: tokio::sync::Mutex<Option<h2::client::SendRequest<Bytes>>>,
    dot: Mutex<Vec<TlsStream<TcpStream>>>,
    doq: tokio::sync::Mutex<Option<(quinn::Endpoint, quinn::Connection)>>,
}

impl Resolver {
    pub fn new(cfg: DnsCfg) -> Arc<Resolver> {
        let alpn: &[u8] = match cfg.proto.as_str() {
            "doh" => b"h2",
            "doq" => b"doq",
            _ => b"",
        };
        Arc::new(Resolver { tls: tls_config(alpn), cfg, doh: Default::default(), dot: Default::default(), doq: Default::default() })
    }

    fn port(&self) -> u16 {
        match (self.cfg.port, self.cfg.proto.as_str()) {
            (0, "doh") => 443,
            (0, _) => 853,
            (p, _) => p,
        }
    }

    async fn addrs(&self) -> io::Result<Vec<SocketAddr>> {
        if !self.cfg.ips.is_empty() {
            return Ok(self.cfg.ips.iter().map(|ip| SocketAddr::new(*ip, self.port())).collect());
        }
        // Our app is outside the VPN, so this uses the network's resolver: bootstrap only.
        Ok(tokio::net::lookup_host((self.cfg.host.as_str(), self.port())).await?.collect())
    }

    async fn tls_stream(&self) -> io::Result<TlsStream<TcpStream>> {
        let mut last = io::Error::other("no resolver address");
        for a in self.addrs().await? {
            match timeout(Duration::from_secs(3), TcpStream::connect(a)).await {
                Ok(Ok(tcp)) => {
                    tcp.set_nodelay(true)?;
                    let name = ServerName::try_from(self.cfg.host.clone()).map_err(err)?;
                    return TlsConnector::from(self.tls.clone()).connect(name, tcp).await;
                }
                Ok(Err(e)) => last = e,
                Err(_) => last = io::ErrorKind::TimedOut.into(),
            }
        }
        Err(last)
    }

    /// Send one DNS message and return the answer. Retries once on a fresh connection.
    pub async fn query(&self, q: &[u8]) -> io::Result<Vec<u8>> {
        for attempt in 0..2 {
            let r = timeout(QUERY_TIMEOUT, self.query_once(q)).await.unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()));
            match r {
                Ok(a) => return Ok(a),
                Err(e) if attempt == 1 => return Err(e),
                Err(e) => {
                    log::debug!("dns upstream: {e}, reconnecting");
                    self.reset().await;
                }
            }
        }
        unreachable!()
    }

    async fn reset(&self) {
        *self.doh.lock().await = None;
        self.dot.lock().unwrap().clear();
        *self.doq.lock().await = None;
    }

    async fn query_once(&self, q: &[u8]) -> io::Result<Vec<u8>> {
        match self.cfg.proto.as_str() {
            "dot" => self.dot(q).await,
            "doq" => self.doq(q).await,
            _ => self.doh(q).await,
        }
    }

    async fn doh(&self, q: &[u8]) -> io::Result<Vec<u8>> {
        let cached = self.doh.lock().await.clone();
        let sr = match cached {
            Some(s) => s,
            None => {
                let (s, conn) = h2::client::handshake(self.tls_stream().await?).await.map_err(err)?;
                tokio::spawn(async move {
                    let _ = conn.await;
                });
                *self.doh.lock().await = Some(s.clone());
                s
            }
        };
        let mut sr = sr.ready().await.map_err(err)?;
        let req = http::Request::post(format!("https://{}{}", self.cfg.host, self.cfg.path))
            .header("content-type", "application/dns-message")
            .header("accept", "application/dns-message")
            .header("content-length", q.len()) // Cloudflare answers 400 without it
            .body(())
            .map_err(err)?;
        let (resp, mut send) = sr.send_request(req, false).map_err(err)?;
        send.send_data(Bytes::copy_from_slice(q), true).map_err(err)?;
        let resp = resp.await.map_err(err)?;
        if resp.status() != http::StatusCode::OK {
            return Err(err(format!("doh status {}", resp.status())));
        }
        let mut body = resp.into_body();
        let mut out = Vec::new();
        while let Some(chunk) = body.data().await {
            let chunk = chunk.map_err(err)?;
            let _ = body.flow_control().release_capacity(chunk.len());
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }

    async fn dot(&self, q: &[u8]) -> io::Result<Vec<u8>> {
        let pooled = self.dot.lock().unwrap().pop();
        let mut s = match pooled {
            Some(s) => s,
            None => self.tls_stream().await?,
        };
        let a = framed_exchange(&mut s, q).await?;
        let mut pool = self.dot.lock().unwrap();
        if pool.len() < DOT_POOL {
            pool.push(s);
        }
        Ok(a)
    }

    async fn doq(&self, q: &[u8]) -> io::Result<Vec<u8>> {
        let conn = {
            let mut g = self.doq.lock().await;
            match g.as_ref() {
                Some((_, c)) if c.close_reason().is_none() => c.clone(),
                _ => {
                    let addr = *self.addrs().await?.first().ok_or_else(|| err("no resolver address"))?;
                    let bind: SocketAddr = if addr.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }.parse().unwrap();
                    let mut ep = quinn::Endpoint::client(bind)?;
                    let qc = quinn::crypto::rustls::QuicClientConfig::try_from(self.tls.clone()).map_err(err)?;
                    ep.set_default_client_config(quinn::ClientConfig::new(Arc::new(qc)));
                    let c = ep.connect(addr, &self.cfg.host).map_err(err)?.await.map_err(err)?;
                    *g = Some((ep, c.clone()));
                    c
                }
            }
        };
        let (mut send, mut recv) = conn.open_bi().await.map_err(err)?;
        // RFC 9250: message ID must be 0 on the wire; restore the client's ID after.
        let mut m = q.to_vec();
        let id = [m[0], m[1]];
        m[0] = 0;
        m[1] = 0;
        send.write_all(&frame(&m)).await.map_err(err)?;
        send.finish().map_err(err)?;
        let resp = recv.read_to_end(65537).await.map_err(err)?;
        let mut a = unframe(&resp)?.to_vec();
        a[..2].copy_from_slice(&id);
        Ok(a)
    }
}

fn frame(q: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(q.len() + 2);
    v.extend_from_slice(&(q.len() as u16).to_be_bytes());
    v.extend_from_slice(q);
    v
}

fn unframe(b: &[u8]) -> io::Result<&[u8]> {
    let n = u16::from_be_bytes([*b.first().ok_or_else(|| err("short"))?, *b.get(1).ok_or_else(|| err("short"))?]) as usize;
    let a = b.get(2..2 + n).ok_or_else(|| err("short dns frame"))?;
    if a.len() < 12 {
        return Err(err("short dns message"));
    }
    Ok(a)
}

/// One length-prefixed DNS exchange (DoT, DNS over TCP).
pub async fn framed_exchange<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(s: &mut S, q: &[u8]) -> io::Result<Vec<u8>> {
    s.write_all(&frame(q)).await?;
    s.flush().await?;
    let mut l = [0u8; 2];
    s.read_exact(&mut l).await?;
    let mut a = vec![0u8; u16::from_be_bytes(l) as usize];
    s.read_exact(&mut a).await?;
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing() {
        let q = [7u8; 12];
        let f = frame(&q);
        assert_eq!(&f[..2], &[0, 12]);
        assert_eq!(unframe(&f).unwrap(), &q);
        assert!(unframe(&f[..5]).is_err());
        assert!(unframe(&[0, 2, 1, 2]).is_err());
    }

    #[tokio::test]
    async fn framed_roundtrip() {
        let (mut a, mut b) = tokio::io::duplex(1024);
        let srv = tokio::spawn(async move {
            let mut l = [0u8; 2];
            b.read_exact(&mut l).await.unwrap();
            let mut m = vec![0u8; u16::from_be_bytes(l) as usize];
            b.read_exact(&mut m).await.unwrap();
            m.reverse();
            b.write_all(&frame(&m)).await.unwrap();
        });
        let r = framed_exchange(&mut a, &[1, 2, 3]).await.unwrap();
        assert_eq!(r, vec![3, 2, 1]);
        srv.await.unwrap();
    }
}
