import Foundation

public struct MacSettings: Codable {
    public var theme: String = "papercut"
    public var lang: String = "auto"
    public var lowMode: Bool = false
    public var disableAutoPause: Bool = false
    public var displayMode: String = "primary"
    public var virtualBarMode: String = "auto"
    public var solarSync: Bool = false
    public var windowAware: Bool = false
    public var playlistEnabled: Bool = false
    public var playlistIntervalMin: Int = 30
    public var nativeVideo: Bool = true

    public init() {}
}

public enum NativeGlSupport {
    public static let nativeGlThemes: Set<String> = [
        "material-impulse-gl", "material-impulse", "liquidglass", "thinking-orbs", "solar-system",
        "studio-glass", "beach", "meadow", "desert", "rosebrook", "glade", "zen-archipelago",
        "aurora", "polarnight", "quietsnow", "winter", "neumorph", "claymorph", "neobrutalism",
        "voxelcraft", "papercut", "istanbul", "software-world", "rift", "strike", "pocket", "roach",
        "ai-mascots", "cat-shore", "persephone", "eye-within-words", "cosmic-eye",
        "ascii-clownfish", "ascii-jellyfish", "ascii-shark", "ascii-lotus", "ascii-cat-knight",
        "turkish-flag", "lull-focus", "lily", "lavalamp"
    ]

    public static let customGlEngines: Set<String> = ["opengl-glsl", "opengl-rust"]
    public static let avFoundationVideoExts: Set<String> = ["mp4", "mov", "m4v"]

