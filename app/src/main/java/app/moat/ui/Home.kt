package app.moat.ui

import android.provider.Settings
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.moat.MoatVpnService
import app.moat.PRESETS
import app.moat.Prefs
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.TextButton
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

@Composable
fun HomeTab(powerOn: () -> Unit, open: (String) -> Unit, saveBackup: () -> Unit, restoreBackup: () -> Unit) {
    val ctx = LocalContext.current
    val on by MoatVpnService.running.collectAsState()
    val err by MoatVpnService.error.collectAsState()
    val stats = polled(1000, null) { if (on) withContext(Dispatchers.IO) { uniffi.moat_core.stats() } else null }
    val privateDns = polled(5000, false) { Settings.Global.getString(ctx.contentResolver, "private_dns_mode") == "hostname" }

    Page {
        Box(Modifier.fillMaxWidth().padding(top = 32.dp, bottom = 16.dp), contentAlignment = Alignment.Center) {
            Button(
                onClick = { if (on) MoatVpnService.stop(ctx) else powerOn() },
                shape = CircleShape,
                modifier = Modifier.size(160.dp),
                colors = if (on) ButtonDefaults.buttonColors() else ButtonDefaults.filledTonalButtonColors(),
            ) {
                // Square box with a tick (on) or an X (off). Drawn, not a glyph, so it looks the same on every font.
                val c = androidx.compose.material3.LocalContentColor.current
                Box(
                    Modifier.size(72.dp).border(5.dp, c, RoundedCornerShape(10.dp))
                        .semantics { contentDescription = if (on) "Turn off" else "Turn on" },
                    contentAlignment = Alignment.Center,
                ) { Text(if (on) "✓" else "✕", fontSize = 44.sp, fontWeight = FontWeight.Bold, color = c) }
            }
        }
        Text(if (on) "On" else "Off", style = MaterialTheme.typography.headlineSmall,
            modifier = Modifier.fillMaxWidth().padding(bottom = 8.dp), textAlign = androidx.compose.ui.text.style.TextAlign.Center)
        err?.let { Warn("Error: $it") }
        if (privateDns) Warn("Private DNS is set to a hostname. Android sends DNS there, around Moat. Set it to Automatic or Off.")

        Prefs.version.intValue
        val dns = when (Prefs.dnsMode(ctx)) {
            "off" -> "off (network DNS)"
            else -> prefString("dns_preset", "Cloudflare").let { p -> if (PRESETS.any { it.name == p }) p else prefString("dns_host", "Custom") } +
                " over " + prefString("dns_proto", "doh").uppercase() + if (Prefs.dnsMode(ctx) == "tailscale") ", Tailscale first" else ""
        }
        val route = prefString("route_mode", "direct").replace('_', ' ')
        Header("Summary")
        Hint("DNS: $dns · Route: $route")
        stats?.let {
            Hint("Queries ${it.dnsQueries} · blocked ${it.dnsBlocked}")
            Hint("Connections ${it.flows} · blocked ${it.flowsBlocked}")
        }
        LinkRow("Activity", if (prefBool("log", false)) "Recording" else "Off") { open("Activity") }
        LinkRow("Route", route) { open("Route") }

        Header("Backup")
        Hint("Saves every setting and the Tailscale sign-in to one file. Restoring it signs back in without the browser.")
        var confirmRestore by remember { mutableStateOf(false) }
        if (confirmRestore) AlertDialog(
            onDismissRequest = { confirmRestore = false },
            title = { Text("Restore backup?") },
            text = { Text("This replaces every setting and the Tailscale sign-in on this device.") },
            confirmButton = { TextButton({ confirmRestore = false; restoreBackup() }) { Text("Restore") } },
            dismissButton = { TextButton({ confirmRestore = false }) { Text("Cancel") } },
        )
        ButtonRow {
            Button(saveBackup) { Text("Save") }
            OutlinedButton({ confirmRestore = true }) { Text("Restore") }
        }
    }
}

@Composable
fun Warn(text: String) = Card(
    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer),
    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
) {
    Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(text, color = MaterialTheme.colorScheme.onErrorContainer, style = MaterialTheme.typography.bodyMedium)
    }
}
