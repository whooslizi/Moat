package app.moat

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RoutesTest {
    private fun covered(routes: List<Cidr>, ip: String) = routes.any { it.contains(Cidr.parse("$ip/${if (':' in ip) 128 else 32}")) }

    @Test
    fun v4MinusLan() {
        val r = Routes.allBut("0.0.0.0/0", Routes.LAN_V4)
        for (ip in listOf("8.8.8.8", "1.1.1.1", "100.64.0.1", "172.32.0.1", "11.0.0.0", "223.255.255.255", "240.0.0.1")) assertTrue(ip, covered(r, ip))
        for (ip in listOf("10.1.2.3", "192.168.1.1", "172.16.5.5", "169.254.0.1", "224.0.0.251", "239.255.255.250", "255.255.255.255")) assertFalse(ip, covered(r, ip))
        // Routes never overlap each other.
        for (i in r.indices) for (j in r.indices) if (i != j) assertFalse(r[i].overlaps(r[j]))
    }

    @Test
    fun v6MinusLan() {
        val r = Routes.allBut("::/0", Routes.LAN_V6)
        assertTrue(covered(r, "2001:db8::1"))
        assertTrue(covered(r, "2606:4700::1"))
        assertFalse(covered(r, "fd7a:115c:a1e0::1")) // ULA: MoatVpnService adds the tailnet /48 back
        assertFalse(covered(r, "fe80::1"))
        assertFalse(covered(r, "ff02::fb"))
    }

    @Test
    fun formatting() {
        assertEquals("0.0.0.0/1", Routes.allBut("0.0.0.0/0", listOf("128.0.0.0/1")).single().toString())
        assertEquals("10.0.0.0/8", Cidr.parse("10.0.0.0/8").toString())
    }
}
