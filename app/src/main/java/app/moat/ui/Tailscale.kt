package app.moat.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ListItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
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
                sub = "Every name asks Tailscale, then your DNS provider. Tailnet names always go to Tailscale. Also set on the DNS tab.") { v -> setMode(ctx, if (v) "tailscale" else "moat") }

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
            var open by remember { mutableStateOf<JSONObject?>(null) }
            open?.let { DeviceDialog(it) { open = null } }
            for (i in 0 until peers.length()) {
                val p = peers.getJSONObject(i)
                val ips = p.optJSONArray("ips")?.let { a -> (0 until a.length()).joinToString { a.getString(it) } } ?: ""
                ListItem(modifier = Modifier.clickable { open = p },
                    headlineContent = { Text(p.optString("name")) },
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

private fun list(p: JSONObject, key: String) =
    p.optJSONArray(key)?.let { a -> (0 until a.length()).joinToString("\n") { a.getString(it) } } ?: ""

/** Every field of one device; tap a row to copy it. */
@Composable
private fun DeviceDialog(p: JSONObject, onClose: () -> Unit) {
    val ctx = LocalContext.current
    val rows = listOf(
        "Hostname" to p.optString("name"),
        "DNS name" to p.optString("dns").trimEnd('.'),
        "IPs" to list(p, "ips"),
        "ID" to p.optString("id"),
        "OS" to p.optString("os"),
        "Status" to if (p.optBoolean("online")) "Online" else "Offline",
        "Connection" to p.optString("conn"),
        "Last seen" to p.optString("last_seen"),
        "Tags" to list(p, "tags"),
        "Routes" to list(p, "routes"),
        "Exit node" to if (p.optBoolean("exit_active")) "In use" else if (p.optBoolean("exit_option")) "Available" else "",
        "Public key" to p.optString("public_key"),
    ).filter { it.second.isNotEmpty() }
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text(p.optString("name")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                Hint("Tap a row to copy it.")
                for ((k, v) in rows) {
                    ListItem(modifier = Modifier.clickable { copy(ctx, k, v) },
                        headlineContent = { Text(v) }, overlineContent = { Text(k) })
                }
            }
        },
        confirmButton = { TextButton(onClose) { Text("Close") } },
        dismissButton = { TextButton({ copy(ctx, "Device", rows.joinToString("\n") { "${it.first}: ${it.second}" }) }) { Text("Copy all") } },
    )
}

private fun copy(ctx: Context, label: String, text: String) {
    ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(label, text))
    // Android 13+ shows its own copy confirmation.
    if (android.os.Build.VERSION.SDK_INT < 33) android.widget.Toast.makeText(ctx, "Copied", android.widget.Toast.LENGTH_SHORT).show()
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
