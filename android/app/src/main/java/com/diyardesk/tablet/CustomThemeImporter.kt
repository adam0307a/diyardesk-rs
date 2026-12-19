package com.diyardesk.tablet

import org.json.JSONArray
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.File
import java.io.FileOutputStream
import java.io.InputStream
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Locale
import java.util.UUID
import java.util.zip.ZipInputStream

/**
 * Custom theme validator, package importer and merged themes.json builder for Android.
 * Supports native OpenGL GLSL shaders (.glsl/.frag), native image wallpapers (rendered via GLSL),
 * native hardware video wallpapers (.mp4/.webm/.mkv/.mov), and native .zip/.deskland packages.
 */
class CustomThemeImporter(private val customThemesRoot: File) {

    private val registryFile = File(customThemesRoot, "registry.json")

    init {
        customThemesRoot.mkdirs()
    }

    fun loadCustomThemes(): List<JSONObject> {
        if (!registryFile.exists()) return emptyList()
        return try {
            val arr = JSONArray(registryFile.readText(Charsets.UTF_8))
            buildList {
                for (i in 0 until arr.length()) {
                    arr.optJSONObject(i)?.let { add(it) }
                }
            }
        } catch (_: Exception) {
            emptyList()
        }
    }

    private fun saveCustomThemes(entries: List<JSONObject>) {
        customThemesRoot.mkdirs()
        val arr = JSONArray()
        for (e in entries) arr.put(e)
        registryFile.writeText(arr.toString(2), Charsets.UTF_8)
    }

    fun mergedThemesJson(builtInThemesJson: String): String {
        val root = JSONObject(builtInThemesJson)
        val themes = root.optJSONArray("themes") ?: JSONArray()
        for (custom in loadCustomThemes()) {
            themes.put(custom)
        }
        root.put("themes", themes)
        return root.toString()
    }

    fun findCustomTheme(themeId: String): JSONObject? {
        if (!themeId.startsWith("custom-")) return null
        return loadCustomThemes().firstOrNull { it.optString("id") == themeId }
    }

    fun resolveCustomThemeDir(themeId: String): File? {
        if (!themeId.startsWith("custom-") || themeId.contains('/') || themeId.contains('\\')) return null
        val dir = resolveCustomAsset(themeId)
        return if (dir != null && dir.isDirectory) dir else null
    }

    fun importStream(input: InputStream, originalFileName: String): JSONObject {
        val cleanName = originalFileName.substringAfterLast('/').substringAfterLast('\\').ifBlank { "theme.zip" }
        var ext = cleanName.substringAfterLast('.', "").lowercase(Locale.US)
        val buffered = BufferedInputStream(input, 16384)
        if (ext !in SUPPORTED_EXTS) {
            buffered.mark(64)
            val head = ByteArray(64)
            val n = buffered.read(head)
            buffered.reset()
            if (n >= 4 && head[0] == 0x50.toByte() && head[1] == 0x4B.toByte() &&
                (head[2] == 0x03.toByte() || head[2] == 0x05.toByte() || head[2] == 0x07.toByte())
            ) {
                ext = "zip"
            }
        }
        val baseTitle = cleanName.substringBeforeLast('.').ifBlank { "Custom Theme" }
        val id = "custom-${slugify(baseTitle).take(24)}-${UUID.randomUUID().toString().take(8)}"
        val destDir = File(customThemesRoot, id)
        if (!destDir.mkdirs() && !destDir.isDirectory) {
            throw IllegalStateException("Cannot create theme directory")
        }

        try {
            val entry = when (ext) {
                "zip", "deskland" -> importZipPackage(buffered, destDir, id, baseTitle)
                "glsl", "frag" -> importSingleShader(buffered, destDir, id, baseTitle)
                in IMAGE_EXTS -> importImageWallpaper(buffered, cleanName, destDir, id, baseTitle)
                in VIDEO_EXTS -> importVideoWallpaper(buffered, cleanName, destDir, id, baseTitle)
                else -> throw IllegalArgumentException("Unsupported format: .$ext (supported: .zip, .deskland, .glsl, .frag, images, videos)")
            }
            val current = loadCustomThemes().toMutableList()
            current.add(entry)
            saveCustomThemes(current)
            return entry
        } catch (t: Throwable) {
            destDir.deleteRecursively()
            throw t
        }
    }

    fun removeTheme(themeId: String): Boolean {
        if (!themeId.startsWith("custom-")) return false
        val current = loadCustomThemes()
        val filtered = current.filterNot { it.optString("id") == themeId }
        if (filtered.size == current.size) return false
        saveCustomThemes(filtered)
        val targetDir = resolveCustomAsset(themeId)
        if (targetDir != null && targetDir.exists()) {
            targetDir.deleteRecursively()
        }
        return true
    }

