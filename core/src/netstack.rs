//! smoltcp glue shared by the tun stack (server side) and each WireGuard stack (client side):
//! packet queues as a Device, TCP sockets, and pumping bytes between sockets and tokio streams.

use bytes::{Buf, Bytes};
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::tcp;
use smoltcp::time::{Duration as SDuration, Instant as SInstant};
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr, IpEndpoint, IpListenEndpoint};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::mpsc::error::{TryRecvError, TrySendError};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_util::sync::PollSender;

const SOCK_BUF: usize = 64 * 1024;
const CHUNK: usize = 16 * 1024;
const DEPTH: usize = 8;

pub type Key = (SocketAddr, SocketAddr);

#[derive(Default)]
pub struct Queues {
    pub rx: VecDeque<Vec<u8>>,
    pub tx: VecDeque<Vec<u8>>,
    mtu: usize,
}

pub struct Rx(Vec<u8>);
pub struct Tx<'a>(&'a mut VecDeque<Vec<u8>>);

impl RxToken for Rx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

impl TxToken for Tx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut b = vec![0u8; len];
        let r = f(&mut b);
        self.0.push_back(b);
        r
    }
}

impl Device for Queues {
    type RxToken<'a> = Rx;
    type TxToken<'a> = Tx<'a>;

    fn receive(&mut self, _: SInstant) -> Option<(Rx, Tx<'_>)> {
        let p = self.rx.pop_front()?;
        Some((Rx(p), Tx(&mut self.tx)))
    }

    fn transmit(&mut self, _: SInstant) -> Option<Tx<'_>> {
        Some(Tx(&mut self.tx))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ip;
        c.max_transmission_unit = self.mtu;
        c
    }
}

/// The tokio side of a bridged TCP connection.
pub struct ChanStream {
    rx: mpsc::Receiver<Bytes>,
    tx: PollSender<Bytes>,
    buf: Bytes,
    notify: Arc<Notify>,
}

/// The stack side of a bridged TCP connection.
pub struct Flow {
    tx: Option<mpsc::Sender<Bytes>>,
    rx: mpsc::Receiver<Bytes>,
    pending: Bytes,
    rx_done: bool,
    key: Option<Key>,
}

pub fn pair(notify: Arc<Notify>) -> (ChanStream, Flow) {
    let (to_app_tx, to_app_rx) = mpsc::channel(DEPTH);
    let (to_stack_tx, to_stack_rx) = mpsc::channel(DEPTH);
    (
        ChanStream { rx: to_app_rx, tx: PollSender::new(to_stack_tx), buf: Bytes::new(), notify },
        Flow { tx: Some(to_app_tx), rx: to_stack_rx, pending: Bytes::new(), rx_done: false, key: None },
    )
}

impl AsyncRead for ChanStream {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, out: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        if self.buf.is_empty() {
            match ready!(self.rx.poll_recv(cx)) {
                Some(b) => {
                    self.buf = b;
                    self.notify.notify_one(); // room in the channel: the stack may read more from the socket
                }
                None => return Poll::Ready(Ok(())),
            }
        }
        let n = out.remaining().min(self.buf.len());
        out.put_slice(&self.buf[..n]);
        self.buf.advance(n);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for ChanStream {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        ready!(self.tx.poll_reserve(cx)).map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        let n = data.len().min(CHUNK);
        self.tx.send_item(Bytes::copy_from_slice(&data[..n])).map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        self.notify.notify_one();
        Poll::Ready(Ok(n))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.tx.close();
        self.notify.notify_one();
        Poll::Ready(Ok(()))
    }
}

pub struct Stack {
    pub iface: Interface,
    pub sockets: SocketSet<'static>,
    pub dev: Queues,
    flows: HashMap<SocketHandle, Flow>,
    keys: HashSet<Key>,
    connecting: HashMap<SocketHandle, oneshot::Sender<bool>>,
    pub notify: Arc<Notify>,
}

fn new_socket() -> tcp::Socket<'static> {
    let mut s = tcp::Socket::new(tcp::SocketBuffer::new(vec![0; SOCK_BUF]), tcp::SocketBuffer::new(vec![0; SOCK_BUF]));
    s.set_nagle_enabled(false);
    s.set_ack_delay(None);
    s.set_keep_alive(Some(SDuration::from_secs(60)));
    s.set_timeout(Some(SDuration::from_secs(180)));
    s
}

