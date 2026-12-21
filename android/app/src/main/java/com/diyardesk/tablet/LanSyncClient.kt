package com.diyardesk.tablet

import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap
import javax.crypto.Cipher
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * Cloud-free local Wi-Fi (LAN) companion client.
 * Connects strictly to user-entered RFC1918 private LAN addresses using a
 * 128-bit pairing secret, challenge-response + domain-separated HMAC-SHA256 signing,
 * and AES-256-GCM payload encryption (protocol v4).
 */
object LanSyncClient {

    internal const val LAN_PROTOCOL_VERSION = 4
    internal const val LAN_ENC_HEADER = "X-Diyar-Enc"
    internal const val LAN_ENC_VALUE = "aes256gcm-v4"
    internal const val GCM_IV_BYTES = 12
    internal const val GCM_TAG_BITS = 128
    internal const val GCM_OVERHEAD_BYTES = 28
    private const val MAX_HANDOFF_BYTES = 262_144
    private const val MAX_THEME_ARCHIVE_WIRE_BYTES = 150 * 1024 * 1024 + GCM_OVERHEAD_BYTES

    data class PairingTarget(val host: String, val port: Int, val secret: String) {
        val pin: String get() = secret
    }
    data class LanSession(val sessionId: String, val macKey: ByteArray, val encKey: ByteArray)

    private val IPV4_REGEX = Regex("^(\\d{1,3})\\.(\\d{1,3})\\.(\\d{1,3})\\.(\\d{1,3})$")
    private val SECRET_REGEX = Regex("^[0-9a-f]{32,64}$")
    private val rng = SecureRandom()
    private val sessionCache = ConcurrentHashMap<String, LanSession>()

    /** Returns true only for RFC1918 private LAN IPv4 addresses (or loopback for local tests). */
    fun isPrivateLanHost(host: String): Boolean {
        val m = IPV4_REGEX.matchEntire(host.trim()) ?: return false
        val a = m.groupValues[1].toIntOrNull() ?: return false
        val b = m.groupValues[2].toIntOrNull() ?: return false
        val c = m.groupValues[3].toIntOrNull() ?: return false
        val d = m.groupValues[4].toIntOrNull() ?: return false
        if (a !in 0..255 || b !in 0..255 || c !in 0..255 || d !in 0..255) return false
        return when {
            a == 10 -> true
            a == 172 && b in 16..31 -> true
            a == 192 && b == 168 -> true
            a == 127 && b == 0 && c == 0 && d == 1 -> true
            else -> false
        }
    }

    internal fun normalizeSecret(raw: String): String {
        return raw.trim().replace("-", "").replace(" ", "").lowercase()
    }

    fun parsePairingInput(rawInput: String, fallbackSecret: String = ""): PairingTarget? {
        val trimmed = rawInput.trim()
        if (trimmed.isEmpty()) return null
        if (trimmed.startsWith("diyardesk://", ignoreCase = true)) {
            val uri = try { URI(trimmed) } catch (_: Exception) { return null }
            val params = (uri.rawQuery ?: "").split('&')
                .mapNotNull { kv ->
                    val eq = kv.indexOf('=')
                    if (eq <= 0) null else kv.substring(0, eq) to kv.substring(eq + 1)
                }.toMap()
            val host = params["host"]?.trim() ?: return null
            val port = params["port"]?.toIntOrNull() ?: return null
            val rawSecret = params["secret"] ?: params["pin"] ?: fallbackSecret
            return validateTarget(host, port, rawSecret)
        }
        val colon = trimmed.lastIndexOf(':')
        if (colon <= 0 || colon >= trimmed.length - 1) return null
        val host = trimmed.substring(0, colon).trim()
        val port = trimmed.substring(colon + 1).trim().toIntOrNull() ?: return null
        return validateTarget(host, port, fallbackSecret)
    }

    private fun validateTarget(host: String, port: Int, rawSecret: String): PairingTarget? {
        if (!isPrivateLanHost(host)) return null
        if (port !in 1024..65535) return null
        val normalized = normalizeSecret(rawSecret)
        if (!SECRET_REGEX.matches(normalized)) return null
        return PairingTarget(host, port, normalized)
    }

    internal fun toHex(bytes: ByteArray): String {
        val sb = StringBuilder(bytes.size * 2)
        for (b in bytes) {
            val v = b.toInt() and 0xff
            sb.append(Character.forDigit(v ushr 4, 16))
            sb.append(Character.forDigit(v and 0x0f, 16))
        }
        return sb.toString()
    }

    internal fun sha256Hex(data: ByteArray): String {
        val md = MessageDigest.getInstance("SHA-256")
        return toHex(md.digest(data))
    }

