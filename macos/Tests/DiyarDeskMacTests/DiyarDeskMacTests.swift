import XCTest
@testable import DiyarDeskCore

final class DiyarDeskMacTests: XCTestCase {
    func testSecurityPolicies() {
        XCTAssertTrue(DiyarSecurity.isAllowedArchiveMember("shader.glsl"))
        XCTAssertTrue(DiyarSecurity.isAllowedArchiveMember("main.frag"))
        XCTAssertTrue(DiyarSecurity.isAllowedArchiveMember("LICENSE"))
        XCTAssertFalse(DiyarSecurity.isAllowedArchiveMember("index.html"))
        XCTAssertFalse(DiyarSecurity.isAllowedArchiveMember("dropper.sh"))
        XCTAssertFalse(DiyarSecurity.isAllowedArchiveMember("evil.dylib"))

        XCTAssertTrue(DiyarSecurity.isSafeRelativePath("assets/bg.png"))
        XCTAssertFalse(DiyarSecurity.isSafeRelativePath("../../etc/passwd"))
        XCTAssertFalse(DiyarSecurity.isSafeRelativePath("/abs/path.frag"))

        XCTAssertEqual(DiyarSecurity.sanitizeColor("#0AF"), "#00aaff")
        XCTAssertEqual(DiyarSecurity.sanitizeColor("#123456"), "#123456")
        XCTAssertEqual(DiyarSecurity.sanitizeColor("bad"), "#4a90e2")
    }

    func testSolarPhaseCalculation() {
        let noon = SolarHelper.computeEnvironment(hour: 12.0, darkMode: false, solarSync: true)
        XCTAssertEqual(noon["phase"] as? String, "day")
        XCTAssertEqual(noon["daylight"] as? Double ?? 0, 1.0, accuracy: 0.01)

        let night = SolarHelper.computeEnvironment(hour: 23.0, darkMode: true, solarSync: true)
        XCTAssertEqual(night["phase"] as? String, "night")
        XCTAssertEqual(night["daylight"] as? Double ?? 1, 0.0, accuracy: 0.01)
    }

