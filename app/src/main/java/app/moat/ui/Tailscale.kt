package app.moat.ui

import android.content.Intent
import android.net.Uri
import androidx.compose.material3.Button
import androidx.compose.material3.ListItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import app.moat.Prefs
import app.moat.Ts
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

@Composable
fun TailscaleTab() {
    val ctx = LocalContext.current
    val enabled = prefBool("ts_enabled", false)
    val st = polled(2000, JSONObject()) { withContext(Dispatchers.IO) { Ts.status(ctx) } }
    val peers = polled(5000, JSONArray()) { withContext(Dispatchers.IO) { Ts.peers() } }
    val state = st.optString("state", "Stopped")
    val authUrl = st.optString("auth_url", "")
    val exitId = prefString("ts_exit_node", "")

    Page {
        SwitchRow("Tailscale", enabled, sub = state) { v ->
            Prefs.update(ctx) { putBoolean("ts_enabled", v) }
            if (v) Ts.start(ctx)
        }
        if (enabled) {
            st.optJSONObject("self")?.let { s ->
                Hint("${s.optString("name")} · ${s.optJSONArray("ips")?.let { a -> (0 until a.length()).joinToString { a.getString(it) } } ?: ""}")
            }
            st.optString("tailnet").takeIf { it.isNotEmpty() }?.let { Hint("Tailnet: $it") }
            ButtonRow {
                if (authUrl.isNotEmpty()) Button({ ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(authUrl))) }) { Text("Sign in") }
                else if (state == "NeedsLogin" || state == "Stopped") Button({ Ts.start(ctx) }) { Text("Sign in") }
                if (state == "Running") OutlinedButton({ Ts.exec.execute { uniffi.moat_core.tsLogout() } }) { Text("Sign out") }
            }
            prefString("dns_mode", "")
            SwitchRow("Tailscale DNS first", Prefs.dnsMode(ctx) == "tailscale",
                sub = "MagicDNS names, then your DNS provider. Also set on the DNS tab.") { v -> setMode(ctx, if (v) "tailscale" else "moat") }

            Header("Exit node")
            Hint("Used when Route is set to Exit node. If it goes offline, routed apps lose access: no fallback.")
            RadioRow("None", exitId.isEmpty()) { setExit(ctx, "") }
            for (i in 0 until peers.length()) {
                val p = peers.getJSONObject(i)
                if (!p.optBoolean("exit_option")) continue
                RadioRow(p.optString("name"), exitId == p.optString("id"), sub = if (p.optBoolean("online")) "Online" else "Offline") {
                    setExit(ctx, p.optString("id"))
                }
            }

            Header("Devices")
            for (i in 0 until peers.length()) {
                val p = peers.getJSONObject(i)
                val ips = p.optJSONArray("ips")?.let { a -> (0 until a.length()).joinToString { a.getString(it) } } ?: ""
                ListItem(headlineContent = { Text(p.optString("name")) },
                    supportingContent = { Text("${p.optString("os")} · $ips") },
                    trailingContent = { Text(if (p.optBoolean("online")) "Online" else "Offline") })
            }

            Header("Advanced")
            var url by remember { mutableStateOf(Prefs.get(ctx).getString("ts_control_url", "")!!) }
            var key by remember { mutableStateOf(Prefs.get(ctx).getString("ts_auth_key", "")!!) }
            Field("Control URL (blank = Tailscale)", url) { url = it.trim() }
            Field("Auth key (optional)", key, secret = true) { key = it.trim() }
            Hint("Takes effect on next sign-in.")
            ButtonRow { Button({ Prefs.update(ctx) { putString("ts_control_url", url); putString("ts_auth_key", key) } }) { Text("Save") } }
        }
    }
}

private fun setExit(ctx: android.content.Context, id: String) {
    Prefs.update(ctx) { putString("ts_exit_node", id) }
    Ts.exec.execute {
        try {
            uniffi.moat_core.tsSetExitNode(id)
        } catch (_: Exception) {
        }
    }
}
