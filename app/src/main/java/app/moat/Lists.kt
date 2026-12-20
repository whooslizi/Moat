package app.moat

import android.content.Context
import android.util.Log
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit

/** Adblock list downloads. One at a time on their own executor; the core parses the files. */
object Lists {
    val BUILT_IN = listOf(
        "AdGuard DNS filter" to "https://adguardteam.github.io/AdGuardSDNSFilter/Filters/filter.txt",
        "StevenBlack hosts" to "https://raw.githubusercontent.com/StevenBlack/hosts/master/hosts",
        "OISD small" to "https://small.oisd.nl/",
        "HaGeZi Pro" to "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/domains/pro.txt",
    )
    private const val MAX_BYTES = 50L shl 20
    private const val DAY_MS = 24 * 3600 * 1000L

    private val exec = Executors.newSingleThreadScheduledExecutor()
    private var daily: ScheduledFuture<*>? = null
    @Volatile var busy = false
        private set

    fun file(ctx: Context, url: String): File {
        val h = MessageDigest.getInstance("SHA-1").digest(url.toByteArray()).joinToString("") { "%02x".format(it) }
        return File(ctx.filesDir, "lists/$h.txt")
    }

    fun enabled(ctx: Context): Set<String> = Prefs.get(ctx).getStringSet("adlist_urls", setOf(BUILT_IN[0].second))!!

    fun paths(ctx: Context): List<String> = enabled(ctx).map { file(ctx, it) }.filter { it.exists() }.map { it.path }

    /** Download every enabled list, then reload. `done` gets an error summary or null. */
    fun update(ctx: Context, done: (String?) -> Unit = {}) {
        val app = ctx.applicationContext
        exec.execute {
            busy = true
            val errors = mutableListOf<String>()
            for (url in enabled(app)) {
                try {
                    download(url, file(app, url))
                } catch (e: Exception) {
                    Log.w("moat", "list $url: $e")
                    errors += url.substringAfter("://").substringBefore('/')
                }
            }
            busy = false
            Prefs.update(app) { putLong("lists_updated", System.currentTimeMillis()) }
            done(errors.takeIf { it.isNotEmpty() }?.joinToString(prefix = "Failed: "))
        }
    }

    private fun download(url: String, out: File) {
        out.parentFile!!.mkdirs()
        val c = URL(url).openConnection() as HttpURLConnection
        c.connectTimeout = 15_000
        c.readTimeout = 30_000
        try {
            if (c.responseCode != 200) error("HTTP ${c.responseCode}")
            val tmp = File(out.path + ".tmp")
            c.inputStream.use { inp ->
                tmp.outputStream().use { o ->
                    val buf = ByteArray(64 * 1024)
                    var total = 0L
                    while (true) {
                        val n = inp.read(buf)
                        if (n < 0) break
                        total += n
                        if (total > MAX_BYTES) error("too large")
                        o.write(buf, 0, n)
                    }
                }
            }
            if (!tmp.renameTo(out)) error("rename failed")
        } finally {
            c.disconnect()
        }
    }

    /** While the VPN runs, check hourly and refresh lists older than a day. */
    fun startDaily(ctx: Context) {
        val app = ctx.applicationContext
        daily?.cancel(false)
        daily = exec.scheduleWithFixedDelay({
            val p = Prefs.get(app)
            if (p.getBoolean("adblock", false) && System.currentTimeMillis() - p.getLong("lists_updated", 0) > DAY_MS) update(app)
        }, 1, 60, TimeUnit.MINUTES)
    }

    fun stopDaily() {
        daily?.cancel(false)
        daily = null
    }
}
