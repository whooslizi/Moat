# Using Moat

Moat is a local VPN. When it's on, your phone's traffic goes through Moat on the phone itself and then straight out to the internet (or to the route you pick). There is no Moat server.

## First start

1. Open Moat and tap the power button on **Home**.
2. Android asks to let Moat set up a VPN. Tap **OK**. This happens once.
3. Allow notifications if asked. The notification shows Moat is on and has a **Stop** button.

You can also switch Moat on and off from the Quick Settings tile. Add it by editing your Quick Settings panel.

To keep Moat on after a reboot, go to Android **Settings → Network & internet → VPN → Moat** and turn on **Always-on VPN**.

## Home

- **Power button:** on/off. It shows a ticked box when Moat is on and a crossed box when off.
- **Warnings:** errors from the last start, and a warning when Android's Private DNS is set to a hostname (see [Troubleshooting](#troubleshooting)).
- **Summary:** your DNS provider and route, and counts of lookups and connections since Moat started, with how many were blocked.
- **Activity** and **Route** open those pages.
- **Backup:**
  - **Save** writes every setting and the Tailscale sign-in to one file you pick.
  - **Restore** puts it all back, including the Tailscale sign-in, so no browser login is needed. Restoring replaces everything on this device.

## DNS

Choose who handles DNS:

- **Moat** (default): encrypted to your provider, with ad blocking, custom rules and bypass blocking. With Tailscale on, tailnet device names (`laptop`, `laptop.tail1234.ts.net`) still go to Tailscale and never reach your provider.
- **Tailscale first:** the same, but Tailscale's resolver is asked first for every name, so your tailnet's split DNS works too. Anything Tailscale can't answer goes to your provider. Needs Tailscale on.
- **Off:** Moat leaves DNS alone. Apps use the network's own DNS server, with no encryption, filtering or ad blocking. Traffic is still routed and IP rules still apply. Tailnet devices are reachable by IP. Switching to or from Off briefly restarts the VPN.

The settings below apply to Moat and Tailscale first:

- **Provider:** Cloudflare, Quad9, AdGuard, Google, or Custom.
- **Protocol:**
  - DoH: DNS over HTTPS, port 443.
  - DoT: DNS over TLS, port 853.
  - DoQ: DNS over QUIC, port 853. Of the presets, only AdGuard offers DoQ.
- **Custom:** hostname, path (DoH only), port (blank uses the default), and optional bootstrap IPs. Without IPs, Moat looks up the hostname with your network's DNS once to find the server. Tap **Save**.
- **Block DNS bypass** (on by default) stops apps from going around Moat's DNS:
  - Blocks port 853, so apps can't use their own DoT or DoQ.
  - Blocks HTTPS to well-known public resolver IPs such as 8.8.8.8 and 1.1.1.1.
  - Fails lookups of public DoH hostnames such as `dns.google`.
  - Turns off Firefox's built-in DoH.
- **Ad blocking**, **Custom rules** and **Anti-censorship** open those pages.

Every app's DNS goes through Moat, including apps that hard-code a server like 8.8.8.8.

## Ad blocking

- **Ad blocking** switch: on/off. Blocked names fail to resolve, so ads and trackers can't load.
- **Lists:** tick the lists to use. AdGuard DNS filter is selected by default. You can add any HTTPS URL in hosts format (`0.0.0.0 ads.example.com`), plain domains (one per line), or AdGuard/uBlock `||example.com^` format.
- **Update now** downloads the ticked lists. While Moat is on, lists refresh about once a day.

A list entry blocks the domain and all its subdomains. If ad blocking breaks a site, allow its domain in Custom rules.

## Custom rules

- **Allowed domains:** always resolve. This beats blocked domains and ad lists.
- **Blocked domains:** always fail. Matches subdomains too.
- **Blocked IPs:** an address (`203.0.113.7`) or a range (`203.0.113.0/24`, `2001:db8::/32`). Connections to it are refused for every app.

Domain rules act when an app looks a name up. An app that connects by IP, or that cached an answer from before the rule, isn't affected until its next lookup. The quickest way to add rules is from the Activity page.

## Apps

A list of installed apps. Turn on **System apps** to include them.

- **Switch off** an app to block its network access. Its connections are refused straight away.
- **Skip** sends an app around Moat entirely: no filtering, no DNS, no routing. Changing this briefly restarts the VPN.

## Activity

Turn on **Record activity** to see what apps are doing. The log is kept in memory only and holds the last 2000 entries. Turning it off clears it.

Each entry shows the app, the domain or IP, the protocol and the time, and whether it was **Allowed** or **Blocked**:

- `rule`: your Custom rules
- `adlist`: an ad blocking list
- `bypass`: DNS bypass blocking
- `app`: the app is switched off on the Apps tab
- `ip rule`: a blocked IP or range
- `quic`: Block QUIC is on
- `exit node offline`: see Route
- `dial failed`: the destination or route didn't answer
- `upstream failed`: the DNS provider didn't answer

Allowed connections show which route they took: direct, proxy, wireguard, tailnet or exit node.

Tap an entry to **always allow** or **always block** its domain, or **block its IP**.

## Anti-censorship

Only for networks that block sites by looking at the hostname in your connection. Leave these off otherwise.