    public static func isCustomGlTheme(_ meta: [String: Any]?) -> Bool {
        guard let meta = meta,
              let eng = (meta["engine"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() else {
            return false
        }
        return customGlEngines.contains(eng)
    }

    public static func isNativeGlTheme(_ id: String, meta: [String: Any]? = nil) -> Bool {
        if isCustomGlTheme(meta) { return true }
        guard !id.isEmpty else { return false }
        return nativeGlThemes.contains(id.lowercased())
    }

    public static func shouldUseNativeGl(
        themeId: String,
        glAvailable: Bool,
        themeMeta: [String: Any]? = nil
    ) -> Bool {
        guard glAvailable else { return false }
        return isNativeGlTheme(themeId, meta: themeMeta)
    }

    public static func buildCustomGlMessage(_ meta: [String: Any]?) -> [String: Any]? {
        guard isCustomGlTheme(meta),
              let meta = meta,
              let engine = (meta["engine"] as? String)?.lowercased(),
              let dir = meta["themeDir"] as? String, !dir.isEmpty,
              let entry = meta["entry"] as? String, !entry.isEmpty else {
            return nil
        }
        var msg: [String: Any] = [
            "t": "customGl",
            "engine": engine,
            "dir": dir,
            "entry": entry
        ]
        if let vert = meta["vert"] as? String, !vert.isEmpty {
            msg["vert"] = vert
        }
        if let textures = meta["textures"] as? [String], !textures.isEmpty {
            msg["textures"] = Array(textures.prefix(4))
        }
        var paramOrder: [String] = []
        var colorOrder: [String] = []
        if let groups = meta["groups"] as? [[String: Any]] {
            for g in groups {
                guard let params = g["params"] as? [[String: Any]] else { continue }
                for p in params {
                    guard let key = p["key"] as? String, !key.isEmpty else { continue }
                    if (p["type"] as? String)?.lowercased() == "color" {
                        if colorOrder.count < 8 { colorOrder.append(key) }
                    } else if paramOrder.count < 16 {
                        paramOrder.append(key)
                    }
                }
            }
        }
        if !paramOrder.isEmpty { msg["paramOrder"] = paramOrder }
        if !colorOrder.isEmpty { msg["colorOrder"] = colorOrder }
        return msg
    }

    public static func clampVideoSpeed(_ speed: Double) -> Float {
        return Float(max(0.25, min(2.0, speed)))
    }

    public static func brightnessOverlayStyle(_ brightness: Double) -> (isWhite: Bool, alpha: Double) {
        let clamped = max(0.4, min(1.4, brightness))
        if clamped < 0.99 {
            return (false, min(0.75, max(0.0, 1.0 - clamped)))
        }
        if clamped > 1.01 {
            return (true, min(0.22, (clamped - 1.0) * 0.45))
        }
        return (false, 0.0)
    }
}

public final class MacI18n {
    public static let supportedLangs = ["en", "tr", "zh-CN", "zh-TW", "de", "fr", "ja", "ko"]

    private let resourcesDir: URL
    public private(set) var code: String
    private var cache: [String: [String: Any]] = [:]

    public init(resourcesDir: URL, setting: String = "auto") {
        self.resourcesDir = resourcesDir
        self.code = MacI18n.resolveEffectiveLang(setting)
    }

    public static func resolveEffectiveLang(_ setting: String) -> String {
        if setting != "auto" && supportedLangs.contains(setting) {
            return setting
        }
        let sys = Locale.preferredLanguages.first ?? "en"
        if sys.hasPrefix("tr") { return "tr" }
        if sys.hasPrefix("zh-Hant") || sys.hasPrefix("zh-TW") || sys.hasPrefix("zh-HK") { return "zh-TW" }
        if sys.hasPrefix("zh") { return "zh-CN" }
        if sys.hasPrefix("de") { return "de" }
        if sys.hasPrefix("fr") { return "fr" }
        if sys.hasPrefix("ja") { return "ja" }
        if sys.hasPrefix("ko") { return "ko" }
        return "en"
    }

    public func setSetting(_ setting: String) {
        self.code = MacI18n.resolveEffectiveLang(setting)
    }

    private func table(for langCode: String) -> [String: Any] {
        if let existing = cache[langCode] { return existing }
        let url = resourcesDir.appendingPathComponent("i18n/\(langCode).json")
        let parsed: [String: Any]
        if let data = try? Data(contentsOf: url),
           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            parsed = obj
        } else {
            parsed = [:]
        }
        cache[langCode] = parsed
        return parsed
    }

    private var chain: [String] {
        var out: [String] = []
        for c in [code, "en", "zh-CN"] where !out.contains(c) {
            out.append(c)
        }
        return out
    }

    public func langDisplayName(_ langCode: String) -> String {
        return (table(for: langCode)["name"] as? String) ?? langCode
    }

    public func ui(_ key: String, fallback: String? = nil) -> String {
        for c in chain {
            if let uiMap = table(for: c)["ui"] as? [String: Any],
               let val = uiMap[key] as? String, !val.isEmpty {
                return val
            }
        }
        return fallback ?? key
    }

    private func themeEntry(_ themeId: String, _ langCode: String) -> [String: Any] {
        guard let themes = table(for: langCode)["themes"] as? [String: Any],
              let entry = themes[themeId] as? [String: Any] else {
            return [:]
        }
        return entry
    }

    public func themeName(_ themeId: String, fallback: String = "") -> String {
        for c in chain {
            if let v = themeEntry(themeId, c)["name"] as? String, !v.isEmpty { return v }
        }
        return fallback.isEmpty ? themeId : fallback
    }

    public func themeDesc(_ themeId: String, fallback: String = "") -> String {
        for c in chain {
            if let v = themeEntry(themeId, c)["desc"] as? String, !v.isEmpty { return v }
        }
        return fallback
    }

    public func groupName(_ themeId: String, index: Int, fallback: String = "") -> String {
        for c in chain {
            if let groups = themeEntry(themeId, c)["groups"] as? [String],
               index >= 0 && index < groups.count && !groups[index].isEmpty {
                return groups[index]
            }
        }
        return fallback
    }

    private func paramEntry(_ themeId: String, key: String, langCode: String) -> [String: Any] {
        guard let params = themeEntry(themeId, langCode)["params"] as? [String: Any],
              let p = params[key] as? [String: Any] else {
            return [:]
        }
        return p
    }

    public func paramLabel(_ themeId: String, key: String, fallback: String = "") -> String {
        for c in chain {
            if let v = paramEntry(themeId, key: key, langCode: c)["label"] as? String, !v.isEmpty { return v }
        }
        return fallback.isEmpty ? key : fallback
    }

    public func paramHint(_ themeId: String, key: String, fallback: String = "") -> String {
        for c in chain {
            if let v = paramEntry(themeId, key: key, langCode: c)["hint"] as? String, !v.isEmpty { return v }
        }
        return fallback
    }

    public func paramOptions(_ themeId: String, key: String, fallback: [String]) -> [String] {
        for c in chain {
            if let opts = paramEntry(themeId, key: key, langCode: c)["options"] as? [String],
               opts.count == fallback.count {
                return opts
            }
        }
        return fallback
    }
}

public final class ThemeStore {
    public let dataDir: URL
    public let resourcesDir: URL
    public let customThemesDir: URL
    public let settingsURL: URL
    public let customRegistryURL: URL

