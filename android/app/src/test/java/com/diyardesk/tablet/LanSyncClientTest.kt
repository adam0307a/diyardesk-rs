package com.diyardesk.tablet

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LanSyncClientTest {

    private val testSecret = "0123456789abcdef0123456789abcdef"

    @Test
    fun allowsOnlyPrivateLanHosts() {
        assertTrue(LanSyncClient.isPrivateLanHost("192.168.1.42"))
        assertTrue(LanSyncClient.isPrivateLanHost("10.0.0.5"))
        assertTrue(LanSyncClient.isPrivateLanHost("172.16.0.1"))
        assertTrue(LanSyncClient.isPrivateLanHost("172.31.255.254"))
        assertTrue(LanSyncClient.isPrivateLanHost("127.0.0.1"))

        assertFalse(LanSyncClient.isPrivateLanHost("8.8.8.8"))
        assertFalse(LanSyncClient.isPrivateLanHost("172.32.0.1"))
        assertFalse(LanSyncClient.isPrivateLanHost("192.169.1.1"))
        assertFalse(LanSyncClient.isPrivateLanHost("example.com"))
        assertFalse(LanSyncClient.isPrivateLanHost("999.1.1.1"))
    }

    @Test
    fun parsesPairingUriAndRejectsWeakPins() {
        val fromUri = LanSyncClient.parsePairingInput(
            "diyardesk://pair?host=192.168.1.12&port=51234&secret=$testSecret&v=4"
        )
        assertNotNull(fromUri)
        assertEquals("192.168.1.12", fromUri!!.host)
        assertEquals(51234, fromUri.port)
        assertEquals(testSecret, fromUri.secret)

        val grouped = "0123-4567-89ab-cdef-0123-4567-89AB-CDEF"
        val fromHostPort = LanSyncClient.parsePairingInput("10.0.1.9:55100", grouped)
        assertNotNull(fromHostPort)
        assertEquals("10.0.1.9", fromHostPort!!.host)
        assertEquals(55100, fromHostPort.port)
        assertEquals(testSecret, fromHostPort.secret)

        // Public host, invalid port, and weak 4/6-digit PINs must all be rejected
        assertNull(LanSyncClient.parsePairingInput("diyardesk://pair?host=8.8.8.8&port=51234&secret=$testSecret"))
        assertNull(LanSyncClient.parsePairingInput("192.168.1.12:80", testSecret))
        assertNull(LanSyncClient.parsePairingInput("192.168.1.12:51234", "4821"))
        assertNull(LanSyncClient.parsePairingInput("192.168.1.12:51234", "482193"))
    }

    @Test
    fun computesDomainSeparatedV4KeysAndAesGcmRoundTrip() {
        val nonce = "aabbccddeeff00112233445566778899"
        val clientNonce = "0102030405060708090a0b0c0d0e0f10"
        val proof1 = LanSyncClient.computeAuthProof(testSecret, nonce, clientNonce)
        val proof2 = LanSyncClient.computeAuthProof(testSecret, nonce, clientNonce)
        assertEquals(64, proof1.length)
        assertEquals(proof1, proof2)

        val (macKey, encKey) = LanSyncClient.deriveSessionKeys(testSecret, nonce, clientNonce)
        assertEquals(32, macKey.size)
        assertEquals(32, encKey.size)
        assertFalse(macKey.contentEquals(encKey))

        val sigGet = LanSyncClient.signRequest("GET", "/pair/info", 1700000000L, "deadbeef01020304", ByteArray(0), macKey)
        val sigPost = LanSyncClient.signRequest("POST", "/pair/handoff", 1700000000L, "deadbeef01020304", "{}".toByteArray(Charsets.UTF_8), macKey)
        assertEquals(64, sigGet.length)
        assertEquals(64, sigPost.length)
        assertFalse(sigGet == sigPost)

        val iv = byteArrayOf(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12)
        val aad = LanSyncClient.authRespAad(nonce, clientNonce)
        val pt = """{"ok":true,"v":4}""".toByteArray(Charsets.UTF_8)
        val wire = LanSyncClient.aeadSealWithIv(encKey, iv, pt, aad)
        assertEquals(12 + pt.size + 16, wire.size)
        assertEquals("421aa29f79b66f99417c6f71ed239a61c066619ac6247639666c86e026706503", LanSyncClient.toHex(macKey))
        assertEquals("81c2e1e337ba4a633d8ab4056ec38564b6411a01c3c27589d3ab763ebc64887e", LanSyncClient.toHex(encKey))
        assertEquals(
            "0102030405060708090a0b0c2d49fb4267f9f7ba1028516808a769ec03d2ed7128ea5782b8413b58512c6bbe50",
            LanSyncClient.toHex(wire)
        )
        assertArrayEquals(pt, LanSyncClient.aeadOpen(encKey, wire, aad))

        var failed = false
        try {
            LanSyncClient.aeadOpen(encKey, wire, "wrong-aad".toByteArray(Charsets.UTF_8))
        } catch (_: Exception) {
            failed = true
        }
        assertTrue("wrong AAD must fail decryption", failed)
    }
}
