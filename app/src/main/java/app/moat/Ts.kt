package app.moat

import android.content.Context
import android.os.Build
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.NetworkInterface
import java.util.concurrent.Executors

/** Tailscale glue: everything goes through the core's ts_* functions into tsshim (Go). Calls block, so run them on [exec]. */
object Ts {
    val exec = Executors.newSingleThreadExecutor()

    /** Android blocks Go's net.Interfaces; Java's NetworkInterface still works, so hand tsnet the list. */
    fun pushInterfaces() {
        val a = JSONArray()
        try {
            for (i in NetworkInterface.getNetworkInterfaces()?.toList().orEmpty()) {
                val addrs = JSONArray()
                i.interfaceAddresses.forEach { addrs.put("${it.address.hostAddress!!.substringBefore('%')}/${it.networkPrefixLength}") }
                a.put(JSONObject().put("name", i.name).put("index", i.index).put("mtu", i.mtu)
                    .put("up", i.isUp).put("loopback", i.isLoopback).put("addrs", addrs))
            }
        } catch (_: Exception) {
        }
        uniffi.moat_core.tsSetInterfaces(a.toString())
    }

    /** Start tsnet if enabled. Idempotent; the browser sign-in URL shows up in status. */
    fun start(ctx: Context) {
        val p = Prefs.get(ctx)
        if (!p.getBoolean("ts_enabled", false)) return
        val dir = File(ctx.filesDir, "tailscale").apply { mkdirs() }
        exec.execute {
            try {
                pushInterfaces()
                uniffi.moat_core.tsLogin(dir.path, p.getString("ts_control_url", "")!!, p.getString("ts_auth_key", "")!!,
                    "moat-" + Build.MODEL.lowercase().replace(Regex("[^a-z0-9-]"), "-"))
                val exit = p.getString("ts_exit_node", "")!!
                if (exit.isNotEmpty()) uniffi.moat_core.tsSetExitNode(exit)
            } catch (e: Exception) {
                android.util.Log.w("moat", "tailscale start: $e")
            }
        }
    }

    /** Status JSON. Also remembers the MagicDNS suffix, which the VPN uses as its search domain. */
    fun status(ctx: Context): JSONObject {
        val s = JSONObject(uniffi.moat_core.tsStatus())
        val suffix = s.optString("magic_suffix", "")
        if (s.optString("state") == "Running" && suffix != Prefs.get(ctx).getString("ts_magic_suffix", "")) {
            Prefs.update(ctx) { putString("ts_magic_suffix", suffix) }
        }
        return s
    }
    fun peers(): JSONArray = JSONArray(uniffi.moat_core.tsPeers())
}
