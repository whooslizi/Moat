# Moat dev notes

Moat is an Android firewall, adblocker, encrypted DNS client, WireGuard client and Tailscale node in one app, no root needed. A local `VpnService` puts all app traffic through a tun and a Rust engine decides what to do with each flow. There's no Moat server.

Status: all of the below builds. Tested on the emulator (API 37): DoH, bypass blocking (RST), domain/IP rules, per-app firewall, activity log, adblock download + NXDOMAIN, a 10 MB TCP download. Tested on the host against live resolvers: DoH, DoT, DoQ. Not yet tried against real servers: WireGuard, SOCKS5/HTTP proxy, Tailscale (sign-in, dial, exit node, DNS, device details), desync on a censored network, the QS tile, the notification Start action, skip-LAN routes, IPv6.

## Features
- Encrypted DNS for every app. Any query to :53 on any IP is answered locally and forwarded over DoH, DoT or DoQ. Presets: Cloudflare, Quad9, AdGuard, Google, custom. Bypasses get blocked: :853, :443 to known resolver IPs, and lookups of public DoH hostnames.
- Per-app firewall. Flow UID comes from `getConnectionOwnerUid`; blocked apps get RST (TCP) or a drop (UDP).
- Adblock. Hosts / plain-domain / `||x^` lists, downloaded in Kotlin, matched in Rust by suffix. Blocked names get NXDOMAIN. Refreshed daily while on, plus an "Update now" button.
- Activity log, off by default. In-memory ring of 2000 entries (app, domain, IP, verdict, reason). Each entry can allow/block its domain or block its IP.
- Anti-censorship: ClientHello split inside the SNI, TLS record fragmentation at the same point, HTTP `Host:`→`hoSt:`, QUIC block (UDP 443 drop).
- Upstream route: Direct, SOCKS5 / HTTP CONNECT (TCP only), userspace WireGuard (TCP+UDP) or Tailscale exit node, for all apps or selected ones. Several saved WG profiles, switchable live.
- Tailscale via tsnet: browser sign-in, optional control URL and auth key, device list (tap a device for its details, tap a row to copy), exit node picker.
- Backup (Home tab): one user-picked zip with every pref plus `filesDir/tailscale` (the tsnet state, i.e. the sign-in). Restore swaps both, so a restored device needs no fresh Tailscale login.
- DNS mode: `moat` (answer :53, rules, encrypted upstream), `tailscale` (same, but Tailscale's resolver first for every name), `off` (tun uses the network's DNS servers, :53 forwarded like any flow and always direct, no DNS rules or bypass blocking).