    internal fun hmacSha256Bytes(key: ByteArray, message: ByteArray): ByteArray {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(key, "HmacSHA256"))
        return mac.doFinal(message)
    }

    internal fun hmacSha256Hex(key: ByteArray, message: ByteArray): String {
        return toHex(hmacSha256Bytes(key, message))
    }

    internal fun computeAuthProof(secret: String, nonce: String, clientNonce: String): String {
        val secretKey = "diyardesk-lan-v4:${normalizeSecret(secret)}".toByteArray(Charsets.UTF_8)
        return hmacSha256Hex(secretKey, "$nonce:$clientNonce".toByteArray(Charsets.UTF_8))
    }

    internal fun deriveSessionKeys(secret: String, nonce: String, clientNonce: String): Pair<ByteArray, ByteArray> {
        val secretKey = "diyardesk-lan-v4:${normalizeSecret(secret)}".toByteArray(Charsets.UTF_8)
        val macKey = hmacSha256Bytes(secretKey, "mac:$nonce:$clientNonce".toByteArray(Charsets.UTF_8))
        val encKey = hmacSha256Bytes(secretKey, "enc:$nonce:$clientNonce".toByteArray(Charsets.UTF_8))
        return macKey to encKey
    }

    internal fun authRespAad(nonce: String, clientNonce: String): ByteArray =
        "diyardesk-lan-v4\nAUTH_RESP\n$nonce\n$clientNonce".toByteArray(Charsets.UTF_8)

    internal fun reqAad(method: String, path: String, sessionId: String, ts: String, reqNonce: String): ByteArray =
        "diyardesk-lan-v4\nREQ\n$method\n$path\n$sessionId\n$ts\n$reqNonce".toByteArray(Charsets.UTF_8)

    internal fun respAad(method: String, path: String, sessionId: String, ts: String, reqNonce: String): ByteArray =
        "diyardesk-lan-v4\nRESP\n$method\n$path\n$sessionId\n$ts\n$reqNonce".toByteArray(Charsets.UTF_8)

    internal fun aeadSealWithIv(encKey: ByteArray, iv: ByteArray, plaintext: ByteArray, aad: ByteArray): ByteArray {
        require(iv.size == GCM_IV_BYTES) { "IV must be 12 bytes" }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(encKey, "AES"), GCMParameterSpec(GCM_TAG_BITS, iv))
        if (aad.isNotEmpty()) cipher.updateAAD(aad)
        val ctAndTag = cipher.doFinal(plaintext)
        return ByteArray(GCM_IV_BYTES + ctAndTag.size).also { out ->
            System.arraycopy(iv, 0, out, 0, GCM_IV_BYTES)
            System.arraycopy(ctAndTag, 0, out, GCM_IV_BYTES, ctAndTag.size)
        }
    }

    internal fun aeadSeal(encKey: ByteArray, plaintext: ByteArray, aad: ByteArray): ByteArray {
        val iv = ByteArray(GCM_IV_BYTES)
        rng.nextBytes(iv)
        return aeadSealWithIv(encKey, iv, plaintext, aad)
    }

    internal fun aeadOpen(encKey: ByteArray, wire: ByteArray, aad: ByteArray): ByteArray {
        require(wire.size >= GCM_OVERHEAD_BYTES) { "Ciphertext too short" }
        val iv = wire.copyOfRange(0, GCM_IV_BYTES)
        val ctAndTag = wire.copyOfRange(GCM_IV_BYTES, wire.size)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, SecretKeySpec(encKey, "AES"), GCMParameterSpec(GCM_TAG_BITS, iv))
        if (aad.isNotEmpty()) cipher.updateAAD(aad)
        return cipher.doFinal(ctAndTag)
    }

    internal fun signRequest(
        method: String,
        path: String,
        timestampSec: Long,
        reqNonce: String,
        bodyBytes: ByteArray,
        macKey: ByteArray
    ): String {
        val bodyHash = sha256Hex(bodyBytes)
        val canonical = "$method\n$path\n$timestampSec\n$reqNonce\n$bodyHash".toByteArray(Charsets.UTF_8)
        return hmacSha256Hex(macKey, canonical)
    }

    private fun randomHex(byteCount: Int): String {
        val buf = ByteArray(byteCount)
        rng.nextBytes(buf)
        return toHex(buf)
    }

    private fun cacheKey(target: PairingTarget): String = "${target.host}:${target.port}:${target.secret}"

    private fun readEncryptedResponse(
        conn: HttpURLConnection,
        encKey: ByteArray,
        aad: ByteArray,
        maxWireBytes: Int = 4 * 1024 * 1024
    ): ByteArray {
        val encHdr = conn.getHeaderField(LAN_ENC_HEADER) ?: ""
        if (encHdr != LAN_ENC_VALUE) {
            throw SecurityException("Desktop response was not encrypted with LAN Sync v4")
        }
        val wire = conn.inputStream.use { stream ->
            val buf = java.io.ByteArrayOutputStream()
            val tmp = ByteArray(16 * 1024)
            var total = 0
            while (true) {
                val n = stream.read(tmp)
                if (n <= 0) break
                total += n
                if (total > maxWireBytes) throw IllegalStateException("Response exceeds size limit")
                buf.write(tmp, 0, n)
            }
            buf.toByteArray()
        }
        return aeadOpen(encKey, wire, aad)
    }

    private fun authenticate(target: PairingTarget, forceRefresh: Boolean = false): LanSession {
        val key = cacheKey(target)
        if (!forceRefresh) {
            sessionCache[key]?.let { return it }
        }
        val chalUrl = URL("http://${target.host}:${target.port}/pair/challenge")
        val chalConn = (chalUrl.openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 4000
            readTimeout = 8000
        }
        val serverNonce = try {
            val code = chalConn.responseCode
            if (code == 410) throw IllegalStateException("Pairing session expired on desktop")
            if (code != 200) throw IllegalStateException("Desktop returned HTTP $code")
            val body = chalConn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
            val obj = JSONObject(body)
            if (obj.optInt("v", 0) != LAN_PROTOCOL_VERSION) {
                throw SecurityException("Desktop does not support LAN Sync v4")
            }
            obj.getString("nonce")
        } finally {
            chalConn.disconnect()
        }

        val clientNonce = randomHex(16)
        val proof = computeAuthProof(target.secret, serverNonce, clientNonce)
        val (macKey, encKey) = deriveSessionKeys(target.secret, serverNonce, clientNonce)
        val authBytes = JSONObject().apply {
            put("nonce", serverNonce)
            put("clientNonce", clientNonce)
            put("proof", proof)
        }.toString().toByteArray(Charsets.UTF_8)

        val authUrl = URL("http://${target.host}:${target.port}/pair/auth")
        val authConn = (authUrl.openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 4000
            readTimeout = 8000
            setRequestProperty("Content-Type", "application/json; charset=utf-8")
            setFixedLengthStreamingMode(authBytes.size)
        }
        val sessionId = try {
            authConn.outputStream.use { it.write(authBytes) }
            val code = authConn.responseCode
            if (code == 403) throw SecurityException("Invalid pairing PIN")
            if (code == 410) throw IllegalStateException("Pairing session expired on desktop")
            if (code != 200) throw IllegalStateException("Desktop returned HTTP $code")
            val plain = readEncryptedResponse(authConn, encKey, authRespAad(serverNonce, clientNonce), 16 * 1024)
            JSONObject(String(plain, Charsets.UTF_8)).getString("sessionId")
        } finally {
            authConn.disconnect()
        }

        val session = LanSession(sessionId, macKey, encKey)
        sessionCache[key] = session
        return session
    }

    private fun applySignedHeaders(
        conn: HttpURLConnection,
        method: String,
        path: String,
        bodyBytes: ByteArray,
        session: LanSession
    ): Pair<String, String> {
        val ts = System.currentTimeMillis() / 1000L
        val tsStr = ts.toString()
        val reqNonce = randomHex(16)
        val sig = signRequest(method, path, ts, reqNonce, bodyBytes, session.macKey)
        conn.setRequestProperty("X-Diyar-Session", session.sessionId)
        conn.setRequestProperty("X-Diyar-Ts", tsStr)
        conn.setRequestProperty("X-Diyar-ReqNonce", reqNonce)
        conn.setRequestProperty("X-Diyar-Sig", sig)
        return tsStr to reqNonce
    }

    fun fetchPairInfo(target: PairingTarget): JSONObject {
        require(isPrivateLanHost(target.host)) { "Only private LAN IP addresses are allowed" }
        val path = "/pair/info"
        for (attempt in 0..1) {
            val session = authenticate(target, forceRefresh = attempt > 0)
            val url = URL("http://${target.host}:${target.port}$path")
            val conn = (url.openConnection() as HttpURLConnection).apply {
                requestMethod = "GET"
                connectTimeout = 4000
                readTimeout = 8000
            }
            val (tsStr, reqNonce) = applySignedHeaders(conn, "GET", path, ByteArray(0), session)
            try {
                val code = conn.responseCode
                if (code == 403 && attempt == 0) {
                    sessionCache.remove(cacheKey(target))
                    continue
                }
                if (code == 403) throw SecurityException("Invalid pairing PIN")
                if (code == 410) throw IllegalStateException("Pairing session expired on desktop")
                if (code != 200) throw IllegalStateException("Desktop returned HTTP $code")
                val plain = readEncryptedResponse(
                    conn,
                    session.encKey,
                    respAad("GET", path, session.sessionId, tsStr, reqNonce)
                )
                return JSONObject(String(plain, Charsets.UTF_8))
            } finally {
                conn.disconnect()
            }
        }
        throw SecurityException("Invalid pairing PIN")
    }

    fun downloadCustomTheme(
        target: PairingTarget,
        themeId: String,
        importer: CustomThemeImporter
    ): JSONObject {
        require(isPrivateLanHost(target.host)) { "Only private LAN IP addresses are allowed" }
        require(themeId.startsWith("custom-") && !themeId.contains('/') && !themeId.contains("..")) {
            "Invalid custom theme id"
        }
        val path = "/pair/theme/$themeId.deskland"
        for (attempt in 0..1) {
            val session = authenticate(target, forceRefresh = attempt > 0)
            val url = URL("http://${target.host}:${target.port}$path")
            val conn = (url.openConnection() as HttpURLConnection).apply {
                requestMethod = "GET"
                connectTimeout = 4000
                readTimeout = 30000
            }
            val (tsStr, reqNonce) = applySignedHeaders(conn, "GET", path, ByteArray(0), session)
            try {
                val code = conn.responseCode
                if (code == 403 && attempt == 0) {
                    sessionCache.remove(cacheKey(target))
                    continue
                }
                if (code == 403) throw SecurityException("Invalid pairing PIN")
                if (code == 410) throw IllegalStateException("Pairing session expired on desktop")
                if (code != 200) throw IllegalStateException("Theme download failed (HTTP $code)")
                val plainZip = readEncryptedResponse(
                    conn,
                    session.encKey,
                    respAad("GET", path, session.sessionId, tsStr, reqNonce),
                    maxWireBytes = MAX_THEME_ARCHIVE_WIRE_BYTES
                )
                return ByteArrayInputStream(plainZip).use { stream ->
                    importer.importStream(stream, "$themeId.deskland")
                }
            } finally {
                conn.disconnect()
            }
        }
        throw SecurityException("Invalid pairing PIN")
    }

    fun pushHandoff(
        target: PairingTarget,
        activeTheme: String,
        params: JSONObject?,
        impulseState: JSONObject?
    ): JSONObject {
        require(isPrivateLanHost(target.host)) { "Only private LAN IP addresses are allowed" }
        val payload = JSONObject().apply {
            put("activeTheme", activeTheme)
            if (params != null) put("params", params)
            if (impulseState != null) put("impulseState", impulseState)
        }
        val plainBytes = payload.toString().toByteArray(Charsets.UTF_8)
        require(plainBytes.size <= MAX_HANDOFF_BYTES) { "Handoff payload too large" }
        val path = "/pair/handoff"
        for (attempt in 0..1) {
            val session = authenticate(target, forceRefresh = attempt > 0)
            val ts = System.currentTimeMillis() / 1000L
            val tsStr = ts.toString()
            val reqNonce = randomHex(16)
            val wireBytes = aeadSeal(
                session.encKey,
                plainBytes,
                reqAad("POST", path, session.sessionId, tsStr, reqNonce)
            )
            val sig = signRequest("POST", path, ts, reqNonce, wireBytes, session.macKey)
            val url = URL("http://${target.host}:${target.port}$path")
            val conn = (url.openConnection() as HttpURLConnection).apply {
                requestMethod = "POST"
                doOutput = true
                connectTimeout = 4000
                readTimeout = 8000
                setRequestProperty("X-Diyar-Session", session.sessionId)
                setRequestProperty("X-Diyar-Ts", tsStr)
                setRequestProperty("X-Diyar-ReqNonce", reqNonce)
                setRequestProperty("X-Diyar-Sig", sig)
                setRequestProperty(LAN_ENC_HEADER, LAN_ENC_VALUE)
                setRequestProperty("Content-Type", "application/octet-stream")
                setFixedLengthStreamingMode(wireBytes.size)
            }
            try {
                conn.outputStream.use { it.write(wireBytes) }
                val code = conn.responseCode
                if (code == 403 && attempt == 0) {
                    sessionCache.remove(cacheKey(target))
                    continue
                }
                if (code == 403) throw SecurityException("Invalid pairing PIN")
                if (code == 410) throw IllegalStateException("Pairing session expired on desktop")
                if (code != 200) throw IllegalStateException("Desktop returned HTTP $code")
                val plainAck = readEncryptedResponse(
                    conn,
                    session.encKey,
                    respAad("POST", path, session.sessionId, tsStr, reqNonce),
                    maxWireBytes = 16 * 1024
                )
                return JSONObject(String(plainAck, Charsets.UTF_8))
            } finally {
                conn.disconnect()
            }
        }
        throw SecurityException("Invalid pairing PIN")
    }
}