- **Split ClientHello:** sends the start of an HTTPS connection in two pieces, cut in the middle of the hostname.
- **Fragment TLS records:** splits the same message into two TLS records.
- **Mangle HTTP Host:** for plain HTTP sites, writes the `Host` header in a way servers accept but simple filters miss.
- **Block QUIC:** blocks HTTP/3, so apps fall back to regular HTTPS, where the tricks above apply. Also useful if QUIC is throttled.

These change how connections look, not where they go. They don't hide your traffic, and they don't help against IP blocking.

## Route

Where app traffic goes after Moat:

- **Direct:** straight to the internet. This is the default.
- **Proxy:** through a SOCKS5 or HTTP proxy. Enter host, port and optional username and password, then tap **Save**. Only TCP goes through the proxy; UDP (such as video calls) goes direct.
- **WireGuard:** through the active profile on the WireGuard tab.
- **Exit node:** through the Tailscale exit node chosen on the Tailscale tab. If the exit node is offline, or Tailscale isn't signed in, routed apps are **blocked**, never sent direct.

**All apps** routes everything. Turn it off and use **Choose apps** to route only some apps; the rest go direct.

DNS lookups always go to your DNS provider directly, encrypted, whatever the route. Addresses on your tailnet always go to Tailscale when Tailscale is on, whatever the route.

## WireGuard

- **Add profile:** give it a name and paste a standard WireGuard config (the `.conf` file your provider gives you). Moat checks it as you type.
- Tap a profile to make it **active**. Switching profiles takes effect at once. Connections already open keep using the old tunnel until they close.
- **Edit** and **Delete** are under each profile.

Moat uses the `[Interface]` PrivateKey, Address and MTU, and the first `[Peer]`'s PublicKey, PresharedKey, Endpoint and PersistentKeepalive. `DNS` and `AllowedIPs` are ignored: Moat's DNS settings apply, and everything routed to WireGuard goes into the tunnel.

Set **Route** to WireGuard to use it.

## Tailscale

- Turn **Tailscale** on, then tap **Sign in** to log in in your browser. Your status, Tailscale IPs and tailnet name appear once you're signed in.
- **Tailscale DNS first:** the same as choosing "Tailscale first" on the DNS tab. Only needed for split DNS: tailnet device names work without it. Device names start working once this tab has shown you as signed in (Moat learns your tailnet's domain from it), followed by a quick VPN restart.
- **Exit node:** pick one of your tailnet's exit nodes, then set **Route** to Exit node.
- **Devices:** your tailnet, with each device's OS, addresses and online state. Tap a device to see its hostname, DNS name, IPs, ID, connection, tags, routes and key. Tap a row to copy it, or **Copy all**.
- **Advanced:**
  - **Control URL:** for Headscale or another control server.
  - **Auth key:** to sign in without the browser.
  - Both take effect at the next sign-in.
- **Sign out** logs this device out.

Moat joins your tailnet as its own device named `moat-<phone model>`. It doesn't need the Tailscale app, and it can't run alongside it (both use the VPN slot). Tailscale logging to Tailscale's servers is turned off.

## Troubleshooting

**"Private DNS is set to a hostname" warning.** In Android Settings → Network & internet → Private DNS, a specific hostname makes Android send DNS there, around Moat. Set it to **Automatic** or **Off**. Moat already encrypts DNS.

**A site or app is broken.**
1. Turn on Activity, reproduce the problem, and look for blocked entries from that app.
2. Allow the domain from the entry.
3. If it's an ad list, consider a smaller list.

**An app ignores Moat.** Check it isn't marked **Skip** on the Apps tab. Apps with their own VPN-detection may refuse to work while any VPN is on.

**Tailnet devices don't open by name.** Open the Tailscale tab once while signed in, so Moat learns your tailnet's domain. Names don't work with DNS **Off**. Addresses like `100.x.y.z` work in every mode while Tailscale is on.

**Nothing loads with Exit node.** That's the fail-closed behaviour: the exit node is offline, Tailscale is signed out, or no exit node is picked. Check the Tailscale tab.

**Nothing loads with WireGuard.** The endpoint may be unreachable or the keys wrong. Connections show "dial failed" in Activity.

**Battery.** All traffic passes through Moat, so it uses some CPU. The activity log adds a little more; leave it off when you don't need it.

## Known limits

- Proxies carry TCP only. UDP from proxied apps goes direct.
- WireGuard uses one peer per profile.
- No ICMP: `ping` doesn't work while Moat is on, although name lookups still do.
- Fragmented IP packets and IPv6 extension headers are dropped.
- Ad lists don't support exception (`@@`) rules or most modifiers.
- Domain rules don't affect apps that connect by IP.
- Not yet tested against real servers: WireGuard, proxies, Tailscale, anti-censorship.

## Privacy

- Moat has no servers, accounts, analytics or crash reporting.
- Your DNS provider sees your lookups. The block-list hosts see list downloads. Tailscale's control server sees your device if you use Tailscale.
- The activity log never leaves memory.
- Moat's data is excluded from Android backups, because it contains WireGuard private keys and Tailscale state. A backup file you save with **Backup** contains both too: keep it somewhere private, and delete it when you no longer need it.