impl Stack {
    pub fn new(addrs: &[IpCidr], mtu: usize) -> Stack {
        let mut dev = Queues { mtu, ..Default::default() };
        let mut iface = Interface::new(Config::new(HardwareAddress::Ip), &mut dev, SInstant::now());
        iface.update_ip_addrs(|a| {
            for c in addrs {
                let _ = a.push(*c);
            }
        });
        // AnyIP: accept connections to every destination, not just our own address.
        iface.set_any_ip(true);
        for c in addrs {
            let _ = match c.address() {
                IpAddress::Ipv4(a) => iface.routes_mut().add_default_ipv4_route(a).map(|_| ()),
                IpAddress::Ipv6(a) => iface.routes_mut().add_default_ipv6_route(a).map(|_| ()),
            };
        }
        Stack {
            iface,
            sockets: SocketSet::new(vec![]),
            dev,
            flows: HashMap::new(),
            keys: HashSet::new(),
            connecting: HashMap::new(),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn has(&self, key: &Key) -> bool {
        self.keys.contains(key)
    }

    /// Feed one packet in and process it now.
    pub fn input(&mut self, pkt: Vec<u8>) {
        self.dev.rx.push_back(pkt);
        self.iface.poll(SInstant::now(), &mut self.dev, &mut self.sockets);
    }

    /// Server side: listen on `key.1`, inject the held SYN, bridge to `flow`. False if the SYN wasn't taken.
    pub fn accept(&mut self, key: Key, syn: Vec<u8>, mut flow: Flow) -> bool {
        let mut s = new_socket();
        if s.listen(IpListenEndpoint::from(IpEndpoint::from(key.1))).is_err() {
            return false;
        }
        let h = self.sockets.add(s);
        // Nothing else is fed between listen and the SYN, so this listener can't take another flow's SYN.
        self.input(syn);
        if self.sockets.get::<tcp::Socket>(h).state() == tcp::State::Listen {
            self.sockets.remove(h);
            return false;
        }
        flow.key = Some(key);
        self.keys.insert(key);
        self.flows.insert(h, flow);
        true
    }

    /// Client side: connect from `local` to `remote`; `ready` gets true once established.
    pub fn connect(&mut self, remote: SocketAddr, local: SocketAddr, flow: Flow, ready: oneshot::Sender<bool>) {
        let mut s = new_socket();
        if s.connect(self.iface.context(), IpEndpoint::from(remote), IpEndpoint::from(local)).is_err() {
            let _ = ready.send(false);
            return;
        }
        let h = self.sockets.add(s);
        self.flows.insert(h, flow);
        self.connecting.insert(h, ready);
    }

    /// Run the stack, move bytes between sockets and streams, drop finished sockets.
    pub fn poll(&mut self) {
        self.iface.poll(SInstant::now(), &mut self.dev, &mut self.sockets);
        let mut dead = vec![];
        for (&h, f) in self.flows.iter_mut() {
            let s = self.sockets.get_mut::<tcp::Socket>(h);
            if self.connecting.contains_key(&h) {
                let st = s.state();
                if st == tcp::State::Established || st == tcp::State::Closed {
                    let _ = self.connecting.remove(&h).unwrap().send(st == tcp::State::Established);
                }
            }
            pump(s, f);
            if s.state() == tcp::State::Closed {
                dead.push(h);
            }
        }
        for h in dead {
            if let Some(k) = self.flows.remove(&h).and_then(|f| f.key) {
                self.keys.remove(&k);
            }
            self.connecting.remove(&h);
            self.sockets.remove(h);
        }
        // Push out whatever the pump just queued.
        self.iface.poll(SInstant::now(), &mut self.dev, &mut self.sockets);
    }

    pub fn delay(&mut self) -> Duration {
        self.iface
            .poll_delay(SInstant::now(), &self.sockets)
            .map_or(Duration::from_secs(1), |d| Duration::from_micros(d.total_micros()))
    }
}

fn pump(s: &mut tcp::Socket, f: &mut Flow) {
    // socket → stream
    if let Some(tx) = &f.tx {
        while s.can_recv() {
            match tx.try_reserve() {
                Ok(permit) => {
                    let b = s.recv(|buf| {
                        let n = buf.len().min(CHUNK);
                        (n, Bytes::copy_from_slice(&buf[..n]))
                    });
                    if let Ok(b) = b {
                        permit.send(b);
                    }
                }
                Err(TrySendError::Full(_)) => break,
                Err(TrySendError::Closed(_)) => {
                    s.abort(); // the other side is gone and can't take more data
                    return;
                }
            }
        }
        let opening = matches!(s.state(), tcp::State::Listen | tcp::State::SynSent | tcp::State::SynReceived);
        if !opening && !s.may_recv() && s.recv_queue() == 0 {
            f.tx = None; // EOF to the stream
        }
    }
    // stream → socket
    loop {
        if f.pending.is_empty() {
            if f.rx_done {
                break;
            }
            match f.rx.try_recv() {
                Ok(b) => f.pending = b,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    f.rx_done = true;
                    s.close();
                    break;
                }
            }
        }
        if !s.can_send() {
            break;
        }
        match s.send_slice(&f.pending) {
            Ok(n) if n > 0 => f.pending.advance(n),
            _ => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet;
    use std::net::Ipv4Addr;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn shuttle(a: &mut Stack, b: &mut Stack) {
        for _ in 0..100 {
            a.poll();
            b.poll();
            let pa: Vec<_> = a.dev.tx.drain(..).collect();
            let pb: Vec<_> = b.dev.tx.drain(..).collect();
            if pa.is_empty() && pb.is_empty() {
                break;
            }
            pa.into_iter().for_each(|p| b.input(p));
            pb.into_iter().for_each(|p| a.input(p));
        }
    }

    /// A client stack (as in WireGuard) talks to a server stack (as on the tun) through held-SYN accept.
    #[tokio::test]
    async fn accept_bridge_close_and_reject() {
        let mut cli = Stack::new(&[IpCidr::new(Ipv4Addr::new(10, 0, 0, 1).into(), 24)], 1500);
        let mut srv = Stack::new(&[IpCidr::new(Ipv4Addr::new(10, 0, 0, 2).into(), 24)], 1500);
        let remote: SocketAddr = "1.2.3.4:80".parse().unwrap();

        let (mut c_app, c_flow) = pair(cli.notify.clone());
        let (tx, mut ready) = oneshot::channel();
        cli.connect(remote, "10.0.0.1:40000".parse().unwrap(), c_flow, tx);
        cli.poll();
        let syn = cli.dev.tx.pop_front().unwrap();
        let p = packet::parse(&syn).unwrap();
        assert!(p.syn && p.dst == remote);
        let (mut s_app, s_flow) = pair(srv.notify.clone());
        assert!(srv.accept((p.src, p.dst), syn, s_flow));
        assert!(srv.has(&(p.src, p.dst)));
        shuttle(&mut cli, &mut srv);
        assert_eq!(ready.try_recv(), Ok(true));

        c_app.write_all(b"ping").await.unwrap();
        shuttle(&mut cli, &mut srv);
        let mut b = [0u8; 4];
        s_app.read_exact(&mut b).await.unwrap();
        assert_eq!(&b, b"ping");

        let big = vec![7u8; 300_000]; // bigger than socket + channel buffers: exercises backpressure
        let w = tokio::spawn(async move {
            s_app.write_all(&big).await.unwrap();
            s_app // dropped after: server side closes
        });
        let mut got = 0;
        let mut rb = vec![0u8; 65536];
        while got < 300_000 {
            shuttle(&mut cli, &mut srv);
            tokio::task::yield_now().await;
            if let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(5), c_app.read(&mut rb)).await {
                assert!(rb[..n].iter().all(|&x| x == 7));
                got += n;
            }
        }
        drop(w.await.unwrap());
        for _ in 0..5 {
            tokio::task::yield_now().await;
            shuttle(&mut cli, &mut srv);
        }
        assert_eq!(c_app.read(&mut rb).await.unwrap(), 0); // FIN reached the client

        // No listener for this SYN: the server stack answers RST and the dial fails.
        let (_c2, f2) = pair(cli.notify.clone());
        let (tx2, mut r2) = oneshot::channel();
        cli.connect(remote, "10.0.0.1:40001".parse().unwrap(), f2, tx2);
        cli.poll();
        let syn2 = cli.dev.tx.pop_front().unwrap();
        srv.input(syn2);
        shuttle(&mut cli, &mut srv);
        assert_eq!(r2.try_recv(), Ok(false));
    }
}
