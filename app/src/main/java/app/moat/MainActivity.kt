package app.moat

import android.Manifest
import android.net.VpnService
import android.os.Bundle
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import app.moat.ui.ActivityPage
import app.moat.ui.AdblockPage
import app.moat.ui.AppsTab
import app.moat.ui.CensorshipPage
import app.moat.ui.DnsTab
import app.moat.ui.HomeTab
import app.moat.ui.RoutePage
import app.moat.ui.RulesPage
import app.moat.ui.TailscaleTab
import app.moat.ui.TabIcon
import app.moat.ui.WireGuardTab
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class MainActivity : ComponentActivity() {
    private val consent = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        if (VpnService.prepare(this) == null) MoatVpnService.start(this)
    }
    private val notifPerm = registerForActivityResult(ActivityResultContracts.RequestPermission()) {}
    private val saveBackup = registerForActivityResult(ActivityResultContracts.CreateDocument("application/zip")) { uri ->
        if (uri != null) runBackup("Backup saved") { Backup.export(this, uri) }
    }
    private val restoreBackup = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) runBackup("Backup restored") { Backup.import(this, uri) }
    }
    private val backupScope = CoroutineScope(Dispatchers.Main.immediate)

    /** Run [work] off the main thread, then toast its outcome ([ok] when it returns null). */
    private fun runBackup(ok: String, work: () -> String?) {
        backupScope.launch {
            val err = withContext(Dispatchers.IO) { work() }
            Toast.makeText(this@MainActivity, err ?: ok, Toast.LENGTH_SHORT).show()
        }
    }

    /** Start the VPN, asking for consent first if needed. */
    fun powerOn() {
        val i = VpnService.prepare(this)
        if (i != null) consent.launch(i) else MoatVpnService.start(this)
    }

    @OptIn(ExperimentalMaterial3Api::class)
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        notifPerm.launch(Manifest.permission.POST_NOTIFICATIONS)
        val tabs = listOf("Home", "DNS", "Apps", "WireGuard", "Tailscale")
        setContent {
            val colors = if (isSystemInDarkTheme()) dynamicDarkColorScheme(this) else dynamicLightColorScheme(this)
            MaterialTheme(colorScheme = colors) {
                var tab by rememberSaveable { mutableStateOf(0) }
                var sub by rememberSaveable { mutableStateOf<String?>(null) }
                BackHandler(sub != null) { sub = null }
                Scaffold(
                    topBar = {
                        TopAppBar(
                            title = { Text(sub ?: tabs[tab]) },
                            navigationIcon = { if (sub != null) TextButton({ sub = null }) { Text("‹ Back") } },
                        )
                    },
                    bottomBar = {
                        if (sub == null) NavigationBar {
                            tabs.forEachIndexed { i, t ->
                                NavigationBarItem(selected = tab == i, onClick = { tab = i }, icon = { TabIcon(t) }, label = { Text(t) })
                            }
                        }
                    },
                ) { pad ->
                    val m = Modifier.padding(pad)
                    val open: (String) -> Unit = { sub = it }
                    androidx.compose.foundation.layout.Box(m) {
                        when (sub) {
                            "Activity" -> ActivityPage()
                            "Custom rules" -> RulesPage()
                            "Ad blocking" -> AdblockPage()
                            "Anti-censorship" -> CensorshipPage()
                            "Route" -> RoutePage()
                            else -> when (tab) {
                                0 -> HomeTab(::powerOn, open,
                                    { saveBackup.launch("moat-backup.zip") },
                                    { restoreBackup.launch(arrayOf("application/zip", "application/octet-stream")) })
                                1 -> DnsTab(open)
                                2 -> AppsTab()
                                3 -> WireGuardTab(open)
                                else -> TailscaleTab()
                            }
                        }
                    }
                }
            }
        }
    }
}
