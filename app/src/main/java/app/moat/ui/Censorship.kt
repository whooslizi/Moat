package app.moat.ui

import androidx.compose.runtime.Composable

@Composable
fun CensorshipPage() = Page {
    Hint("For networks that filter by hostname. Leave off unless sites are blocked.")
    PrefSwitch("sni_split", "Split ClientHello", sub = "Sends the TLS hello in two TCP segments, cut inside the hostname")
    PrefSwitch("tls_frag", "Fragment TLS records", sub = "Splits the hello into two TLS records at the same point")
    PrefSwitch("host_mangle", "Mangle HTTP Host", sub = "Rewrites “Host: ” as “hoSt:” on port 80")
    PrefSwitch("block_quic", "Block QUIC", sub = "Drops UDP 443 so apps fall back to TCP")
}