    fun resolveCustomVideoFile(themeId: String): File? {
        if (!themeId.startsWith("custom-")) return null
        val entry = findCustomTheme(themeId) ?: return null
        val engine = entry.optString("engine", "")
        val mediaType = entry.optString("mediaType", "")
        val mediaFile = entry.optString("mediaFile", "").ifBlank {
            if (engine == "native-video") entry.optString("entry", "") else ""
        }
        if ((engine == "native-video" || mediaType == "video") && mediaFile.isNotBlank()) {
            val resolved = resolveCustomAsset("$themeId/$mediaFile")
            if (resolved != null && resolved.isFile) return resolved
        }
        return null
    }

    fun resolveCustomAsset(subPath: String): File? {
        val trimmed = subPath.trimStart('/')
        if (trimmed.isEmpty()) return null
        val rootCanonical = customThemesRoot.canonicalFile
        val target = File(rootCanonical, trimmed).canonicalFile
        val rootPrefix = rootCanonical.path + File.separator
        return if (target == rootCanonical || target.path.startsWith(rootPrefix)) target else null
    }

    private fun importSingleShader(input: InputStream, destDir: File, id: String, fallbackName: String): JSONObject {
        val shaderFile = File(destDir, "main.frag")
        copyLimited(input, shaderFile, 2L * 1024L * 1024L)
        val bytes = shaderFile.readBytes()
        if (bytes.isEmpty() || bytes.any { it == 0.toByte() }) {
            throw IllegalArgumentException("Shader file is empty or corrupted")
        }
        val title = fallbackName.take(60)
        val groups = JSONArray().put(
            JSONObject().apply {
                put("name", "Shader")
                put(
                    "params",
                    JSONArray()
                        .put(JSONObject().put("key", "speed").put("label", "Speed").put("min", 0.1).put("max", 3.0).put("step", 0.05).put("default", 1.0).put("format", "times"))
                        .put(JSONObject().put("key", "brightness").put("label", "Brightness").put("min", 0.4).put("max", 1.4).put("step", 0.01).put("default", 1.0).put("format", "percent"))
                )
            }
        )
        return buildEntry(
            id = id,
            name = title,
            desc = "Imported OpenGL GLSL fragment shader",
            engine = "opengl-glsl",
            entry = "main.frag",
            adaptive = true,
            groups = groups,
            thumb = "radial-gradient(circle at 28% 35%, rgba(168,95,255,0.52) 0%, transparent 50%), radial-gradient(circle at 75% 68%, rgba(72,210,255,0.42) 0%, transparent 48%), linear-gradient(150deg, #131126 0%, #1d2642 55%, #111829 100%)"
        ).apply {
            put("memoryTier", "light")
        }
    }