    public var settings: MacSettings = MacSettings()
    public var params: [String: [String: Any]] = [:]

    public static let imageWallpaperFrag: String = """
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
    """

    public init(dataDir: URL, resourcesDir: URL) {
        self.dataDir = dataDir
        self.resourcesDir = resourcesDir
        self.customThemesDir = dataDir.appendingPathComponent("themes", isDirectory: true)
        self.settingsURL = dataDir.appendingPathComponent("settings.json")
        self.customRegistryURL = customThemesDir.appendingPathComponent("registry.json")
        try? FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(at: customThemesDir, withIntermediateDirectories: true)
        load()
    }

    public func load() {
        guard let data = try? Data(contentsOf: settingsURL),
              let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return
        }
        if let v = root["theme"] as? String, !v.isEmpty { settings.theme = v }
        if let v = root["lang"] as? String, !v.isEmpty { settings.lang = v }
        if let v = root["lowMode"] as? Bool { settings.lowMode = v }
        if let v = root["disableAutoPause"] as? Bool { settings.disableAutoPause = v }
        if let v = root["displayMode"] as? String, ["primary", "independent", "span", "duplicate"].contains(v) {
            settings.displayMode = v
        }
        if let v = root["virtualBarMode"] as? String, ["auto", "always", "off"].contains(v) {
            settings.virtualBarMode = v
        }
        if let v = root["solarSync"] as? Bool { settings.solarSync = v }
        if let v = root["windowAware"] as? Bool { settings.windowAware = v }
        if let v = root["playlistEnabled"] as? Bool { settings.playlistEnabled = v }
        if let v = root["playlistIntervalMin"] as? Int { settings.playlistIntervalMin = max(1, min(1440, v)) }
        if let v = root["nativeVideo"] as? Bool { settings.nativeVideo = v }
        if let p = root["params"] as? [String: [String: Any]] {
            params = p
        }
    }

    public func save() {
        let obj: [String: Any] = [
            "version": 1,
            "theme": settings.theme,
            "lang": settings.lang,
            "lowMode": settings.lowMode,
            "disableAutoPause": settings.disableAutoPause,
            "displayMode": settings.displayMode,
            "virtualBarMode": settings.virtualBarMode,
            "solarSync": settings.solarSync,
            "windowAware": settings.windowAware,
            "playlistEnabled": settings.playlistEnabled,
            "playlistIntervalMin": settings.playlistIntervalMin,
            "nativeVideo": settings.nativeVideo,
            "params": params
        ]
        if let data = try? JSONSerialization.data(withJSONObject: obj, options: [.prettyPrinted]) {
            try? FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
            let tmp = settingsURL.appendingPathExtension("tmp")
            try? data.write(to: tmp, options: .atomic)
            _ = try? FileManager.default.replaceItemAt(settingsURL, withItemAt: tmp)
        }
    }

    public func paramsFor(_ themeId: String) -> [String: Any] {
        return params[themeId] ?? [:]
    }

    public func setParam(themeId: String, key: String, value: Any) {
        var dict = params[themeId] ?? [:]
        dict[key] = value
        params[themeId] = dict
        save()
    }

    public func resetParams(themeId: String) {
        params.removeValue(forKey: themeId)
        save()
    }

    public func loadBuiltInThemes() -> [[String: Any]] {
        let url = resourcesDir.appendingPathComponent("themes.json")
        guard let data = try? Data(contentsOf: url),
              let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let list = root["themes"] as? [[String: Any]] else {
            return []
        }
        return list
    }

    public func loadCustomThemes() -> [[String: Any]] {
        guard let data = try? Data(contentsOf: customRegistryURL),
              let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let list = root["themes"] as? [[String: Any]] else {
            return []
        }
        return list
    }

    public func saveCustomThemes(_ list: [[String: Any]]) {
        let obj: [String: Any] = ["themes": list]
        if let data = try? JSONSerialization.data(withJSONObject: obj, options: [.prettyPrinted]) {
            try? FileManager.default.createDirectory(at: customThemesDir, withIntermediateDirectories: true)
            try? data.write(to: customRegistryURL, options: .atomic)
        }
    }

