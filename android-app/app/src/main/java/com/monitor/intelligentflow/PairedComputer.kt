package com.monitor.intelligentflow

import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONObject
import java.net.Proxy
import java.net.URI
import java.security.MessageDigest
import java.util.concurrent.TimeUnit

// Supplied only by a local build. Never import login secrets from the APK.
internal data class PairedComputer(
    val name: String, val lan: String, val fingerprint: String,
    val zero: String, val networkId: String, val tailscale: String, val tailscaleIp: String = ""
) {
    val binding get() = "$lan#$fingerprint"

    fun systemRemote(config: AppConfig, resolve: (String) -> String? = { null }): AppConfig? {
        if (config.pairedLan() == null || config.lanBinding != binding ||
            config.tailscale.serverName != name || config.tailscale.baseUrl != tailscale ||
            URI(tailscale).host?.endsWith(".ts.net") != true) return null
        return config.systemRoute(tailscaleIp, resolve)
    }

    fun seed(old: AppConfig): AppConfig {
        val urls = mapOf(TransportMode.SYSTEM to lan, TransportMode.ZERO_TIER to zero,
            TransportMode.TAILSCALE to tailscale)
        val active = old.profile()
        if (old.isConfigured && active.baseUrl != urls[old.mode] && active.serverName != name) return old
        var result = old
        for ((mode, url) in urls) {
            val profile = old.profile(mode)
            if (profile.serverName.isNotEmpty() && profile.serverName != name) continue
            if (profile.baseUrl != url && (profile.baseUrl.isNotBlank() || !profile.automaticAddress ||
                    profile.username.isNotBlank() || profile.password.isNotBlank())) continue
            if (mode == TransportMode.ZERO_TIER) {
                if (profile.baseUrl.isNotBlank() && old.zeroTierNetworkId != networkId) continue
                result = result.copy(zeroTierNetworkId = networkId)
            }
            result = result.withProfile(profile.copy(baseUrl = url, serverName = name), mode)
        }
        if (result.system.baseUrl == lan && result.system.serverName == name)
            result = result.copy(lanBinding = binding)
        return if (!old.isConfigured && result.system.baseUrl == lan) result.copy(mode = TransportMode.SYSTEM) else result
    }

    companion object {
        fun parse(raw: String): PairedComputer = JSONObject(raw).run {
            val paired = PairedComputer(getString("name").lowercase(), getString("lan"),
                getString("fingerprint"), getString("zero"), getString("networkId"), getString("tailscale"), optString("tailscaleIp"))
            require(paired.name.isNotBlank() && paired.fingerprint.matches(Regex("[a-f0-9]{64}")))
            require(paired.networkId.matches(Regex("[a-f0-9]{16}")))
            for (url in listOf(paired.lan, paired.zero, paired.tailscale)) {
                val uri = URI(url)
                require(uri.scheme == "https" && uri.host != null && uri.userInfo == null &&
                    uri.path.isEmpty() && uri.query == null && uri.fragment == null)
            }
            require(URI(paired.tailscale).host.endsWith(".ts.net"))
            paired
        }
    }
}

internal fun AppConfig.restorePair(imported: String?, storedHost: String?, storedIp: String?): PairedComputer? {
    if (lanBinding != imported || !lanBinding.startsWith(system.baseUrl + "#") ||
        system.serverName.isBlank() || system.serverName != tailscale.serverName) return null
    val url = runCatching { URI(tailscale.baseUrl) }.getOrNull() ?: return null
    if (url.scheme != "https" || url.host?.endsWith(".ts.net") != true || url.userInfo != null ||
        url.query != null || url.fragment != null || url.path.isNotEmpty()) return null
    return PairedComputer(system.serverName, system.baseUrl, lanBinding.substringAfter('#'),
        zeroTier.baseUrl, zeroTierNetworkId, tailscale.baseUrl,
        if (storedHost == tailscale.baseUrl) storedIp.orEmpty() else "")
}

