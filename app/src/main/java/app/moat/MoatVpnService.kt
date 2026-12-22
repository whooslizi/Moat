package app.moat

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.VpnService
import android.service.quicksettings.TileService
import android.util.Log
import kotlinx.coroutines.flow.MutableStateFlow
import uniffi.moat_core.Platform
import java.net.Inet6Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.util.concurrent.Executors

class MoatVpnService : VpnService() {
    companion object {
        /** start/reconfigure/stop all run here, in order. */
        private val exec = Executors.newSingleThreadExecutor()
        val running = MutableStateFlow(false)
        val error = MutableStateFlow<String?>(null)

        private const val START = "start"
        private const val STOP = "stop"
        private const val RELOAD = "reload"
        private const val CHANNEL = "vpn"
        private const val NOTE_ID = 1

        fun start(ctx: Context) = ctx.startForegroundService(Intent(ctx, MoatVpnService::class.java).setAction(START))
        fun stop(ctx: Context) = ctx.startService(Intent(ctx, MoatVpnService::class.java).setAction(STOP))
        fun reload(ctx: Context) {
            if (running.value) ctx.startService(Intent(ctx, MoatVpnService::class.java).setAction(RELOAD))
        }
    }

    private var tunKey: String? = null
    private var v6 = false
    private var netDns = ""
    private lateinit var cm: ConnectivityManager

    private val platform = object : Platform {
        override fun uid(proto: UByte, srcIp: String, srcPort: UShort, dstIp: String, dstPort: UShort): Int = try {
            cm.getConnectionOwnerUid(proto.toInt(),
                InetSocketAddress(InetAddress.getByName(srcIp), srcPort.toInt()),
                InetSocketAddress(InetAddress.getByName(dstIp), dstPort.toInt()))
        } catch (_: Exception) {
            -1
        }
    }

    private val netCb = object : ConnectivityManager.NetworkCallback() {
        override fun onLinkPropertiesChanged(network: Network, lp: LinkProperties) {
            Ts.exec.execute { Ts.pushInterfaces() }
            val dnsChanged = Prefs.dnsMode(this@MoatVpnService) == "off" && networkDns().joinToString() != netDns
            if (hasGlobalV6() != v6 || dnsChanged) exec.execute { if (running.value) restart() }
        }
    }