    public func allThemes() -> [[String: Any]] {
        var seen = Set<String>()
        var merged: [[String: Any]] = []
        for item in loadBuiltInThemes() + loadCustomThemes() {
            guard let id = item["id"] as? String,
                  !seen.contains(id),
                  (item["status"] as? String) == "ready" else { continue }
            seen.insert(id)
            merged.append(item)
        }
        return merged
    }

    public func findTheme(id: String) -> [String: Any]? {
        return allThemes().first { ($0["id"] as? String) == id }
    }

    public func readyThemeIds() -> [String] {
        return allThemes().compactMap { $0["id"] as? String }
    }

    public func resolveThumbnailURL(for theme: [String: Any]) -> URL? {
        if let thumbStr = theme["thumb"] as? String {
            let trimmed = thumbStr.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.hasPrefix("/") && FileManager.default.fileExists(atPath: trimmed) {
                return URL(fileURLWithPath: trimmed)
            }
            if trimmed.hasPrefix("thumbs/") {
                let u = resourcesDir.appendingPathComponent(trimmed)
                if FileManager.default.fileExists(atPath: u.path) { return u }
            }
        }
        if let id = theme["id"] as? String {
            let webp = resourcesDir.appendingPathComponent("thumbs/\(id).webp")
            if FileManager.default.fileExists(atPath: webp.path) { return webp }
            let png = resourcesDir.appendingPathComponent("thumbs/\(id).png")
            if FileManager.default.fileExists(atPath: png.path) { return png }
        }
        return nil
    }

    /// Returns a native AVFoundation-playable video file inside an imported theme folder (`.mp4`, `.mov`, `.m4v`).
    public func resolveAVPlayerVideoURL(themeId: String) -> URL? {
        guard !themeId.isEmpty else { return nil }
        let themeDir = customThemesDir.appendingPathComponent(themeId, isDirectory: true)
        var isDir: ObjCBool = false
        guard FileManager.default.fileExists(atPath: themeDir.path, isDirectory: &isDir), isDir.boolValue else {
            return nil
        }

        if let meta = loadCustomThemes().first(where: { ($0["id"] as? String) == themeId }),
           let mediaFile = (meta["mediaFile"] as? String) ?? (meta["entry"] as? String),
           DiyarSecurity.isSafeRelativePath(mediaFile) {
            let cand = themeDir.appendingPathComponent(mediaFile)
            if NativeGlSupport.avFoundationVideoExts.contains(cand.pathExtension.lowercased()),
               FileManager.default.fileExists(atPath: cand.path) {
                return cand
            }
        }

        guard let entries = try? FileManager.default.contentsOfDirectory(
            at: themeDir,
            includingPropertiesForKeys: [.isRegularFileKey],
            options: [.skipsHiddenFiles]
        ) else {
            return nil
        }
        for url in entries.sorted(by: { $0.lastPathComponent < $1.lastPathComponent }) {
            let vals = try? url.resourceValues(forKeys: [.isRegularFileKey])
            if vals?.isRegularFile == true &&
                NativeGlSupport.avFoundationVideoExts.contains(url.pathExtension.lowercased()) {
                return url
            }
        }
        return nil
    }

    public func removeCustomTheme(id: String) -> Bool {
        guard id.hasPrefix("custom-") else { return false }
        let current = loadCustomThemes()
        let filtered = current.filter { ($0["id"] as? String) != id }
        if filtered.count == current.count { return false }
        saveCustomThemes(filtered)
        let dir = customThemesDir.appendingPathComponent(id, isDirectory: true)
        try? FileManager.default.removeItem(at: dir)
        params.removeValue(forKey: id)
        if settings.theme == id {
            settings.theme = readyThemeIds().first ?? "papercut"
        }
        save()
        return true
    }