    private fun importZipPackage(input: InputStream, destDir: File, id: String, fallbackName: String): JSONObject {
        var totalBytes = 0L
        var fileCount = 0
        val buffer = ByteArray(16384)
        val destCanonical = destDir.canonicalFile
        val destPrefix = destCanonical.path + File.separator

        val tmpZip = File.createTempFile("diyardesk-import-", ".zip", customThemesRoot)
        try {
            FileOutputStream(tmpZip).use { fos ->
                var compressedBytes = 0L
                while (true) {
                    val n = input.read(buffer)
                    if (n <= 0) break
                    compressedBytes += n
                    if (compressedBytes > MAX_ARCHIVE_BYTES) {
                        throw IllegalArgumentException("Archive exceeds 150 MB limit")
                    }
                    fos.write(buffer, 0, n)
                }
            }
            if (containsZipSymlink(tmpZip)) {
                throw IllegalArgumentException("Archive contains unsupported symbolic link")
            }

            ZipInputStream(BufferedInputStream(tmpZip.inputStream())).use { zis ->
                while (true) {
                    val ze = zis.nextEntry ?: break
                    val rawName = ze.name.replace('\\', '/')
                    if (rawName.startsWith("/") || rawName.contains("..") || rawName.startsWith("./..") || rawName.contains(':')) {
                        throw IllegalArgumentException("Unsafe archive path: ${ze.name}")
                    }
                    val cleanRel = rawName.trimStart('/')
                    if (cleanRel.isEmpty()) {
                        zis.closeEntry()
                        continue
                    }
                    val firstSeg = cleanRel.substringBefore('/')
                    if (firstSeg.equals("__MACOSX", ignoreCase = true)) {
                        zis.closeEntry()
                        continue
                    }

                    val outFile = File(destCanonical, cleanRel).canonicalFile
                    if (!outFile.path.startsWith(destPrefix) && outFile != destCanonical) {
                        throw IllegalArgumentException("Zip-slip traversal detected: ${ze.name}")
                    }

                    if (ze.isDirectory) {
                        outFile.mkdirs()
                    } else {
                        if (!isAllowedArchiveMember(outFile.name)) {
                            throw IllegalArgumentException("Unsupported file type in theme archive: ${ze.name}")
                        }
                        fileCount++
                        if (fileCount > MAX_ARCHIVE_FILES) {
                            throw IllegalArgumentException("Archive exceeds maximum $MAX_ARCHIVE_FILES files")
                        }
                        outFile.parentFile?.mkdirs()
                        FileOutputStream(outFile).use { fos ->
                            while (true) {
                                val n = zis.read(buffer)
                                if (n <= 0) break
                                totalBytes += n
                                if (totalBytes > MAX_ARCHIVE_BYTES) {
                                    throw IllegalArgumentException("Archive exceeds 150 MB limit")
                                }
                                fos.write(buffer, 0, n)
                            }
                        }
                    }
                    zis.closeEntry()
                }
            }
        } finally {
            tmpZip.delete()
        }

        // Flatten single wrapping directory if present
        val children = destDir.listFiles()?.filter { it.name != "__MACOSX" } ?: emptyList()
        if (children.size == 1 && children[0].isDirectory) {
            val wrapper = children[0]
            wrapper.listFiles()?.forEach { inner ->
                inner.renameTo(File(destDir, inner.name))
            }
            wrapper.deleteRecursively()
        }

        val manifestFile = listOf("manifest.json", "theme.json").map { File(destDir, it) }.firstOrNull { it.isFile }
        val manifest = manifestFile?.let {
            try { JSONObject(it.readText(Charsets.UTF_8)) } catch (_: Exception) { null }
        }
        val livelyInfo = File(destDir, "LivelyInfo.json").takeIf { it.isFile }?.let {
            try { JSONObject(it.readText(Charsets.UTF_8)) } catch (_: Exception) { null }
        }
        val livelyProps = File(destDir, "LivelyProperties.json").takeIf { it.isFile }?.let {
            try { JSONObject(it.readText(Charsets.UTF_8)) } catch (_: Exception) { null }
        }

        val requestedEntry = listOf("shader", "fragment", "entry", "main", "file", "video")
            .firstNotNullOfOrNull { k -> manifest?.optString(k)?.trim()?.ifBlank { null } }
            ?: livelyInfo?.optString("FileName")?.trim()?.ifBlank { null }

        val declaredEngine = manifest?.optString("engine")?.trim()?.lowercase(Locale.US) ?: ""
        var resolvedEngine: String? = null
        var resolvedEntry: String? = null

        if (requestedEntry != null) {
            val cleanEntry = requestedEntry.trimStart('/').replace('\\', '/')
            val entryFile = File(destDir, cleanEntry).canonicalFile
            val entryExt = entryFile.extension.lowercase(Locale.US)
            if (entryFile.path.startsWith(destPrefix) && entryFile.isFile) {
                when {
                    entryExt in SHADER_EXTS -> {
                        resolvedEngine = "opengl-glsl"
                        resolvedEntry = cleanEntry
                    }
                    entryExt in VIDEO_EXTS -> {
                        resolvedEngine = "native-video"
                        resolvedEntry = cleanEntry
                    }
                }
            }
        }

        if (resolvedEntry == null && declaredEngine != "native-video") {
            val preferred = listOf("main.frag", "shader.frag", "main.glsl", "shader.glsl")
            val found = preferred.firstOrNull { File(destDir, it).isFile }
                ?: destDir.walkTopDown()
                    .filter { it.isFile && it.extension.lowercase(Locale.US) in SHADER_EXTS }
                    .sortedBy { it.path }
                    .firstOrNull()
                    ?.relativeTo(destDir)?.path?.replace(File.separatorChar, '/')
            if (found != null) {
                resolvedEngine = "opengl-glsl"
                resolvedEntry = found
            }
        }

        if (resolvedEntry == null) {
            val foundVid = destDir.walkTopDown()
                .filter { it.isFile && it.extension.lowercase(Locale.US) in VIDEO_EXTS }
                .sortedBy { it.path }
                .firstOrNull()
                ?.relativeTo(destDir)?.path?.replace(File.separatorChar, '/')
            if (foundVid != null) {
                resolvedEngine = "native-video"
                resolvedEntry = foundVid
            }
        }

        if (resolvedEngine == null || resolvedEntry == null) {
            throw IllegalArgumentException(
                "Archive contains no native GLSL shader (.glsl/.frag) or video file (HTML themes are not supported)"
            )
        }

        val name = (manifest?.optString("name")?.ifBlank { null }
            ?: manifest?.optString("title")?.ifBlank { null }
            ?: livelyInfo?.optString("Title")?.ifBlank { null }
            ?: fallbackName).take(60)
        val desc = manifest?.optString("desc")?.ifBlank { null }
            ?: manifest?.optString("description")?.ifBlank { null }
            ?: livelyInfo?.optString("Desc")?.ifBlank { null }
            ?: if (resolvedEngine == "native-video") "Imported native video wallpaper" else "Imported OpenGL GLSL shader theme"
        val adaptive = manifest?.optBoolean("adaptive", resolvedEngine != "native-video") ?: (resolvedEngine != "native-video")
        val thumbSpec = listOf("thumb", "thumbnail", "preview")
            .firstNotNullOfOrNull { k -> manifest?.optString(k)?.trim()?.ifBlank { null } }
            ?: livelyInfo?.optString("Thumbnail")?.trim()?.ifBlank { null }
        val thumbCss = findArchiveThumb(destDir, id, thumbSpec)
        val sanitizedGroups = sanitizeGroups(manifest?.optJSONArray("groups"))
        val groups = when {
            sanitizedGroups.length() > 0 -> sanitizedGroups
            manifest?.opt("settings") != null -> groupsFromSettings(manifest.opt("settings"))
            livelyProps != null -> groupsFromSettings(livelyProps)
            else -> JSONArray()
        }

        val obj = buildEntry(
            id = id,
            name = name,
            desc = desc,
            engine = resolvedEngine,
            entry = resolvedEntry,
            adaptive = adaptive,
            groups = groups,
            thumb = thumbCss
        )
        if (resolvedEngine == "opengl-glsl") {
            val rawVert = manifest?.optString("vert")?.trim()?.ifBlank { null }
                ?: manifest?.optString("vertex")?.trim()?.ifBlank { null }
            if (rawVert != null) {
                val cleanVert = rawVert.trimStart('/').replace('\\', '/')
                val vf = File(destDir, cleanVert).canonicalFile
                if (vf.path.startsWith(destPrefix) && vf.isFile && vf.extension.lowercase(Locale.US) in setOf("vert", "glsl")) {
                    obj.put("vert", cleanVert)
                }
            }
            val rawTex = manifest?.optJSONArray("textures")
            if (rawTex != null && rawTex.length() > 0) {
                val texArr = JSONArray()
                for (i in 0 until minOf(4, rawTex.length())) {
                    val tp = rawTex.optString(i, "").trim().trimStart('/').replace('\\', '/')
                    if (tp.isEmpty()) continue
                    val tf = File(destDir, tp).canonicalFile
                    if (tf.path.startsWith(destPrefix) && tf.isFile && tf.extension.lowercase(Locale.US) in IMAGE_EXTS) {
                        texArr.put(tp)
                    }
                }
                if (texArr.length() > 0) obj.put("textures", texArr)
            }
            obj.put("memoryTier", "light")
        } else {
            obj.put("mediaType", "video")
            obj.put("mediaFile", resolvedEntry)
            obj.put("memoryTier", "light")
        }
        return obj
    }