    override fun onCreate() {
        super.onCreate()
        cm = getSystemService(ConnectivityManager::class.java)
        getSystemService(NotificationManager::class.java)
            .createNotificationChannel(NotificationChannel(CHANNEL, "VPN", NotificationManager.IMPORTANCE_LOW))
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            STOP -> exec.execute {
                stopEngine()
                stopForeground(STOP_FOREGROUND_REMOVE)
                getSystemService(NotificationManager::class.java).notify(NOTE_ID, note(false))
                stopSelf()
            }
            RELOAD -> exec.execute {
                if (!running.value) return@execute
                if (tunKey != Prefs.tunKey(this)) restart() else try {
                    uniffi.moat_core.reconfigure(Prefs.configJson(this))
                    error.value = null
                } catch (e: Exception) {
                    error.value = e.message
                }
                Ts.start(this)
            }
            else -> { // START, or null when the system restarts us (always-on VPN)
                startForeground(NOTE_ID, note(true), ServiceInfo.FOREGROUND_SERVICE_TYPE_SYSTEM_EXEMPTED)
                exec.execute { startEngine() }
            }
        }
        return START_STICKY
    }

    override fun onRevoke() {
        exec.execute { stopEngine() }
        stopSelf()
    }

    override fun onDestroy() {
        exec.execute { stopEngine() }
        super.onDestroy()
    }

    private fun note(on: Boolean): Notification {
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val action = Intent(this, MoatVpnService::class.java).setAction(if (on) STOP else START)
        val pi = if (on) PendingIntent.getService(this, 1, action, PendingIntent.FLAG_IMMUTABLE)
        else PendingIntent.getForegroundService(this, 2, action, PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_moat)
            .setContentTitle(if (on) "Moat is on" else "Moat is off")
            .setContentIntent(open)
            .setOngoing(on)
            .addAction(Notification.Action.Builder(null, if (on) "Stop" else "Start", pi).build())
            .build()
    }

    /** True if the underlying (non-VPN) network has a global IPv6 address. */
    private fun hasGlobalV6(): Boolean = cm.allNetworks.any { n ->
        val caps = cm.getNetworkCapabilities(n) ?: return@any false
        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) return@any false
        cm.getLinkProperties(n)?.linkAddresses.orEmpty().any {
            val a = it.address
            a is Inet6Address && !a.isLinkLocalAddress && !a.isSiteLocalAddress && !a.isLoopbackAddress &&
                (a.address[0].toInt() and 0xfe) != 0xfc
        }
    }

    /** DNS servers of the underlying (non-VPN) network, for DNS "off" mode. */
    private fun networkDns(): List<InetAddress> = cm.allNetworks.firstNotNullOfOrNull { n ->
        val caps = cm.getNetworkCapabilities(n) ?: return@firstNotNullOfOrNull null
        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) || !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) null
        else cm.getLinkProperties(n)?.dnsServers?.takeIf { it.isNotEmpty() }
    }.orEmpty()

    private fun startEngine() {
        try {
            v6 = hasGlobalV6()
            val skipLan = Prefs.get(this).getBoolean("skip_lan", false)
            val dnsMode = Prefs.dnsMode(this)
            val b = Builder().setSession("Moat").setMtu(1500).setMetered(false)
                .addAddress("10.111.0.1", 24).addRoute("10.111.0.0", 24)
            if (dnsMode == "off") {
                // Apps ask the network's resolver; the core forwards :53 untouched.
                val servers = networkDns().filter { v6 || it !is Inet6Address }
                netDns = networkDns().joinToString()
                servers.forEach { b.addDnsServer(it) }
            } else {
                b.addDnsServer("10.111.0.53")
                if (v6) b.addDnsServer("fd00:6d6f:6174::53")
            }
            // Lets apps reach tailnet devices by short name ("laptop" → laptop.tailXXXX.ts.net) in any mode that answers :53.
            val suffix = Prefs.get(this).getString("ts_magic_suffix", "")!!
            if (dnsMode != "off" && Prefs.get(this).getBoolean("ts_enabled", false) && suffix.isNotEmpty()) b.addSearchDomain(suffix)
            if (skipLan) Routes.allBut("0.0.0.0/0", Routes.LAN_V4).forEach { b.addRoute(it.host(), it.prefix) }
            else b.addRoute("0.0.0.0", 0)
            if (v6) {
                b.addAddress("fd00:6d6f:6174::1", 64).addRoute("fd00:6d6f:6174::", 64)
                if (skipLan) {
                    Routes.allBut("::/0", Routes.LAN_V6).forEach { b.addRoute(it.host(), it.prefix) }
                    b.addRoute("fd7a:115c:a1e0::", 48) // tailnet ULA sits inside fc00::/7
                } else b.addRoute("::", 0)
            }
            // Our own sockets (resolvers, WireGuard, tsnet, list downloads) bypass the tun: no protect() needed.
            b.addDisallowedApplication(packageName)
            for (pkg in Prefs.set(this, "bypass_pkgs")) {
                try {
                    b.addDisallowedApplication(pkg)
                } catch (_: PackageManager.NameNotFoundException) {
                }
            }
            val pfd = b.establish() ?: error("VPN permission missing")
            tunKey = Prefs.tunKey(this)
            uniffi.moat_core.start(pfd.detachFd(), Prefs.configJson(this), platform) // core owns the fd now
            running.value = true
            error.value = null
            cm.registerDefaultNetworkCallback(netCb)
            Lists.startDaily(this)
            Ts.start(this)
        } catch (e: Exception) {
            Log.e("moat", "start", e)
            error.value = e.message
            stopEngine()
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
        }
        TileService.requestListeningState(this, android.content.ComponentName(this, MoatTileService::class.java))
    }

    private fun stopEngine() {
        if (running.value) {
            try {
                cm.unregisterNetworkCallback(netCb)
            } catch (_: IllegalArgumentException) {
            }
        }
        uniffi.moat_core.stop()
        Lists.stopDaily()
        running.value = false
        TileService.requestListeningState(this, android.content.ComponentName(this, MoatTileService::class.java))
    }

    private fun restart() {
        stopEngine()
        startEngine()
    }
}
