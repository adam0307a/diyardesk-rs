import Cocoa
import DiyarDeskCore

final class WallpaperWindow: NSWindow {
    let targetScreen: NSScreen
    private let store: ThemeStore
    private var nativeGlView: NativeGlView?
    private var nativeVideoView: NativeVideoView?
    private var currentThemeId: String = ""
    private var ready = false

    var onReady: (() -> Void)?

    var activeBackend: String {
        if nativeGlView != nil { return "rust-gl" }
        if nativeVideoView != nil { return "native-video" }
        return "none"
    }

    var isNativeActive: Bool {
        return nativeGlView != nil || nativeVideoView != nil
    }

    init(screen: NSScreen, store: ThemeStore) {
        self.targetScreen = screen
        self.store = store

        super.init(
            contentRect: screen.frame,
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )

        self.level = NSWindow.Level(rawValue: Int(CGWindowLevelForKey(.desktopWindow)) + 1)
        self.collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle]
        self.ignoresMouseEvents = true
        self.isOpaque = false
        self.backgroundColor = .clear
        self.hasShadow = false
        self.setFrame(screen.frame, display: true)
    }

    private func releaseNativeGl() {
        guard let gl = nativeGlView else { return }
        nativeGlView = nil
        gl.teardown()
    }

    private func releaseNativeVideo() {
        guard let vid = nativeVideoView else { return }
        nativeVideoView = nil
        vid.teardown()
    }

    private func startNativeGl(themeId: String, meta: [String: Any]?) -> Bool {
        guard let lib = NativeGlLibrary.shared else { return false }
        releaseNativeVideo()

        let glView: NativeGlView
        if let existing = nativeGlView {
            glView = existing
        } else if let created = NativeGlView(frame: NSRect(origin: .zero, size: targetScreen.frame.size), lib: lib) {
            nativeGlView = created
            glView = created
            self.contentView = glView
        } else {
            return false
        }

        glView.setLowMode(store.settings.lowMode)
        glView.postJSON(["t": "lowMode", "v": store.settings.lowMode])
        glView.postJSON(["t": "theme", "id": themeId])
        if let customMsg = NativeGlSupport.buildCustomGlMessage(meta) {
            glView.postJSON(customMsg)
        }
        glView.postJSON(["t": "settings", "v": store.paramsFor(themeId)])
        ready = true
        onReady?()
        return true
    }

    private func startNativeVideo(themeId: String, videoURL: URL) -> Bool {
        releaseNativeGl()

        let p = store.paramsFor(themeId)
        let spd = (p["speed"] as? NSNumber)?.doubleValue ?? 1.0
        let bright = (p["brightness"] as? NSNumber)?.doubleValue ?? 1.0

        if let existing = nativeVideoView, existing.matchesURL(videoURL) {
            existing.updateParams(speed: spd, brightness: bright)
            ready = true
            onReady?()
            return true
        }

        releaseNativeVideo()
        let vidView = NativeVideoView(
            frame: NSRect(origin: .zero, size: targetScreen.frame.size),
            videoURL: videoURL,
            speed: spd,
            brightness: bright
        )
        vidView.onFailure = { [weak self] _ in
            self?.releaseNativeVideo()
        }
        nativeVideoView = vidView
        self.contentView = vidView
        ready = true
        onReady?()
        return true
    }

    func loadTheme(_ themeId: String) {
        let tid = themeId.isEmpty ? store.settings.theme : themeId
        currentThemeId = tid
        let meta = store.findTheme(id: tid)

        if NativeGlSupport.shouldUseNativeGl(
            themeId: tid,
            glAvailable: NativeGlLibrary.isAvailable,
            themeMeta: meta
        ) {
            if startNativeGl(themeId: tid, meta: meta) {
                return
            }
        }

        if let videoURL = store.resolveAVPlayerVideoURL(themeId: tid),
           startNativeVideo(themeId: tid, videoURL: videoURL) {
            return
        }

        releaseNativeGl()
        releaseNativeVideo()
        ready = false
    }

    func reloadTheme() {
        loadTheme(store.settings.theme)
    }

    func postJSON(_ obj: [String: Any]) {
        if let gl = nativeGlView {
            if let kind = obj["t"] as? String {
                if kind == "pause", let v = obj["v"] as? Bool {
                    gl.setPaused(v)
                } else if kind == "lowMode", let v = obj["v"] as? Bool {
                    gl.setLowMode(v)
                }
            }
            gl.postJSON(obj)
            return
        }

        if let vid = nativeVideoView {
            guard let kind = obj["t"] as? String else { return }
            if kind == "pause", let v = obj["v"] as? Bool {
                vid.setPaused(v)
            } else if kind == "reset" {
                vid.updateParams(speed: 1.0, brightness: 1.0)
            } else if kind == "settings" {
                let saved = store.paramsFor(currentThemeId)
                let spd = (saved["speed"] as? NSNumber)?.doubleValue ?? 1.0
                let bright = (saved["brightness"] as? NSNumber)?.doubleValue ?? 1.0
                vid.updateParams(speed: spd, brightness: bright)
            }
        }
    }

    func captureSnapshotPNG(to url: URL) -> Bool {
        return nativeGlView?.renderSnapshotPNG(to: url) ?? false
    }

    func teardown() {
        releaseNativeGl()
        releaseNativeVideo()
        orderOut(nil)
    }
}
