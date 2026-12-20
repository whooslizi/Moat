package app.moat.ui

import android.content.Context
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.unit.dp
import app.moat.Prefs
import kotlinx.coroutines.delay

/** Read a pref and recompose when any pref changes. */
@Composable
fun prefBool(key: String, def: Boolean): Boolean {
    Prefs.version.intValue
    return Prefs.get(LocalContext.current).getBoolean(key, def)
}

@Composable
fun prefString(key: String, def: String): String {
    Prefs.version.intValue
    return Prefs.get(LocalContext.current).getString(key, def)!!
}

@Composable
fun prefSet(key: String): Set<String> {
    Prefs.version.intValue
    return Prefs.set(LocalContext.current, key)
}

@Composable
fun Page(content: @Composable ColumnScope.() -> Unit) =
    Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(bottom = 16.dp), content = content)

@Composable
fun Header(text: String) = Text(text, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary,
    modifier = Modifier.padding(start = 16.dp, top = 16.dp, bottom = 4.dp))

@Composable
fun Hint(text: String) = Text(text, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
    modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp))

@Composable
fun SwitchRow(label: String, checked: Boolean, sub: String? = null, onChange: (Boolean) -> Unit) = ListItem(
    headlineContent = { Text(label) },
    supportingContent = sub?.let { { Text(it) } },
    trailingContent = { Switch(checked, onChange) },
    modifier = Modifier.clickable { onChange(!checked) },
)

@Composable
fun PrefSwitch(key: String, label: String, def: Boolean = false, sub: String? = null) {
    val ctx = LocalContext.current
    SwitchRow(label, prefBool(key, def), sub) { v -> Prefs.update(ctx) { putBoolean(key, v) } }
}

@Composable
fun RadioRow(label: String, selected: Boolean, sub: String? = null, enabled: Boolean = true, onClick: () -> Unit) = ListItem(
    headlineContent = { Text(label) },
    supportingContent = sub?.let { { Text(it) } },
    leadingContent = { RadioButton(selected, onClick, enabled = enabled) },
    modifier = if (enabled) Modifier.clickable(onClick = onClick) else Modifier,
)

@Composable
fun LinkRow(label: String, sub: String? = null, onClick: () -> Unit) = ListItem(
    headlineContent = { Text(label) },
    supportingContent = sub?.let { { Text(it) } },
    trailingContent = { Text("›", style = MaterialTheme.typography.titleLarge) },
    modifier = Modifier.clickable(onClick = onClick),
)

@Composable
fun Field(label: String, value: String, secret: Boolean = false, number: Boolean = false, onChange: (String) -> Unit) = OutlinedTextField(
    value, onChange, label = { Text(label) }, singleLine = true,
    visualTransformation = if (secret) PasswordVisualTransformation() else androidx.compose.ui.text.input.VisualTransformation.None,
    keyboardOptions = KeyboardOptions(keyboardType = if (number) KeyboardType.Number else KeyboardType.Uri),
    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
)

@Composable
fun ButtonRow(content: @Composable () -> Unit) =
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) { content() }

/** Re-run `block` every `ms` while on screen. */
@Composable
fun <T> polled(ms: Long, initial: T, block: suspend () -> T): T {
    var v by remember { mutableStateOf(initial) }
    LaunchedEffect(Unit) {
        while (true) {
            v = block()
            delay(ms)
        }
    }
    return v
}

/** App label for a UID, for logs and lists. */
fun appName(ctx: Context, uid: Int): String {
    if (uid < 0) return "Unknown"
    val pm = ctx.packageManager
    val pkg = pm.getPackagesForUid(uid)?.firstOrNull() ?: return pm.getNameForUid(uid) ?: "UID $uid"
    return try {
        pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString()
    } catch (_: Exception) {
        pkg
    }
}
