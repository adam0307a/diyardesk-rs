import Cocoa
import DiyarDeskCore

private final class FlippedView: NSView {
    override var isFlipped: Bool { true }
}

private final class ActionTarget: NSObject {
    private let handler: (AnyObject) -> Void
    init(_ handler: @escaping (AnyObject) -> Void) {
        self.handler = handler
    }
    @objc func invoke(_ sender: AnyObject) {
        handler(sender)
    }
}

private extension NSColor {
    static func fromHex(_ raw: String, fallback: NSColor = .systemBlue) -> NSColor {
        let hex = DiyarSecurity.sanitizeColor(raw).dropFirst()
        guard hex.count == 6, let val = UInt32(hex, radix: 16) else { return fallback }
        let r = CGFloat((val >> 16) & 0xFF) / 255.0
        let g = CGFloat((val >> 8) & 0xFF) / 255.0
        let b = CGFloat(val & 0xFF) / 255.0
        return NSColor(srgbRed: r, green: g, blue: b, alpha: 1.0)
    }

    func toHexString() -> String {
        guard let rgb = usingColorSpace(.sRGB) else { return "#4a90e2" }
        let r = Int((max(0, min(1, rgb.redComponent)) * 255.0).rounded())
        let g = Int((max(0, min(1, rgb.greenComponent)) * 255.0).rounded())
        let b = Int((max(0, min(1, rgb.blueComponent)) * 255.0).rounded())
        return String(format: "#%02x%02x%02x", r, g, b)
    }
}

/// Pure AppKit settings window with live Rust OpenGL 3.3 Core preview (zero WebKit).
final class SettingsWindowController: NSWindowController, NSWindowDelegate, NSTableViewDataSource, NSTableViewDelegate, NSSearchFieldDelegate {
    private let store: ThemeStore
    private let i18n: MacI18n
    private unowned let coordinator: AppDelegate

    private var filteredThemes: [[String: Any]] = []
    private var thumbCache: [String: NSImage] = [:]
    private var paramTargets: [ActionTarget] = []
    private var staticTargets: [ActionTarget] = []
    private var filterText: String = ""
    private var isSyncing = false

    // Sidebar widgets
    private let searchField = NSSearchField()
    private let tableView = NSTableView()
    private let importBtn = NSButton(title: "+ Import", target: nil, action: nil)
    private let removeBtn = NSButton(title: "Remove", target: nil, action: nil)

    // Header & Preview
    private let themeTitleLabel = NSTextField(labelWithString: "DiyarDesk")
    private let engineBadgeLabel = NSTextField(labelWithString: "Rust OpenGL 3.3")
    private let ramLabel = NSTextField(labelWithString: "RAM: -- MB")
    private let langPopup = NSPopUpButton()
    private let snapshotBtn = NSButton(title: "Snapshot", target: nil, action: nil)
    private let resetBtn = NSButton(title: "Reset", target: nil, action: nil)
    private let statusLabel = NSTextField(labelWithString: "")

    private let previewContainer = NSView()
    private let previewFallbackLabel = NSTextField(wrappingLabelWithString: "")
    private var previewGlView: NativeGlView?

    // Tabs
    private let tabView = NSTabView()
    private let customizeTab = NSTabViewItem(identifier: "customize")
    private let systemTab = NSTabViewItem(identifier: "system")
    private let paramsStack = NSStackView()
    private let systemStack = NSStackView()

    // System controls
    private let lowModeSwitch = NSSwitch()
    private let disableAutoPauseSwitch = NSSwitch()
    private let solarSyncSwitch = NSSwitch()
    private let windowAwareSwitch = NSSwitch()
    private let displayModePopup = NSPopUpButton()
    private let playlistSwitch = NSSwitch()
    private let playlistIntervalField = NSTextField(labelWithString: "30 min")
    private let playlistStepper = NSStepper()

    private let displayModes = ["primary", "independent", "span", "duplicate"]

