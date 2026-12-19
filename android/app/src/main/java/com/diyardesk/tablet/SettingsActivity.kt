package com.diyardesk.tablet

import android.app.WallpaperManager
import android.content.ComponentName
import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.text.TextUtils
import android.view.Gravity
import android.view.ViewGroup
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import org.json.JSONObject

/**
 * Pure native Android tablet configuration UI backed by Rust + OpenGL ES 3.0.
 */
class SettingsActivity : AppCompatActivity(), ThemeStore.Listener {

    private lateinit var store: ThemeStore
    private lateinit var importer: CustomThemeImporter
    private lateinit var brandLabel: TextView
    private lateinit var contentHost: FrameLayout
    private var nativeSettings: NativeSettingsController? = null
    private var pendingExportPresetJson: String? = null

    private val importPicker = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@registerForActivityResult
        handlePickedThemeUri(uri)
    }

    private val exportPresetLauncher = registerForActivityResult(
        ActivityResultContracts.CreateDocument("application/json")
    ) { uri ->
        val json = pendingExportPresetJson
        pendingExportPresetJson = null
        if (uri == null || json == null) return@registerForActivityResult
        try {
            contentResolver.openOutputStream(uri)?.use { it.write(json.toByteArray(Charsets.UTF_8)) }
            Toast.makeText(this, "Preset exported", Toast.LENGTH_SHORT).show()
        } catch (t: Throwable) {
            val msg = t.message ?: "Export failed"
            Toast.makeText(this, msg, Toast.LENGTH_LONG).show()
        }
    }

    private val importPresetLauncher = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@registerForActivityResult
        try {
            val text = contentResolver.openInputStream(uri)?.use {
                it.bufferedReader(Charsets.UTF_8).readText()
            } ?: throw IllegalStateException("Cannot open preset file")
            val appliedId = store.applyPresetJson(text)
            nativeSettings?.refresh()
            Toast.makeText(this, "Preset applied: $appliedId", Toast.LENGTH_SHORT).show()
        } catch (t: Throwable) {
            Toast.makeText(this, t.message ?: "Preset import failed", Toast.LENGTH_LONG).show()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = DiyarAppState.store(this)
        importer = DiyarAppState.importer(this)
        store.addListener(this)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.parseColor("#0E1D19"))
        }

        // Top tablet action bar (two-row layout on narrow/split screens <600dp so brandLabel never squeezes contentHost to 0px)
        val compactBar = resources.configuration.screenWidthDp < 600
        val bar = LinearLayout(this).apply {
            orientation = if (compactBar) LinearLayout.VERTICAL else LinearLayout.HORIZONTAL
            setBackgroundColor(Color.parseColor("#132A24"))
            setPadding(24, 14, 24, 14)
            gravity = if (compactBar) Gravity.START else Gravity.CENTER_VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
        }

        brandLabel = TextView(this).apply {
            val suffix = if (NativeGlBridge.isLibraryLoaded) " · OpenGL ES 3.0" else ""
            text = getString(R.string.app_name) + " Tablet" + suffix
            setTextColor(Color.WHITE)
            textSize = 18f
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            layoutParams = if (compactBar) {
                LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { bottomMargin = 10 }
            } else {
                LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
            }
        }

        val btnIcons = Button(this).apply {
            text = getString(R.string.btn_icon_layout)
            isAllCaps = false
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            setTextColor(Color.WHITE)
            setBackgroundColor(Color.parseColor("#24594B"))
            if (compactBar) {
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
            }
            setOnClickListener { startActivity(Intent(this@SettingsActivity, IconLayoutActivity::class.java)) }
        }

        val btnWallpaper = Button(this).apply {
            text = getString(R.string.btn_set_wallpaper)
            isAllCaps = false
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            setTextColor(Color.WHITE)
            setBackgroundColor(Color.parseColor("#1F6F5B"))
            val lp = if (compactBar) {
                LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
            } else {
                LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT)
            }
            lp.marginStart = 12
            layoutParams = lp
            setOnClickListener { openLiveWallpaperChooser() }
        }

        bar.addView(brandLabel)
        if (compactBar) {
            val btnRow = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                )
            }
            btnRow.addView(btnIcons)
            btnRow.addView(btnWallpaper)
            bar.addView(btnRow)
        } else {
            bar.addView(btnIcons)
            bar.addView(btnWallpaper)
        }

        root.addView(bar)

        // Show non-blocking notice banner only if opened on a phone-sized (<600dp) screen
        if (resources.configuration.smallestScreenWidthDp < 600) {
            val banner = TextView(this).apply {
                text = getString(R.string.tablet_notice)
                setTextColor(Color.parseColor("#FFE4B8"))
                setBackgroundColor(Color.parseColor("#4D3518"))
                textSize = 12f
                setPadding(24, 10, 24, 10)
            }
            root.addView(banner)
        }

        contentHost = FrameLayout(this).apply {
            layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
        }
        root.addView(contentHost)
        ViewCompat.setOnApplyWindowInsetsListener(root) { v, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            insets
        }
        setContentView(root)

        mountNativeSettings()
    }

    override fun onResume() {
        super.onResume()
        nativeSettings?.setPollingActive(true)
        nativeSettings?.refresh()
    }

    override fun onPause() {
        nativeSettings?.setPollingActive(false)
        super.onPause()
    }

    override fun onDestroy() {
        store.removeListener(this)
        destroyNativeSettings()
        super.onDestroy()
    }

    override fun onThemesRegistryChanged(store: ThemeStore) {
        runOnUiThread {
            nativeSettings?.refresh()
        }
    }

    private fun mountNativeSettings() {
        contentHost.removeAllViews()
        val controller = NativeSettingsController(
            context = this,
            store = store,
            importer = importer,
            onImportTheme = { importPicker.launch(arrayOf("*/*")) },
            onRemoveTheme = { id -> removeCustomTheme(id) },
            onExportPreset = { launchExportPreset() },
            onImportPreset = { launchImportPreset() },
            isLiveWallpaperActive = { isDiyarWallpaperActive() },
            onOpenWallpaperPicker = { openLiveWallpaperChooser() },
            onOpenIconLayout = { startActivity(Intent(this, IconLayoutActivity::class.java)) }
        )
        nativeSettings = controller
        contentHost.addView(
            controller.rootView,
            FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        )
    }

    private fun destroyNativeSettings() {
        val ns = nativeSettings ?: return
        nativeSettings = null
        try {
            (ns.rootView.parent as? ViewGroup)?.removeView(ns.rootView)
        } catch (_: Exception) {
        }
        ns.destroy()
    }

    private fun removeCustomTheme(id: String) {
        if (importer.removeTheme(id)) {
            if (store.activeTheme == id) {
                store.setActiveTheme(ThemeStore.DEFAULT_THEME)
            } else {
                store.notifyThemesRegistryChanged()
            }
            nativeSettings?.refresh()
        }
    }

    private fun launchExportPreset(customPayload: JSONObject? = null) {
        val payload = customPayload ?: store.exportPresetJson()
        pendingExportPresetJson = payload.toString(2)
        val tid = payload.optString("theme", store.activeTheme).ifBlank { "diyardesk" }
        exportPresetLauncher.launch("$tid.deskland-preset")
    }

    private fun launchImportPreset() {
        importPresetLauncher.launch(arrayOf("application/json", "application/octet-stream", "*/*"))
    }

    private fun handlePickedThemeUri(uri: Uri) {
        val displayName = queryDisplayName(uri) ?: "imported.zip"
        try {
            val entry = contentResolver.openInputStream(uri)?.use { stream ->
                importer.importStream(stream, displayName)
            } ?: throw IllegalStateException("Cannot open selected file")
            val newId = entry.optString("id")
            store.setActiveTheme(newId)
            store.notifyThemesRegistryChanged()
            nativeSettings?.refresh()
        } catch (t: Throwable) {
            val err = t.message ?: "Import failed"
            Toast.makeText(this, err, Toast.LENGTH_LONG).show()
        }
    }

    private fun queryDisplayName(uri: Uri): String? {
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) return c.getString(0)
        }
        return uri.lastPathSegment
    }

    private fun isDiyarWallpaperActive(): Boolean {
        return try {
            val info = WallpaperManager.getInstance(this).wallpaperInfo
            info?.packageName == packageName
        } catch (_: Exception) {
            false
        }
    }

    private fun openLiveWallpaperChooser() {
        val component = ComponentName(this, DiyarWallpaperService::class.java)
        val direct = Intent(WallpaperManager.ACTION_CHANGE_LIVE_WALLPAPER).apply {
            putExtra(WallpaperManager.EXTRA_LIVE_WALLPAPER_COMPONENT, component)
        }
        try {
            startActivity(direct)
        } catch (_: Exception) {
            try {
                startActivity(Intent(WallpaperManager.ACTION_LIVE_WALLPAPER_CHOOSER))
            } catch (_: Exception) {
                Toast.makeText(this, R.string.toast_wallpaper_picker_unavailable, Toast.LENGTH_LONG).show()
            }
        }
    }
}
