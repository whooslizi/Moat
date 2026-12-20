package app.moat.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import app.moat.Prefs
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import uniffi.moat_core.Event
import java.text.DateFormat
import java.util.Date

private const val KEEP = 2000

@Composable
fun ActivityPage() {
    val ctx = LocalContext.current
    val on = prefBool("log", false)
    val list = remember { mutableStateListOf<Event>() }
    val names = remember { HashMap<Int, String>() }
    var picked by remember { mutableStateOf<Event?>(null) }

    LaunchedEffect(on) {
        var seq = 0UL
        list.clear()
        while (on) {
            val new = withContext(Dispatchers.IO) { uniffi.moat_core.events(seq) }
            if (new.isNotEmpty()) {
                seq = new.last().seq
                list.addAll(0, new.reversed())
                if (list.size > KEEP) list.removeRange(KEEP, list.size)
            }
            delay(1000)
        }
    }

    Column {
        PrefSwitch("log", "Record activity", sub = "Kept in memory only, last $KEEP")
        LazyColumn {
            items(list, key = { it.seq.toLong() }) { e ->
                val app = names.getOrPut(e.uid) { appName(ctx, e.uid) }
                val target = e.domain.ifEmpty { e.ip }
                ListItem(
                    headlineContent = { Text(target) },
                    overlineContent = { Text("$app · ${e.proto.uppercase()} · ${DateFormat.getTimeInstance().format(Date(e.timeMs.toLong()))}") },
                    supportingContent = {
                        Text(
                            (if (e.blocked) "Blocked" else "Allowed") + (if (e.reason.isNotEmpty()) " · ${e.reason}" else "") +
                                (if (e.ip.isNotEmpty() && e.domain.isNotEmpty()) " · ${e.ip}" else "") + (if (e.port.toInt() != 53) ":${e.port}" else ""),
                            color = if (e.blocked) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    },
                    modifier = Modifier.clickable { picked = e },
                )
            }
        }
    }

    picked?.let { e ->
        val done = { picked = null }
        AlertDialog(
            onDismissRequest = done,
            title = { Text(e.domain.ifEmpty { e.ip }) },
            text = {
                Column {
                    if (e.domain.isNotEmpty()) {
                        TextButton({ addRule(ctx, "allow_domains", e.domain); done() }) { Text("Always allow ${e.domain}") }
                        TextButton({ addRule(ctx, "block_domains", e.domain); done() }) { Text("Always block ${e.domain}") }
                    }
                    if (e.ip.isNotEmpty()) TextButton({ addRule(ctx, "block_ips", e.ip); done() }) { Text("Block IP ${e.ip}") }
                }
            },
            confirmButton = { TextButton(done) { Text("Close") } },
        )
    }
}

private fun addRule(ctx: android.content.Context, key: String, v: String) {
    Prefs.toggle(ctx, key, v, true)
    // A domain can't be both allowed and blocked.
    if (key == "allow_domains") Prefs.toggle(ctx, "block_domains", v, false)
    if (key == "block_domains") Prefs.toggle(ctx, "allow_domains", v, false)
}