## Layout
```
CLAUDE.md                     these notes
README.md                     user-facing overview, install, status
docs.md                       user guide per screen, troubleshooting, known limits, privacy
developer.md                  human contributor guide: setup, build, test, release
build-core.sh                 Go shim + Rust core per ABI → app/src/main/jniLibs; Kotlin bindings → app/src/main/java/uniffi (both gitignored)
.github/workflows/ci.yml      CI, see below
.github/dependabot.yml        weekly grouped update PRs: cargo, gomod, gradle (Compose BOM held below 2026.11), actions; rebase-strategy auto
settings.gradle.kts, build.gradle.kts, gradle.properties, gradlew, gradle/wrapper/   Gradle root
core/Cargo.toml               crate moat_core (cdylib+lib), workspace incl. bindgen; release: opt-level "s" (smaller zipped than "z"), lto, strip
core/bindgen/                 uniffi-bindgen binary (cargo run -p uniffi-bindgen)
core/src/lib.rs               UniFFI surface: start/reconfigure/stop, events, stats, validate_wg, ts_*; Platform callback trait (uid lookup); global ENGINE
core/src/engine.rs            State (rules + resolver + wg + platform), Tun (nonblocking fd), main loop: dispatch packets, Cmd Accept/Reject, UDP flow table
core/src/config.rs            Config JSON (serde) → Rules; DNS decision order; per-flow block rules; adlist parse cache
core/src/netstack.rs          smoltcp Device over packet queues, Stack (accept with held SYN / connect), ChanStream (tokio side), pump
core/src/packet.rs            parse IPv4/IPv6 TCP/UDP headers; build UDP packets with checksums
core/src/tcp.rs               per-flow task: uid → rules → route → dial → Accept/Reject → desync first bytes → copy_bidirectional
core/src/udp.rs               per-flow task: uid → rules → route → relay with 60 s idle timeout; blocked flows drain silently
core/src/route.rs             Via pick (tailnet first, then mode), dial_tcp / dial_udp per Via, 10 s dial timeout
core/src/proxy.rs             SOCKS5 (with user/pass) and HTTP CONNECT handshakes
core/src/wg.rs                wg-quick parser; Wg: boringtun + own client Stack for TCP, raw packets for UDP; endpoint resolved in-task with retry
core/src/tailscale.rs         dlopen libtsshim.so; login/logout/status/peers/set_exit_node/set_interfaces/dial/dns_query
core/src/dns.rs               DNS server: answer(), NXDOMAIN/SERVFAIL/TC replies, TCP :53 server, IP→name cache for the log
core/src/dns/upstream.rs      Resolver: DoH (h2 POST), DoT (pooled), DoQ (quinn); retry once on a fresh connection
core/src/dns/bypass.rs        built-in DoH hostname list and resolver IP list
core/src/domainset.rs         HashSet of names + suffix walk; list parser
core/src/ipset.rs             CIDR set (linear scan), parse_cidr
core/src/desync.rs            find_sni, split_point, fragment_records, mangle_host
core/src/activity.rs          log ring, atomic on/off, monotonic seq, counters
tsshim/main.go                tsnet wrapper, cgo exports ts_start, ts_logout, ts_status, ts_peers, ts_set_exit_node, ts_set_interfaces, ts_dial, ts_dns
tsshim/go.mod, go.sum         tailscale.com v1.106.7
app/build.gradle.kts          app.moat; R8+shrink; ABI splits arm64-v8a, x86_64 + universal; jniLibs and dex stored compressed; signing from env
app/proguard-rules.pro        keep JNA + uniffi.moat_core
app/src/main/AndroidManifest.xml   permissions, allowBackup=false + no_backup rules, VpnService (systemExempted FGS), TileService
art/logo.svg                  logo source (tower over moat; navy #16324F, stone #F3E9D2, water #6CC4F0); used by README
app/src/main/res/             ic_moat (one-colour mark: notification, tile), ic_launcher_fg + mipmap-anydpi adaptive icon, theme, no_backup.xml
app/src/main/java/app/moat/MoatVpnService.kt  tun builder, single-thread executor, Platform impl, notification Stop/Start, v6 detection, network callback
app/src/main/java/app/moat/Prefs.kt           SharedPreferences "moat" → config JSON; DNS presets; tunKey(); every write reloads the VPN
app/src/main/java/app/moat/Lists.kt           adlist downloads (own executor, one at a time, 50 MB cap), hourly check / daily refresh while on
app/src/main/java/app/moat/Backup.kt         backup zip (prefs.json + tailscale state) over SAF; import logs tsnet out first, on Ts's executor
app/src/main/java/app/moat/Routes.kt          Cidr (BigInteger) + recursive subtraction for skip-LAN routes
app/src/main/java/app/moat/Ts.kt              tsnet start (interfaces, login, exit node), status/peers JSON; own executor
app/src/main/java/app/moat/MoatTileService.kt QS tile
app/src/main/java/app/moat/MainActivity.kt    tabs + sub-pages (plain state), VPN consent, backup pickers (SAF CreateDocument/OpenDocument)
app/src/main/java/app/moat/ui/Common.kt       pref readers, rows, fields, polled(), appName()
app/src/main/java/app/moat/ui/Symbols.kt       drawn tab icons (house, globe, grid, shield, nodes), no icon library
app/src/main/java/app/moat/ui/{Home,Dns,Apps,WireGuard,Tailscale}.kt     tabs
app/src/main/java/app/moat/ui/{Activity,Rules,Adblock,Censorship,Route}.kt sub-pages
app/src/test/java/app/moat/RoutesTest.kt      skip-LAN route math
```

## Build and test
Toolchain: Rust 1.100.1 from rustup (`~/.cargo/bin`, targets aarch64/x86_64-linux-android). Homebrew's rustc comes first on PATH and can't cross-compile, so build-core.sh puts `~/.cargo/bin` in front. Also cargo-ndk 4.1.2, NDK 28.2.13676358, Go 1.27.5, JDK 21, Gradle 9.9.4, AGP 9.5.3 (built-in Kotlin), Compose compiler plugin 2.2.10, Compose BOM 2026.09.00, activity-compose 1.13.1, JNA 5.19.1, minSdk 29, compileSdk 37, targetSdk 36.

