package app.moat.ui

import android.content.Context
import android.content.pm.ApplicationInfo
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Checkbox
import androidx.compose.material3.FilterChip
import androidx.compose.material3.ListItem
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import app.moat.Prefs
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

data class App(val pkg: String, val label: String, val system: Boolean)

fun loadApps(ctx: Context): List<App> {
    val pm = ctx.packageManager
    return pm.getInstalledApplications(0).filter { it.packageName != ctx.packageName }.map {
        App(it.packageName, pm.getApplicationLabel(it).toString(), it.flags and ApplicationInfo.FLAG_SYSTEM != 0)
    }.sortedBy { it.label.lowercase() }
}

/** Searchable app list. `trailing` draws the per-app controls. */
@Composable
fun AppList(trailing: @Composable (App) -> Unit) {
    val ctx = LocalContext.current
    val apps by produceState(emptyList<App>()) { value = withContext(Dispatchers.IO) { loadApps(ctx) } }
    var q by remember { mutableStateOf("") }
    var system by remember { mutableStateOf(false) }
    Field("Search", q) { q = it }
    ButtonRow { FilterChip(system, { system = !system }, { Text("System apps") }) }
    LazyColumn {
        items(apps.filter { (system || !it.system) && (q.isEmpty() || it.label.contains(q, true) || it.pkg.contains(q, true)) }, key = { it.pkg }) { a ->
            ListItem(headlineContent = { Text(a.label) }, supportingContent = { Text(a.pkg) }, trailingContent = { trailing(a) })
        }
    }
}

@Composable
fun AppsTab() {
    val ctx = LocalContext.current
    val blocked = prefSet("blocked_pkgs")
    val bypass = prefSet("bypass_pkgs")
    androidx.compose.foundation.layout.Column {
        Hint("Switch off to block an app. “Skip” sends it around the VPN (restarts the VPN).")
        AppList { a ->
            Row {
                FilterChip(a.pkg in bypass, { Prefs.toggle(ctx, "bypass_pkgs", a.pkg, a.pkg !in bypass) }, { Text("Skip") })
                Switch(a.pkg !in blocked, { Prefs.toggle(ctx, "blocked_pkgs", a.pkg, !it) })
            }
        }
    }
}

/** Checkbox list for choosing which apps take the route. */
@Composable
fun RouteApps() {
    val ctx = LocalContext.current
    val sel = prefSet("route_pkgs")
    AppList { a -> Checkbox(a.pkg in sel, { Prefs.toggle(ctx, "route_pkgs", a.pkg, it) }) }
}