    private fun findArchiveThumb(destDir: File, id: String, manifestThumb: String?): String {
        if (!manifestThumb.isNullOrBlank()) {
            val trimmed = manifestThumb.trim()
            if (trimmed.startsWith("radial-gradient", true) ||
                trimmed.startsWith("linear-gradient", true) ||
                trimmed.startsWith("#")
            ) {
                return trimmed
            }
            val rel = trimmed.trimStart('/')
            val destCanonical = destDir.canonicalFile
            val cand = File(destCanonical, rel).canonicalFile
            if (cand.path.startsWith(destCanonical.path + File.separator) && cand.isFile) {
                return "url(__custom/$id/$rel) center / cover no-repeat"
            }
        }
        val candidates = listOf(
            "thumb.webp", "thumb.png", "thumb.jpg",
            "preview.webp", "preview.png", "preview.jpg"
        )
        for (name in candidates) {
            if (File(destDir, name).isFile) {
                return "url(__custom/$id/$name) center / cover no-repeat"
            }
        }
        return DEFAULT_ARCHIVE_THUMB
    }

    private fun sanitizeColor(raw: Any?): String {
        val s = raw?.toString()?.trim() ?: ""
        if (Regex("^#[0-9a-fA-F]{6}$").matches(s)) return s.lowercase(Locale.US)
        if (Regex("^#[0-9a-fA-F]{3}$").matches(s)) {
            return "#${s[1]}${s[1]}${s[2]}${s[2]}${s[3]}${s[3]}".lowercase(Locale.US)
        }
        return "#4a90e2"
    }

