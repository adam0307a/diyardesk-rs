/*
 * Deskland / DiyarDesk native Rust + OpenGL 3.3 Core wallpaper for KDE Plasma 6 (Wayland).
 *
 * Always renders via NativeGlLayer.qml (`libdiyardesk_plasma_gl.so` + `libdiyardesk_gl.so`).
 */

import QtQuick
import Qt.labs.platform
import org.kde.kwindowsystem
import org.kde.plasma.plasmoid
import org.kde.taskmanager as TaskManager

WallpaperItem {
    id: root
    objectName: "desklandWallpaper"

    property string homeDir: {
        var base = String(StandardPaths.writableLocation(StandardPaths.GenericConfigLocation));
        base = base.replace(/^file:\/\//, "");
        base = base.replace(/\/\.config\/?$/, "");
        return base.replace(/\/+$/, "");
    }

    property string theme: "papercut"
    property bool settingsLoaded: false
    property var themeParams: ({})

    property bool windowPaused: false
    property bool screenshotPaused: false
    property bool lowMode: false
    property bool disableAutoPause: false
    property var iconMover: null
    readonly property bool showingDesktop: KWindowSystem.showingDesktop
    readonly property bool effectivePaused: !disableAutoPause && (screenshotPaused || (windowPaused && !showingDesktop))

    onShowingDesktopChanged: pauseEvalTimer.restart()

    property string _lastParamsJson: ""

    function applySettingsObject(data) {
        if (!data || typeof data !== "object") return;
        if (typeof data.theme === "string" && data.theme.length > 0 && data.theme !== root.theme) {
            root.theme = data.theme;
        }
        var nextLow = !!data.lowMode;
        if (nextLow !== root.lowMode) {
            root.lowMode = nextLow;
            root.updateWindowPause();
        }
        var nextDisable = !!data.disableAutoPause;
        if (nextDisable !== root.disableAutoPause) {
            root.disableAutoPause = nextDisable;
            root.updateWindowPause();
        }
        var p = (data.params && data.params[root.theme]) ? data.params[root.theme] : {};
        var serialized = JSON.stringify(p);
        if (serialized !== root._lastParamsJson) {
            root._lastParamsJson = serialized;
            root.themeParams = p;
        }
    }

    function pollHostSettings() {
        if (!root.homeDir) return;
        var bridge = hostBridgeLoader.item;
        if (!bridge || typeof bridge.readFileText !== "function") return;
        var txt = bridge.readFileText(root.homeDir + "/.config/deskland/settings.json");
        if (txt && txt.length > 0) {
            try { applySettingsObject(JSON.parse(txt)); } catch (e) {}
        }
    }

    function dispatchPointer(kind, x, y) {
        if (root.effectivePaused) return;
        if (engineLoader.item && typeof engineLoader.item.dispatchPointer === "function") {
            engineLoader.item.dispatchPointer(kind, x, y);
        }
    }

    function updateWindowPause() {
        var covered = false;
        var hasScreenshot = false;
        var count = tasksModel.count;
        for (var i = 0; i < count; i++) {
            var idx = tasksModel.index(i, 0);
            if (!tasksModel.data(idx, TaskManager.AbstractTasksModel.IsWindow))
                continue;
            if (tasksModel.data(idx, TaskManager.AbstractTasksModel.IsMinimized))
                continue;
            if (tasksModel.data(idx, TaskManager.AbstractTasksModel.IsHidden))
                continue;
            var appId = String(tasksModel.data(idx, TaskManager.AbstractTasksModel.AppId) || "").toLowerCase();
            if (appId.indexOf("deskland") !== -1 || appId.indexOf("diyardesk") !== -1)
                continue;
            if (appId.indexOf("spectacle") !== -1 || appId.indexOf("flameshot") !== -1 || appId.indexOf("ksnip") !== -1) {
                hasScreenshot = true;
                covered = true;
                break;
            }
            if (!tasksModel.data(idx, TaskManager.AbstractTasksModel.IsActive))
                continue;
            if (tasksModel.data(idx, TaskManager.AbstractTasksModel.SkipTaskbar))
                continue;
            if (!KWindowSystem.showingDesktop
                    && (Boolean(tasksModel.data(idx, TaskManager.AbstractTasksModel.IsFullScreen))
                        || (root.lowMode && Boolean(tasksModel.data(idx, TaskManager.AbstractTasksModel.IsMaximized))))) {
                covered = true;
                break;
            }
        }
        root.screenshotPaused = hasScreenshot;
        root.windowPaused = (KWindowSystem.showingDesktop && !hasScreenshot) ? false : covered;
    }

    Loader {
        id: hostBridgeLoader
        asynchronous: false
        source: Qt.resolvedUrl("HostBridge.qml")
        onStatusChanged: {
            if (status === Loader.Ready) {
                root.pollHostSettings();
            }
        }
    }

    Timer {
        id: pauseEvalTimer
        interval: 80
        repeat: false
        onTriggered: root.updateWindowPause()
    }

    Timer {
        id: configPollTimer
        interval: 1000
        repeat: true
        running: hostBridgeLoader.status === Loader.Ready
        onTriggered: root.pollHostSettings()
    }

    TaskManager.ActivityInfo {
        id: activityInfo
    }

    TaskManager.TasksModel {
        id: tasksModel
        groupMode: TaskManager.TasksModel.GroupDisabled
        filterByCurrentVirtualDesktop: true
        filterByActivity: true
        activity: activityInfo.currentActivity
        filterMinimized: true
        filterHidden: true
        onActiveTaskChanged: pauseEvalTimer.restart()
        onCountChanged: pauseEvalTimer.restart()
        onDataChanged: pauseEvalTimer.restart()
        onRowsInserted: pauseEvalTimer.restart()
        onRowsRemoved: pauseEvalTimer.restart()
        onModelReset: pauseEvalTimer.restart()
    }

    Loader {
        id: engineLoader
        anchors.fill: parent
        asynchronous: false
        source: root.settingsLoaded ? Qt.resolvedUrl("NativeGlLayer.qml") : ""

        onLoaded: {
            if (!item) return;
            item.themeId = Qt.binding(function () { return root.theme; });
            item.lowMode = Qt.binding(function () { return root.lowMode; });
            item.hostPaused = Qt.binding(function () { return root.effectivePaused; });
            item.themeParams = Qt.binding(function () { return root.themeParams; });
            item.homeDir = Qt.binding(function () { return root.homeDir; });
        }
    }

    Connections {
        target: engineLoader.item
        ignoreUnknownSignals: true
        function onMoveIconsRequested(rawJson) {
            var mover = root.iconMover;
            if (mover && typeof mover.applyMoveIcons === "function") {
                mover.applyMoveIcons(rawJson);
            }
        }
    }

    Component.onCompleted: {
        pollHostSettings();
        root.settingsLoaded = true;
        updateWindowPause();
    }

    Component.onDestruction: {
        if (root.iconMover && typeof root.iconMover.resetMoveIcons === "function") {
            root.iconMover.resetMoveIcons(true);
        }
    }
}
