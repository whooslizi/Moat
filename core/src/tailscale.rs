//! Safe wrapper over libtsshim.so (Go tsnet). Loaded with dlopen so the core builds and tests without it.
//! Dials return a socketpair fd whose other end the Go side pumps to the tsnet connection.

use std::ffi::{CStr, CString, c_char, c_int};
use std::io;
use std::net::SocketAddr;
use std::os::fd::{FromRawFd, OwnedFd};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

type StrFn = unsafe extern "C" fn() -> *mut c_char;

struct Lib {
    start: unsafe extern "C" fn(*const c_char, *const c_char, *const c_char, *const c_char) -> c_int,
    logout: unsafe extern "C" fn(),
    status: StrFn,
    peers: StrFn,
    dial: unsafe extern "C" fn(*const c_char, c_int, c_int) -> c_int,
    dns: unsafe extern "C" fn(*const u8, c_int, *mut u8, c_int) -> c_int,
    set_exit: unsafe extern "C" fn(*const c_char) -> c_int,
    set_ifaces: unsafe extern "C" fn(*const c_char),
}

static LIB: LazyLock<Option<Lib>> = LazyLock::new(|| unsafe {
    // SAFETY: symbols are looked up by name and cast to the signatures exported by tsshim/main.go.
    let h = libc::dlopen(c"libtsshim.so".as_ptr(), libc::RTLD_NOW);
    if h.is_null() {
        log::info!("tailscale: libtsshim.so not available");
        return None;
    }
    macro_rules! sym {
        ($n:literal) => {{
            let p = libc::dlsym(h, $n.as_ptr());
            if p.is_null() {
                log::warn!("tailscale: missing {:?}", $n);
                return None;
            }
            std::mem::transmute::<*mut libc::c_void, _>(p)
        }};
    }
    Some(Lib {
        start: sym!(c"ts_start"),
        logout: sym!(c"ts_logout"),
        status: sym!(c"ts_status"),
        peers: sym!(c"ts_peers"),
        dial: sym!(c"ts_dial"),
        dns: sym!(c"ts_dns"),
        set_exit: sym!(c"ts_set_exit_node"),
        set_ifaces: sym!(c"ts_set_interfaces"),
    })
});

static STARTED: AtomicBool = AtomicBool::new(false);

fn lib() -> io::Result<&'static Lib> {
    LIB.as_ref().ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "tailscale not built in"))
}

fn cs(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap()
}

fn take_str(p: *mut c_char) -> String {
    if p.is_null() {
        return "{}".into();
    }
    // SAFETY: Go returns a C.CString (malloc'd, NUL-terminated); we own it and free it here.
    unsafe {
        let s = CStr::from_ptr(p).to_string_lossy().into_owned();
        libc::free(p.cast());
        s
    }
}

pub fn running() -> bool {
    STARTED.load(Relaxed)
}

/// Start tsnet (idempotent). Sign-in progress and the browser URL show up in `status()`.
pub fn login(dir: &str, control_url: &str, auth_key: &str, hostname: &str) -> io::Result<()> {
    let l = lib()?;
    let r = unsafe { (l.start)(cs(dir).as_ptr(), cs(control_url).as_ptr(), cs(auth_key).as_ptr(), cs(hostname).as_ptr()) };
    if r != 0 {
        return Err(io::Error::other("tailscale start failed"));
    }
    STARTED.store(true, Relaxed);
    Ok(())
}

pub fn logout() {
    if let Ok(l) = lib() {
        unsafe { (l.logout)() };
    }
    STARTED.store(false, Relaxed);
}

pub fn status() -> String {
    lib().map_or_else(|_| "{}".into(), |l| take_str(unsafe { (l.status)() }))
}

pub fn peers() -> String {
    lib().map_or_else(|_| "[]".into(), |l| take_str(unsafe { (l.peers)() }))
}

pub fn set_exit_node(id: &str) -> io::Result<()> {
    let r = unsafe { (lib()?.set_exit)(cs(id).as_ptr()) };
    if r != 0 { Err(io::Error::other("set exit node failed")) } else { Ok(()) }
}

/// Android blocks net.Interfaces for apps; Kotlin hands the interface list in as JSON.
pub fn set_interfaces(json: &str) {
    if let Ok(l) = lib() {
        unsafe { (l.set_ifaces)(cs(json).as_ptr()) };
    }
}

async fn dial(dst: SocketAddr, udp: bool, via_exit: bool) -> io::Result<OwnedFd> {
    let l = lib()?;
    if !running() {
        return Err(io::ErrorKind::NotConnected.into());
    }
    let addr = cs(&dst.to_string());
    let fd = tokio::task::spawn_blocking(move || unsafe { (l.dial)(addr.as_ptr(), udp as c_int, via_exit as c_int) })
        .await
        .map_err(io::Error::other)?;
    if fd < 0 {
        // -1 also covers "exit node offline": the Go side refuses rather than falling back. Fail closed.
        return Err(io::ErrorKind::ConnectionRefused.into());
    }
    // SAFETY: the Go side hands us sole ownership of this socketpair end.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

pub async fn dial_tcp(dst: SocketAddr, via_exit: bool) -> io::Result<tokio::net::UnixStream> {
    let s = std::os::unix::net::UnixStream::from(dial(dst, false, via_exit).await?);
    s.set_nonblocking(true)?;
    tokio::net::UnixStream::from_std(s)
}

pub async fn dial_udp(dst: SocketAddr, via_exit: bool) -> io::Result<tokio::net::UnixDatagram> {
    let s = std::os::unix::net::UnixDatagram::from(dial(dst, true, via_exit).await?);
    s.set_nonblocking(true)?;
    tokio::net::UnixDatagram::from_std(s)
}

/// Ask Tailscale's resolver (100.100.100.100). Errors when Tailscale isn't up.
pub async fn dns_query(q: Vec<u8>) -> io::Result<Vec<u8>> {
    let l = lib()?;
    if !running() {
        return Err(io::ErrorKind::NotConnected.into());
    }
    tokio::task::spawn_blocking(move || {
        let mut out = vec![0u8; 65535];
        let n = unsafe { (l.dns)(q.as_ptr(), q.len() as c_int, out.as_mut_ptr(), out.len() as c_int) };
        if n < 0 {
            return Err(io::Error::other("tailscale dns failed"));
        }
        out.truncate(n as usize);
        Ok(out)
    })
    .await
    .map_err(io::Error::other)?
}
