//! SOCKS5 and HTTP CONNECT clients (TCP only).

use crate::config::ProxyCfg;
use base64::Engine as _;
use std::io;
use std::net::{IpAddr, SocketAddr};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

fn refused(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionRefused, msg.to_string())
}

pub async fn connect(p: &ProxyCfg, dst: SocketAddr) -> io::Result<TcpStream> {
    let mut s = TcpStream::connect((p.host.as_str(), p.port)).await?;
    s.set_nodelay(true)?;
    if p.kind == "http" {
        http_connect(&mut s, p, dst).await?;
    } else {
        socks5(&mut s, p, dst).await?;
    }
    Ok(s)
}

pub async fn socks5<S: AsyncRead + AsyncWrite + Unpin>(s: &mut S, p: &ProxyCfg, dst: SocketAddr) -> io::Result<()> {
    let auth = !p.user.is_empty();
    s.write_all(if auth { &[5, 2, 0, 2] } else { &[5, 1, 0] }).await?;
    let mut r = [0u8; 2];
    s.read_exact(&mut r).await?;
    match r {
        [5, 0] => {}
        [5, 2] if auth => {
            let (u, pw) = (p.user.as_bytes(), p.pass.as_bytes());
            if u.len() > 255 || pw.len() > 255 {
                return Err(refused("socks5 credentials too long"));
            }
            let mut m = vec![1, u.len() as u8];
            m.extend_from_slice(u);
            m.push(pw.len() as u8);
            m.extend_from_slice(pw);
            s.write_all(&m).await?;
            s.read_exact(&mut r).await?;
            if r[1] != 0 {
                return Err(refused("socks5 auth failed"));
            }
        }
        _ => return Err(refused("socks5 method rejected")),
    }
    let mut req = vec![5, 1, 0];
    match dst.ip() {
        IpAddr::V4(a) => {
            req.push(1);
            req.extend_from_slice(&a.octets());
        }
        IpAddr::V6(a) => {
            req.push(4);
            req.extend_from_slice(&a.octets());
        }
    }
    req.extend_from_slice(&dst.port().to_be_bytes());
    s.write_all(&req).await?;
    let mut h = [0u8; 4];
    s.read_exact(&mut h).await?;
    if h[0] != 5 || h[1] != 0 {
        return Err(refused("socks5 connect refused"));
    }
    let rest = match h[3] {
        1 => 4 + 2,
        4 => 16 + 2,
        3 => {
            let mut l = [0u8; 1];
            s.read_exact(&mut l).await?;
            l[0] as usize + 2
        }
        _ => return Err(refused("socks5 bad reply")),
    };
    let mut skip = vec![0u8; rest];
    s.read_exact(&mut skip).await?;
    Ok(())
}

pub async fn http_connect<S: AsyncRead + AsyncWrite + Unpin>(s: &mut S, p: &ProxyCfg, dst: SocketAddr) -> io::Result<()> {
    let mut req = format!("CONNECT {dst} HTTP/1.1\r\nHost: {dst}\r\n");
    if !p.user.is_empty() {
        let cred = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", p.user, p.pass));
        req += &format!("Proxy-Authorization: Basic {cred}\r\n");
    }
    req += "\r\n";
    s.write_all(req.as_bytes()).await?;
    // Read byte by byte so no tunneled data is swallowed.
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 8192 {
            return Err(refused("http proxy reply too long"));
        }
        let mut b = [0u8; 1];
        s.read_exact(&mut b).await?;
        head.push(b[0]);
    }
    let status = head.split(|&b| b == b' ').nth(1).unwrap_or_default();
    if !head.starts_with(b"HTTP/1.") || status != b"200" {
        return Err(refused("http proxy refused CONNECT"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(user: &str) -> ProxyCfg {
        ProxyCfg { kind: "socks5".into(), host: "h".into(), port: 1, user: user.into(), pass: "pw".into() }
    }

    #[tokio::test]
    async fn socks5_auth_and_connect() {
        let (mut c, mut s) = tokio::io::duplex(256);
        let srv = tokio::spawn(async move {
            let mut b = [0u8; 4];
            s.read_exact(&mut b).await.unwrap();
            assert_eq!(b, [5, 2, 0, 2]);
            s.write_all(&[5, 2]).await.unwrap();
            let mut a = [0u8; 6];
            s.read_exact(&mut a).await.unwrap();
            assert_eq!(&a, b"\x01\x01u\x02pw");
            s.write_all(&[1, 0]).await.unwrap();
            let mut r = [0u8; 10];
            s.read_exact(&mut r).await.unwrap();
            assert_eq!(r, [5, 1, 0, 1, 1, 2, 3, 4, 0, 80]);
            s.write_all(&[5, 0, 0, 3, 2, b'a', b'b', 0, 1, b'X']).await.unwrap();
            s
        });
        socks5(&mut c, &cfg("u"), "1.2.3.4:80".parse().unwrap()).await.unwrap();
        let mut x = [0u8; 1];
        c.read_exact(&mut x).await.unwrap();
        assert_eq!(&x, b"X"); // data after the reply is left for the caller
        srv.await.unwrap();
    }

    #[tokio::test]
    async fn socks5_refused() {
        let (mut c, mut s) = tokio::io::duplex(256);
        tokio::spawn(async move {
            let mut b = [0u8; 3];
            s.read_exact(&mut b).await.unwrap();
            s.write_all(&[5, 0xff]).await.unwrap();
        });
        assert!(socks5(&mut c, &cfg(""), "[::1]:80".parse().unwrap()).await.is_err());
    }

    #[tokio::test]
    async fn http_connect_ok_and_refused() {
        for (reply, ok) in [(&b"HTTP/1.1 200 Connection established\r\n\r\nX"[..], true), (b"HTTP/1.1 407 Auth\r\n\r\n", false)] {
            let (mut c, mut s) = tokio::io::duplex(1024);
            let reply = reply.to_vec();
            tokio::spawn(async move {
                let mut req = vec![0u8; 512];
                let n = s.read(&mut req).await.unwrap();
                let req = String::from_utf8_lossy(&req[..n]).to_string();
                assert!(req.starts_with("CONNECT [::1]:443 HTTP/1.1\r\n"));
                assert!(req.contains("Proxy-Authorization: Basic dTpwdw==\r\n"));
                s.write_all(&reply).await.unwrap();
                s
            });
            let r = http_connect(&mut c, &cfg("u"), "[::1]:443".parse().unwrap()).await;
            assert_eq!(r.is_ok(), ok);
            if ok {
                let mut x = [0u8; 1];
                c.read_exact(&mut x).await.unwrap();
                assert_eq!(&x, b"X");
            }
        }
    }
}
