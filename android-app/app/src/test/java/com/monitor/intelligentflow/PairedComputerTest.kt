package com.monitor.intelligentflow

import androidx.datastore.preferences.core.mutablePreferencesOf
import org.junit.Assert.*
import org.junit.Test

class PairedComputerTest {
    private val pc = PairedComputer("desk", "https://192.168.1.3:8000", "a".repeat(64),
        "https://10.1.2.3:8000", "1234567890123456", "https://desk.example.ts.net")

    @Test fun systemTailscaleKeepsHttpsIdentityAndUsesOnlyThePairedIp() {
        val host = pc.copy(tailscaleIp = "100.80.12.5")
        val saved = host.seed(AppConfig()).let { it.copy(system = it.system.copy(password = "lan-only")) }
        val route = host.systemRemote(saved)!!
        assertEquals(pc.tailscale, route.baseUrl)
        assertEquals("", route.password)
        assertEquals(pc.lan, saved.baseUrl)
        val client = route.directClient().build()
        assertEquals("100.80.12.5", client.dns.lookup("desk.example.ts.net").single().hostAddress)
        assertThrows(java.net.UnknownHostException::class.java) { client.dns.lookup("other.example.ts.net") }
        assertFalse(client.followRedirects)
        assertFalse(saved.sameActiveConnection(route))
    }

    @Test fun remoteRequiresMatchingPairAndAdaptiveMode() {
        val host = pc.copy(tailscaleIp = "100.120.0.3")
        val saved = host.seed(AppConfig())
        assertNull(host.systemRemote(saved.copy(adaptive = false)))
        assertNull(host.systemRemote(saved.copy(lanBinding = "")))
        assertNull(host.systemRemote(saved.copy(tailscale = saved.tailscale.copy(serverName = "other"))))
        assertNull(host.systemRemote(saved.copy(tailscale = saved.tailscale.copy(baseUrl = "https://other.ts.net"))))
        assertNull(host.copy(tailscaleIp = "100.128.0.1").systemRemote(saved))
        assertNull(host.copy(tailscaleIp = "127.0.0.1").systemRemote(saved))
        assertNull(host.copy(tailscaleIp = "100.70.0.999").systemRemote(saved))
    }

    @Test fun publicUpdateRestoresOldPairViaSystemDnsWithoutBundlingIt() {
        val old = pc.seed(AppConfig())
        val restored = old.restorePair(old.lanBinding, null, null)!!
        assertNull(restored.systemRemote(old) { "192.168.1.22" })
        assertNull(old.restorePair(null, null, null))
        assertNull(old.restorePair("unrelated", null, null))
        val route = restored.systemRemote(old) { "100.90.80.70" }!!
        assertEquals("100.90.80.70", route.systemRelayIp)
        assertEquals(pc.tailscale, route.baseUrl)
        val cached = old.restorePair(old.lanBinding, pc.tailscale, "100.92.1.1")!!
        assertEquals("100.92.1.1", cached.systemRemote(old)!!.systemRelayIp)
        assertNull(old.restorePair(old.lanBinding, "https://other.ts.net", "100.92.1.1")!!.systemRemote(old))
    }

    @Test fun publicLanInstallUsesLearnedSystemVpnWithoutCopyingSecrets() {
        val lan = AppConfig(mode = TransportMode.SYSTEM, system = ConnectionProfile(pc.lan, password = "local"))
        val saved = lan.withConnectionHints("""{"computer_name":"Desk","connection_endpoints":[{"mode":"tailscale","url":"https://desk.example.ts.net"}]}""")
        val route = saved.vpnCandidate(null) { "100.100.2.3" }!!
        assertEquals(pc.tailscale, route.baseUrl)
        assertEquals("", route.password)
        assertEquals(pc.lan, saved.baseUrl)
        assertNull(saved.vpnCandidate(null) { "192.168.1.3" })
        assertNull(saved.copy(adaptive = false).vpnCandidate(null) { "100.100.2.3" })
        assertNull(saved.copy(tailscale = saved.tailscale.copy(serverName = "another")).vpnCandidate(null) { "100.100.2.3" })
        assertNull(saved.copy(lanBinding = pc.binding).vpnCandidate(null) { "100.100.2.3" })
    }

    @Test fun pairedVpnDoesNotNeedMagicDns() {
        val pair = pc.copy(tailscaleIp = "100.80.1.2")
        val route = pair.seed(AppConfig()).vpnCandidate(pair) { error("unexpected DNS lookup") }
        assertEquals("100.80.1.2", route?.systemRelayIp)
    }

    @Test fun freshInstallUsesLanAndLearnsBothFallbacks() {
        val seeded = pc.seed(AppConfig())
        assertEquals(TransportMode.SYSTEM, seeded.mode)
        assertEquals(pc.lan, seeded.baseUrl)
        assertEquals(pc.networkId, seeded.zeroTierNetworkId)
        assertEquals(listOf(pc.zero, pc.tailscale), seeded.alternatives().map { it.baseUrl })
        val prefs = mutablePreferencesOf()
        ConnectionConfigStorage.write(prefs, seeded)
        assertEquals(seeded, ConnectionConfigStorage.read(prefs))
        assertEquals(seeded, seeded.copy(mode = TransportMode.TAILSCALE).pairedLan())
    }

    @Test fun neverTransfersCredentialsToDifferentHosts() {
        val other = AppConfig(zeroTier = ConnectionProfile("https://other", "user", "secret"))
        assertEquals(other, pc.seed(other))
        val existing = AppConfig(zeroTier = ConnectionProfile(pc.zero, "user", "secret"),
            zeroTierNetworkId = pc.networkId)
        val result = pc.seed(existing)
        assertEquals("secret", result.zeroTier.password)
        assertTrue(result.system.password.isEmpty() && result.tailscale.username.isEmpty())
        assertEquals(existing.mode, result.mode)
        assertNull(result.copy(adaptive = false).pairedLan())
        assertNull(result.copy(system = result.system.copy(baseUrl = "https://other")).pairedLan())
    }

    @Test fun pairedLanRequiresExactHostAndCertificate() {
        val app = pc.seed(AppConfig())
        val verifier = app.directClient().build().hostnameVerifier
        val session = javax.net.ssl.SSLContext.getDefault().createSSLEngine().session
        assertFalse(verifier.verify("192.168.1.4", session))
        assertFalse(app.copy(system = app.system.copy(baseUrl = "https://other")).directClient()
            .build().hostnameVerifier === verifier)
    }
}
