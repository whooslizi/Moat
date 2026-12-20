package app.moat.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp
import app.moat.Prefs

@Composable
fun WireGuardTab(open: (String) -> Unit) {
    val ctx = LocalContext.current
    prefString("wg_profiles", "{}") // recompose on change
    val profiles = Prefs.wgProfiles(ctx)
    val active = prefString("wg_active", "")
    var editing by remember { mutableStateOf<Pair<String, String>?>(null) }

    Page {
        if (prefString("route_mode", "direct") != "wireguard") {
            Hint("Route isn't set to WireGuard, so the active profile is unused.")
            LinkRow("Route") { open("Route") }
        }
        Header("Profiles")
        if (profiles.length() == 0) Hint("No profiles. Add one from a wg-quick config.")
        profiles.keys().asSequence().sorted().forEach { name ->
            RadioRow(name, name == active) { Prefs.update(ctx) { putString("wg_active", name) } }
            ButtonRow {
                TextButton({ editing = name to profiles.getString(name) }) { Text("Edit") }
                TextButton({
                    profiles.remove(name)
                    Prefs.update(ctx) {
                        putString("wg_profiles", profiles.toString())
                        if (name == active) putString("wg_active", "")
                    }
                }) { Text("Delete") }
            }
        }
        ButtonRow { Button({ editing = "" to "" }) { Text("Add profile") } }
    }

    editing?.let { (oldName, oldText) ->
        var name by remember(oldName) { mutableStateOf(oldName) }
        var text by remember(oldName) { mutableStateOf(oldText) }
        val err = remember(text) { if (text.isBlank()) null else uniffi.moat_core.validateWg(text) }
        AlertDialog(
            onDismissRequest = { editing = null },
            title = { Text(if (oldName.isEmpty()) "Add profile" else "Edit profile") },
            text = {
                Column {
                    OutlinedTextField(name, { name = it }, label = { Text("Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                    OutlinedTextField(text, { text = it }, label = { Text("wg-quick config") },
                        textStyle = TextStyle(fontFamily = FontFamily.Monospace),
                        modifier = Modifier.fillMaxWidth().heightIn(min = 200.dp))
                    err?.let { Text(it, color = androidx.compose.material3.MaterialTheme.colorScheme.error) }
                }
            },
            confirmButton = {
                TextButton({
                    val p = Prefs.wgProfiles(ctx)
                    if (oldName.isNotEmpty() && oldName != name) p.remove(oldName)
                    p.put(name.trim(), text)
                    Prefs.update(ctx) {
                        putString("wg_profiles", p.toString())
                        if (active == oldName || active.isEmpty()) putString("wg_active", name.trim())
                    }
                    editing = null
                }, enabled = name.isNotBlank() && text.isNotBlank() && err == null) { Text("Save") }
            },
            dismissButton = { TextButton({ editing = null }) { Text("Cancel") } },
        )
    }
}