```
cd core && cargo test --lib                          # unit tests (host)
cd core && cargo test --lib -- --ignored live_       # live DoH/DoT/DoQ (needs internet)
cd tsshim && go vet ./...
./build-core.sh [release|debug]                      # native libs + bindings (default release)
./gradlew :app:installDebug                          # needs build-core.sh first
./gradlew :app:testDebugUnitTest
MOAT_KEYSTORE=… MOAT_KEYSTORE_PASSWORD=… MOAT_KEY_ALIAS=… MOAT_KEY_PASSWORD=… ./gradlew :app:assembleRelease
```
`MOAT_VERSION` (versionName) and `MOAT_VERSION_CODE` are optional. No `MOAT_KEYSTORE` means unsigned release APKs.

CI runs on every push and PR: Rust tests, Go vet, build-core.sh, debug APK + unit tests, debug APKs uploaded as artifacts.

Dependabot PRs: once `build` passes, the `dependabot` job squash-merges the PR unless an update is breaking (semver major, or a minor bump of a 0.x version). Breaking ones get the `breaking` label and stay open. Conflicting PRs are skipped and Dependabot rebases them itself. A merge made with GITHUB_TOKEN doesn't trigger push runs, so the job starts CI on the default branch via `workflow_dispatch`, and that run publishes the dev release.

Each push to the default branch also publishes a normal (not pre-release) GitHub release tagged `0.1.<run>` (`DEV_SERIES` in ci.yml, bumped by hand; 1.0 is saved for an official release), marked latest, with `moat-0.1.<run>-<abi>.apk`. The tag matches versionName and versionCode is the run number, so both go up on every push (with gaps, since PR runs count too). Older dev releases (tags without a leading `v`, plus the old `dev-*`) get deleted; `vX.Y.Z` releases stay. It's a full release with a fresh tag because Obtainium ignores pre-releases and only spots an update when the tag changes (the old rolling `dev` pre-release was invisible to it). APKs are signed release builds if `MOAT_KEYSTORE_B64` is set, otherwise debug builds with a new CI key per run, which can't update in place.

A `vX.Y.Z` tag builds signed release APKs (secret `MOAT_KEYSTORE_B64` plus the three password/alias secrets; the run fails without them) and makes a release with `moat-X.Y.Z-{arm64-v8a,x86_64,universal}.apk`. Newer runs on the same ref cancel older ones. The signing secrets are set (since 2026-12-22, alias `moat`, CN=Moat). The keystore lives outside the repo; losing it means users have to uninstall to update.

Sizes (release, 2026-12-21): arm64 9.5 MB, x86_64 10.1 MB, universal 18.5 MB. libtsshim.so is most of it (~17.6 MB raw, ~6.2 MB zipped); libmoat_core.so is ~4.1 MB / 1.8 MB. Measure again after dependency or build tag changes.

