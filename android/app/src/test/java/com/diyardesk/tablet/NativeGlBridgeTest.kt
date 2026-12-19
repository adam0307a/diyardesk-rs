package com.diyardesk.tablet

import android.view.MotionEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class NativeGlBridgeTest {

    @Test
    fun recognizesAllBuiltInNativeThemesIncludingNewOnes() {
        val expected = listOf(
            "papercut",
            "meadow",
            "beach",
            "desert",
            "aurora",
            "polarnight",
            "istanbul",
            "liquidglass",
            "studio-glass",
            "voxelcraft",
            "cat-shore",
            "persephone",
            "eye-within-words",
            "cosmic-eye",
            "ascii-clownfish",
            "ascii-jellyfish",
            "ascii-shark",
            "ascii-lotus",
            "ascii-cat-knight",
            "turkish-flag",
            "lull-focus"
        )
        for (id in expected) {
            assertTrue("Expected native GL theme: $id", NativeGlBridge.isNativeTheme(id))
            assertTrue("Expected case-insensitive match: $id", NativeGlBridge.isNativeTheme(id.uppercase()))
        }
        assertFalse(NativeGlBridge.isNativeTheme(""))
        assertFalse(NativeGlBridge.isNativeTheme("custom-my-html-1234"))
        assertFalse(NativeGlBridge.isNativeTheme("custom-video-abcd"))
    }

    @Test
    fun fallbackThemeListMatchesRustNativeGlThemes() {
        val candidates = listOf(
            File("../../native/diyardesk-gl/src/theme_registry.rs"),
            File("../native/diyardesk-gl/src/theme_registry.rs"),
            File("native/diyardesk-gl/src/theme_registry.rs"),
            File("../../native/diyardesk-gl/src/lib.rs"),
            File("../native/diyardesk-gl/src/lib.rs"),
            File("native/diyardesk-gl/src/lib.rs"),
        )
        val rustLib = candidates.firstOrNull { it.isFile } ?: return
        val src = rustLib.readText(Charsets.UTF_8)
        val block = Regex("""pub const NATIVE_GL_THEMES:\s*&\[&str\]\s*=\s*&\[(.*?)];""", RegexOption.DOT_MATCHES_ALL)
            .find(src)
            ?.groupValues
            ?.get(1)
            ?: throw AssertionError("NATIVE_GL_THEMES not found in ${rustLib.path}")
        val rustThemes = Regex(""""([^"]+)"""")
            .findAll(block)
            .map { it.groupValues[1].trim().lowercase() }
            .toSet()

        assertEquals(
            "Kotlin FALLBACK_NATIVE_GL_THEMES drifted from Rust NATIVE_GL_THEMES",
            rustThemes,
            NativeGlBridge.FALLBACK_NATIVE_GL_THEMES
        )
    }

    @Test
    fun framePacingRespectsQualityBatteryAndReducedMotion() {
        assertEquals(62L, NativeGlProtocol.targetFrameIntervalMs("balanced", lowMode = true, onBattery = false, reducedMotion = false))
        assertEquals(62L, NativeGlProtocol.targetFrameIntervalMs("high", lowMode = false, onBattery = false, reducedMotion = true))
        assertEquals(62L, NativeGlProtocol.targetFrameIntervalMs("eco", lowMode = false, onBattery = false, reducedMotion = false))
        assertEquals(33L, NativeGlProtocol.targetFrameIntervalMs("balanced", lowMode = false, onBattery = false, reducedMotion = false))
        assertEquals(33L, NativeGlProtocol.targetFrameIntervalMs("high", lowMode = false, onBattery = true, reducedMotion = false))
        assertEquals(16L, NativeGlProtocol.targetFrameIntervalMs("high", lowMode = false, onBattery = false, reducedMotion = false))
    }

    @Test
    fun mapsMotionActionsAndFormatsJsonMessages() {
        assertEquals(NativeGlProtocol.POINTER_MOVE, NativeGlProtocol.mapMotionActionToPointerKind(MotionEvent.ACTION_MOVE))
        assertEquals(NativeGlProtocol.POINTER_DOWN, NativeGlProtocol.mapMotionActionToPointerKind(MotionEvent.ACTION_DOWN))
        assertEquals(NativeGlProtocol.POINTER_UP, NativeGlProtocol.mapMotionActionToPointerKind(MotionEvent.ACTION_UP))
        assertEquals(NativeGlProtocol.POINTER_LEAVE, NativeGlProtocol.mapMotionActionToPointerKind(MotionEvent.ACTION_CANCEL))
        assertEquals(-1, NativeGlProtocol.mapMotionActionToPointerKind(999))

        val themeMsg = NativeGlProtocol.buildThemeMessage("cosmic-eye")
        assertEquals("theme", themeMsg.getString("t"))
        assertEquals("cosmic-eye", themeMsg.getString("id"))

        val lowMsg = NativeGlProtocol.buildLowModeMessage(true)
        assertEquals("lowMode", lowMsg.getString("t"))
        assertTrue(lowMsg.getBoolean("v"))

        val pauseMsg = NativeGlProtocol.buildPauseMessage(false)
        assertEquals("pause", pauseMsg.getString("t"))
        assertFalse(pauseMsg.getBoolean("v"))
    }

    @Test
    fun resetDecisionAvoidsSpuriousResetsAndDetectsKeyRemoval() {
        // Default params on same theme (resize, lowMode, qualityProfile) must NOT send reset
        assertFalse(NativeGlProtocol.shouldSendReset(false, emptySet(), emptySet()))
        // Adding or updating a param on same theme must NOT send reset
        assertFalse(NativeGlProtocol.shouldSendReset(false, setOf("speed"), setOf("speed", "scale")))
        // Theme switch MUST send reset
        assertTrue(NativeGlProtocol.shouldSendReset(true, emptySet(), emptySet()))
        // Full reset (all keys cleared) MUST send reset
        assertTrue(NativeGlProtocol.shouldSendReset(false, setOf("speed", "scale"), emptySet()))
        // Removing a single key while another remains MUST send reset
        assertTrue(NativeGlProtocol.shouldSendReset(false, setOf("speed", "scale"), setOf("scale")))
    }

    @Test
    fun wallpaperRoutingSupportsBuiltInAndCustomGlslThemes() {
        val customGlMeta = org.json.JSONObject().apply {
            put("engine", "opengl-glsl")
            put("entry", "main.frag")
            put("textures", org.json.JSONArray().put("media.png"))
        }
        val customVideoMeta = org.json.JSONObject().apply {
            put("engine", "native-video")
            put("entry", "media.mp4")
        }

        // Built-in themes run natively when library is loaded
        assertTrue(NativeGlProtocol.shouldUseNativeWallpaper("papercut", libLoaded = true, failedTheme = null))
        assertTrue(NativeGlProtocol.shouldUseNativeWallpaper("cosmic-eye", libLoaded = true, failedTheme = null))
        // Custom GLSL themes run via native OpenGL ES 3.0 engine
        assertTrue(NativeGlProtocol.shouldUseNativeWallpaper("custom-shader-1", libLoaded = true, failedTheme = null, themeMeta = customGlMeta))
        // Native video themes route to MediaPlayer (not GL engine)
        assertFalse(NativeGlProtocol.shouldUseNativeWallpaper("custom-video-1", libLoaded = true, failedTheme = null, themeMeta = customVideoMeta))
        // Unknown custom theme without GL meta does not route to GL
        assertFalse(NativeGlProtocol.shouldUseNativeWallpaper("custom-unknown-1", libLoaded = true, failedTheme = null))
        // Failed theme does not re-enter GL immediately
        assertFalse(NativeGlProtocol.shouldUseNativeWallpaper("papercut", libLoaded = true, failedTheme = "papercut"))
        // Missing native library returns false
        assertFalse(NativeGlProtocol.shouldUseNativeWallpaper("cosmic-eye", libLoaded = false, failedTheme = null))

        val msg = NativeGlProtocol.buildCustomGlMessage(customGlMeta, File("/tmp/custom-shader-1"))
        assertTrue(msg != null)
        assertEquals("customGl", msg!!.getString("t"))
        assertEquals("opengl-glsl", msg.getString("engine"))
        assertEquals("main.frag", msg.getString("entry"))
        assertEquals("media.png", msg.getJSONArray("textures").getString(0))
    }
}
