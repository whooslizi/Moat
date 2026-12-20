package app.moat.ui

import androidx.compose.material3.Button
import androidx.compose.material3.ListItem
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import app.moat.Prefs

@Composable
fun RulesPage() = Page {
    Hint("Domain rules match subdomains too and act when apps look names up. Allow wins over block and ad lists.")
    RuleList("allow_domains", "Allowed domains", "example.com")
    RuleList("block_domains", "Blocked domains", "example.com")
    RuleList("block_ips", "Blocked IPs", "203.0.113.0/24")
}

@Composable
private fun RuleList(key: String, title: String, example: String) {
    val ctx = LocalContext.current
    val items = prefSet(key).sorted()
    var draft by remember { mutableStateOf("") }
    Header(title)
    items.forEach { v ->
        ListItem(headlineContent = { Text(v) }, trailingContent = { TextButton({ Prefs.toggle(ctx, key, v, false) }) { Text("Remove") } })
    }
    Field("Add, e.g. $example", draft) { draft = it.trim().lowercase() }
    ButtonRow {
        Button({ Prefs.toggle(ctx, key, draft, true); draft = "" }, enabled = draft.isNotEmpty()) { Text("Add") }
    }
}
