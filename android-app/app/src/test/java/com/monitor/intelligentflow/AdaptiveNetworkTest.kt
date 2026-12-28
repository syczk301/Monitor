package com.monitor.intelligentflow

import com.monitor.intelligentflow.data.AnalysisFilter
import java.io.IOException
import javax.net.ssl.SSLHandshakeException
import org.junit.Assert.*
import org.junit.Test
import androidx.datastore.preferences.core.mutablePreferencesOf

class AdaptiveNetworkTest {
    @Test fun routesNeverMixServersOrCredentials() {
        val config = AppConfig(mode=TransportMode.SYSTEM,
            system=ConnectionProfile("https://home","user","private",serverName="pc"),
            tailscale=ConnectionProfile("https://example.ts.net",serverName="pc"),
            zeroTier=ConnectionProfile("https://10.0.0.1",serverName="other"))
        val candidate=config.alternatives().single()
        assertEquals(TransportMode.TAILSCALE,candidate.mode)
        assertTrue(candidate.password.isEmpty())
        assertTrue(config.copy(adaptive=false).alternatives().isEmpty())
        assertTrue(config.copy(system=config.system.copy(serverName="")).alternatives().isEmpty())
        assertTrue(config.copy(tailscale=config.tailscale.copy(baseUrl="http://plain")).alternatives().isEmpty())
    }
    @Test fun switchingRequiresRepeatedFailuresWithCooldown() {
        val p=RoutePolicy()
        val problem=IOException()
        assertFalse(p.sample(0,problem))
        assertFalse(p.sample(10,problem))
        assertFalse(p.sample(20,null))
        repeat(2){assertFalse(p.sample(30,problem))}
        assertTrue(p.sample(40,problem))
        repeat(5){assertFalse(p.sample(50,problem))}
        assertTrue(p.sample(60040,problem))
    }
    @Test fun loginAndCertificateErrorsKeepSelectedProfile(){
        val p=RoutePolicy()
        repeat(4){assertFalse(p.sample(0,SSLHandshakeException("invalid")))}
        repeat(4){assertFalse(p.sample(0,Exception("HTTP 401")))}
    }
    @Test fun sustainedWeakPreviewAndRecovery(){
        val p=PreviewPolicy()
        repeat(5){assertFalse(p.sample(it*1000L,1.0,100.0))}
        assertTrue(p.sample(5000,1.0,100.0))
        assertTrue(p.sample(35000,1.0,600.0))
        assertFalse(p.sample(36000,1.0,120.0))
        repeat(30){assertFalse(p.sample(37000+it*1000L,28.0,90.0))}
    }
    @Test fun configAndDraftPreserveChoice(){
        val prefs=mutablePreferencesOf()
        val config=AppConfig(adaptive=false)
        ConnectionConfigStorage.write(prefs,config)
        assertEquals(config, ConnectionConfigStorage.read(prefs))
        assertFalse(mergeConnectionDraft(config,AppConfig(),AppConfig()).adaptive)
    }
    @Test fun directoryNeverReusesEventThumbnail(){
        val known=setOf(1L,2L)
        assertEquals(0,AnalysisFilter(directory=true).request(known).getJSONArray("known").length())
        val query=AnalysisFilter(expanded=1L,detail=1).request(known)
        assertEquals(2,query.getJSONArray("known").length())
        assertEquals(1,query.getInt("detail"))
        assertFalse(query.has("profile"))
    }
}
