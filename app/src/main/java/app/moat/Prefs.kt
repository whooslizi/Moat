package app.moat

import android.content.Context
import android.content.SharedPreferences
import android.content.pm.PackageManager
import androidx.compose.runtime.mutableIntStateOf
import org.json.JSONArray
import org.json.JSONObject

/** DNS preset: one host per protocol (null = not offered), plus bootstrap IPs. */
data class Preset(val name: String, val doh: String?, val dot: String?, val doq: String?, val ips: List<String>)

val PRESETS = listOf(
    Preset("Cloudflare", "cloudflare-dns.com", "one.one.one.one", null, listOf("1.1.1.1", "1.0.0.1", "2606:4700:4700::1111")),
    Preset("Quad9", "dns.quad9.net", "dns.quad9.net", null, listOf("9.9.9.9", "149.112.112.112", "2620:fe::fe")),
    Preset("AdGuard", "dns.adguard-dns.com", "dns.adguard-dns.com", "dns.adguard-dns.com", listOf("94.140.14.14", "94.140.15.15", "2a10:50c0::ad1:ff")),
    Preset("Google", "dns.google", "dns.google", null, listOf("8.8.8.8", "8.8.4.4", "2001:4860:4860::8888")),
)

/** All settings live in one SharedPreferences file. Every write goes through [update], which reloads the VPN. */
object Prefs {
    /** Bumped on every write; composables read it so they recompose. */
    val version = mutableIntStateOf(0)

    fun get(ctx: Context): SharedPreferences = ctx.getSharedPreferences("moat", Context.MODE_PRIVATE)

    fun update(ctx: Context, block: SharedPreferences.Editor.() -> Unit) {
        get(ctx).edit().apply(block).apply()
        version.intValue++
        MoatVpnService.reload(ctx)
    }

    fun set(ctx: Context, key: String): Set<String> = get(ctx).getStringSet(key, emptySet())!!.toSet()

    fun toggle(ctx: Context, key: String, item: String, on: Boolean) {
        val s = set(ctx, key).toMutableSet()
        if (on) s.add(item) else s.remove(item)
        update(ctx) { putStringSet(key, s) }
    }

    /** "moat", "tailscale" (Tailscale's resolver first) or "off" (apps use the network's DNS, untouched). */
    fun dnsMode(ctx: Context): String {
        val p = get(ctx)
        return p.getString("dns_mode", null) ?: if (p.getBoolean("ts_dns_first", false)) "tailscale" else "moat"
    }

    fun wgProfiles(ctx: Context): JSONObject = JSONObject(get(ctx).getString("wg_profiles", "{}")!!)

    /** Settings that only take effect by rebuilding the tun. */
    fun tunKey(ctx: Context): String {
        val p = get(ctx)
        val mode = dnsMode(ctx)
        // DNS servers and the search domain are tun settings too.
        val search = if (mode != "off" && p.getBoolean("ts_enabled", false)) p.getString("ts_magic_suffix", "") else ""
        return "${p.getBoolean("skip_lan", false)}|${set(ctx, "bypass_pkgs").sorted()}|${mode == "off"}|$search"
    }

    private fun uids(ctx: Context, pkgs: Set<String>): JSONArray {
        val pm = ctx.packageManager
        val a = JSONArray()
        pkgs.mapNotNull {
            try {
                pm.getPackageUid(it, 0)
            } catch (_: PackageManager.NameNotFoundException) {
                null
            }
        }.distinct().forEach { a.put(it) }
        return a
    }

    private fun arr(items: Collection<String>) = JSONArray().also { a -> items.forEach { a.put(it) } }

    /** The one JSON string the Rust core parses (core/src/config.rs). */
    fun configJson(ctx: Context): String {
        val p = get(ctx)
        val proto = p.getString("dns_proto", "doh")!!
        val preset = PRESETS.find { it.name == p.getString("dns_preset", "Cloudflare") }
        val dns = JSONObject().put("proto", proto)
        if (preset != null) {
            val host = when (proto) {
                "dot" -> preset.dot
                "doq" -> preset.doq
                else -> preset.doh
            } ?: preset.doh!!
            if (host == preset.doh && proto != "doh") dns.put("proto", "doh") // preset lacks this protocol
            dns.put("host", host).put("path", "/dns-query").put("ips", arr(preset.ips))
        } else {
            dns.put("host", p.getString("dns_host", "")).put("path", p.getString("dns_path", "/dns-query"))
                .put("port", p.getString("dns_port", "")!!.toIntOrNull() ?: 0)
                .put("ips", arr(p.getString("dns_ips", "")!!.split(',').map { it.trim() }.filter { it.isNotEmpty() }))
        }
        val route = JSONObject()
            .put("mode", p.getString("route_mode", "direct"))
            .put("proxy", JSONObject()
                .put("kind", p.getString("proxy_kind", "socks5"))
                .put("host", p.getString("proxy_host", ""))
                .put("port", p.getString("proxy_port", "")!!.toIntOrNull() ?: 0)
                .put("user", p.getString("proxy_user", ""))
                .put("pass", p.getString("proxy_pass", "")))
            .put("wg", wgProfiles(ctx).optString(p.getString("wg_active", "") ?: "", ""))
        if (!p.getBoolean("route_all", true)) route.put("apps", uids(ctx, set(ctx, "route_pkgs")))
        val mode = dnsMode(ctx)
        return JSONObject()
            .put("dns_mode", mode)
            .put("dns", dns)
            // With DNS off, apps may legitimately use DoT/DoH resolvers; don't block them.
            .put("block_bypass", mode != "off" && p.getBoolean("block_bypass", true))
            .put("blocked_uids", uids(ctx, set(ctx, "blocked_pkgs")))
            .put("adlists", arr(if (p.getBoolean("adblock", false)) Lists.paths(ctx) else emptyList()))
            .put("allow_domains", arr(set(ctx, "allow_domains")))
            .put("block_domains", arr(set(ctx, "block_domains")))
            .put("block_ips", arr(set(ctx, "block_ips")))
            .put("log", p.getBoolean("log", false))
            .put("desync", JSONObject()
                .put("sni_split", p.getBoolean("sni_split", false))
                .put("tls_frag", p.getBoolean("tls_frag", false))
                .put("host_mangle", p.getBoolean("host_mangle", false))
                .put("block_quic", p.getBoolean("block_quic", false)))
            .put("route", route)
            .put("tailscale", JSONObject().put("enabled", p.getBoolean("ts_enabled", false))
                .put("magic_suffix", p.getString("ts_magic_suffix", "")))
            .toString()
    }
}
