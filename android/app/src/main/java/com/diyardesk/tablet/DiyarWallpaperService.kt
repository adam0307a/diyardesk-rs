package com.diyardesk.tablet

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.provider.Settings
import android.service.wallpaper.WallpaperService
import android.util.Log
import android.view.MotionEvent
import android.view.Surface
import android.view.SurfaceHolder
import java.io.File

/**
 * Hardware-accelerated Android Tablet Live Wallpaper Service.
 *
 * Renders all built-in themes and imported GLSL/image themes natively via Rust + OpenGL ES 3.0
 * (`libdiyardesk_gl.so`) directly onto [WallpaperService.Engine]'s [SurfaceHolder] using EGL 1.4,
 * and renders imported video wallpapers via Android's hardware [android.media.MediaPlayer].
 */
class DiyarWallpaperService : WallpaperService() {

    companion object {
        private const val TAG = "DiyarWallpaperService"
    }

    override fun onCreateEngine(): Engine = TabletWallpaperEngine()

    inner class TabletWallpaperEngine : Engine(), ThemeStore.Listener {
        private val mainHandler = Handler(Looper.getMainLooper())
        private val store by lazy { DiyarAppState.store(this@DiyarWallpaperService) }
        private val importer by lazy { DiyarAppState.importer(this@DiyarWallpaperService) }

        // Active SurfaceHolder state
        private var currentHolder: SurfaceHolder? = null
        private var activeNativeSurface: Surface? = null

        // Native Rust + OpenGL ES 3.0 backend (built-in + custom GLSL/image themes)
        private var nativeRenderer: NativeGlWallpaperRenderer? = null
        private var nativeFailedForTheme: String? = null
        private var nativeRecoveryAttempts: Int = 0
        private var lastNativeParamKeys: Set<String> = emptySet()

        // Hardware MediaPlayer backend for imported video wallpapers
        private var nativeVideoPlayer: NativeVideoWallpaperPlayer? = null
        private var activeVideoSurface: Surface? = null
        private var videoFailedForTheme: String? = null

        private var loadedThemeId: String = ""
        private var surfaceW: Int = 1
        private var surfaceH: Int = 1
        private var engineVisible: Boolean = true
        private var screenOff: Boolean = false
        private var powerReceiverRegistered: Boolean = false

        private val powerReceiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context?, intent: Intent?) {
                when (intent?.action) {
                    Intent.ACTION_SCREEN_OFF -> screenOff = true
                    Intent.ACTION_SCREEN_ON, Intent.ACTION_USER_PRESENT -> screenOff = false
                }
                mainHandler.post { applyPowerAndPauseState() }
            }
        }

        private fun shouldUseNativeGl(themeId: String): Boolean {
            val customMeta = importer.findCustomTheme(themeId)
            return NativeGlProtocol.shouldUseNativeWallpaper(
                themeId = themeId,
                libLoaded = NativeGlBridge.isLibraryLoaded,
                failedTheme = nativeFailedForTheme,
                themeMeta = customMeta
            )
        }

        private fun resolveNativeVideoFile(themeId: String): File? {
            if (videoFailedForTheme == themeId) return null
            return importer.resolveCustomVideoFile(themeId)
        }

        private fun displayDensity(): Float {
            return resources.displayMetrics.density.coerceAtLeast(0.5f)
        }

        private fun isPowerSaveMode(): Boolean {
            val pm = getSystemService(Context.POWER_SERVICE) as? PowerManager
            return pm?.isPowerSaveMode == true
        }

        private fun isOnBattery(): Boolean {
            val bm = getSystemService(Context.BATTERY_SERVICE) as? BatteryManager
            return if (bm != null) !bm.isCharging else true
        }

        private fun isReducedMotion(): Boolean {
            return try {
                val scale = Settings.Global.getFloat(contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f)
                scale == 0f
            } catch (_: Exception) {
                false
            }
        }

        private fun shouldPause(): Boolean {
            if (!engineVisible || screenOff) return true
            if (!store.disableAutoPause && isPowerSaveMode()) return true
            return false
        }

        private fun applyPowerAndPauseState() {
            val paused = shouldPause()
            val onBattery = isOnBattery()
            val reducedMotion = isReducedMotion()

            nativeRenderer?.let { nr ->
                nr.setPowerState(store.qualityProfile, onBattery, reducedMotion)
                nr.setLowMode(store.lowMode)
                nr.setPaused(paused)
            }

            nativeVideoPlayer?.setPaused(paused)
        }

        override fun onCreate(surfaceHolder: SurfaceHolder) {
            super.onCreate(surfaceHolder)
            setTouchEventsEnabled(true)
            store.addListener(this)
            val filter = IntentFilter().apply {
                addAction(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED)
                addAction(Intent.ACTION_SCREEN_OFF)
                addAction(Intent.ACTION_SCREEN_ON)
                addAction(Intent.ACTION_USER_PRESENT)
            }
            try {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    registerReceiver(powerReceiver, filter, Context.RECEIVER_NOT_EXPORTED)
                } else {
                    @Suppress("DEPRECATION")
                    registerReceiver(powerReceiver, filter)
                }
                powerReceiverRegistered = true
            } catch (_: Exception) {
            }
        }

        override fun onDestroy() {
            if (powerReceiverRegistered) {
                try {
                    unregisterReceiver(powerReceiver)
                } catch (_: Exception) {
                }
                powerReceiverRegistered = false
            }
            store.removeListener(this)
            tearDownNative()
            tearDownVideo()
            currentHolder = null
            super.onDestroy()
        }

        override fun onSurfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
            super.onSurfaceChanged(holder, format, width, height)
            val newSurface = holder.surface
            if (newSurface != null && newSurface !== activeNativeSurface) {
                nativeFailedForTheme = null
                nativeRecoveryAttempts = 0
            }
            if (newSurface != null && newSurface !== activeVideoSurface) {
                videoFailedForTheme = null
            }
            currentHolder = holder
            surfaceW = width.coerceAtLeast(1)
            surfaceH = height.coerceAtLeast(1)
            syncRendererBackend(holder, surfaceW, surfaceH)
        }

        override fun onSurfaceDestroyed(holder: SurfaceHolder) {
            // Detach EGL / MediaPlayer synchronously BEFORE Android invalidates the underlying ANativeWindow.
            tearDownNative()
            tearDownVideo()
            if (currentHolder === holder) {
                currentHolder = null
            }
            super.onSurfaceDestroyed(holder)
        }

        override fun onVisibilityChanged(visible: Boolean) {
            engineVisible = visible
            if (visible) screenOff = false
            mainHandler.post { applyPowerAndPauseState() }
        }

        override fun onTouchEvent(event: MotionEvent) {
            super.onTouchEvent(event)
            nativeRenderer?.dispatchTouch(event.actionMasked, event.x, event.y)
        }

        override fun onSettingsChanged(store: ThemeStore) {
            mainHandler.post {
                val active = store.activeTheme
                if (nativeFailedForTheme != null && nativeFailedForTheme != active) {
                    nativeFailedForTheme = null
                    nativeRecoveryAttempts = 0
                }
                if (videoFailedForTheme != null && videoFailedForTheme != active) {
                    videoFailedForTheme = null
                }
                val holder = currentHolder ?: return@post
                if (shouldUseNativeGl(active)) {
                    val nr = nativeRenderer
                    if (nr != null) {
                        pushAllStateToNative(nr)
                    } else {
                        syncRendererBackend(holder, surfaceW, surfaceH)
                    }
                    return@post
                }

                val videoFile = resolveNativeVideoFile(active)
                if (videoFile != null) {
                    val vp = nativeVideoPlayer
                    if (vp != null && active == loadedThemeId && vp.file == videoFile) {
                        val speed = store.getParamsCopy(active).optDouble("speed", 1.0).toFloat()
                        vp.setSpeed(speed)
                        vp.setPaused(shouldPause())
                    } else {
                        syncRendererBackend(holder, surfaceW, surfaceH)
                    }
                    return@post
                }

                // Unsupported custom theme -> fall back cleanly to default native GL theme
                if (active != ThemeStore.DEFAULT_THEME) {
                    Log.w(TAG, "Theme '$active' is not a native OpenGL or video theme; falling back to ${ThemeStore.DEFAULT_THEME}")
                    store.setActiveTheme(ThemeStore.DEFAULT_THEME)
                }
            }
        }

        override fun onIconsChanged(store: ThemeStore) {
            mainHandler.post {
                nativeRenderer?.postJson(store.buildIconsMessage(surfaceW, surfaceH).toString())
            }
        }

        override fun onThemesRegistryChanged(store: ThemeStore) {
            onSettingsChanged(store)
        }

        private fun syncRendererBackend(holder: SurfaceHolder, width: Int, height: Int) {
            val active = store.activeTheme
            val surface = holder.surface
            if (surface == null || !surface.isValid) return

            if (shouldUseNativeGl(active)) {
                val existing = nativeRenderer
                if (existing != null && activeNativeSurface === surface) {
                    existing.resize(width, height, displayDensity())
                    pushAllStateToNative(existing)
                    return
                }
                tearDownVideo()
                tearDownNative()
                startNativeRenderer(surface, width, height)
                return
            }

            val videoFile = resolveNativeVideoFile(active)
            if (videoFile != null) {
                val existingVp = nativeVideoPlayer
                val speed = store.getParamsCopy(active).optDouble("speed", 1.0).toFloat()
                if (existingVp != null && loadedThemeId == active && existingVp.file == videoFile) {
                    activeVideoSurface = surface
                    existingVp.updateSurface(surface)
                    existingVp.setSpeed(speed)
                    existingVp.setPaused(shouldPause())
                    return
                }
                tearDownNative()
                tearDownVideo()
                startNativeVideo(active, videoFile, surface, speed)
                return
            }

            tearDownVideo()
            tearDownNative()
        }

        private fun currentParamKeySet(themeId: String): Set<String> {
            val obj = store.getParamsCopy(themeId)
            val keys = LinkedHashSet<String>()
            val it = obj.keys()
            while (it.hasNext()) {
                keys.add(it.next())
            }
            return keys
        }

        private fun buildNativeStateMessages(includeReset: Boolean): List<String> = buildList {
            val active = store.activeTheme
            add(NativeGlProtocol.buildThemeMessage(active).toString())
            val customMeta = importer.findCustomTheme(active)
            val customDir = importer.resolveCustomThemeDir(active)
            if (customMeta != null && customDir != null) {
                NativeGlProtocol.buildCustomGlMessage(customMeta, customDir)?.let {
                    add(it.toString())
                }
            }
            if (includeReset) {
                add("{\"t\":\"reset\"}")
            }
            add(NativeGlProtocol.buildLowModeMessage(store.lowMode).toString())
            add(store.buildWallpaperSettingsMessage().toString())
            add(store.buildIconsMessage(surfaceW, surfaceH).toString())
        }

        private fun pushAllStateToNative(nr: NativeGlWallpaperRenderer) {
            val active = store.activeTheme
            val themeChanged = active != loadedThemeId
            val currentKeys = currentParamKeySet(active)
            val needsReset = NativeGlProtocol.shouldSendReset(
                themeChanged = themeChanged,
                previousParamKeys = lastNativeParamKeys,
                currentParamKeys = currentKeys
            )
            loadedThemeId = active
            lastNativeParamKeys = currentKeys
            nr.setPowerState(store.qualityProfile, isOnBattery(), isReducedMotion())
            nr.setLowMode(store.lowMode)
            for (msg in buildNativeStateMessages(includeReset = needsReset)) {
                nr.postJson(msg)
            }
            nr.setPaused(shouldPause())
        }

        private fun startNativeRenderer(surface: Surface, width: Int, height: Int) {
            val startingTheme = store.activeTheme
            loadedThemeId = startingTheme
            lastNativeParamKeys = currentParamKeySet(startingTheme)
            activeNativeSurface = surface
            lateinit var renderer: NativeGlWallpaperRenderer
            renderer = NativeGlWallpaperRenderer(
                surface = surface,
                width = width,
                height = height,
                density = displayDensity(),
                initialMessages = buildNativeStateMessages(includeReset = false),
                initialPaused = shouldPause(),
                initialLowMode = store.lowMode,
                initialQualityProfile = store.qualityProfile,
                initialOnBattery = isOnBattery(),
                initialReducedMotion = isReducedMotion(),
                onError = { reason, recoverable ->
                    mainHandler.post {
                        if (nativeRenderer !== renderer) return@post
                        val holder = currentHolder
                        val holderSurface = holder?.surface
                        if (recoverable && nativeRecoveryAttempts < 1 && holderSurface != null && holderSurface.isValid) {
                            nativeRecoveryAttempts++
                            Log.w(TAG, "Native GL ES 3.0 transient loss for '$startingTheme': $reason; recreating EGL surface")
                            tearDownNative()
                            startNativeRenderer(holderSurface, surfaceW, surfaceH)
                            return@post
                        }
                        Log.e(TAG, "Native GL ES 3.0 failed for '$startingTheme': $reason")
                        nativeFailedForTheme = startingTheme
                        tearDownNative()
                    }
                }
            )
            nativeRenderer = renderer
            renderer.start()
        }

        private fun startNativeVideo(themeId: String, videoFile: File, surface: Surface, speed: Float) {
            loadedThemeId = themeId
            activeVideoSurface = surface
            lateinit var player: NativeVideoWallpaperPlayer
            player = NativeVideoWallpaperPlayer(
                file = videoFile,
                initialSurface = surface,
                initialPaused = shouldPause(),
                initialSpeed = speed,
                onError = { reason ->
                    mainHandler.post {
                        if (nativeVideoPlayer !== player) return@post
                        Log.e(TAG, "Hardware MediaPlayer failed for '$themeId': $reason")
                        videoFailedForTheme = themeId
                        tearDownVideo()
                    }
                }
            )
            nativeVideoPlayer = player
        }

        private fun tearDownVideo() {
            val vp = nativeVideoPlayer
            nativeVideoPlayer = null
            activeVideoSurface = null
            vp?.destroy()
        }

        private fun tearDownNative() {
            val nr = nativeRenderer
            nativeRenderer = null
            activeNativeSurface = null
            lastNativeParamKeys = emptySet()
            nr?.destroySync()
        }
    }
}
