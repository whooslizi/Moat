package app.moat.ui

import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import app.moat.PRESETS
import app.moat.Prefs

@Composable
fun DnsTab(open: (String) -> Unit) {
    val ctx = LocalContext.current
    val preset = prefString("dns_preset", "Cloudflare")
    val proto = prefString("dns_proto", "doh")
    val p = PRESETS.find { it.name == preset }
    prefString("dns_mode", "")
    val mode = Prefs.dnsMode(ctx)
    val tsOn = prefBool("ts_enabled", false)
    Page {
        Header("DNS")
        RadioRow("Moat", mode == "moat", "Encrypted to your provider, with filtering") { setMode(ctx, "moat") }
        RadioRow("Tailscale first", mode == "tailscale",
            if (tsOn) "MagicDNS and tailnet DNS, then your provider. Filtering still applies." else "Turn on Tailscale first",
            enabled = tsOn) { setMode(ctx, "tailscale") }
        RadioRow("Off", mode == "off", "Apps use the network's DNS. No filtering or ad blocking. Traffic is still routed, and tailnet devices stay reachable by IP.") {
            setMode(ctx, "off")
        }
        if (mode == "off") {
            // IP rules and anti-censorship don't depend on DNS.
            LinkRow("Custom rules", "Blocked IPs still apply") { open("Custom rules") }
            LinkRow("Anti-censorship") { open("Anti-censorship") }
            return@Page
        }

        Header("Provider")
        PRESETS.forEach { r -> RadioRow(r.name, preset == r.name) { Prefs.update(ctx) { putString("dns_preset", r.name) } } }
        RadioRow("Custom", p == null) { Prefs.update(ctx) { putString("dns_preset", "custom") } }

        Header("Protocol")
        ButtonRow {
            for ((id, label) in listOf("doh" to "DoH", "dot" to "DoT", "doq" to "DoQ")) {
                val offered = p == null || when (id) { "dot" -> p.dot; "doq" -> p.doq; else -> p.doh } != null
                FilterChip(proto == id, { Prefs.update(ctx) { putString("dns_proto", id) } }, { Text(label) }, enabled = offered)
            }
        }
        if (p != null && p.doq == null && proto == "doq") Hint("${p.name} has no DoQ. Using DoH.")

        if (p == null) {
            var host by remember { mutableStateOf(Prefs.get(ctx).getString("dns_host", "")!!) }
            var path by remember { mutableStateOf(Prefs.get(ctx).getString("dns_path", "/dns-query")!!) }
            var port by remember { mutableStateOf(Prefs.get(ctx).getString("dns_port", "")!!) }
            var ips by remember { mutableStateOf(Prefs.get(ctx).getString("dns_ips", "")!!) }
            Field("Hostname", host) { host = it.trim() }
            if (proto == "doh") Field("Path", path) { path = it.trim() }
            Field("Port (blank = default)", port, number = true) { port = it.filter(Char::isDigit) }
            Field("Bootstrap IPs, comma-separated (optional)", ips) { ips = it }
            ButtonRow {
                Button({
                    Prefs.update(ctx) { putString("dns_host", host); putString("dns_path", path); putString("dns_port", port); putString("dns_ips", ips) }
                }, enabled = host.isNotEmpty()) { Text("Save") }
            }
        }

        Header("Filtering")
        PrefSwitch("block_bypass", "Block DNS bypass", def = true, sub = "Port 853, DoH to public resolvers, and DoH hostnames")
        LinkRow("Ad blocking", if (prefBool("adblock", false)) "On" else "Off") { open("Ad blocking") }
        LinkRow("Custom rules") { open("Custom rules") }
        LinkRow("Anti-censorship") { open("Anti-censorship") }
    }
}

/** Changing to or from "off" swaps the tun's DNS servers, so the VPN restarts. */
fun setMode(ctx: android.content.Context, mode: String) = Prefs.update(ctx) { putString("dns_mode", mode) }
