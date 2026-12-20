package app.moat

import java.math.BigInteger
import java.net.InetAddress

/** A CIDR block as a big integer, so v4 and v6 share one code path. */
data class Cidr(val addr: BigInteger, val prefix: Int, val bits: Int) {
    private fun size(): BigInteger = BigInteger.ONE.shiftLeft(bits - prefix)
    private val last: BigInteger get() = addr + size() - BigInteger.ONE

    fun contains(o: Cidr) = bits == o.bits && prefix <= o.prefix && o.addr >= addr && o.last <= last
    fun overlaps(o: Cidr) = bits == o.bits && addr <= o.last && o.addr <= last

    fun halves(): List<Cidr> = listOf(Cidr(addr, prefix + 1, bits), Cidr(addr + size().shiftRight(1), prefix + 1, bits))

    fun host(): String {
        val raw = addr.toByteArray()
        val n = bits / 8
        val b = ByteArray(n)
        for (i in 0 until minOf(n, raw.size)) b[n - 1 - i] = raw[raw.size - 1 - i]
        return InetAddress.getByAddress(b).hostAddress!!
    }

    override fun toString() = "${host()}/$prefix"

    companion object {
        fun parse(s: String): Cidr {
            val (ip, p) = s.split('/')
            val b = InetAddress.getByName(ip).address // literal IPs only: no DNS lookup
            val c = Cidr(BigInteger(1, b), p.toInt(), b.size * 8)
            require(c.addr.mod(c.size()) == BigInteger.ZERO) { "not aligned: $s" }
            return c
        }
    }
}

/** Tun routes for "skip local network": everything minus LAN, link-local and multicast (excludeRoute needs API 33). */
object Routes {
    val LAN_V4 = listOf("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "169.254.0.0/16", "224.0.0.0/4", "255.255.255.255/32")
    val LAN_V6 = listOf("fc00::/7", "fe80::/10", "ff00::/8")

    fun minus(base: Cidr, excl: List<Cidr>): List<Cidr> = when {
        excl.none { it.overlaps(base) } -> listOf(base)
        excl.any { it.contains(base) } -> emptyList()
        else -> base.halves().flatMap { minus(it, excl) }
    }

    fun allBut(base: String, excl: List<String>): List<Cidr> = minus(Cidr.parse(base), excl.map(Cidr::parse))
}