## How it fits together
- Own app excluded: `addDisallowedApplication(packageName)`, so all engine sockets (resolvers, WG UDP, tsnet, proxy, list downloads) go straight out. No `protect()` anywhere.
- Tun: Android side 10.111.0.1/24 and fd00:6d6f:6174::1/64. DNS servers .53 / ::53, or with DNS off the underlying network's servers (restart when they change). smoltcp's own address is .2 / ::2 (`engine.rs`). MTU 1500. v6 address/route/DNS only get added if a non-VPN network has a global v6 address (not link-local, site-local, ULA or loopback).
- Config flow: every UI write calls `Prefs.update` → `MoatVpnService.reload` → on the service's single-thread executor, either `reconfigure(configJson)`, or a full stop+start if `Prefs.tunKey` changed (skip LAN, per-app bypass, DNS off on/off, Tailscale search domain). Rust parses JSON → `Rules` → `State` → `ArcSwap` store. Flow tasks keep the `Arc<State>` they started with, so existing flows keep their decision and their old WG tunnel.
- Reuse: `State::build` keeps the old `Resolver` if `DnsCfg` is equal and the old `Wg` if the config text is byte-identical. Adlists are only re-parsed when file paths or mtimes change.
- Executors: Kotlin has one for start/reconfigure/stop (MoatVpnService), one for list downloads (Lists), one for blocking Tailscale calls (Ts). Rust gets a 2-worker tokio runtime per `start`; `stop()` shuts it down, which drops all tasks and closes the tun fd.
- Packet path: the engine loop reads the tun. TCP SYN to a new key → pending set + `tcp::handle` task. Other TCP → smoltcp. UDP :53 → `answer_udp`. Other UDP → per-key channel + `udp::run` task. Non-TCP/UDP, fragments and v6 extension headers are dropped.
- TCP dial-before-accept: the SYN is held while the task looks up the UID, checks rules and dials. Success → `Cmd::Accept` (listen on the destination, inject the SYN, bridge). Failure or block → `Cmd::Reject` (inject the SYN with no listener, smoltcp answers RST). Nothing else goes into the stack between listen and inject.
- DNS decision order (`Rules::dns`): user allow → user block → adlists → bypass hostnames (if block_bypass) → forward. Rules only act at DNS time. Blocked → NXDOMAIN, upstream failure → SERVFAIL. UDP answers over 1400 bytes → empty reply with TC, client retries on TCP :53 (`dns::serve_tcp`). Firewalled apps still get DNS answers. DNS always goes direct to the resolver, never through WG/proxy/exit node.
- Flow rules (`Rules::flow`, block-only, global): bypass (:853, or :443 to a resolver IP) → app UID blocked → IP/CIDR rule → QUIC. Port 53 only gets here in DNS mode off.
- Routing (`route::pick`): Tailscale enabled and destination in 100.64.0.0/10 or fd7a:115c:a1e0::/48 → tailnet. Else port 53 or apps not selected for the route → direct. Else the mode: proxy (TCP only, UDP goes direct), wireguard, or exit_node.
- Exit node fails closed: exit-mode dials go to `ts_dial(viaExit=1)`, which returns -1 unless `ExitNodeStatus` is set and online. Tailscale not started or dlopen failed → error. The app gets RST/drop in every case, never a direct fallback. Logged as "exit node offline".
- DNS modes (`Config.dns_mode`, `Prefs.dnsMode`; the old `ts_dns_first` pref maps to `tailscale`):
  - MagicDNS names (`Rules::tailnet_name`: under `tailscale.magic_suffix`, Tailscale enabled) go to 100.100.100.100 in both `moat` and `tailscale` modes while tsnet is running. Its answer is final, NXDOMAIN included, so tailnet names never reach the provider. With Tailscale enabled the suffix is the tun search domain in both modes.
  - `tailscale`: with tsnet running, every name asks 100.100.100.100 first. Only NOERROR with records is used; anything else falls through to the provider. `ts_status` returns `magic_suffix`, `Ts.status(ctx)` saves it as pref `ts_magic_suffix`, and Kotlin puts it in the config and uses it as the search domain.
  - `off`: `Rules::answers_dns()` is false, so engine/tcp leave :53 alone and it's a normal flow. `route::pick` sends :53 direct (network resolvers are often on the LAN) unless it's a tailnet IP like 100.100.100.100. Kotlin sends `block_bypass=false`.
- Logging: `activity::record` is one atomic load when off. Flow tasks only work out the domain when it's on, and DNS only looks up the UID when it's on. Kotlin polls `events(after_seq)` every second. The seq is a process-global atomic and never resets.
- Skip local network: Routes.kt subtracts LAN_V4/LAN_V6 from 0/0 and ::/0. The tun /24 and /64 are always routed, and the tailnet /48 is added back since it sits inside the excluded ULA fc00::/7.
- Home shows a warning when `Settings.Global private_dns_mode == "hostname"`.
- `allowBackup="false"` and dataExtractionRules exclude everything, since WG keys live in prefs and Tailscale state in filesDir/tailscale. The manual Backup (Home tab) writes both to a user-picked zip instead; restore logs tsnet out before swapping the state dir, then Ts.start brings it back with the saved login.

## On-device testing
- Emulator AVD `Medium_Phone` (API 37.1, Play image, 16 KB pages): `emulator -avd Medium_Phone -no-window -no-audio -no-snapshot-save`.
- Skip VPN consent: `adb shell appops set app.moat ACTIVATE_VPN allow`. Notifications: `adb shell pm grant app.moat android.permission.POST_NOTIFICATIONS`.
- The service needs BIND_VPN_SERVICE, so `am start-foreground-service` from shell gets refused. Tap the power button instead. It has no text, just `content-desc="Turn on"`/`"Turn off"` (a drawn box with ✓/✕). Get its bounds from `uiautomator dump /sdcard/ui.xml` or tap the circle's centre (540,525 on Medium_Phone) with `input tap x y`. Wake the screen first (`input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard`) or screencaps come out blank.
- Tun DNS servers: `adb shell dumpsys connectivity | grep -o "InterfaceName: tun0[^}]*DnsAddresses: \[[^]]*\]"`.
- `adb shell` (uid 2000, com.android.shell) goes through the VPN. Play images have no curl or nslookup, so:
  - DNS: `ping -c1 -W2 host` prints the resolved IP or "unknown host".
  - TCP: `nc -z -w3 1.1.1.1 853` (blocked → "Connection refused", i.e. our RST).
  - HTTP: `(printf 'GET / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n'; sleep 5) | nc -w8 example.com 80`. The sleep keeps stdin open; toybox nc quits on stdin EOF.
  - Bulk: `speed.cloudflare.com/__down?bytes=10000000` over HTTP works. Some hosts (Hetzner speedtest, for one) hang from the emulator even with the VPN off, so compare with it off before blaming the engine.
