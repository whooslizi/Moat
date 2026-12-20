//! Moat core: UniFFI surface for the Android app. Kotlin calls start/reconfigure/stop from one
//! single-thread executor, so these never race each other.

uniffi::setup_scaffolding!();

pub mod activity;
pub mod config;
pub mod desync;
pub mod dns;
pub mod domainset;
pub mod engine;
pub mod ipset;
pub mod netstack;
pub mod packet;
pub mod proxy;
pub mod route;
pub mod tailscale;
pub mod tcp;
pub mod udp;
pub mod wg;

use activity::{Event, Stats};
use arc_swap::ArcSwap;
use config::Rules;
use engine::{State, Tun};
use std::os::fd::{FromRawFd, OwnedFd};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum MoatError {
    Failed(String),
}

impl std::fmt::Display for MoatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let MoatError::Failed(m) = self;
        f.write_str(m)
    }
}

impl From<String> for MoatError {
    fn from(e: String) -> Self {
        MoatError::Failed(e)
    }
}

impl From<std::io::Error> for MoatError {
    fn from(e: std::io::Error) -> Self {
        MoatError::Failed(e.to_string())
    }
}

/// Implemented in Kotlin.
#[uniffi::export(with_foreign)]
pub trait Platform: Send + Sync {
    /// Owner UID of a connection (ConnectivityManager.getConnectionOwnerUid), -1 if unknown.
    fn uid(&self, proto: u8, src_ip: String, src_port: u16, dst_ip: String, dst_port: u16) -> i32;
}

struct Engine {
    rt: tokio::runtime::Runtime,
    state: Arc<ArcSwap<State>>,
}

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

fn init_logging() {
    #[cfg(target_os = "android")]
    android_logger::init_once(android_logger::Config::default().with_tag("moat").with_max_level(log::LevelFilter::Info));
}

/// Start the engine on a tun fd. Takes ownership of the fd (Kotlin must have called detachFd()).
#[uniffi::export]
pub fn start(tun_fd: i32, config: String, platform: Arc<dyn Platform>) -> Result<(), MoatError> {
    // SAFETY: Kotlin detached the fd and passes sole ownership; it is closed when the runtime drops the Tun.
    let fd = unsafe { OwnedFd::from_raw_fd(tun_fd) };
    init_logging();
    stop();
    let rules = Rules::parse(&config)?;
    activity::set_on(rules.cfg.log);
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("moat").enable_all().build()?;
    let (tun, state) = {
        let _g = rt.enter();
        (Arc::new(Tun::new(fd)?), Arc::new(ArcSwap::from_pointee(State::build(rules, None, Some(platform))?)))
    };
    rt.spawn(engine::run(tun, state.clone()));
    *ENGINE.lock().unwrap() = Some(Engine { rt, state });
    log::info!("engine started");
    Ok(())
}

/// Apply a new config live. Existing flows keep their old decision. No-op when stopped.
#[uniffi::export]
pub fn reconfigure(config: String) -> Result<(), MoatError> {
    let g = ENGINE.lock().unwrap();
    let Some(e) = g.as_ref() else { return Ok(()) };
    let rules = Rules::parse(&config)?;
    activity::set_on(rules.cfg.log);
    let old = e.state.load_full();
    let new = {
        let _g = e.rt.enter();
        State::build(rules, Some(&old), old.platform.clone())?
    };
    e.state.store(Arc::new(new));
    Ok(())
}

#[uniffi::export]
pub fn stop() {
    let e = ENGINE.lock().unwrap().take();
    if let Some(e) = e {
        // Dropping the runtime drops every task, which closes the tun fd and all upstream sockets.
        e.rt.shutdown_timeout(Duration::from_secs(1));
        log::info!("engine stopped");
    }
}

#[uniffi::export]
pub fn events(after_seq: u64) -> Vec<Event> {
    activity::after(after_seq)
}

#[uniffi::export]
pub fn stats() -> Stats {
    activity::stats()
}

/// Error text for a WireGuard config, or None if it parses.
#[uniffi::export]
pub fn validate_wg(text: String) -> Option<String> {
    wg::parse(&text).err()
}

#[uniffi::export]
pub fn ts_login(state_dir: String, control_url: String, auth_key: String, hostname: String) -> Result<(), MoatError> {
    init_logging();
    Ok(tailscale::login(&state_dir, &control_url, &auth_key, &hostname)?)
}

#[uniffi::export]
pub fn ts_logout() {
    tailscale::logout()
}

/// JSON: {state, auth_url, self, exit_node, exit_online, tailnet, ...}; see tsshim/main.go.
#[uniffi::export]
pub fn ts_status() -> String {
    tailscale::status()
}

/// JSON array of peers; see tsshim/main.go.
#[uniffi::export]
pub fn ts_peers() -> String {
    tailscale::peers()
}

/// Peer stable ID, or "" to clear.
#[uniffi::export]
pub fn ts_set_exit_node(id: String) -> Result<(), MoatError> {
    Ok(tailscale::set_exit_node(&id)?)
}

#[uniffi::export]
pub fn ts_set_interfaces(json: String) {
    tailscale::set_interfaces(&json)
}
