import Cocoa
import Darwin
import DiyarDeskCore

final class AppDelegate: NSObject, NSApplicationDelegate {
    private var store: ThemeStore!
    private var wallpapers: [WallpaperWindow] = []
    private var settingsController: SettingsWindowController?
    private var statusItem: NSStatusItem!
    private let iconsReader = DesktopIconsReader()

    private var pollTimer: Timer?
    private var manualPause = false
    private var screenLocked = false
    private var lastEnvSent = Date.distantPast
    private var lastMemSent = Date.distantPast
    private var lastPlaylistSwitch = Date()

    func applicationDidFinishLaunching(_ notification: Notification) {
        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
            .appendingPathComponent("DiyarDesk", isDirectory: true)
        let resDir = resolveResourcesDir()
        setenv("DESKLAND_RESOURCES", resDir.path, 1)
        self.store = ThemeStore(dataDir: appSupport, resourcesDir: resDir)

        setupMenuBar()
        spawnWallpapers()
        observeSystemNotifications()

        pollTimer = Timer.scheduledTimer(withTimeInterval: 0.7, repeats: true) { [weak self] _ in
            self?.tick()
        }

        if !CommandLine.arguments.contains("--autostart") {
            openSettings()
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        pollTimer?.invalidate()
        teardownWallpapers()
        store.save()
    }

    private func resolveResourcesDir() -> URL {
        if let res = Bundle.main.resourceURL?.appendingPathComponent("resources", isDirectory: true),
           FileManager.default.fileExists(atPath: res.appendingPathComponent("themes.json").path) {
            return res
        }
        let cwd = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
        for cand in [
            cwd.appendingPathComponent("resources", isDirectory: true),
            cwd.deletingLastPathComponent().appendingPathComponent("resources", isDirectory: true)
        ] {
            if FileManager.default.fileExists(atPath: cand.appendingPathComponent("themes.json").path) {
                return cand
            }
        }
        return cwd.appendingPathComponent("resources", isDirectory: true)
    }

    private func setupMenuBar() {
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        if let btn = statusItem.button {
            btn.image = NSImage(systemSymbolName: "sparkles", accessibilityDescription: "DiyarDesk")
            if btn.image == nil { btn.title = "DD" }
        }
        rebuildMenu()
    }

    private func rebuildMenu() {
        let menu = NSMenu()
        menu.autoenablesItems = false
        let settingsItem = NSMenuItem(title: "Settings…", action: #selector(openSettings), keyEquivalent: ",")
        settingsItem.target = self
        menu.addItem(settingsItem)

        let pauseItem = NSMenuItem(title: manualPause ? "Resume Animation" : "Pause Animation", action: #selector(togglePause), keyEquivalent: "p")
        pauseItem.target = self
        menu.addItem(pauseItem)

        let lowItem = NSMenuItem(title: "Low Mode (Eco)", action: #selector(toggleLowMode), keyEquivalent: "")
        lowItem.state = store.settings.lowMode ? .on : .off
        lowItem.target = self
        menu.addItem(lowItem)

        let reloadItem = NSMenuItem(title: "Reload", action: #selector(reloadWallpapers), keyEquivalent: "r")
        reloadItem.target = self
        menu.addItem(reloadItem)

        menu.addItem(NSMenuItem.separator())
        let quitItem = NSMenuItem(title: "Quit DiyarDesk", action: #selector(quitApp), keyEquivalent: "q")
        quitItem.target = self
        menu.addItem(quitItem)
        statusItem.menu = menu
    }

    @objc func openSettings() {
        if settingsController == nil {
            settingsController = SettingsWindowController(store: store, coordinator: self)
        }
        settingsController?.showWindow(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    func onSettingsWindowClosed() {
        settingsController = nil
    }

    @objc private func togglePause() {
        manualPause.toggle()
        rebuildMenu()
        tick()
    }

    @objc private func toggleLowMode() {
        setLowMode(!store.settings.lowMode)
    }

    func currentProcessRamMb() -> Int {
        var info = mach_task_basic_info()
        var count = mach_msg_type_number_t(MemoryLayout<mach_task_basic_info>.size / MemoryLayout<integer_t>.size)
        let kr = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(MACH_TASK_BASIC_INFO), $0, &count)
            }
        }
        guard kr == KERN_SUCCESS else { return 0 }
        return Int((Double(info.resident_size) / 1_048_576.0).rounded())
    }

    @objc private func reloadWallpapers() {
        for wp in wallpapers { wp.reloadTheme() }
    }

    @objc private func quitApp() {
        NSApp.terminate(nil)
    }

    private func teardownWallpapers() {
        for wp in wallpapers { wp.teardown() }
        wallpapers.removeAll()
    }

    private func spawnWallpapers() {
        teardownWallpapers()
        let screens: [NSScreen]
        if store.settings.displayMode == "primary", let main = NSScreen.main ?? NSScreen.screens.first {
            screens = [main]
        } else {
            screens = NSScreen.screens
        }
        let tid = store.settings.theme
        for scr in screens {
            let wp = WallpaperWindow(screen: scr, store: store)
            wp.onReady = { [weak self, weak wp] in
                guard let self = self, let wp = wp else { return }
                self.pushInitialWallpaperState(wp)
            }
            wp.orderFrontRegardless()
            wp.loadTheme(tid)
            wallpapers.append(wp)
        }
    }

    private func isSystemDarkMode() -> Bool {
        let match = NSApp.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua])
        return match == .darkAqua
    }

    private func pushInitialWallpaperState(_ wp: WallpaperWindow) {
        wp.postJSON(["t": "lowMode", "v": store.settings.lowMode])
        let reduced = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        let lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
        wp.postJSON(["t": "perf", "adaptiveFps": true, "onBattery": lowPower, "reducedMotion": reduced])
        wp.postJSON(SolarHelper.computeEnvironment(darkMode: isSystemDarkMode(), solarSync: store.settings.solarSync))
        wp.postJSON(["t": "settings", "v": store.paramsFor(store.settings.theme)])
        tick()
    }

    private func observeSystemNotifications() {
        let nc = NotificationCenter.default
        nc.addObserver(forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main) { [weak self] _ in
            self?.spawnWallpapers()
        }
        let wnc = NSWorkspace.shared.notificationCenter
        wnc.addObserver(forName: NSWorkspace.screensDidSleepNotification, object: nil, queue: .main) { [weak self] _ in
            self?.screenLocked = true
            self?.tick()
        }
        wnc.addObserver(forName: NSWorkspace.screensDidWakeNotification, object: nil, queue: .main) { [weak self] _ in
            self?.screenLocked = false
            self?.tick()
        }
        let dnc = DistributedNotificationCenter.default()
        dnc.addObserver(forName: NSNotification.Name("com.apple.screenIsLocked"), object: nil, queue: .main) { [weak self] _ in
            self?.screenLocked = true
            self?.tick()
        }
        dnc.addObserver(forName: NSNotification.Name("com.apple.screenIsUnlocked"), object: nil, queue: .main) { [weak self] _ in
            self?.screenLocked = false
            self?.tick()
        }
    }

    private func tick() {
        let lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
        let reduced = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        let pushEnv = Date().timeIntervalSince(lastEnvSent) >= 60.0
        if pushEnv { lastEnvSent = Date() }
        let envMsg = SolarHelper.computeEnvironment(darkMode: isSystemDarkMode(), solarSync: store.settings.solarSync)

        for (idx, wp) in wallpapers.enumerated() {
            let obs = iconsReader.observe(screen: wp.targetScreen, windowAware: store.settings.windowAware)
            let paused = manualPause || screenLocked || (!store.settings.disableAutoPause && (obs.occluded || lowPower))
            wp.postJSON(["t": "pause", "v": paused])
            wp.postJSON(["t": "perf", "adaptiveFps": true, "onBattery": lowPower, "reducedMotion": reduced])
            if pushEnv { wp.postJSON(envMsg) }
            let iconMsg: [String: Any] = ["t": "icons", "vis": !obs.iconRects.isEmpty, "r": obs.iconRects]
            wp.postJSON(iconMsg)
            if idx == 0 {
                let scale = wp.targetScreen.backingScaleFactor
                let screenPx = NSSize(
                    width: wp.targetScreen.frame.width * scale,
                    height: wp.targetScreen.frame.height * scale
                )
                settingsController?.updatePreviewIcons(obs.iconRects, screenSize: screenPx)
            }
            if store.settings.windowAware {
                wp.postJSON(["t": "windows", "r": obs.windowRects])
            }
        }

        if store.settings.playlistEnabled && !manualPause && !screenLocked {
            let elapsedMin = Date().timeIntervalSince(lastPlaylistSwitch) / 60.0
            if elapsedMin >= Double(store.settings.playlistIntervalMin) {
                let ids = store.readyThemeIds()
                if ids.count > 1 {
                    let curIdx = ids.firstIndex(of: store.settings.theme) ?? 0
                    let nextId = ids[(curIdx + 1) % ids.count]
                    selectTheme(id: nextId)
                    settingsController?.refreshAfterExternalChange()
                }
                lastPlaylistSwitch = Date()
            }
        }

        if let sc = settingsController, Date().timeIntervalSince(lastMemSent) >= 3.0 {
            lastMemSent = Date()
            sc.updateRamMb(currentProcessRamMb())
        }
    }

    // MARK: - Direct Native Settings Actions
    func selectTheme(id: String) {
        store.settings.theme = id
        store.save()
        lastPlaylistSwitch = Date()
        for wp in wallpapers { wp.loadTheme(id) }
    }

    func setThemeParam(themeId: String, key: String, value: Any) {
        store.setParam(themeId: themeId, key: key, value: value)
        if themeId == store.settings.theme {
            for wp in wallpapers { wp.postJSON(["t": "settings", "v": [key: value]]) }
        }
    }

    func resetThemeParams(themeId: String) {
        store.resetParams(themeId: themeId)
        if themeId == store.settings.theme {
            for wp in wallpapers { wp.postJSON(["t": "reset"]) }
        }
    }

    func setLanguage(_ code: String) {
        store.settings.lang = code
        store.save()
        settingsController?.refreshAfterExternalChange()
    }

    func setLowMode(_ enabled: Bool) {
        store.settings.lowMode = enabled
        store.save()
        rebuildMenu()
        for wp in wallpapers { wp.postJSON(["t": "lowMode", "v": enabled]) }
        settingsController?.refreshAfterExternalChange()
    }

    func setDisableAutoPause(_ enabled: Bool) {
        store.settings.disableAutoPause = enabled
        store.save()
        tick()
    }

    func setDisplayMode(_ mode: String) {
        guard mode != store.settings.displayMode else { return }
        store.settings.displayMode = mode
        store.save()
        spawnWallpapers()
    }

    func setSolarSync(_ enabled: Bool) {
        store.settings.solarSync = enabled
        store.save()
        lastEnvSent = Date.distantPast
        tick()
    }

    func setWindowAware(_ enabled: Bool) {
        store.settings.windowAware = enabled
        store.save()
        tick()
    }

    func setPlaylist(enabled: Bool, intervalMin: Int) {
        store.settings.playlistEnabled = enabled
        store.settings.playlistIntervalMin = max(1, min(1440, intervalMin))
        lastPlaylistSwitch = Date()
        store.save()
    }

    func importTheme(from url: URL) -> Result<[String: Any], Error> {
        do {
            let entry = try store.importFile(at: url)
            if let newId = entry["id"] as? String {
                selectTheme(id: newId)
            }
            return .success(entry)
        } catch {
            return .failure(error)
        }
    }

    func removeCustomTheme(id: String) {
        guard store.removeCustomTheme(id: id) else { return }
        for wp in wallpapers { wp.loadTheme(store.settings.theme) }
        settingsController?.refreshAfterExternalChange()
    }

    func captureSnapshot() -> Result<URL, Error> {
        guard let wp = wallpapers.first else {
            return .failure(NSError(domain: "DiyarDesk", code: 10, userInfo: [NSLocalizedDescriptionKey: "Wallpaper not ready"]))
        }
        let pics = FileManager.default.urls(for: .picturesDirectory, in: .userDomainMask).first!
            .appendingPathComponent("DiyarDesk", isDirectory: true)
        try? FileManager.default.createDirectory(at: pics, withIntermediateDirectories: true)
        let outURL = pics.appendingPathComponent("DiyarDesk-\(Int(Date().timeIntervalSince1970)).png")
        guard wp.captureSnapshotPNG(to: outURL) else {
            return .failure(NSError(domain: "DiyarDesk", code: 11, userInfo: [NSLocalizedDescriptionKey: "OpenGL snapshot unavailable for current theme"]))
        }
        if let img = NSImage(contentsOf: outURL) {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.writeObjects([img])
        }
        return .success(outURL)
    }

    func exportDiagnostics() -> Result<URL, Error> {
        let diag: [String: Any] = [
            "app": "DiyarDesk",
            "platform": "macOS",
            "renderer": "Rust OpenGL 3.3 Core (native)",
            "osVersion": ProcessInfo.processInfo.operatingSystemVersionString,
            "theme": store.settings.theme,
            "displayMode": store.settings.displayMode,
            "lowMode": store.settings.lowMode,
            "solarSync": store.settings.solarSync,
            "windowAware": store.settings.windowAware
        ]
        let outURL = store.dataDir.appendingPathComponent("diyardesk-diagnostics.json")
        do {
            let data = try JSONSerialization.data(withJSONObject: diag, options: [.prettyPrinted])
            try data.write(to: outURL, options: .atomic)
            return .success(outURL)
        } catch {
            return .failure(error)
        }
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let delegate = AppDelegate()
app.delegate = delegate
app.run()
