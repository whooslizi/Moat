package app.moat

import android.content.Context
import android.net.Uri
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.zip.ZipEntry
import java.util.zip.ZipInputStream
import java.util.zip.ZipOutputStream

/**
 * Manual backup: every setting plus the Tailscale state dir (filesDir/tailscale) in one zip,
 * written to a file the user picks. Restoring puts the Tailscale sign-in back, so a restored
 * device needs no fresh browser login. Android's own cloud backup stays off; this is the
 * user-driven way to keep or move a device's setup.
 */
object Backup {
    private const val PREFS = "prefs.json"
    private const val TS = "tailscale"
    private const val MAX = 16 * 1024 * 1024 // state is small; refuse anything silly

    /** Write settings + Tailscale state to [uri]. Null on success, else an error message. */
    fun export(ctx: Context, uri: Uri): String? = try {
        val prefs = JSONObject()
        for ((k, v) in Prefs.get(ctx).all) when (v) {
            is String -> prefs.put(k, JSONObject().put("t", "s").put("v", v))
            is Boolean -> prefs.put(k, JSONObject().put("t", "b").put("v", v))
            is Int -> prefs.put(k, JSONObject().put("t", "i").put("v", v))
            is Long -> prefs.put(k, JSONObject().put("t", "l").put("v", v))
            is Float -> prefs.put(k, JSONObject().put("t", "f").put("v", v.toDouble()))
            is Set<*> -> prefs.put(k, JSONObject().put("t", "p")
                .put("v", JSONArray().also { a -> v.forEach { a.put(it.toString()) } }))
        }
        ctx.contentResolver.openOutputStream(uri)?.use { out ->
            ZipOutputStream(out).use { z ->
                z.putNextEntry(ZipEntry(PREFS))
                z.write(prefs.toString().toByteArray())
                z.closeEntry()
                val root = File(ctx.filesDir, TS)
                if (root.isDirectory) root.walkTopDown().filter { it.isFile }.forEach { f ->
                    z.putNextEntry(ZipEntry(f.relativeTo(root).path.replace(File.separatorChar, '/')))
                    f.inputStream().use { it.copyTo(z) }
                    z.closeEntry()
                }
            }
        } ?: return "Couldn't open the file"
        null
    } catch (e: Exception) {
        e.message ?: e.toString()
    }

    /** Replace settings + Tailscale state from [uri]. Null on success, else an error message. */
    fun import(ctx: Context, uri: Uri): String? {
        val prefs = JSONObject()
        val files = mutableMapOf<String, ByteArray>()
        try {
            ctx.contentResolver.openInputStream(uri)?.use { ins ->
                ZipInputStream(ins).use { z ->
                    var e = z.nextEntry
                    while (e != null) {
                        val n = e.name
                        when {
                            n == PREFS -> JSONObject(String(z.readBytes())).let { r ->
                                for (k in r.keys()) prefs.put(k, r.get(k))
                            }
                            // no ".." and no leading "/": a backup can't write outside the state dir
                            n.startsWith("$TS/") && !n.contains("..") ->
                                files[n.removePrefix("$TS/")] = z.readBytes().also {
                                    if (it.size > MAX) return "Backup file is too large"
                                }
                        }
                        e = z.nextEntry
                    }
                }
            } ?: return "Couldn't open the file"
        } catch (e: Exception) {
            return e.message ?: e.toString()
        }
        if (prefs.length() == 0 && files.isEmpty()) return "Not a Moat backup"
        // tsnet holds the state dir open: log out first, and do the swap on Ts's executor
        // so it can't race a start.
        return Ts.exec.submit<String?> {
            try {
                try {
                    uniffi.moat_core.tsLogout()
                } catch (_: Exception) {
                }
                val dir = File(ctx.filesDir, TS)
                dir.deleteRecursively()
                files.forEach { (path, bytes) ->
                    File(dir, path).apply { parentFile?.mkdirs() }.writeBytes(bytes)
                }
                Prefs.update(ctx) {
                    clear()
                    for (k in prefs.keys()) {
                        val o = prefs.getJSONObject(k)
                        when (o.getString("t")) {
                            "s" -> putString(k, o.getString("v"))
                            "b" -> putBoolean(k, o.getBoolean("v"))
                            "i" -> putInt(k, o.getInt("v"))
                            "l" -> putLong(k, o.getLong("v"))
                            "f" -> putFloat(k, o.getDouble("v").toFloat())
                            "p" -> {
                                val a = o.getJSONArray("v")
                                putStringSet(k, (0 until a.length()).mapTo(HashSet()) { a.getString(it) })
                            }
                        }
                    }
                }
                Ts.start(ctx) // queued behind this task on the same executor
                null
            } catch (err: Exception) {
                err.message ?: err.toString()
            }
        }.get()
    }
}
