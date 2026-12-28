package com.monitor.intelligentflow

import javax.net.ssl.SSLException

internal fun AppConfig.alternatives(): List<AppConfig> {
    val server = profile().serverName
    if (!adaptive || server.isBlank()) return emptyList()
    return TransportMode.entries.filter { it != mode }.map { copy(mode = it) }.filter {
        it.isConfigured && it.baseUrl.startsWith("https://") && it.profile().serverName == server &&
            (it.mode != TransportMode.ZERO_TIER || it.zeroTierNetworkId.matches(Regex("[a-fA-F0-9]{16}")))
    }
}

internal class RoutePolicy {
    private var failures = 0
    private var lastAttempt: Long? = null
    fun sample(now: Long, error: Throwable?): Boolean {
        if (error == null || error is SSLException || error.message?.startsWith("HTTP 4") == true) {
            failures = 0
            return false
        }
        if (++failures < 3 || lastAttempt?.let { now - it < 60_000 } == true) return false
        failures = 0
        lastAttempt = now
        return true
    }
}

// Keep the recording settings unchanged. Only the selected preview requests compact-v1.
internal class PreviewPolicy {
    var compact = false
        private set
    private var slow = 0
    private var compactSince = 0L
    private var cooldown = 30_000L
    private var normal = 0
    fun sample(now: Long, fps: Double, latency: Double): Boolean {
        if (compact) {
            if (now - compactSince >= cooldown && latency in 0.0..450.0) {
                compact = false
                slow = 0
                cooldown = (cooldown * 2).coerceAtMost(180_000L)
            }
        } else {
            if (fps < 7 && (fps < 3 || latency > 350)) {
                normal = 0
                if (++slow >= 6) {
                    compact = true
                    compactSince = now
                }
            } else {
                slow = 0
                if (++normal >= 20) cooldown = 30_000L
            }
        }
        return compact
    }
}