    init(store: ThemeStore, coordinator: AppDelegate) {
        self.store = store
        self.coordinator = coordinator
        self.i18n = MacI18n(resourcesDir: store.resourcesDir, setting: store.settings.lang)

        let frame = NSRect(x: 0, y: 0, width: 1120, height: 740)
        let win = NSWindow(
            contentRect: frame,
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered,
            defer: false
        )
        win.title = "DiyarDesk"
        win.minSize = NSSize(width: 880, height: 600)
        win.center()

        super.init(window: win)
        win.delegate = self

        buildUI(in: win)
        reloadThemeList()
        rebuildThemeControls()
        syncSystemControls()
        syncPreview()
        updateRamMb(coordinator.currentProcessRamMb())
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    // MARK: - UI Construction
    private func bindAction(_ control: NSControl, _ handler: @escaping (AnyObject) -> Void) {
        let target = ActionTarget(handler)
        staticTargets.append(target)
        control.target = target
        control.action = #selector(ActionTarget.invoke(_:))
    }

    private func bindParamAction(_ control: NSControl, _ handler: @escaping (AnyObject) -> Void) {
        let target = ActionTarget(handler)
        paramTargets.append(target)
        control.target = target
        control.action = #selector(ActionTarget.invoke(_:))
    }

    private func buildUI(in win: NSWindow) {
        let root = NSView()
        root.translatesAutoresizingMaskIntoConstraints = false
        win.contentView = root

        // Left sidebar
        let sidebar = NSView()
        sidebar.translatesAutoresizingMaskIntoConstraints = false

        searchField.translatesAutoresizingMaskIntoConstraints = false
        searchField.placeholderString = i18n.ui("themes", fallback: "Themes") + "…"
        searchField.delegate = self
        sidebar.addSubview(searchField)

        let tableScroll = NSScrollView()
        tableScroll.translatesAutoresizingMaskIntoConstraints = false
        tableScroll.hasVerticalScroller = true
        tableScroll.borderType = .bezelBorder

        let col = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("themeCol"))
        col.width = 276
        tableView.addTableColumn(col)
        tableView.headerView = nil
        tableView.rowHeight = 58
        tableView.intercellSpacing = NSSize(width: 0, height: 2)
        tableView.selectionHighlightStyle = .regular
        tableView.dataSource = self
        tableView.delegate = self
        tableScroll.documentView = tableView
        sidebar.addSubview(tableScroll)

        let sideButtons = NSStackView(views: [importBtn, removeBtn])
        sideButtons.translatesAutoresizingMaskIntoConstraints = false
        sideButtons.orientation = .horizontal
        sideButtons.distribution = .fillEqually
        sideButtons.spacing = 8
        importBtn.bezelStyle = .rounded
        removeBtn.bezelStyle = .rounded
        bindAction(importBtn) { [weak self] _ in self?.openImportPanel() }
        bindAction(removeBtn) { [weak self] _ in
            guard let self = self else { return }
            self.coordinator.removeCustomTheme(id: self.store.settings.theme)
        }
        sidebar.addSubview(sideButtons)

        NSLayoutConstraint.activate([
            searchField.topAnchor.constraint(equalTo: sidebar.topAnchor, constant: 12),
            searchField.leadingAnchor.constraint(equalTo: sidebar.leadingAnchor, constant: 12),
            searchField.trailingAnchor.constraint(equalTo: sidebar.trailingAnchor, constant: -12),

            tableScroll.topAnchor.constraint(equalTo: searchField.bottomAnchor, constant: 8),
            tableScroll.leadingAnchor.constraint(equalTo: sidebar.leadingAnchor, constant: 12),
            tableScroll.trailingAnchor.constraint(equalTo: sidebar.trailingAnchor, constant: -12),
            tableScroll.bottomAnchor.constraint(equalTo: sideButtons.topAnchor, constant: -8),

            sideButtons.leadingAnchor.constraint(equalTo: sidebar.leadingAnchor, constant: 12),
            sideButtons.trailingAnchor.constraint(equalTo: sidebar.trailingAnchor, constant: -12),
            sideButtons.bottomAnchor.constraint(equalTo: sidebar.bottomAnchor, constant: -12),
            sideButtons.heightAnchor.constraint(equalToConstant: 28)
        ])

        // Vertical divider
        let divider = NSBox()
        divider.translatesAutoresizingMaskIntoConstraints = false
        divider.boxType = .separator

        // Right main area
        let right = NSView()
        right.translatesAutoresizingMaskIntoConstraints = false

        // Header row
        themeTitleLabel.font = NSFont.boldSystemFont(ofSize: 16)
        themeTitleLabel.lineBreakMode = .byTruncatingTail
        themeTitleLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        engineBadgeLabel.font = NSFont.boldSystemFont(ofSize: 11)
        engineBadgeLabel.textColor = .systemGreen

        ramLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .medium)
        ramLabel.textColor = .secondaryLabelColor

        populateLangPopup()
        bindAction(langPopup) { [weak self] _ in
            guard let self = self, !self.isSyncing else { return }
            let codes = ["auto"] + MacI18n.supportedLangs
            let idx = self.langPopup.indexOfSelectedItem
            if idx >= 0 && idx < codes.count {
                self.coordinator.setLanguage(codes[idx])
            }
        }

        snapshotBtn.bezelStyle = .rounded
        bindAction(snapshotBtn) { [weak self] _ in self?.triggerSnapshot() }

        resetBtn.bezelStyle = .rounded
        bindAction(resetBtn) { [weak self] _ in
            guard let self = self else { return }
            self.coordinator.resetThemeParams(themeId: self.store.settings.theme)
            self.rebuildThemeControls()
            self.previewGlView?.postJSON(["t": "reset"])
            self.previewGlView?.postJSON(["t": "settings", "v": self.store.paramsFor(self.store.settings.theme)])
        }

        let headerBar = NSStackView(views: [themeTitleLabel, engineBadgeLabel, ramLabel, langPopup, snapshotBtn, resetBtn])
        headerBar.translatesAutoresizingMaskIntoConstraints = false
        headerBar.orientation = .horizontal
        headerBar.alignment = .centerY
        headerBar.spacing = 8
        headerBar.setHuggingPriority(.defaultLow, for: .horizontal)
        right.addSubview(headerBar)

        // Preview container
        previewContainer.translatesAutoresizingMaskIntoConstraints = false
        previewContainer.wantsLayer = true
        previewContainer.layer?.backgroundColor = NSColor(calibratedRed: 0.05, green: 0.07, blue: 0.10, alpha: 1.0).cgColor
        previewContainer.layer?.cornerRadius = 10
        previewContainer.layer?.borderWidth = 1
        previewContainer.layer?.borderColor = NSColor.separatorColor.cgColor

        previewFallbackLabel.translatesAutoresizingMaskIntoConstraints = false
        previewFallbackLabel.alignment = .center
        previewFallbackLabel.textColor = .secondaryLabelColor
        previewFallbackLabel.font = NSFont.systemFont(ofSize: 13)
        previewContainer.addSubview(previewFallbackLabel)
        NSLayoutConstraint.activate([
            previewFallbackLabel.centerXAnchor.constraint(equalTo: previewContainer.centerXAnchor),
            previewFallbackLabel.centerYAnchor.constraint(equalTo: previewContainer.centerYAnchor),
            previewFallbackLabel.leadingAnchor.constraint(greaterThanOrEqualTo: previewContainer.leadingAnchor, constant: 16),
            previewFallbackLabel.trailingAnchor.constraint(lessThanOrEqualTo: previewContainer.trailingAnchor, constant: -16)
        ])
        right.addSubview(previewContainer)