    public func importFile(at sourceURL: URL) throws -> [String: Any] {
        let ext = sourceURL.pathExtension.lowercased()
        let attrs = try FileManager.default.attributesOfItem(atPath: sourceURL.path)
        let fileSize = (attrs[.size] as? NSNumber)?.int64Value ?? 0
        if fileSize <= 0 || fileSize > DiyarSecurity.maxArchiveBytes {
            throw NSError(domain: "DiyarDesk", code: 1, userInfo: [NSLocalizedDescriptionKey: "File is empty or exceeds 150 MB limit."])
        }

        let stem = sourceURL.deletingPathExtension().lastPathComponent
        let slug = stem.lowercased().replacingOccurrences(of: "[^a-z0-9]+", with: "-", options: .regularExpression).trimmingCharacters(in: CharacterSet(charactersIn: "-"))
        let id = "custom-\(slug.isEmpty ? "theme" : String(slug.prefix(24)))-\(String(UUID().uuidString.prefix(8)).lowercased())"
        let destDir = customThemesDir.appendingPathComponent(id, isDirectory: true)
        try FileManager.default.createDirectory(at: destDir, withIntermediateDirectories: true)

        do {
            let entry: [String: Any]
            if DiyarSecurity.shaderExts.contains(ext) {
                let glsl = try String(contentsOf: sourceURL, encoding: .utf8)
                try glsl.write(to: destDir.appendingPathComponent("main.frag"), atomically: true, encoding: .utf8)
                let groups: [[String: Any]] = [[
                    "name": "Shader",
                    "params": [
                        ["key": "speed", "label": "Speed", "min": 0.1, "max": 3.0, "step": 0.05, "default": 1.0, "format": "times"],
                        ["key": "brightness", "label": "Brightness", "min": 0.4, "max": 1.4, "step": 0.01, "default": 1.0, "format": "percent"]
                    ]
                ]]
                entry = makeEntry(
                    id: id,
                    name: stem,
                    desc: "Imported OpenGL 3.3 Core GLSL fragment shader.",
                    engine: "opengl-glsl",
                    themeDir: destDir.path,
                    entry: "main.frag",
                    adaptive: true,
                    groups: groups,
                    memoryTier: "light"
                )
            } else if DiyarSecurity.imageExts.contains(ext) {
                let mediaName = "media.\(ext)"
                try FileManager.default.copyItem(at: sourceURL, to: destDir.appendingPathComponent(mediaName))
                try ThemeStore.imageWallpaperFrag.write(to: destDir.appendingPathComponent("wallpaper.frag"), atomically: true, encoding: .utf8)
                let groups: [[String: Any]] = [[
                    "name": "Appearance",
                    "params": [
                        ["key": "brightness", "label": "Brightness", "min": 0.4, "max": 1.4, "step": 0.01, "default": 1.0, "format": "percent"],
                        ["key": "motion", "label": "Gentle drift", "min": 0.0, "max": 1.0, "step": 0.01, "default": 0.35, "format": "percent"],
                        ["key": "dimIcons", "label": "Icon halo", "min": 0.0, "max": 1.0, "step": 0.01, "default": 0.28, "format": "percent"]
                    ]
                ]]
                entry = makeEntry(
                    id: id,
                    name: stem,
                    desc: "Imported native OpenGL image wallpaper.",
                    engine: "opengl-glsl",
                    themeDir: destDir.path,
                    entry: "wallpaper.frag",
                    adaptive: true,
                    groups: groups,
                    mediaType: "image",
                    mediaFile: mediaName,
                    textures: [mediaName],
                    thumb: destDir.appendingPathComponent(mediaName).path,
                    memoryTier: "light"
                )
            } else if DiyarSecurity.videoExts.contains(ext) {
                let mediaName = "media.\(ext)"
                try FileManager.default.copyItem(at: sourceURL, to: destDir.appendingPathComponent(mediaName))
                let groups: [[String: Any]] = [[
                    "name": "Playback",
                    "params": [
                        ["key": "speed", "label": "Speed", "min": 0.25, "max": 2.0, "step": 0.05, "default": 1.0, "format": "times"],
                        ["key": "brightness", "label": "Brightness", "min": 0.4, "max": 1.4, "step": 0.01, "default": 1.0, "format": "percent"]
                    ]
                ]]
                entry = makeEntry(
                    id: id,
                    name: stem,
                    desc: "Imported native hardware video wallpaper.",
                    engine: "native-video",
                    themeDir: destDir.path,
                    entry: mediaName,
                    adaptive: false,
                    groups: groups,
                    mediaType: "video",
                    mediaFile: mediaName,
                    memoryTier: "light"
                )
            } else if DiyarSecurity.archiveExts.contains(ext) {
                entry = try importArchive(sourceURL: sourceURL, destDir: destDir, id: id, fallbackName: stem)
            } else {
                throw NSError(domain: "DiyarDesk", code: 3, userInfo: [NSLocalizedDescriptionKey: "Unsupported theme format: .\(ext). Use .deskland, .zip (GLSL/video), .frag, .glsl, images, or .mp4/.mov."])
            }
            var list = loadCustomThemes()
            list.append(entry)
            saveCustomThemes(list)
            return entry
        } catch {
            try? FileManager.default.removeItem(at: destDir)
            throw error
        }
    }

