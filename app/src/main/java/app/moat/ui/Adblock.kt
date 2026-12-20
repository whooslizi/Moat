package app.moat.ui

import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.ListItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import app.moat.Lists
import app.moat.Prefs
import java.text.DateFormat
import java.util.Date

@Composable
fun AdblockPage() {
    val ctx = LocalContext.current
    prefSet("adlist_urls") // recompose on change
    val urls = Lists.enabled(ctx)
    val updated = Prefs.get(ctx).getLong("lists_updated", 0).also { Prefs.version.intValue }
    var msg by remember { mutableStateOf<String?>(null) }
    var draft by remember { mutableStateOf("") }

    fun setUrl(url: String, on: Boolean) {
        val s = urls.toMutableSet()
        if (on) s.add(url) else s.remove(url)
        Prefs.update(ctx) { putStringSet("adlist_urls", s) }
    }

    Page {
        PrefSwitch("adblock", "Ad blocking", sub = "Blocked names get NXDOMAIN")
        Hint(if (updated == 0L) "Lists not downloaded yet" else "Updated ${DateFormat.getDateTimeInstance().format(Date(updated))}. Refreshed daily while on.")
        msg?.let { Hint(it) }
        ButtonRow {
            Button({ msg = "Updating…"; Lists.update(ctx) { e -> msg = e ?: "Updated" } }) { Text("Update now") }
        }
        Header("Lists")
        Lists.BUILT_IN.forEach { (name, url) ->
            ListItem(headlineContent = { Text(name) }, supportingContent = { Text(url) },
                leadingContent = { Checkbox(url in urls, { setUrl(url, it) }) })
        }
        urls.filter { u -> Lists.BUILT_IN.none { it.second == u } }.sorted().forEach { url ->
            ListItem(headlineContent = { Text(url) }, leadingContent = { Checkbox(true, { setUrl(url, false) }) })
        }
        Field("Add list URL (hosts, domains or ||x^)", draft) { draft = it.trim() }
        ButtonRow {
            Button({ setUrl(draft, true); draft = "" }, enabled = draft.startsWith("https://")) { Text("Add") }
        }
    }
}
