package app.moat.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.height
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import app.moat.Prefs

@Composable
fun RoutePage() {
    val ctx = LocalContext.current
    val mode = prefString("route_mode", "direct")
    val all = prefBool("route_all", true)
    var picking by remember { mutableStateOf(false) }

    Page {
        Hint("Tailnet addresses always go to Tailscale first.")
        for ((id, label, sub) in listOf(
            Triple("direct", "Direct", null),
            Triple("proxy", "Proxy", "SOCKS5 or HTTP CONNECT. TCP only; UDP goes direct."),
            Triple("wireguard", "WireGuard", "Active profile from the WireGuard tab"),
            Triple("exit_node", "Exit node", "Tailscale exit node. Blocks traffic if it's offline."),
        )) RadioRow(label, mode == id, sub) { Prefs.update(ctx) { putString("route_mode", id) } }

        if (mode == "proxy") {
            val p = Prefs.get(ctx)
            var kind by remember { mutableStateOf(p.getString("proxy_kind", "socks5")!!) }
            var host by remember { mutableStateOf(p.getString("proxy_host", "")!!) }
            var port by remember { mutableStateOf(p.getString("proxy_port", "")!!) }
            var user by remember { mutableStateOf(p.getString("proxy_user", "")!!) }
            var pass by remember { mutableStateOf(p.getString("proxy_pass", "")!!) }
            Header("Proxy")
            ButtonRow {
                FilterChip(kind == "socks5", { kind = "socks5" }, { Text("SOCKS5") })
                FilterChip(kind == "http", { kind = "http" }, { Text("HTTP") })
            }
            Field("Host", host) { host = it.trim() }
            Field("Port", port, number = true) { port = it.filter(Char::isDigit) }
            Field("Username (optional)", user) { user = it }
            Field("Password (optional)", pass, secret = true) { pass = it }
            ButtonRow {
                Button({
                    Prefs.update(ctx) {
                        putString("proxy_kind", kind); putString("proxy_host", host); putString("proxy_port", port)
                        putString("proxy_user", user); putString("proxy_pass", pass)
                    }
                }, enabled = host.isNotEmpty() && port.isNotEmpty()) { Text("Save") }
            }
        }

        if (mode != "direct") {
            Header("Apps")
            PrefSwitch("route_all", "All apps", def = true)
            if (!all) LinkRow("Choose apps", "${prefSet("route_pkgs").size} selected") { picking = true }
        }
    }

    if (picking) AlertDialog(
        onDismissRequest = { picking = false },
        title = { Text("Apps using this route") },
        text = { Column(Modifier.height(480.dp)) { RouteApps() } },
        confirmButton = { TextButton({ picking = false }) { Text("Done") } },
    )
}