    private fun sanitizeGroups(rawGroups: JSONArray?): JSONArray {
        val out = JSONArray()
        if (rawGroups == null) return out
        for (gi in 0 until rawGroups.length()) {
            val g = rawGroups.optJSONObject(gi) ?: continue
            val rawParams = g.optJSONArray("params") ?: continue
            val cleanParams = JSONArray()
            for (pi in 0 until rawParams.length()) {
                val p = rawParams.optJSONObject(pi) ?: continue
                val key = p.optString("key").trim()
                if (key.isEmpty() || !KEY_REGEX.matches(key)) continue
                val label = p.optString("label").trim().ifBlank { key }.take(48)
                val item = JSONObject().apply {
                    put("key", key)
                    put("label", label)
                }
                val hint = p.optString("hint").trim()
                if (hint.isNotEmpty()) item.put("hint", hint.take(180))

                if (p.optString("type").trim().lowercase(Locale.US) == "color") {
                    item.put("type", "color")
                    val cDef = if (p.has("default")) p.opt("default") else p.opt("value")
                    item.put("default", sanitizeColor(cDef))
                    cleanParams.put(item)
                    continue
                }

                val rawOpts = p.optJSONArray("options")
                if (rawOpts != null && rawOpts.length() > 0) {
                    val opts = JSONArray()
                    val vals = JSONArray()
                    var hasObjOpts = false
                    val limit = minOf(8, rawOpts.length())
                    for (oi in 0 until limit) {
                        val o = rawOpts.opt(oi)
                        if (o is JSONObject) {
                            hasObjOpts = true
                            val vv = if (o.has("value")) o.opt("value") else o.opt("label")
                            val lbl = o.optString("label").ifBlank { vv?.toString() ?: "" }.take(48)
                            opts.put(lbl)
                            vals.put(vv)
                        } else if (o != null) {
                            opts.put(o.toString().take(48))
                        }
                    }
                    val rawVals = p.optJSONArray("values")
                    if (!hasObjOpts && rawVals != null && rawVals.length() >= opts.length()) {
                        for (vi in 0 until opts.length()) vals.put(rawVals.opt(vi))
                    }
                    if (opts.length() == 0) continue
                    item.put("options", opts)
                    val rawDef = if (p.has("default")) p.opt("default") else null
                    if (vals.length() > 0) {
                        item.put("values", vals)
                        var matched: Any? = vals.opt(0)
                        var found = false
                        if (rawDef != null && rawDef !== JSONObject.NULL) {
                            for (vi in 0 until vals.length()) {
                                val v = vals.opt(vi)
                                if (v == rawDef || v?.toString() == rawDef.toString()) {
                                    matched = v
                                    found = true
                                    break
                                }
                            }
                            if (!found && rawDef is String) {
                                for (oi in 0 until opts.length()) {
                                    if (opts.optString(oi) == rawDef) {
                                        matched = vals.opt(oi)
                                        found = true
                                        break
                                    }
                                }
                            }
                            if (!found && rawDef is Number) {
                                val idx = rawDef.toInt().coerceIn(0, vals.length() - 1)
                                matched = vals.opt(idx)
                            }
                        }
                        item.put("default", matched)
                    } else {
                        val defIdx = (rawDef as? Number)?.toInt()?.coerceIn(0, opts.length() - 1) ?: 0
                        item.put("default", defIdx)
                    }
                    cleanParams.put(item)
                } else {
                    val pMin = p.optDouble("min", 0.0)
                    val pMax = p.optDouble("max", 1.0)
                    val pStep = p.optDouble("step", 0.01)
                    val pDef = p.optDouble("default", pMin)
                    if (pMin.isNaN() || pMax.isNaN() || pStep.isNaN() || pMax <= pMin || pStep <= 0.0) continue
                    item.put("min", pMin)
                    item.put("max", pMax)
                    item.put("step", pStep)
                    item.put("default", pDef.coerceIn(pMin, pMax))
                    val fmt = p.optString("format")
                    if (fmt == "times" || fmt == "percent") {
                        item.put("format", fmt)
                    } else {
                        val unit = p.optString("unit").trim()
                        if (unit.isNotEmpty()) item.put("unit", unit.take(12))
                    }
                    cleanParams.put(item)
                }
            }
            if (cleanParams.length() > 0) {
                val gName = g.optString("name").trim().ifBlank { "Settings" }.take(48)
                out.put(JSONObject().apply {
                    put("name", gName)
                    put("params", cleanParams)
                })
            }
        }
        return out
    }