- Prefs: force-stop the app first (it caches prefs), then `adb push moat.xml /data/local/tmp/` and `adb shell run-as app.moat cp /data/local/tmp/moat.xml shared_prefs/moat.xml`. Read them with `run-as app.moat cat shared_prefs/moat.xml`. Key names are in Prefs.kt.
- Logs: `adb logcat | grep ' moat '` (Rust tag "moat").

## Gotchas
- Cloudflare DoH returns 400 to an h2 POST without `content-length`.
- Tests that touch the global activity log (`activity::tests::ring`, the DNS answer tests) need `activity::TEST_LOCK`, or they flake with parallel test threads. This broke CI once.
- smoltcp `may_recv()` is false during Listen/SynSent/SynReceived. Treating that as EOF kills every flow before it starts, so pump checks the state.
- Release `.so` files are stripped, so UniFFI library-mode bindgen finds no metadata. Bindings are generated from an unstripped host build (`target/debug/libmoat_core.{dylib,so}`).
- cargo-ndk also copies boringtun's own cdylib (`libboringtun.so`). build-core.sh deletes it; boringtun is linked statically.
- Compose BOM 2026.11+ needs compileSdk 37.1. Only android-37.0 is installed here, hence the pin to 2026.09.00.
- The repo is in iCloud-synced `~/Documents`. iCloud makes `name 2.ext` copies in `app/build` and `core/target`, which breaks dexing ("Type … is defined multiple times") and resource parsing. `rm -rf app/build` fixes it; moving the repo out of iCloud would be better.
- build-core.sh runs under macOS bash 3.2 with `set -u`, where expanding an empty array errors. Use `${a[@]+"${a[@]}"}`.
- tokio `AsyncFd::new` is deprecated. Use `unsafe AsyncFd::register_with_interest`.
- rustls' `ring` provider is deprecated (no post-quantum KEX). We keep it because aws-lc-rs needs cmake in the NDK build.
- Go's `syscall.SOCK_CLOEXEC` doesn't exist on darwin and breaks host `go vet`. tsshim calls `CloseOnExec` after `Socketpair` instead.
- tsnet on Android: no `$HOME`/`$TMPDIR` (ts_start points both at the state dir). `net.Interfaces` is blocked, so Kotlin pushes `NetworkInterface` JSON through `ts_set_interfaces` and pushes again on link changes. Go has no resolv.conf, so keep the `androiddns` feature and never add `ts_omit_androiddns`.
- tsnet's own `Dial` to 100.100.100.100 never gets an answer (its packets skip netstack's quad-100 intercept). `ts_dns` calls `Sys().DNSManager` `Query` directly instead.
- Log upload: `ts_omit_logtail` compiles it out and `envknob.SetNoLogsNoSupport()` is set as well. Keep both.
- Tun fd ownership: Kotlin calls `detachFd()`. Rust wraps it in `OwnedFd` first thing in `start` so error paths close it, and the runtime closes it on stop.
- Android's private-DNS probe (UID 1051) tries DoT to 10.111.0.53:853 and gets blocked as a bypass. Harmless, it falls back to :53.
- The emulator's wlan has `fec0::` site-local v6. It isn't global; counting it would advertise v6 with no route.
- Skip-LAN, the per-app bypass list and v6 availability changes need a full VPN restart. Everything else applies live.
- Not verified yet: that tsnet `Server.Dial` to a public IP goes through the exit node once `ExitNodeID` is set (tsdial uses netstack for IPs in its route table). Check on a device before relying on it. Fail-closed holds either way.

## Conventions
- Conventional Commits, no Co-Authored-By or "Generated with" lines. If a change makes these notes wrong, fix them in the same commit. Same for docs.md (user-visible changes), developer.md (build/test/release) and the README status line.
- Smallest change that fully works. Mark known limits with `// shortcut: <limit>, <when to upgrade>`; `grep -rn "shortcut:" core/src app/src tsshim` lists them.
- Byte-level protocol code (packet, desync, DNS framing, list parsing, proxy handshakes, netstack) and security logic (DNS order, flow rules, routing, fail-closed) need unit tests. Kotlin route math has JVM tests.
- UI copy: Material You, terse, sentence case, no exclamation marks. Nav icons are drawn paths (ui/Symbols.kt) instead of an icon library, to keep size down. The power button draws its box and ✓/✕ rather than using icon glyphs, and keeps a contentDescription for screen readers.
