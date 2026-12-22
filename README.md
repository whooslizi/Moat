<p align="center"><img src="art/logo.svg" width="128" alt="Moat logo: a castle tower above two waves"></p>

# Moat

Firewall, ad blocker, encrypted DNS, WireGuard and Tailscale for Android, in one app. No root needed.

Moat runs a local VPN on your phone. Every app's traffic passes through it, and Moat decides what happens to each connection: allow it, block it, or send it through a proxy, a WireGuard tunnel or a Tailscale exit node. It all happens on the device. Moat has no servers and collects nothing.

## What it does

- **Encrypted DNS for every app.** All lookups go over DoH, DoT or DoQ to Cloudflare, Quad9, AdGuard, Google or a server you choose. Apps that try to use their own DNS are blocked.
- **Per-app firewall.** Cut any app off from the network.
- **Ad blocking.** Downloads public block lists and checks names on the phone. Lists refresh daily.
- **Activity log.** Optional, kept in memory only. Shows which app connected where, and lets you allow or block a domain or IP from any entry.
- **Anti-censorship.** Optional tricks for networks that filter by hostname.
- **Routing.** Send all apps or chosen apps direct, through a SOCKS5/HTTP proxy, through WireGuard, or through a Tailscale exit node.
- **Tailscale.** Sign in, reach your tailnet devices, pick an exit node. If the exit node goes offline, routed apps are blocked rather than leaking.

## Install

Download the APK for your phone from [Releases](../../releases):

| File | For |
|---|---|
| `moat-X.Y.Z-arm64-v8a.apk` | Almost all phones |
| `moat-X.Y.Z-x86_64.apk` | Emulators, Chromebooks |
| `moat-X.Y.Z-universal.apk` | If unsure |

The newest release is often a `dev-…` build of the latest commit, for testing. To follow updates with [Obtainium](https://github.com/ImranR98/Obtainium), add `https://github.com/whooslizi/Moat` as a GitHub source.

Needs Android 10 or later. Moat uses Android's VPN slot, so it can't run alongside another VPN app.

## Status

Early. DNS, ad blocking, the firewall, rules and the activity log work on an emulator. WireGuard, proxies, Tailscale and anti-censorship are built but not yet tested against real servers. See [docs.md](docs.md#known-limits).

## More

- [docs.md](docs.md): how to use each screen, and troubleshooting
- [developer.md](developer.md): building, testing and releasing
- [CLAUDE.md](CLAUDE.md): detailed internals reference

## Credits

Moat builds on the work of these projects:

- [Tailscale](https://tailscale.com): `tsnet` runs Moat's tailnet node, exit node support and MagicDNS.
- [WireGuard](https://www.wireguard.com): the VPN protocol behind the WireGuard route, by Jason A. Donenfeld. "WireGuard" is a registered trademark of Jason A. Donenfeld.
- [Rethink DNS + Firewall](https://github.com/celzero/rethink-app): the per-app firewall, DNS and WireGuard-in-one-app idea that inspired Moat.
- [BoringTun](https://github.com/cloudflare/boringtun) (Cloudflare): the userspace WireGuard implementation.
- [smoltcp](https://github.com/smoltcp-rs/smoltcp): the TCP/IP stack that terminates app connections.
- [Tokio](https://tokio.rs), [Hickory DNS](https://github.com/hickory-dns/hickory-dns), [rustls](https://github.com/rustls/rustls), [Quinn](https://github.com/quinn-rs/quinn) and [h2](https://github.com/hyperium/h2): async runtime, DNS messages, TLS, QUIC and HTTP/2 for DoH, DoT and DoQ.
- [UniFFI](https://github.com/mozilla/uniffi-rs) (Mozilla) and [JNA](https://github.com/java-native-access/jna): the bridge between Kotlin and Rust.
- [Jetpack Compose](https://developer.android.com/compose) and [Material 3](https://m3.material.io): the UI.
- Block lists: [AdGuard DNS filter](https://github.com/AdguardTeam/AdGuardSDNSFilter), [StevenBlack hosts](https://github.com/StevenBlack/hosts), [OISD](https://oisd.nl) and [HaGeZi](https://github.com/hagezi/dns-blocklists).
- DNS presets: [Cloudflare](https://one.one.one.one), [Quad9](https://quad9.net), [AdGuard DNS](https://adguard-dns.io) and [Google Public DNS](https://developers.google.com/speed/public-dns).