internal fun AppConfig.pairedLan(): AppConfig? = copy(mode = TransportMode.SYSTEM).takeIf {
    adaptive && system.serverName.isNotBlank() && system.serverName == profile().serverName &&
        lanBinding.substringBefore('#') == system.baseUrl && lanBinding.contains('#')
}

// Android still validates the chain and validity period. The exact leaf digest identifies
// the paired PC on a private IP which is absent from the certificate's SAN list.
internal fun AppConfig.directClient(): OkHttpClient.Builder {
    val builder = OkHttpClient.Builder().proxy(Proxy.NO_PROXY)
    if (mode == TransportMode.SYSTEM && systemRelayIp.isNotEmpty()) {
        val target = URI(baseUrl)
        // Resolve just this paired node locally. SNI and certificate checks use the full HTTPS name.
        return builder.followRedirects(false).dns(object : okhttp3.Dns {
            override fun lookup(hostname: String): List<java.net.InetAddress> {
                if (hostname != target.host) throw java.net.UnknownHostException(hostname)
                return listOf(java.net.InetAddress.getByName(systemRelayIp))
            }
        }).addInterceptor { chain ->
            val url = chain.request().url
            if (!url.isHttps || url.host != target.host || url.port != (if (target.port == -1) 443 else target.port))
                throw java.io.IOException("远程地址与配对电脑不一致")
            chain.proceed(chain.request())
        }
    }
    if (mode != TransportMode.SYSTEM || lanBinding.substringBefore('#') != baseUrl ||
        !lanBinding.contains('#') || baseUrl.isBlank()) return builder
    val target = URI(baseUrl)
    val digest = lanBinding.substringAfter('#')
    return builder.followRedirects(false).hostnameVerifier { host, session ->
        host == target.host && session.peerCertificates.firstOrNull()?.encoded?.let { leaf ->
            MessageDigest.getInstance("SHA-256").digest(leaf).joinToString("") { "%02x".format(it) } == digest
        } == true
    }.addInterceptor { chain ->
        val url = chain.request().url
        if (!url.isHttps || url.host != target.host || url.port != target.port)
            throw java.io.IOException("连接目标与配对电脑不一致")
        chain.proceed(chain.request())
    }
}

internal fun AppConfig.probeComputer(network: android.net.Network? = null): Boolean {
    val builder = directClient()
    if (network != null) builder.socketFactory(network.socketFactory)
    val client = builder.callTimeout(if (systemRelayIp.isEmpty()) 2200L else 4500L, TimeUnit.MILLISECONDS).build()
    return try {
        client.newCall(Request.Builder().url("$baseUrl/api/health").build()).execute().use {
            it.isSuccessful && JSONObject(it.body?.string().orEmpty()).optString("computer_name")
                .equals(system.serverName, ignoreCase = true)
        }
    } catch (_: Exception) { false }
    finally { client.connectionPool.evictAll() }
}

// A public install can learn the endpoint over HTTPS without sharing LAN credentials.
internal fun AppConfig.vpnCandidate(pair: PairedComputer?, resolve: (String) -> String?): AppConfig? {
    if (!adaptive || profile().serverName.isBlank() || tailscale.serverName != profile().serverName) return null
    if (lanBinding.isNotEmpty()) return pair?.systemRemote(this, resolve)
    if (!tailscale.automaticAddress) return null
    return systemRoute("", resolve)
}

private fun AppConfig.systemRoute(ip: String, resolve: (String) -> String?): AppConfig? {
    val url = runCatching { URI(tailscale.baseUrl) }.getOrNull() ?: return null
    if (url.scheme != "https" || url.host?.endsWith(".ts.net") != true || url.userInfo != null ||
        url.query != null || url.fragment != null || url.path.isNotEmpty() || url.port == 0 || url.port > 65535) return null
    val address = ip.ifBlank { resolve(url.host) ?: return null }
    val parts = address.split('.').map { it.toIntOrNull() ?: return null }
    if (parts.size != 4 || parts[0] != 100 || parts[1] !in 64..127 || parts.any { it !in 0..255 }) return null
    return copy(mode = TransportMode.SYSTEM, system = tailscale, systemRelayIp = address)
}