        statusLabel.translatesAutoresizingMaskIntoConstraints = false
        statusLabel.font = NSFont.systemFont(ofSize: 11)
        statusLabel.textColor = .secondaryLabelColor
        statusLabel.isHidden = true
        right.addSubview(statusLabel)

        // Tabs: Customize + System
        tabView.translatesAutoresizingMaskIntoConstraints = false

        let paramsScroll = makeScrollableStack(paramsStack)
        customizeTab.label = i18n.ui("customize", fallback: "Customize")
        customizeTab.view = paramsScroll
        tabView.addTabViewItem(customizeTab)

        let sysScroll = makeScrollableStack(systemStack)
        buildSystemTab()
        systemTab.label = i18n.ui("settings", fallback: "System")
        systemTab.view = sysScroll
        tabView.addTabViewItem(systemTab)

        right.addSubview(tabView)

        NSLayoutConstraint.activate([
            headerBar.topAnchor.constraint(equalTo: right.topAnchor, constant: 12),
            headerBar.leadingAnchor.constraint(equalTo: right.leadingAnchor, constant: 14),
            headerBar.trailingAnchor.constraint(equalTo: right.trailingAnchor, constant: -14),

            previewContainer.topAnchor.constraint(equalTo: headerBar.bottomAnchor, constant: 10),
            previewContainer.leadingAnchor.constraint(equalTo: right.leadingAnchor, constant: 14),
            previewContainer.trailingAnchor.constraint(equalTo: right.trailingAnchor, constant: -14),
            previewContainer.heightAnchor.constraint(equalToConstant: 230),

            statusLabel.topAnchor.constraint(equalTo: previewContainer.bottomAnchor, constant: 6),
            statusLabel.leadingAnchor.constraint(equalTo: right.leadingAnchor, constant: 14),
            statusLabel.trailingAnchor.constraint(equalTo: right.trailingAnchor, constant: -14),

            tabView.topAnchor.constraint(equalTo: statusLabel.bottomAnchor, constant: 6),
            tabView.leadingAnchor.constraint(equalTo: right.leadingAnchor, constant: 14),
            tabView.trailingAnchor.constraint(equalTo: right.trailingAnchor, constant: -14),
            tabView.bottomAnchor.constraint(equalTo: right.bottomAnchor, constant: -12)
        ])

        root.addSubview(sidebar)
        root.addSubview(divider)
        root.addSubview(right)

        NSLayoutConstraint.activate([
            sidebar.topAnchor.constraint(equalTo: root.topAnchor),
            sidebar.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            sidebar.bottomAnchor.constraint(equalTo: root.bottomAnchor),
            sidebar.widthAnchor.constraint(equalToConstant: 310),

            divider.topAnchor.constraint(equalTo: root.topAnchor),
            divider.leadingAnchor.constraint(equalTo: sidebar.trailingAnchor),
            divider.bottomAnchor.constraint(equalTo: root.bottomAnchor),
            divider.widthAnchor.constraint(equalToConstant: 1),

            right.topAnchor.constraint(equalTo: root.topAnchor),
            right.leadingAnchor.constraint(equalTo: divider.trailingAnchor),
            right.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            right.bottomAnchor.constraint(equalTo: root.bottomAnchor)
        ])