    func testThemeStoreSettingsShaderAndImageImport() throws {
        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("diyardesk-mac-test-\(UUID().uuidString)")
        let res = tmp.appendingPathComponent("resources", isDirectory: true)
        try FileManager.default.createDirectory(at: res, withIntermediateDirectories: true)
        try "{\"themes\":[{\"id\":\"papercut\",\"name\":\"Papercut\",\"status\":\"ready\"}]}".write(
            to: res.appendingPathComponent("themes.json"),
            atomically: true,
            encoding: .utf8
        )
        defer { try? FileManager.default.removeItem(at: tmp) }

        let store = ThemeStore(dataDir: tmp.appendingPathComponent("data", isDirectory: true), resourcesDir: res)
        store.settings.solarSync = true
        store.settings.windowAware = true
        store.settings.displayMode = "independent"
        store.save()

        let store2 = ThemeStore(dataDir: tmp.appendingPathComponent("data", isDirectory: true), resourcesDir: res)
        XCTAssertTrue(store2.settings.solarSync)
        XCTAssertTrue(store2.settings.windowAware)
        XCTAssertEqual(store2.settings.displayMode, "independent")

        // HTML is rejected
        let htmlURL = tmp.appendingPathComponent("legacy.html")
        try "<html><body>legacy</body></html>".write(to: htmlURL, atomically: true, encoding: .utf8)
        XCTAssertThrowsError(try store2.importFile(at: htmlURL))

        // Standalone GLSL shader imports cleanly as native opengl-glsl
        let fragURL = tmp.appendingPathComponent("aurora_test.frag")
        try "void mainImage(out vec4 c, in vec2 p){ c = vec4(p / u_resolution, 0.5, 1.0); }".write(
            to: fragURL,
            atomically: true,
            encoding: .utf8
        )
        let entry = try store2.importFile(at: fragURL)
        let id = try XCTUnwrap(entry["id"] as? String)
        XCTAssertTrue(id.hasPrefix("custom-"))
        XCTAssertEqual(entry["engine"] as? String, "opengl-glsl")
        XCTAssertEqual(entry["entry"] as? String, "main.frag")
        let fragPath = store2.customThemesDir.appendingPathComponent(id).appendingPathComponent("main.frag")
        XCTAssertTrue(FileManager.default.fileExists(atPath: fragPath.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: store2.customThemesDir.appendingPathComponent(id).appendingPathComponent("index.html").path))
        XCTAssertTrue(store2.removeCustomTheme(id: id))

        // Image wallpaper generates native wallpaper.frag using u_tex0 + u_tex0_size
        let imgURL = tmp.appendingPathComponent("mountain.png")
        try Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]).write(to: imgURL)
        let imgEntry = try store2.importFile(at: imgURL)
        let imgId = try XCTUnwrap(imgEntry["id"] as? String)
        XCTAssertEqual(imgEntry["engine"] as? String, "opengl-glsl")
        XCTAssertEqual(imgEntry["mediaType"] as? String, "image")
        XCTAssertEqual(imgEntry["textures"] as? [String], ["media.png"])
        let wpFrag = try String(contentsOf: store2.customThemesDir.appendingPathComponent(imgId).appendingPathComponent("wallpaper.frag"), encoding: .utf8)
        XCTAssertTrue(wpFrag.contains("uniform sampler2D u_tex0;"))
        XCTAssertTrue(wpFrag.contains("uniform vec2 u_tex0_size;"))
        XCTAssertTrue(store2.removeCustomTheme(id: imgId))
    }

    func testNativeGlSupportAndVideoDiscovery() throws {
        XCTAssertTrue(NativeGlSupport.isNativeGlTheme("papercut"))
        XCTAssertTrue(NativeGlSupport.isNativeGlTheme("EYE-WITHIN-WORDS"))
        XCTAssertTrue(NativeGlSupport.isNativeGlTheme("lily"))
        XCTAssertTrue(NativeGlSupport.isNativeGlTheme("lavalamp"))
        XCTAssertFalse(NativeGlSupport.isNativeGlTheme("custom-video-123"))

        XCTAssertTrue(NativeGlSupport.shouldUseNativeGl(themeId: "papercut", glAvailable: true))
        XCTAssertTrue(NativeGlSupport.shouldUseNativeGl(themeId: "cosmic-eye", glAvailable: true))
        XCTAssertFalse(NativeGlSupport.shouldUseNativeGl(themeId: "cosmic-eye", glAvailable: false))
        XCTAssertTrue(NativeGlSupport.shouldUseNativeGl(themeId: "custom-shader", glAvailable: true, themeMeta: ["engine": "opengl-glsl"]))

        XCTAssertEqual(NativeGlSupport.clampVideoSpeed(0.05), 0.25, accuracy: 0.001)
        XCTAssertEqual(NativeGlSupport.clampVideoSpeed(4.0), 2.0, accuracy: 0.001)
        XCTAssertEqual(NativeGlSupport.brightnessOverlayStyle(1.0).alpha, 0.0, accuracy: 0.001)
        XCTAssertFalse(NativeGlSupport.brightnessOverlayStyle(0.6).isWhite)
        XCTAssertEqual(NativeGlSupport.brightnessOverlayStyle(0.6).alpha, 0.4, accuracy: 0.001)
        XCTAssertTrue(NativeGlSupport.brightnessOverlayStyle(1.2).isWhite)

        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("diyardesk-mac-video-\(UUID().uuidString)")
        let res = tmp.appendingPathComponent("resources", isDirectory: true)
        try FileManager.default.createDirectory(at: res, withIntermediateDirectories: true)
        try "{\"themes\":[]}".write(to: res.appendingPathComponent("themes.json"), atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: tmp) }

        let store = ThemeStore(dataDir: tmp.appendingPathComponent("data", isDirectory: true), resourcesDir: res)
        let mp4 = tmp.appendingPathComponent("clip.mp4")
        try Data("fake-mp4".utf8).write(to: mp4)
        let entry = try store.importFile(at: mp4)
        let vidId = try XCTUnwrap(entry["id"] as? String)
        XCTAssertEqual(entry["engine"] as? String, "native-video")
        XCTAssertEqual(entry["mediaType"] as? String, "video")
        XCTAssertEqual(entry["memoryTier"] as? String, "light")
        XCTAssertNotNil(store.resolveAVPlayerVideoURL(themeId: vidId))

        let webm = tmp.appendingPathComponent("clip.webm")
        try Data("fake-webm".utf8).write(to: webm)
        XCTAssertThrowsError(try store.importFile(at: webm))
    }
}
