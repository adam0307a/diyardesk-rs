import Foundation

public enum DiyarSecurity {
    public static let archiveAllowedExts: Set<String> = [
        "json",
        "glsl", "vert", "frag",
        "txt", "md", "csv",
        "png", "jpg", "jpeg", "webp", "gif", "bmp", "ico",
        "mp4", "mov", "m4v",
        "mp3", "wav", "ogg", "opus", "m4a", "aac", "flac",
        "ttf", "otf",
        "obj", "mtl", "gltf", "glb", "bin", "hdr", "exr", "ktx", "ktx2", "dds", "ply", "stl", "fbx"
    ]

    public static let archiveAllowedBasenames: Set<String> = [
        "license", "notice", "readme", "copying", "authors", "changelog"
    ]

    public static let imageExts: Set<String> = ["png", "jpg", "jpeg", "webp", "gif", "bmp"]
    public static let videoExts: Set<String> = ["mp4", "mov", "m4v"]
    public static let shaderExts: Set<String> = ["glsl", "frag"]
    public static let archiveExts: Set<String> = ["zip", "deskland"]

    public static let maxArchiveBytes: Int64 = 150 * 1024 * 1024
    public static let maxArchiveFiles: Int = 2000

    public static func isAllowedArchiveMember(_ fileName: String) -> Bool {
        let base = (fileName as NSString).lastPathComponent
        if base.isEmpty { return false }
        let ext = (base as NSString).pathExtension.lowercased()
        if !ext.isEmpty {
            return archiveAllowedExts.contains(ext)
        }
        return archiveAllowedBasenames.contains(base.lowercased())
    }

    public static func isSafeRelativePath(_ rawPath: String) -> Bool {
        let normalized = rawPath.replacingOccurrences(of: "\\", with: "/")
        if normalized.hasPrefix("/") || normalized.contains(":") { return false }
        let parts = normalized.split(separator: "/")
        for part in parts {
            if part == ".." { return false }
        }
        return !parts.isEmpty
    }

    public static func sanitizeColor(_ raw: Any?) -> String {
        let s = (raw as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let sixRegex = try? NSRegularExpression(pattern: "^#[0-9a-fA-F]{6}$")
        let threeRegex = try? NSRegularExpression(pattern: "^#[0-9a-fA-F]{3}$")
        let range = NSRange(location: 0, length: s.utf16.count)
        if sixRegex?.firstMatch(in: s, options: [], range: range) != nil {
            return s.lowercased()
        }
        if threeRegex?.firstMatch(in: s, options: [], range: range) != nil {
            let chars = Array(s.lowercased())
            return "#\(chars[1])\(chars[1])\(chars[2])\(chars[2])\(chars[3])\(chars[3])"
        }
        return "#4a90e2"
    }
}

public enum SolarHelper {
    public static func computeEnvironment(hour: Double? = nil, darkMode: Bool = false, solarSync: Bool = false) -> [String: Any] {
        let h: Double
        if let provided = hour {
            h = provided.truncatingRemainder(dividingBy: 24.0)
        } else {
            let comps = Calendar.current.dateComponents([.hour, .minute], from: Date())
            h = Double(comps.hour ?? 12) + Double(comps.minute ?? 0) / 60.0
        }
        let normH = h < 0 ? h + 24.0 : h
        let phase: String
        if normH >= 5.0 && normH < 8.0 { phase = "dawn" }
        else if normH >= 8.0 && normH < 17.0 { phase = "day" }
        else if normH >= 17.0 && normH < 20.0 { phase = "dusk" }
        else { phase = "night" }
        let rawDl = sin(((normH - 6.0) / 12.0) * Double.pi)
        let daylight = max(0.0, min(1.0, rawDl))
        return [
            "t": "environment",
            "hour": (normH * 100.0).rounded() / 100.0,
            "phase": phase,
            "daylight": (daylight * 1000.0).rounded() / 1000.0,
            "darkMode": darkMode,
            "solarSync": solarSync
        ]
    }
}