    private fun groupsFromSettings(rawSettings: Any?): JSONArray {
        val items = mutableListOf<Pair<String, JSONObject>>()
        when (rawSettings) {
            is JSONObject -> {
                val keys = rawSettings.keys()
                while (keys.hasNext()) {
                    val k = keys.next()
                    val spec = rawSettings.optJSONObject(k) ?: continue
                    val key = spec.optString("key").ifBlank { k }
                    items.add(key to spec)
                }
            }
            is JSONArray -> {
                for (i in 0 until rawSettings.length()) {
                    val spec = rawSettings.optJSONObject(i) ?: continue
                    val key = spec.optString("key").trim()
                    if (key.isEmpty()) continue
                    items.add(key to spec)
                }
            }
        }
        if (items.isEmpty()) return JSONArray()

        val grouped = linkedMapOf<String, JSONArray>()
        for ((key, spec) in items) {
            val groupName = spec.optString("group").trim()
                .ifBlank { spec.optString("category").trim() }
                .ifBlank { "Settings" }
            val ptype = spec.optString("type").trim().lowercase(Locale.US)
            if (ptype in setOf("button", "label", "folderdropdown", "file")) continue
            val param = JSONObject().apply {
                put("key", key)
                put("label", spec.optString("label").ifBlank { spec.optString("title").ifBlank { spec.optString("text").ifBlank { key } } })
            }
            val hint = spec.optString("hint").ifBlank { spec.optString("description") }.trim()
            if (hint.isNotEmpty()) param.put("hint", hint)

            val hasDef = spec.has("default") || spec.has("value")
            val rawDef = if (spec.has("default")) spec.opt("default") else spec.opt("value")

            when {
                ptype == "color" -> {
                    param.put("type", "color")
                    param.put("default", sanitizeColor(rawDef))
                }
                ptype in setOf("checkbox", "boolean", "bool", "toggle") -> {
                    param.put("options", JSONArray(listOf("Off", "On")))
                    param.put("values", JSONArray(listOf(false, true)))
                    val b = when (rawDef) {
                        is Boolean -> rawDef
                        is Number -> rawDef.toDouble() != 0.0
                        is String -> rawDef.trim().lowercase(Locale.US) in setOf("1", "true", "yes", "on")
                        else -> false
                    }
                    param.put("default", b)
                }
                (spec.optJSONArray("options")?.takeIf { it.length() > 0 } != null) ||
                    (ptype in setOf("dropdown", "select") && spec.optJSONArray("items")?.takeIf { it.length() > 0 } != null) -> {
                    param.put("options", spec.optJSONArray("options")?.takeIf { it.length() > 0 } ?: spec.optJSONArray("items"))
                    if (hasDef) param.put("default", rawDef)
                }
                else -> {
                    val pMin = spec.optDouble("min", 0.0)
                    param.put("min", pMin)
                    param.put("max", spec.optDouble("max", 1.0))
                    param.put("step", spec.optDouble("step", 0.01))
                    param.put("default", if (rawDef is Number) rawDef.toDouble() else pMin)
                    val fmt = spec.optString("format")
                    if (fmt == "times" || fmt == "percent") {
                        param.put("format", fmt)
                    } else {
                        val unit = spec.optString("unit").trim()
                        if (unit.isNotEmpty()) param.put("unit", unit)
                    }
                }
            }
            grouped.getOrPut(groupName) { JSONArray() }.put(param)
        }

        val rawGroups = JSONArray()
        for ((gName, params) in grouped) {
            rawGroups.put(JSONObject().apply {
                put("name", gName)
                put("params", params)
            })
        }
        return sanitizeGroups(rawGroups)
    }

    private fun importImageWallpaper(
        input: InputStream,
        cleanName: String,
        destDir: File,
        id: String,
        fallbackName: String
    ): JSONObject {
        val ext = cleanName.substringAfterLast('.', "png").lowercase(Locale.US)
        val mediaName = "media.$ext"
        val mediaFile = File(destDir, mediaName)
        copyLimited(input, mediaFile, MAX_ARCHIVE_BYTES)
        File(destDir, "wallpaper.frag").writeText(IMAGE_WALLPAPER_FRAG, Charsets.UTF_8)
        val groups = JSONArray().apply {
            put(JSONObject().apply {
                put("name", "Image")
                put("params", JSONArray().apply {
                    put(slider("brightness", "Brightness", 0.25, 1.35, 0.05, 1.0))
                    put(slider("motion", "Ambient Drift", 0.0, 1.0, 0.05, 0.35))
                    put(slider("dimIcons", "Dim Under Icons", 0.0, 0.6, 0.05, 0.15))
                })
            })
        }
        return buildEntry(
            id = id,
            name = fallbackName,
            desc = "Imported native OpenGL image wallpaper",
            engine = "opengl-glsl",
            entry = "wallpaper.frag",
            adaptive = true,
            groups = groups,
            thumb = "url(__custom/$id/$mediaName) center / cover no-repeat"
        ).apply {
            put("mediaType", "image")
            put("mediaFile", mediaName)
            put("textures", JSONArray().put(mediaName))
            put("memoryTier", "light")
        }
    }