    private func importArchive(sourceURL: URL, destDir: URL, id: String, fallbackName: String) throws -> [String: Any] {
        let listProc = Process()
        listProc.executableURL = URL(fileURLWithPath: "/usr/bin/unzip")
        listProc.arguments = ["-Z1", sourceURL.path]
        let listPipe = Pipe()
        listProc.standardOutput = listPipe
        listProc.standardError = Pipe()
        try listProc.run()
        listProc.waitUntilExit()
        if listProc.terminationStatus != 0 {
            throw NSError(domain: "DiyarDesk", code: 4, userInfo: [NSLocalizedDescriptionKey: "Invalid or corrupted ZIP archive."])
        }
        let output = String(data: listPipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
        let lines = output.split(separator: "\n").map(String.init)
        var fileCount = 0
        for rawLine in lines {
            if rawLine.hasSuffix("/") { continue }
            if !DiyarSecurity.isSafeRelativePath(rawLine) {
                throw NSError(domain: "DiyarDesk", code: 5, userInfo: [NSLocalizedDescriptionKey: "Unsafe archive entry path: \(rawLine)"])
            }
            if rawLine.hasPrefix("__MACOSX/") { continue }
            if !DiyarSecurity.isAllowedArchiveMember(rawLine) {
                throw NSError(domain: "DiyarDesk", code: 6, userInfo: [NSLocalizedDescriptionKey: "Unsupported file type in archive: \(rawLine)"])
            }
            fileCount += 1
            if fileCount > DiyarSecurity.maxArchiveFiles {
                throw NSError(domain: "DiyarDesk", code: 7, userInfo: [NSLocalizedDescriptionKey: "Archive exceeds 2,000 file limit."])
            }
        }

        let unzipProc = Process()
        unzipProc.executableURL = URL(fileURLWithPath: "/usr/bin/unzip")
        unzipProc.arguments = ["-qq", "-o", sourceURL.path, "-d", destDir.path]
        try unzipProc.run()
        unzipProc.waitUntilExit()

        let fm = FileManager.default
        if let enumerator = fm.enumerator(at: destDir, includingPropertiesForKeys: [.isSymbolicLinkKey]) {
            for case let fileURL as URL in enumerator {
                if let vals = try? fileURL.resourceValues(forKeys: [.isSymbolicLinkKey]), vals.isSymbolicLink == true {
                    throw NSError(domain: "DiyarDesk", code: 8, userInfo: [NSLocalizedDescriptionKey: "Archive contains disallowed symbolic link."])
                }
            }
        }

        let topItems = (try? fm.contentsOfDirectory(at: destDir, includingPropertiesForKeys: [.isDirectoryKey]))?.filter { $0.lastPathComponent != "__MACOSX" } ?? []
        if topItems.count == 1, let only = topItems.first, (try? only.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true {
            let children = (try? fm.contentsOfDirectory(at: only, includingPropertiesForKeys: nil)) ?? []
            for ch in children {
                try? fm.moveItem(at: ch, to: destDir.appendingPathComponent(ch.lastPathComponent))
            }
            try? fm.removeItem(at: only)
        }

        var manifest: [String: Any] = [:]
        for mf in ["manifest.json", "theme.json"] {
            let url = destDir.appendingPathComponent(mf)
            if let d = try? Data(contentsOf: url), let obj = try? JSONSerialization.jsonObject(with: d) as? [String: Any] {
                manifest = obj
                break
            }
        }

        let name = (manifest["name"] as? String) ?? (manifest["title"] as? String) ?? fallbackName
        let desc = (manifest["desc"] as? String) ?? (manifest["description"] as? String) ?? "Imported OpenGL 3.3 Core GLSL theme."
        let adaptive = (manifest["adaptive"] as? Bool) ?? true
        let groups = (manifest["groups"] as? [[String: Any]]) ?? []
        let thumbPath = findArchiveThumb(in: destDir, manifestThumb: manifest["thumb"] as? String)

        let preferredShader = (manifest["shader"] as? String) ?? (manifest["fragment"] as? String) ?? (manifest["entry"] as? String)
        if let shaderRel = findFirstShader(in: destDir, preferred: preferredShader) {
            var textures: [String] = []
            if let rawTex = manifest["textures"] as? [String] {
                for t in rawTex.prefix(4) where DiyarSecurity.isSafeRelativePath(t) {
                    if fm.fileExists(atPath: destDir.appendingPathComponent(t).path) {
                        textures.append(t)
                    }
                }
            }
            return makeEntry(
                id: id,
                name: String(name.prefix(60)),
                desc: desc,
                engine: "opengl-glsl",
                themeDir: destDir.path,
                entry: shaderRel,
                adaptive: adaptive,
                groups: groups,
                textures: textures.isEmpty ? nil : textures,
                thumb: thumbPath
            )
        }

        if let videoRel = findFirstVideo(in: destDir) {
            return makeEntry(
                id: id,
                name: String(name.prefix(60)),
                desc: desc,
                engine: "native-video",
                themeDir: destDir.path,
                entry: videoRel,
                adaptive: false,
                groups: groups,
                mediaType: "video",
                mediaFile: videoRel,
                thumb: thumbPath,
                memoryTier: "light"
            )
        }

        throw NSError(domain: "DiyarDesk", code: 9, userInfo: [NSLocalizedDescriptionKey: "Archive must contain a GLSL shader (.frag/.glsl) or native video (.mp4/.mov)."])
    }

    private func findArchiveThumb(in root: URL, manifestThumb: String?) -> String? {
        let fm = FileManager.default
        if let mt = manifestThumb, DiyarSecurity.isSafeRelativePath(mt) {
            let u = root.appendingPathComponent(mt)
            if fm.fileExists(atPath: u.path) { return u.path }
        }
        for name in ["thumb.webp", "thumb.png", "thumb.jpg", "preview.webp", "preview.png", "preview.jpg"] {
            let u = root.appendingPathComponent(name)
            if fm.fileExists(atPath: u.path) { return u.path }
        }
        return nil
    }

    private func findFirstShader(in root: URL, preferred: String?) -> String? {
        let fm = FileManager.default
        if let pref = preferred, DiyarSecurity.isSafeRelativePath(pref) {
            let u = root.appendingPathComponent(pref)
            if fm.fileExists(atPath: u.path) && DiyarSecurity.shaderExts.contains(u.pathExtension.lowercased()) {
                return pref
            }
        }
        for name in ["main.frag", "shader.frag", "main.glsl", "shader.glsl"] {
            if fm.fileExists(atPath: root.appendingPathComponent(name).path) { return name }
        }
        guard let en = fm.enumerator(at: root, includingPropertiesForKeys: nil) else { return nil }
        for case let u as URL in en {
            if DiyarSecurity.shaderExts.contains(u.pathExtension.lowercased()) {
                return u.path.replacingOccurrences(of: root.path + "/", with: "")
            }
        }
        return nil
    }

    private func findFirstVideo(in root: URL) -> String? {
        let fm = FileManager.default
        guard let en = fm.enumerator(at: root, includingPropertiesForKeys: nil) else { return nil }
        for case let u as URL in en {
            if DiyarSecurity.videoExts.contains(u.pathExtension.lowercased()) {
                return u.path.replacingOccurrences(of: root.path + "/", with: "")
            }
        }
        return nil
    }

    private func makeEntry(
        id: String,
        name: String,
        desc: String,
        engine: String,
        themeDir: String,
        entry: String,
        adaptive: Bool,
        groups: [[String: Any]],
        mediaType: String? = nil,
        mediaFile: String? = nil,
        textures: [String]? = nil,
        thumb: String? = nil,
        memoryTier: String? = nil
    ) -> [String: Any] {
        var obj: [String: Any] = [
            "id": id,
            "name": name,
            "desc": desc,
            "engine": engine,
            "themeDir": themeDir,
            "entry": entry,
            "status": "ready",
            "product": "free",
            "custom": true,
            "imported": true,
            "adaptive": adaptive
        ]
        if let mt = mediaType { obj["mediaType"] = mt }
        if let mf = mediaFile { obj["mediaFile"] = mf }
        if let tx = textures, !tx.isEmpty { obj["textures"] = tx }
        if let th = thumb { obj["thumb"] = th }
        if let tier = memoryTier { obj["memoryTier"] = tier }
        if !groups.isEmpty { obj["groups"] = groups }
        return obj
    }
}