        retranslateStatic()
    }

    private func makeScrollableStack(_ stack: NSStackView) -> NSScrollView {
        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = false

        let doc = FlippedView()
        doc.translatesAutoresizingMaskIntoConstraints = false

        stack.translatesAutoresizingMaskIntoConstraints = false
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 10
        stack.edgeInsets = NSEdgeInsets(top: 10, left: 10, bottom: 14, right: 10)
        doc.addSubview(stack)
        scroll.documentView = doc

        NSLayoutConstraint.activate([
            doc.widthAnchor.constraint(equalTo: scroll.contentView.widthAnchor),
            stack.topAnchor.constraint(equalTo: doc.topAnchor),
            stack.leadingAnchor.constraint(equalTo: doc.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: doc.trailingAnchor),
            stack.bottomAnchor.constraint(equalTo: doc.bottomAnchor)
        ])
        return scroll
    }

    private func makeCard(title: String? = nil) -> (NSBox, NSStackView) {
        let box = NSBox()
        box.boxType = .custom
        box.cornerRadius = 8
        box.borderWidth = 1
        box.borderColor = NSColor.separatorColor
        box.fillColor = NSColor.controlBackgroundColor
        box.contentViewMargins = NSSize(width: 12, height: 10)
        box.translatesAutoresizingMaskIntoConstraints = false

        let inner = NSStackView()
        inner.translatesAutoresizingMaskIntoConstraints = false
        inner.orientation = .vertical
        inner.alignment = .leading
        inner.spacing = 8
        if let title = title, !title.isEmpty {
            let lbl = NSTextField(labelWithString: title)
            lbl.font = NSFont.boldSystemFont(ofSize: 12)
            lbl.textColor = .secondaryLabelColor
            inner.addArrangedSubview(lbl)
        }
        box.contentView = inner
        return (box, inner)
    }

    private func makeRow(label: String, control: NSView, hint: String = "") -> NSView {
        let row = NSStackView()
        row.orientation = .horizontal
        row.alignment = .centerY
        row.spacing = 10
        row.translatesAutoresizingMaskIntoConstraints = false

        let lbl = NSTextField(labelWithString: label)
        lbl.lineBreakMode = .byWordWrapping
        lbl.toolTip = hint.isEmpty ? nil : hint
        lbl.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        let spacer = NSView()
        spacer.setContentHuggingPriority(.defaultLow, for: .horizontal)

        row.addArrangedSubview(lbl)
        row.addArrangedSubview(spacer)
        row.addArrangedSubview(control)
        return row
    }

    private func buildSystemTab() {
        let (glBox, glInner) = makeCard(title: "Rust OpenGL 3.3 Core")
        let glDesc = NSTextField(wrappingLabelWithString: "All built-in and custom GLSL themes render natively on Rust OpenGL 3.3 Core with zero WebKit/WebView processes.")
        glDesc.font = NSFont.systemFont(ofSize: 12)
        glDesc.textColor = .secondaryLabelColor
        glInner.addArrangedSubview(glDesc)
        systemStack.addArrangedSubview(glBox)
        glBox.widthAnchor.constraint(equalTo: systemStack.widthAnchor, constant: -20).isActive = true

        let (perfBox, perfInner) = makeCard(title: i18n.ui("settings", fallback: "System"))
        bindAction(lowModeSwitch) { [weak self] sender in
            guard let self = self, !self.isSyncing, let sw = sender as? NSSwitch else { return }
            self.coordinator.setLowMode(sw.state == .on)
        }
        bindAction(disableAutoPauseSwitch) { [weak self] sender in
            guard let self = self, !self.isSyncing, let sw = sender as? NSSwitch else { return }
            self.coordinator.setDisableAutoPause(sw.state == .on)
        }
        bindAction(solarSyncSwitch) { [weak self] sender in
            guard let self = self, !self.isSyncing, let sw = sender as? NSSwitch else { return }
            self.coordinator.setSolarSync(sw.state == .on)
        }
        bindAction(windowAwareSwitch) { [weak self] sender in
            guard let self = self, !self.isSyncing, let sw = sender as? NSSwitch else { return }
            self.coordinator.setWindowAware(sw.state == .on)
        }

        displayModePopup.removeAllItems()
        displayModePopup.addItems(withTitles: displayModes)
        bindAction(displayModePopup) { [weak self] _ in
            guard let self = self, !self.isSyncing else { return }
            let idx = self.displayModePopup.indexOfSelectedItem
            if idx >= 0 && idx < self.displayModes.count {
                self.coordinator.setDisplayMode(self.displayModes[idx])
            }
        }

        playlistStepper.minValue = 1
        playlistStepper.maxValue = 1440
        playlistStepper.increment = 5
        playlistStepper.valueWraps = false
        bindAction(playlistSwitch) { [weak self] _ in
            guard let self = self, !self.isSyncing else { return }
            self.coordinator.setPlaylist(enabled: self.playlistSwitch.state == .on, intervalMin: self.playlistStepper.integerValue)
        }
        bindAction(playlistStepper) { [weak self] _ in
            guard let self = self, !self.isSyncing else { return }
            let mins = max(1, min(1440, self.playlistStepper.integerValue))
            self.playlistIntervalField.stringValue = "\(mins) min"
            self.coordinator.setPlaylist(enabled: self.playlistSwitch.state == .on, intervalMin: mins)
        }
        let playlistRight = NSStackView(views: [playlistIntervalField, playlistStepper, playlistSwitch])
        playlistRight.orientation = .horizontal
        playlistRight.alignment = .centerY
        playlistRight.spacing = 6

        let diagBtn = NSButton(title: i18n.ui("exportDiagnostics", fallback: "Export Diagnostics"), target: nil, action: nil)
        diagBtn.bezelStyle = .rounded
        bindAction(diagBtn) { [weak self] _ in
            guard let self = self else { return }
            switch self.coordinator.exportDiagnostics() {
            case .success(let url):
                self.showStatus("Diagnostics saved: \(url.path)")
            case .failure(let err):
                self.showStatus("Diagnostics error: \(err.localizedDescription)")
            }
        }

        for r in [
            makeRow(label: i18n.ui("lowMode", fallback: "Low-power mode (15 FPS)"), control: lowModeSwitch),
            makeRow(label: i18n.ui("disableAutoPause", fallback: "Keep running behind fullscreen windows"), control: disableAutoPauseSwitch),
            makeRow(label: i18n.ui("solarSync", fallback: "Solar day/night sync"), control: solarSyncSwitch),
            makeRow(label: i18n.ui("windowAware", fallback: "Window-aware scenery"), control: windowAwareSwitch),
            makeRow(label: i18n.ui("displayMode", fallback: "Multi-monitor mode"), control: displayModePopup),
            makeRow(label: i18n.ui("playlist", fallback: "Theme playlist rotation"), control: playlistRight),
            makeRow(label: i18n.ui("diagnostics", fallback: "Diagnostics"), control: diagBtn)
        ] {
            perfInner.addArrangedSubview(r)
            r.widthAnchor.constraint(equalTo: perfInner.widthAnchor).isActive = true
        }
        systemStack.addArrangedSubview(perfBox)
        perfBox.widthAnchor.constraint(equalTo: systemStack.widthAnchor, constant: -20).isActive = true
    }

    private func populateLangPopup() {
        isSyncing = true
        defer { isSyncing = false }
        langPopup.removeAllItems()
        langPopup.addItem(withTitle: i18n.ui("langAuto", fallback: "Auto"))
        for code in MacI18n.supportedLangs {
            langPopup.addItem(withTitle: i18n.langDisplayName(code))
        }
        let codes = ["auto"] + MacI18n.supportedLangs
        if let idx = codes.firstIndex(of: store.settings.lang) {
            langPopup.selectItem(at: idx)
        } else {
            langPopup.selectItem(at: 0)
        }
    }

    private func retranslateStatic() {
        searchField.placeholderString = i18n.ui("themes", fallback: "Themes") + "…"
        importBtn.title = "+ " + i18n.ui("importTheme", fallback: "Import")
        removeBtn.title = i18n.ui("removeTheme", fallback: "Remove")
        snapshotBtn.title = i18n.ui("shareImage", fallback: "Snapshot")
        resetBtn.title = i18n.ui("reset", fallback: "Reset")
        customizeTab.label = i18n.ui("customize", fallback: "Customize")
        systemTab.label = i18n.ui("settings", fallback: "System")
        populateLangPopup()
    }

    // MARK: - Live Updates from Coordinator
    func refreshAfterExternalChange() {
        i18n.setSetting(store.settings.lang)
        retranslateStatic()
        reloadThemeList()
        rebuildThemeControls()
        syncSystemControls()
        syncPreview()
    }

    func updateRamMb(_ mb: Int) {
        if mb > 0 {
            ramLabel.stringValue = "RAM: \(mb) MB"
        }
    }

    func updatePreviewIcons(_ iconRects: [[Int]], screenSize: NSSize) {
        guard let gl = previewGlView else { return }
        let sw = max(1.0, Double(screenSize.width))
        let sh = max(1.0, Double(screenSize.height))
        let backing = gl.convertToBacking(gl.bounds)
        let pw = max(64.0, Double(backing.width))
        let ph = max(64.0, Double(backing.height))
        let sx = pw / sw
        let sy = ph / sh
        let scaled: [[Int]] = iconRects.compactMap { r in
            guard r.count >= 4 else { return nil }
            return [
                Int((Double(r[0]) * sx).rounded()),
                Int((Double(r[1]) * sy).rounded()),
                Int((Double(r[2]) * sx).rounded()),
                Int((Double(r[3]) * sy).rounded())
            ]
        }
        gl.postJSON(["t": "icons", "vis": !scaled.isEmpty, "r": scaled])
    }

    private func showStatus(_ msg: String) {
        statusLabel.stringValue = msg
        statusLabel.isHidden = msg.isEmpty
    }

    // MARK: - Theme Gallery (NSTableView)
    private func reloadThemeList() {
        isSyncing = true
        defer { isSyncing = false }
        let needle = filterText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let all = store.allThemes()
        if needle.isEmpty {
            filteredThemes = all
        } else {
            filteredThemes = all.filter { item in
                let id = (item["id"] as? String ?? "").lowercased()
                let name = i18n.themeName(id, fallback: item["name"] as? String ?? id).lowercased()
                let desc = i18n.themeDesc(id, fallback: item["desc"] as? String ?? "").lowercased()
                return id.contains(needle) || name.contains(needle) || desc.contains(needle)
            }
        }
        tableView.reloadData()
        if let idx = filteredThemes.firstIndex(where: { ($0["id"] as? String) == store.settings.theme }) {
            tableView.selectRowIndexes(IndexSet(integer: idx), byExtendingSelection: false)
            tableView.scrollRowToVisible(idx)
        }
        updateRemoveButtonVisibility()
    }

    private func updateRemoveButtonVisibility() {
        let meta = store.findTheme(id: store.settings.theme)
        let isCustom = (meta?["custom"] as? Bool == true) || (meta?["imported"] as? Bool == true) || store.settings.theme.hasPrefix("custom-")
        removeBtn.isEnabled = isCustom
    }

    func numberOfRows(in tableView: NSTableView) -> Int {
        return filteredThemes.count
    }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        guard row >= 0 && row < filteredThemes.count else { return nil }
        let theme = filteredThemes[row]
        let tid = theme["id"] as? String ?? ""
        let title = i18n.themeName(tid, fallback: theme["name"] as? String ?? tid)
        let desc = i18n.themeDesc(tid, fallback: theme["desc"] as? String ?? "")
        let engine = (theme["engine"] as? String ?? "").lowercased()
        let mediaType = (theme["mediaType"] as? String ?? "").lowercased()
        let badge: String
        if engine == "opengl-rust" { badge = "Rust Plugin" }
        else if engine == "opengl-glsl" { badge = mediaType == "image" ? "Image · GL" : "GLSL" }
        else if engine == "native-video" || mediaType == "video" { badge = "Video" }
        else { badge = "Rust GL" }

        let cell = NSView(frame: NSRect(x: 0, y: 0, width: 276, height: 56))

        let imgView = NSImageView()
        imgView.translatesAutoresizingMaskIntoConstraints = false
        imgView.imageScaling = .scaleProportionallyUpOrDown
        imgView.wantsLayer = true
        imgView.layer?.cornerRadius = 6
        imgView.layer?.masksToBounds = true
        imgView.layer?.backgroundColor = NSColor(calibratedWhite: 0.14, alpha: 1.0).cgColor
        if let cached = thumbCache[tid] {
            imgView.image = cached
        } else if let url = store.resolveThumbnailURL(for: theme), let img = NSImage(contentsOf: url) {
            thumbCache[tid] = img
            imgView.image = img
        }

        let nameLbl = NSTextField(labelWithString: title)
        nameLbl.translatesAutoresizingMaskIntoConstraints = false
        nameLbl.font = NSFont.boldSystemFont(ofSize: 13)
        nameLbl.lineBreakMode = .byTruncatingTail

        let badgeLbl = NSTextField(labelWithString: badge)
        badgeLbl.translatesAutoresizingMaskIntoConstraints = false
        badgeLbl.font = NSFont.boldSystemFont(ofSize: 10)
        badgeLbl.textColor = .systemTeal
        badgeLbl.setContentHuggingPriority(.required, for: .horizontal)

        let descLbl = NSTextField(labelWithString: desc)
        descLbl.translatesAutoresizingMaskIntoConstraints = false
        descLbl.font = NSFont.systemFont(ofSize: 11)
        descLbl.textColor = .secondaryLabelColor
        descLbl.lineBreakMode = .byTruncatingTail

        cell.addSubview(imgView)
        cell.addSubview(nameLbl)
        cell.addSubview(badgeLbl)
        cell.addSubview(descLbl)

        NSLayoutConstraint.activate([
            imgView.leadingAnchor.constraint(equalTo: cell.leadingAnchor, constant: 6),
            imgView.centerYAnchor.constraint(equalTo: cell.centerYAnchor),
            imgView.widthAnchor.constraint(equalToConstant: 56),
            imgView.heightAnchor.constraint(equalToConstant: 40),

            nameLbl.topAnchor.constraint(equalTo: cell.topAnchor, constant: 9),
            nameLbl.leadingAnchor.constraint(equalTo: imgView.trailingAnchor, constant: 8),
            nameLbl.trailingAnchor.constraint(lessThanOrEqualTo: badgeLbl.leadingAnchor, constant: -6),

            badgeLbl.centerYAnchor.constraint(equalTo: nameLbl.centerYAnchor),
            badgeLbl.trailingAnchor.constraint(equalTo: cell.trailingAnchor, constant: -8),

            descLbl.topAnchor.constraint(equalTo: nameLbl.bottomAnchor, constant: 3),
            descLbl.leadingAnchor.constraint(equalTo: imgView.trailingAnchor, constant: 8),
            descLbl.trailingAnchor.constraint(equalTo: cell.trailingAnchor, constant: -8)
        ])
        return cell
    }

    func tableViewSelectionDidChange(_ notification: Notification) {
        guard !isSyncing else { return }
        let row = tableView.selectedRow
        guard row >= 0 && row < filteredThemes.count,
              let tid = filteredThemes[row]["id"] as? String else { return }
        if tid != store.settings.theme {
            coordinator.selectTheme(id: tid)
        }
        updateRemoveButtonVisibility()
        rebuildThemeControls()
        syncPreview()
    }

    func controlTextDidChange(_ obj: Notification) {
        filterText = searchField.stringValue
        reloadThemeList()
    }

    // MARK: - Live OpenGL Preview
    private func syncPreview() {
        let tid = store.settings.theme
        let meta = store.findTheme(id: tid)
        let name = i18n.themeName(tid, fallback: meta?["name"] as? String ?? tid)
        themeTitleLabel.stringValue = name

        let canGl = NativeGlSupport.shouldUseNativeGl(
            themeId: tid,
            glAvailable: NativeGlLibrary.isAvailable,
            themeMeta: meta
        )
        if canGl, let lib = NativeGlLibrary.shared {
            if previewGlView == nil {
                if let gl = NativeGlView(frame: previewContainer.bounds, lib: lib) {
                    gl.translatesAutoresizingMaskIntoConstraints = false
                    previewContainer.addSubview(gl)
                    NSLayoutConstraint.activate([
                        gl.topAnchor.constraint(equalTo: previewContainer.topAnchor),
                        gl.bottomAnchor.constraint(equalTo: previewContainer.bottomAnchor),
                        gl.leadingAnchor.constraint(equalTo: previewContainer.leadingAnchor),
                        gl.trailingAnchor.constraint(equalTo: previewContainer.trailingAnchor)
                    ])
                    previewGlView = gl
                }
            }
            if let gl = previewGlView {
                previewFallbackLabel.isHidden = true
                gl.isHidden = false
                gl.setLowMode(store.settings.lowMode)
                gl.postJSON(["t": "lowMode", "v": store.settings.lowMode])
                gl.postJSON(["t": "theme", "id": tid])
                if let customMsg = NativeGlSupport.buildCustomGlMessage(meta) {
                    gl.postJSON(customMsg)
                }
                gl.postJSON(["t": "settings", "v": store.paramsFor(tid)])
                gl.setPaused(window?.isMiniaturized ?? false)
                return
            }
        }

        previewGlView?.setPaused(true)
        previewGlView?.isHidden = true
        previewFallbackLabel.isHidden = false
        let isVideo = (meta?["engine"] as? String) == "native-video" || (meta?["mediaType"] as? String) == "video"
        previewFallbackLabel.stringValue = isVideo
            ? "\(name)\nNative Hardware Video (AVFoundation)"
            : "\(name)\nRust OpenGL 3.3 Core"
    }

    // MARK: - Dynamic Theme Controls
    private func formatValue(_ param: [String: Any], value: Double) -> String {
        let fmt = param["format"] as? String ?? ""
        let unit = param["unit"] as? String ?? ""
        let step = (param["step"] as? NSNumber)?.doubleValue ?? 1.0
        if fmt == "times" {
            return String(format: step < 0.1 ? "%.2f×" : "%.1f×", value)
        }
        if fmt == "pct" || fmt == "percent" {
            return "\(Int((value * 100.0).rounded()))%"
        }
        if abs(step - step.rounded()) < 1e-6 {
            return "\(Int(value.rounded()))\(unit)"
        }
        return String(format: step < 0.1 ? "%.2f%@" : "%.1f%@", value, unit)
    }

    private func isToggleParam(_ param: [String: Any]) -> Bool {
        if param["options"] != nil { return false }
        let ptype = (param["type"] as? String ?? "").lowercased()
        if ptype == "audio" || ptype == "color" { return false }
        if ptype == "toggle" { return true }
        let lo = (param["min"] as? NSNumber)?.doubleValue
        let hi = (param["max"] as? NSNumber)?.doubleValue
        let st = (param["step"] as? NSNumber)?.doubleValue
        let unit = param["unit"] as? String ?? ""
        let fmt = param["format"] as? String ?? ""
        return lo == 0 && hi == 1 && st == 1 && unit.isEmpty && fmt.isEmpty
    }

    private func rebuildThemeControls() {
        paramTargets.removeAll()
        for v in paramsStack.arrangedSubviews {
            paramsStack.removeArrangedSubview(v)
            v.removeFromSuperview()
        }

        let tid = store.settings.theme
        let theme = store.findTheme(id: tid) ?? [:]
        let desc = i18n.themeDesc(tid, fallback: theme["desc"] as? String ?? "")
        if !desc.isEmpty {
            let dlbl = NSTextField(wrappingLabelWithString: desc)
            dlbl.font = NSFont.systemFont(ofSize: 12)
            dlbl.textColor = .secondaryLabelColor
            paramsStack.addArrangedSubview(dlbl)
            dlbl.widthAnchor.constraint(equalTo: paramsStack.widthAnchor, constant: -20).isActive = true
        }

        let saved = store.paramsFor(tid)
        if (theme["adaptive"] as? Bool) == true {
            let (card, inner) = makeCard()
            let sw = NSSwitch()
            let cur = (saved["adaptive"] as? NSNumber)?.intValue ?? 1
            sw.state = cur != 0 ? .on : .off
            bindParamAction(sw) { [weak self] sender in
                guard let self = self, let s = sender as? NSSwitch else { return }
                self.applyParam(themeId: tid, key: "adaptive", value: s.state == .on ? 1 : 0)
            }
            let r = makeRow(label: i18n.ui("adaptive", fallback: "React to desktop icons"), control: sw)
            inner.addArrangedSubview(r)
            r.widthAnchor.constraint(equalTo: inner.widthAnchor).isActive = true
            paramsStack.addArrangedSubview(card)
            card.widthAnchor.constraint(equalTo: paramsStack.widthAnchor, constant: -20).isActive = true
        }

        var hasSeed = false
        if let groups = theme["groups"] as? [[String: Any]] {
            for (gIdx, grp) in groups.enumerated() {
                guard let params = grp["params"] as? [[String: Any]], !params.isEmpty else { continue }
                let gTitle = i18n.groupName(tid, index: gIdx, fallback: grp["name"] as? String ?? "")
                let (card, inner) = makeCard(title: gTitle)
                for param in params {
                    guard let key = param["key"] as? String else { continue }
                    if key == "seed" { hasSeed = true }
                    if let view = buildParamView(themeId: tid, param: param, saved: saved) {
                        inner.addArrangedSubview(view)
                        view.widthAnchor.constraint(equalTo: inner.widthAnchor).isActive = true
                    }
                }
                paramsStack.addArrangedSubview(card)
                card.widthAnchor.constraint(equalTo: paramsStack.widthAnchor, constant: -20).isActive = true
            }
        }

        if !hasSeed {
            let (card, inner) = makeCard()
            let btn = NSButton(title: "🎲", target: nil, action: nil)
            btn.bezelStyle = .rounded
            bindParamAction(btn) { [weak self] _ in
                self?.applyParam(themeId: tid, key: "seed", value: Int.random(in: 1...999_999))
            }
            let r = makeRow(label: i18n.ui("randomize", fallback: "New variation (seed)"), control: btn)
            inner.addArrangedSubview(r)
            r.widthAnchor.constraint(equalTo: inner.widthAnchor).isActive = true
            paramsStack.addArrangedSubview(card)
            card.widthAnchor.constraint(equalTo: paramsStack.widthAnchor, constant: -20).isActive = true
        }
    }

    private func buildParamView(themeId tid: String, param: [String: Any], saved: [String: Any]) -> NSView? {
        guard let key = param["key"] as? String else { return nil }
        let label = i18n.paramLabel(tid, key: key, fallback: param["label"] as? String ?? key)
        let hint = i18n.paramHint(tid, key: key, fallback: param["hint"] as? String ?? "")
        let curVal = saved[key] ?? param["default"]
        let ptype = (param["type"] as? String ?? "").lowercased()

        if ptype == "audio" {
            return nil
        }

        if ptype == "color" {
            let well = NSColorWell(frame: NSRect(x: 0, y: 0, width: 44, height: 24))
            well.color = NSColor.fromHex(curVal as? String ?? "#4a90e2")
            bindParamAction(well) { [weak self] sender in
                guard let self = self, let cw = sender as? NSColorWell else { return }
                self.applyParam(themeId: tid, key: key, value: cw.color.toHexString())
            }
            return makeRow(label: label, control: well, hint: hint)
        }

        if let rawOpts = param["options"] as? [Any], !rawOpts.isEmpty {
            let fallbackOpts = rawOpts.map { "\($0)" }
            let opts = i18n.paramOptions(tid, key: key, fallback: fallbackOpts)
            let values = param["values"] as? [Any]
            let popup = NSPopUpButton()
            popup.addItems(withTitles: opts)
            var activeIdx = 0
            if let vals = values {
                let curStr = curVal.map { "\($0)" } ?? ""
                for (i, v) in vals.enumerated() where "\(v)" == curStr {
                    activeIdx = i
                    break
                }
            } else if let n = curVal as? NSNumber {
                activeIdx = max(0, min(opts.count - 1, n.intValue))
            }
            popup.selectItem(at: activeIdx)
            bindParamAction(popup) { [weak self] sender in
                guard let self = self, let pop = sender as? NSPopUpButton else { return }
                let idx = pop.indexOfSelectedItem
                guard idx >= 0 else { return }
                let outVal: Any = (values != nil && idx < values!.count) ? values![idx] : idx
                self.applyParam(themeId: tid, key: key, value: outVal)
            }
            return makeRow(label: label, control: popup, hint: hint)
        }

        if isToggleParam(param) {
            let sw = NSSwitch()
            let on: Bool
            if let b = curVal as? Bool { on = b }
            else if let n = curVal as? NSNumber { on = n.intValue != 0 }
            else { on = false }
            sw.state = on ? .on : .off
            bindParamAction(sw) { [weak self] sender in
                guard let self = self, let s = sender as? NSSwitch else { return }
                self.applyParam(themeId: tid, key: key, value: s.state == .on ? 1 : 0)
            }
            return makeRow(label: label, control: sw, hint: hint)
        }

        if let loNum = param["min"] as? NSNumber, let hiNum = param["max"] as? NSNumber {
            let lo = loNum.doubleValue
            let hi = hiNum.doubleValue
            let step = (param["step"] as? NSNumber)?.doubleValue ?? 0.01
            let initial = max(lo, min(hi, (curVal as? NSNumber)?.doubleValue ?? lo))

            let col = NSStackView()
            col.orientation = .vertical
            col.alignment = .leading
            col.spacing = 4
            col.translatesAutoresizingMaskIntoConstraints = false

            let valLbl = NSTextField(labelWithString: formatValue(param, value: initial))
            valLbl.font = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular)
            valLbl.textColor = .secondaryLabelColor
            let top = makeRow(label: label, control: valLbl, hint: hint)

            let slider = NSSlider(value: initial, minValue: lo, maxValue: hi, target: nil, action: nil)
            slider.isContinuous = true
            bindParamAction(slider) { [weak self] sender in
                guard let self = self, let sl = sender as? NSSlider else { return }
                let snapped = (sl.doubleValue / step).rounded() * step
                let clamped = max(lo, min(hi, snapped))
                valLbl.stringValue = self.formatValue(param, value: clamped)
                if abs(step - step.rounded()) < 1e-6 {
                    self.applyParam(themeId: tid, key: key, value: Int(clamped.rounded()))
                } else {
                    self.applyParam(themeId: tid, key: key, value: (clamped * 10000.0).rounded() / 10000.0)
                }
            }

            col.addArrangedSubview(top)
            col.addArrangedSubview(slider)
            top.widthAnchor.constraint(equalTo: col.widthAnchor).isActive = true
            slider.widthAnchor.constraint(equalTo: col.widthAnchor).isActive = true
            return col
        }
        return nil
    }

    private func applyParam(themeId: String, key: String, value: Any) {
        coordinator.setThemeParam(themeId: themeId, key: key, value: value)
        if themeId == store.settings.theme {
            previewGlView?.postJSON(["t": "settings", "v": [key: value]])
        }
    }

    private func syncSystemControls() {
        isSyncing = true
        defer { isSyncing = false }
        let s = store.settings
        lowModeSwitch.state = s.lowMode ? .on : .off
        disableAutoPauseSwitch.state = s.disableAutoPause ? .on : .off
        solarSyncSwitch.state = s.solarSync ? .on : .off
        windowAwareSwitch.state = s.windowAware ? .on : .off
        if let idx = displayModes.firstIndex(of: s.displayMode) {
            displayModePopup.selectItem(at: idx)
        }
        playlistSwitch.state = s.playlistEnabled ? .on : .off
        playlistStepper.integerValue = s.playlistIntervalMin
        playlistIntervalField.stringValue = "\(s.playlistIntervalMin) min"
    }

    // MARK: - Actions
    private func openImportPanel() {
        guard let win = window else { return }
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.title = i18n.ui("importTheme", fallback: "Import DiyarDesk Theme")
        panel.message = "Supported: .deskland, .zip (GLSL/video), .frag, .glsl, images (.png/.jpg/.webp/.gif/.bmp), .mp4/.mov"
        panel.beginSheetModal(for: win) { [weak self] resp in
            guard let self = self, resp == .OK, let url = panel.url else { return }
            switch self.coordinator.importTheme(from: url) {
            case .success(let entry):
                let name = entry["name"] as? String ?? "Theme"
                self.showStatus("Imported: \(name)")
                self.refreshAfterExternalChange()
            case .failure(let err):
                self.showStatus("Import failed: \(err.localizedDescription)")
            }
        }
    }

    private func triggerSnapshot() {
        switch coordinator.captureSnapshot() {
        case .success(let url):
            showStatus("Snapshot saved & copied: \(url.path)")
        case .failure(let err):
            showStatus("Snapshot failed: \(err.localizedDescription)")
        }
    }

    // MARK: - NSWindowDelegate
    func windowDidMiniaturize(_ notification: Notification) {
        previewGlView?.setPaused(true)
    }

    func windowDidDeminiaturize(_ notification: Notification) {
        previewGlView?.setPaused(false)
    }

    func windowWillClose(_ notification: Notification) {
        previewGlView?.teardown()
        previewGlView = nil
        coordinator.onSettingsWindowClosed()
    }
}