    private fun importVideoWallpaper(
        input: InputStream,
        cleanName: String,
        destDir: File,
        id: String,
        fallbackName: String
    ): JSONObject {
        val ext = cleanName.substringAfterLast('.', "mp4").lowercase(Locale.US)
        val mediaName = "media.$ext"
        val mediaFile = File(destDir, mediaName)
        copyLimited(input, mediaFile, MAX_ARCHIVE_BYTES)
        val groups = JSONArray().apply {
            put(JSONObject().apply {
                put("name", "Video")
                put("params", JSONArray().apply {
                    put(slider("brightness", "Brightness", 0.25, 1.35, 0.05, 1.0))
                    put(slider("speed", "Playback Speed", 0.25, 2.0, 0.05, 1.0))
                    put(slider("dimIcons", "Dim Under Icons", 0.0, 0.6, 0.05, 0.15))
                })
            })
        }
        return buildEntry(
            id = id,
            name = fallbackName,
            desc = "Imported native video wallpaper",
            engine = "native-video",
            entry = mediaName,
            adaptive = false,
            groups = groups,
            thumb = DEFAULT_VIDEO_THUMB
        ).apply {
            put("mediaType", "video")
            put("mediaFile", mediaName)
            put("memoryTier", "light")
        }
    }

    private fun buildEntry(
        id: String,
        name: String,
        desc: String,
        engine: String,
        entry: String,
        adaptive: Boolean,
        groups: JSONArray,
        thumb: String = DEFAULT_ARCHIVE_THUMB
    ): JSONObject = JSONObject().apply {
        put("id", id)
        put("name", name)
        put("desc", desc)
        put("engine", engine)
        put("entry", entry)
        put("status", "ready")
        put("product", "free")
        put("adaptive", adaptive)
        put("imported", true)
        put("thumb", thumb)
        if (groups.length() > 0) put("groups", groups)
    }

    private fun slider(key: String, label: String, min: Double, max: Double, step: Double, def: Double): JSONObject =
        JSONObject().apply {
            put("key", key)
            put("label", label)
            put("min", min)
            put("max", max)
            put("step", step)
            put("default", def)
        }

    private fun copyLimited(input: InputStream, dest: File, maxBytes: Long) {
        val buffer = ByteArray(16384)
        var total = 0L
        FileOutputStream(dest).use { fos ->
            while (true) {
                val n = input.read(buffer)
                if (n <= 0) break
                total += n
                if (total > maxBytes) {
                    throw IllegalArgumentException("File exceeds 150 MB limit")
                }
                fos.write(buffer, 0, n)
            }
        }
    }

    private fun slugify(s: String): String =
        s.lowercase(Locale.US).replace(Regex("[^a-z0-9]+"), "-").trim('-').ifBlank { "theme" }

    companion object {
        const val MAX_ARCHIVE_BYTES = 150L * 1024L * 1024L
        const val MAX_ARCHIVE_FILES = 2000
        private val KEY_REGEX = Regex("^[a-zA-Z0-9_-]+$")
        private const val DEFAULT_ARCHIVE_THUMB =
            "radial-gradient(circle at 28% 35%, rgba(120,210,255,0.45) 0%, transparent 45%), " +
                "radial-gradient(circle at 75% 70%, rgba(180,120,255,0.38) 0%, transparent 48%), " +
                "linear-gradient(145deg, #1b2738 0%, #243b55 55%, #16222f 100%)"
        private const val DEFAULT_VIDEO_THUMB =
            "radial-gradient(circle at 32% 38%, rgba(255,170,95,0.45) 0%, transparent 48%), " +
                "linear-gradient(150deg, #1e2130 0%, #342f48 55%, #1b1d29 100%)"
        private val SHADER_EXTS = setOf("glsl", "frag")
        private val IMAGE_EXTS = setOf("png", "jpg", "jpeg", "webp", "gif", "bmp")
        private val VIDEO_EXTS = setOf("mp4", "webm", "mkv", "mov")
        private val SUPPORTED_EXTS = setOf("zip", "deskland") + SHADER_EXTS + IMAGE_EXTS + VIDEO_EXTS
        private val ARCHIVE_ALLOWED_EXTS = setOf(
            "json",
            "glsl", "vert", "frag",
            "txt", "md", "csv",
            "png", "jpg", "jpeg", "webp", "gif", "bmp", "ico",
            "mp4", "webm", "mkv", "mov", "ogv",
            "mp3", "wav", "ogg", "opus", "m4a", "aac", "flac",
            "ttf", "otf",
            "obj", "mtl", "gltf", "glb", "bin", "hdr", "exr", "ktx", "ktx2", "dds", "ply", "stl", "fbx"
        )
        private val ARCHIVE_ALLOWED_BASENAMES = setOf("license", "notice", "readme", "copying", "authors", "changelog")

        val IMAGE_WALLPAPER_FRAG: String = """
            #version 330 core
            in vec2 v_uv;
            out vec4 fragColor;

            uniform float u_time;
            uniform vec2 u_res;
            uniform float u_brightness;
            uniform float u_motion;
            uniform float u_dimIcons;
            uniform int u_adaptive;
            uniform int u_icon_count;
            uniform vec4 u_icons[64];
            uniform sampler2D u_tex0;
            uniform vec2 u_tex0_size;

            void main() {
                vec2 res = max(u_res, vec2(1.0));
                vec2 texSize = max(u_tex0_size, vec2(1.0));
                float brightness = clamp(u_brightness > 0.001 ? u_brightness : 1.0, 0.25, 1.5);
                float motion = clamp(u_motion, 0.0, 1.0);
                float dimIcons = clamp(u_dimIcons, 0.0, 1.0);

                float screenAspect = res.x / res.y;
                float imgAspect = texSize.x / texSize.y;
                vec2 uv = vec2(v_uv.x, 1.0 - v_uv.y);
                if (screenAspect > imgAspect) {
                    float scale = imgAspect / screenAspect;
                    uv.y = (uv.y - 0.5) * scale + 0.5;
                } else {
                    float scale = screenAspect / imgAspect;
                    uv.x = (uv.x - 0.5) * scale + 0.5;
                }

                if (motion > 0.005) {
                    float s = u_time * 0.35;
                    float zoom = 1.0 + motion * (0.04 + 0.03 * (0.5 + 0.5 * sin(s)));
                    vec2 drift = vec2(sin(s * 0.7) * 0.008, cos(s * 0.53) * 0.006) * motion;
                    uv = (uv - 0.5) / zoom + 0.5 + drift;
                }

                vec3 col = texture(u_tex0, clamp(uv, 0.0, 1.0)).rgb * brightness;

                if (u_adaptive != 0 && dimIcons > 0.01 && u_icon_count > 0) {
                    vec2 px = vec2(v_uv.x * res.x, (1.0 - v_uv.y) * res.y);
                    float halo = 0.0;
                    int n = min(u_icon_count, 64);
                    for (int i = 0; i < n; i++) {
                        vec4 r = u_icons[i];
                        vec2 center = r.xy + 0.5 * r.zw;
                        vec2 sz = max(r.zw, vec2(32.0));
                        float rad = max(sz.x, sz.y) * 0.9;
                        float d = length(px - center);
                        float a = smoothstep(rad, rad * 0.15, d);
                        halo = max(halo, a);
                    }
                    col = mix(col, vec3(0.031, 0.047, 0.071), halo * clamp(dimIcons, 0.0, 0.75) * 0.65);
                }

                fragColor = vec4(col, 1.0);
            }
        """.trimIndent()

        fun isAllowedArchiveMember(fileName: String): Boolean {
            if (fileName.isBlank()) return false
            val dot = fileName.lastIndexOf('.')
            if (dot > 0 && dot < fileName.length - 1) {
                val ext = fileName.substring(dot + 1).lowercase(Locale.US)
                return ext in ARCHIVE_ALLOWED_EXTS
            }
            return fileName.lowercase(Locale.US) in ARCHIVE_ALLOWED_BASENAMES
        }

        /** Inspects ZIP Central Directory Unix external attributes for symbolic links (S_IFLNK = 0o120000). */
        fun containsZipSymlink(zipFile: File): Boolean {
            val length = zipFile.length()
            if (length < 22L) return false
            RandomAccessFile(zipFile, "r").use { raf ->
                val tailLen = minOf(length, 65557L).toInt()
                val tail = ByteArray(tailLen)
                raf.seek(length - tailLen)
                raf.readFully(tail)
                var eocdOffset = -1
                for (i in tailLen - 22 downTo 0) {
                    if (tail[i] == 0x50.toByte() && tail[i + 1] == 0x4B.toByte() &&
                        tail[i + 2] == 0x05.toByte() && tail[i + 3] == 0x06.toByte()
                    ) {
                        eocdOffset = i
                        break
                    }
                }
                if (eocdOffset < 0) return false
                val eocd = ByteBuffer.wrap(tail, eocdOffset, 22).slice().order(ByteOrder.LITTLE_ENDIAN)
                val totalEntries = eocd.getShort(10).toInt() and 0xFFFF
                val cdOffset = eocd.getInt(16).toLong() and 0xFFFFFFFFL
                if (cdOffset < 0 || cdOffset >= length) return false
                raf.seek(cdOffset)
                val hdr = ByteArray(46)
                for (i in 0 until totalEntries) {
                    if (raf.filePointer + 46 > length) break
                    raf.readFully(hdr)
                    val bb = ByteBuffer.wrap(hdr).order(ByteOrder.LITTLE_ENDIAN)
                    if (bb.getInt(0) != 0x02014B50) break
                    val nameLen = bb.getShort(28).toInt() and 0xFFFF
                    val extraLen = bb.getShort(30).toInt() and 0xFFFF
                    val commentLen = bb.getShort(32).toInt() and 0xFFFF
                    val extAttrs = bb.getInt(38)
                    val unixType = (extAttrs ushr 16) and 0xF000
                    if (unixType == 0xA000) return true
                    val skip = (nameLen + extraLen + commentLen).toLong()
                    if (raf.filePointer + skip > length) break
                    raf.seek(raf.filePointer + skip)
                }
            }
            return false
        }
    }
}
