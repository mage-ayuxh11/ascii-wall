import QtQuick
import QtMultimedia
import org.kde.plasma.plasmoid

WallpaperItem {
    id: root

    function toFileUrl(raw) {
        const s = (raw || "").trim()
        if (s.length === 0)
            return ""
        if (s.startsWith("file://") || s.startsWith("qrc:/") || s.startsWith("http"))
            return s
        return "file://" + s
    }

    function resolveTransitionId(slug) {
        const key = (slug || "ascii_cascade").trim().toLowerCase()
        switch (key) {
        case "none": return 0
        case "ascii_cascade": return 1
        case "matrix_rain": return 2
        case "glyph_decode": return 3
        case "radial_shockwave": return 4
        case "crt_sweep": return 5
        case "luminance_bloom": return 6
        case "ordered_dither": return 7
        case "diagonal_curtain": return 8
        case "typewriter": return 9
        case "ascii_blinds": return 10
        case "glitch_slice": return 11
        case "random": return 1 + Math.floor(Math.random() * 11)
        default: return 1
        }
    }

    readonly property string rawInput: (root.configuration.InputPath || "").trim()
    readonly property string inputUrl: toFileUrl(rawInput)
    readonly property string posterUrl: toFileUrl(root.configuration.TransitionPosterPath)
    readonly property bool isVideo: /\.(mp4|mkv|webm|mov|avi|m4v)$/i.test(rawInput)
    readonly property string currentDisplayUrl: posterUrl.length > 0
        ? posterUrl
        : (isVideo ? "" : inputUrl)
    readonly property bool prevIsImage: prevDisplayUrl.length > 0
        && !/\.(mp4|mkv|webm|mov|avi|m4v)(\?.*)?$/i.test(prevDisplayUrl)

    readonly property string symbolStyle: (root.configuration.SymbolStyle || "classic").trim().toLowerCase()
    readonly property bool isOriginal: symbolStyle === "original"
    readonly property real symbolStyleFloat: {
        if (symbolStyle === "braille") return 2.0
        if (symbolStyle === "blocks") return 3.0
        if (symbolStyle === "original") return 4.0
        return 0.0
    }
    readonly property string activeCharset: {
        const raw = root.configuration.Charset || ""
        if (raw.length === 0 || raw === ".',:;clodxkO0KXN%@")
            return " .',:;clodxkO0KXN%@"
        return raw
    }
    readonly property int effectiveGlyphCount: {
        if (symbolStyle === "braille") return 9
        if (symbolStyle === "blocks") return 5
        return Math.max(1, activeCharset.length)
    }
    readonly property bool useCustomAtlas: (symbolStyle === "blocks")
        || (activeCharset !== " .',:;clodxkO0KXN%@")
    readonly property int colorModeInt: root.configuration.ColorMode
    readonly property int transitionNonce: root.configuration.TransitionNonce || 0
    readonly property bool pauseWhenCovered: root.configuration.PauseWhenCovered !== undefined
        ? Boolean(root.configuration.PauseWhenCovered)
        : true
    readonly property bool autoEcoOnBattery: root.configuration.AutoEcoOnBattery !== undefined
        ? Boolean(root.configuration.AutoEcoOnBattery)
        : true
    readonly property bool manualPaused: Boolean(root.configuration.ManualPaused)
    readonly property string performanceMode: (root.configuration.PerformanceMode || "balanced").trim().toLowerCase()
    readonly property int configuredFpsCap: root.configuration.VideoFpsCap || 0
    readonly property int effectiveFps: {
        if (configuredFpsCap > 0)
            return configuredFpsCap
        if (performanceMode === "eco")
            return 24
        if (performanceMode === "smooth")
            return 60
        return 30
    }
    readonly property real effectiveEdgeThreshold: (performanceMode === "eco" || shouldPauseForEco)
        ? 1.0
        : root.configuration.EdgeThreshold

    readonly property int cellW: Math.min(24, Math.max(2, root.configuration.CellWidth || 4))
    readonly property int cellH: Math.min(32, Math.max(2, root.configuration.CellHeight || 8))
    readonly property bool useCustomCellSize: Boolean(root.configuration.UseCustomCellSize)
    readonly property int effectiveCellW: {
        const w = Math.max(4, cellW)
        if (useCustomCellSize) {
            return cellW
        }
        if (symbolStyle === "braille") {
            if (w <= 4) return 6
            if (w <= 6) return Math.round(6 + (w - 4) * 2)
            if (w <= 8) return Math.round(10 + (w - 6))
            return Math.round(w * 1.5)
        }
        if (symbolStyle === "blocks") {
            const b = Math.max(w, Math.max(8, cellH) * 0.5)
            return Math.min(64, Math.max(6, Math.round(2 * b - 2)))
        }
        return w
    }
    readonly property int effectiveCellH: {
        const h = Math.max(8, cellH)
        if (useCustomCellSize) {
            return cellH
        }
        if (symbolStyle === "braille") {
            if (h <= 8) return 12
            if (h <= 12) return Math.round(12 + (h - 8) * 2)
            if (h <= 16) return Math.round(20 + (h - 12))
            return Math.round(h * 1.5)
        }
        if (symbolStyle === "blocks") {
            return effectiveCellW
        }
        return h
    }
    readonly property int gridCols: Math.max(16, Math.ceil(Math.max(1, root.width) / effectiveCellW))
    readonly property int gridRows: Math.max(16, Math.ceil(Math.max(1, root.height) / effectiveCellH))
    readonly property bool nativePassThrough: root.isOriginal && !root.transitionActive

    function computeGridTexSize(mediaW, mediaH, cols, rows) {
        const sw = Math.max(1, root.width)
        const sh = Math.max(1, root.height)
        const screenAspect = sw / sh
        const mediaAspect = Math.max(1, mediaW) / Math.max(1, mediaH)
        let tw = cols
        let th = rows
        if (mediaAspect > screenAspect) {
            tw = Math.max(cols, Math.ceil(cols * (mediaAspect / screenAspect)))
        } else if (mediaAspect < screenAspect) {
            th = Math.max(rows, Math.ceil(rows * (screenAspect / mediaAspect)))
        }
        return Qt.size(Math.min(Math.max(16, tw), 1920), Math.min(Math.max(16, th), 1920))
    }

    readonly property color effectiveBgColor: {
        if (colorModeInt === 1)
            return Qt.rgba(4 / 255, 11 / 255, 6 / 255, 1.0)
        if (colorModeInt === 2)
            return Qt.rgba(12 / 255, 7 / 255, 2 / 255, 1.0)
        return Qt.rgba(10 / 255, 10 / 255, 12 / 255, 1.0)
    }

    readonly property color effectiveTintColor: {
        if (colorModeInt === 3)
            return Qt.rgba(0.92, 0.94, 0.97, 1.0)
        if (colorModeInt === 2)
            return Qt.rgba(1.0, 0.70, 0.14, 1.0)
        if (colorModeInt === 1)
            return Qt.rgba(0.18, 1.0, 0.35, 1.0)
        return Qt.rgba(1.0, 1.0, 1.0, 1.0)
    }

    accentColor: colorModeInt === 0 ? effectiveBgColor : effectiveTintColor

    // Auto-pause cover detection + optional battery watcher (loaded dynamically so missing Plasma modules never error).
    property var coverWatcher: null
    property var powerWatcher: null
    readonly property bool desktopCovered: (coverWatcher && coverWatcher.covered) || false
    readonly property bool systemOnBattery: (powerWatcher && powerWatcher.onBattery) || false
    readonly property bool shouldPauseForCover: root.pauseWhenCovered && root.desktopCovered
    readonly property bool shouldPauseForEco: (root.performanceMode === "eco")
        || (root.autoEcoOnBattery && root.systemOnBattery)

    function initPowerWatcher() {
        try {
            const qml = `import QtQuick
import org.kde.plasma.plasma5support as Plasma5Support
Item {
    id: pwatch
    property bool onBattery: false
    Plasma5Support.DataSource {
        id: pmSource
        engine: "powermanagement"
        connectedSources: ["AC Adapter", "PowerDevil"]
        onDataChanged: pwatch.evaluate()
        Component.onCompleted: pwatch.evaluate()
    }
    function evaluate() {
        const ac = pmSource.data["AC Adapter"]
        const plugged = ac && ac["Plugged in"] !== undefined ? (ac["Plugged in"] !== false) : true
        const pd = pmSource.data["PowerDevil"]
        const profile = pd && pd["Current Profile"] ? String(pd["Current Profile"]).toLowerCase() : ""
        pwatch.onBattery = (!plugged) || (profile === "power-saver")
    }
}`
            const obj = Qt.createQmlObject(qml, root, "PowerWatcher")
            if (obj) {
                powerWatcher = obj
            }
        } catch (e) {
            powerWatcher = null
        }
    }

    function initCoverWatcher() {
        try {
            const qml = `import QtQuick
import org.kde.taskmanager as TaskManager
Item {
    id: watcher
    property bool covered: false
    property var hostRoot: null
    TaskManager.VirtualDesktopInfo { id: vdi }
    TaskManager.ActivityInfo { id: ai }
    TaskManager.TasksModel {
        id: tasksModel
        filterByCurrentVirtualDesktop: true
        filterByActivity: true
        filterByScreen: Boolean(hostRoot && hostRoot.screenGeometry !== undefined)
        filterHidden: true
        filterMinimized: true
        screenGeometry: (hostRoot && hostRoot.screenGeometry !== undefined)
            ? hostRoot.screenGeometry
            : Qt.rect(0, 0, Math.max(1, hostRoot ? hostRoot.width : 1920), Math.max(1, hostRoot ? hostRoot.height : 1080))
        virtualDesktop: vdi.currentDesktop
        activity: ai.currentActivity
        groupMode: TaskManager.TasksModel.GroupDisabled
        onCountChanged: watcher.evaluate()
        onDataChanged: watcher.evaluate()
        onModelReset: watcher.evaluate()
        onRowsInserted: watcher.evaluate()
        onRowsRemoved: watcher.evaluate()
    }
    function evaluate() {
        if (!hostRoot || !hostRoot.pauseWhenCovered) {
            covered = false
            return
        }
        for (let i = 0; i < tasksModel.count; i++) {
            const idx = tasksModel.index(i, 0)
            const isWin = tasksModel.data(idx, TaskManager.AbstractTasksModel.IsWindow)
            const isMin = tasksModel.data(idx, TaskManager.AbstractTasksModel.IsMinimized)
            const isMax = tasksModel.data(idx, TaskManager.AbstractTasksModel.IsMaximized)
            const isFs = tasksModel.data(idx, TaskManager.AbstractTasksModel.IsFullScreen)
            if (isWin && !isMin && (isMax || isFs)) {
                covered = true
                return
            }
        }
        covered = false
    }
}`
            const obj = Qt.createQmlObject(qml, root, "CoverWatcher")
            if (obj) {
                obj.hostRoot = root
                obj.evaluate()
                coverWatcher = obj
            }
        } catch (e) {
            coverWatcher = null
        }
    }

    onPauseWhenCoveredChanged: {
        if (coverWatcher)
            coverWatcher.evaluate()
        syncVideoPlayback()
    }
    onShouldPauseForCoverChanged: syncVideoPlayback()
    onShouldPauseForEcoChanged: syncVideoPlayback()
    onAutoEcoOnBatteryChanged: syncVideoPlayback()
    onManualPausedChanged: syncVideoPlayback()
    onSymbolStyleChanged: {
        customAtlasCanvas.requestPaint()
        customAtlasTex.scheduleUpdate()
        Qt.callLater(refreshStaticSnapshot)
    }

    // Transition engine state.
    property bool initialized: false
    property bool transitionActive: false
    property bool waitingForPoster: false
    property real transitionProgress: 1.0
    property int activeTransitionId: 0
    property int prevColorModeInt: 0
    property string prevDisplayUrl: ""
    property string settledDisplayUrl: ""
    property int settledColorModeInt: 0
    property string lastTriggerKey: ""

    function currentTriggerKey() {
        return inputUrl + "|" + colorModeInt + "|" + transitionNonce
    }

    function syncVideoPlayback() {
        if (!isVideo || inputUrl.length === 0) {
            mediaPlayer.stop()
            return
        }
        if (transitionActive || waitingForPoster) {
            mediaPlayer.pause()
            mediaPlayer.position = 0
            return
        }
        if (shouldPauseForCover || shouldPauseForEco || manualPaused) {
            mediaPlayer.pause()
            refreshStaticSnapshot()
            return
        }
        mediaPlayer.play()
        Qt.callLater(refreshStaticSnapshot)
    }

    function refreshStaticSnapshot() {
        if (root.inputUrl.length > 0) {
            sourceTex.scheduleUpdate()
        }
    }

    function beginTransition(playFromScratch) {
        if (!initialized || inputUrl.length === 0)
            return

        const dur = Math.max(0, root.configuration.TransitionDurationMs || 1100)
        const tid = resolveTransitionId(root.configuration.TransitionType)

        if (playFromScratch && tid > 0 && dur > 0) {
            prevDisplayUrl = settledDisplayUrl
            prevColorModeInt = settledColorModeInt
            activeTransitionId = tid
            transitionActive = true
            transitionProgress = 0.0
            prevSourceTex.scheduleUpdate()
            sourceTex.scheduleUpdate()
            syncVideoPlayback()

            if (isVideo && posterUrl.length > 0 && videoPosterImage.status !== Image.Ready) {
                waitingForPoster = true
            } else if (!isVideo && staticImage.status !== Image.Ready && inputUrl.length > 0) {
                waitingForPoster = true
            } else {
                waitingForPoster = false
                transitionAnim.duration = dur
                transitionAnim.restart()
            }
        } else {
            finishTransitionImmediately()
        }
    }

    function finishTransitionImmediately() {
        transitionAnim.stop()
        waitingForPoster = false
        transitionActive = false
        transitionProgress = 1.0
        activeTransitionId = 0
        prevDisplayUrl = ""
        settledDisplayUrl = currentDisplayUrl
        settledColorModeInt = colorModeInt
        refreshStaticSnapshot()
        syncVideoPlayback()
    }

    function maybeTriggerFromConfig() {
        const key = currentTriggerKey()
        if (!initialized || key === lastTriggerKey)
            return
        lastTriggerKey = key
        beginTransition(true)
    }

    function scheduleTriggerCheck() {
        if (initialized)
            Qt.callLater(maybeTriggerFromConfig)
    }

    onInputUrlChanged: scheduleTriggerCheck()
    onColorModeIntChanged: {
        scheduleTriggerCheck()
        Qt.callLater(refreshStaticSnapshot)
    }
    onPosterUrlChanged: scheduleTriggerCheck()
    onTransitionNonceChanged: scheduleTriggerCheck()

    Component.onCompleted: {
        initCoverWatcher()
        initPowerWatcher()
        lastTriggerKey = currentTriggerKey()
        settledDisplayUrl = currentDisplayUrl
        settledColorModeInt = colorModeInt
        initialized = true
        Qt.callLater(refreshStaticSnapshot)
        syncVideoPlayback()
    }

    NumberAnimation {
        id: transitionAnim
        target: root
        property: "transitionProgress"
        from: 0.0
        to: 1.0
        duration: 1100
        easing.type: Easing.Linear
        onFinished: root.finishTransitionImmediately()
    }

    // Paces steady video FBO updates to effectiveFps (24/30/60) without over-shading above cap.
    // Completely stopped on static wallpapers, paused/covered desktops, native Original passthrough, and transitions.
    Timer {
        id: videoTickTimer
        interval: Math.max(16, Math.round(1000 / Math.max(1, root.effectiveFps)))
        repeat: true
        running: !root.transitionActive
            && !root.isOriginal
            && root.isVideo
            && !root.shouldPauseForCover
            && !root.shouldPauseForEco
            && !root.manualPaused
            && root.inputUrl.length > 0
        onTriggered: sourceTex.scheduleUpdate()
    }

    Rectangle {
        anchors.fill: parent
        color: root.effectiveBgColor
    }

    // Native-resolution media host: displayed directly at 1:1 desktop resolution in Original idle mode,
    // and captured offscreen into ShaderEffectSource during ASCII rendering and transitions.
    Item {
        id: mediaContainer
        x: 0
        y: 0
        visible: true
        opacity: root.nativePassThrough ? 1.0 : 0.001
        readonly property bool showPosterForVideo: root.isVideo
            && root.posterUrl.length > 0
            && (root.transitionActive
                || !mediaPlayer.hasVideo
                || (mediaPlayer.position < 30 && mediaPlayer.playbackState !== MediaPlayer.PlayingState))

        width: {
            if (root.nativePassThrough)
                return Math.max(1, root.width)
            if (root.isVideo) {
                if (!showPosterForVideo && mediaVideoOutput.sourceRect.width > 0)
                    return mediaVideoOutput.sourceRect.width
                if (videoPosterImage.implicitWidth > 0)
                    return videoPosterImage.implicitWidth
                return Math.max(1, root.width)
            }
            return Math.max(1, staticImage.implicitWidth > 0 ? staticImage.implicitWidth : root.width)
        }
        height: {
            if (root.nativePassThrough)
                return Math.max(1, root.height)
            if (root.isVideo) {
                if (!showPosterForVideo && mediaVideoOutput.sourceRect.height > 0)
                    return mediaVideoOutput.sourceRect.height
                if (videoPosterImage.implicitHeight > 0)
                    return videoPosterImage.implicitHeight
                return Math.max(1, root.height)
            }
            return Math.max(1, staticImage.implicitHeight > 0 ? staticImage.implicitHeight : root.height)
        }

        Image {
            id: staticImage
            anchors.fill: parent
            visible: !root.isVideo && root.inputUrl.length > 0
            source: (!root.isVideo && root.inputUrl.length > 0) ? root.inputUrl : ""
            asynchronous: true
            cache: false
            smooth: true
            fillMode: root.nativePassThrough ? Image.PreserveAspectCrop : Image.Stretch
            onStatusChanged: {
                if (status === Image.Ready) {
                    Qt.callLater(root.refreshStaticSnapshot)
                    if (root.waitingForPoster && !root.isVideo) {
                        root.waitingForPoster = false
                        transitionAnim.duration = Math.max(100, root.configuration.TransitionDurationMs || 1100)
                        transitionAnim.restart()
                    }
                }
            }
        }

        MediaPlayer {
            id: mediaPlayer
            source: (root.isVideo && root.inputUrl.length > 0) ? root.inputUrl : ""
            loops: MediaPlayer.Infinite
            videoOutput: mediaVideoOutput
            onSourceChanged: root.syncVideoPlayback()
            onMediaStatusChanged: {
                if (mediaStatus === MediaPlayer.LoadedMedia || mediaStatus === MediaPlayer.BufferedMedia) {
                    root.syncVideoPlayback()
                }
            }
            onHasVideoChanged: root.syncVideoPlayback()
            onPlaybackStateChanged: {
                if (playbackState === MediaPlayer.PlayingState) {
                    Qt.callLater(root.refreshStaticSnapshot)
                }
            }
        }

        VideoOutput {
            id: mediaVideoOutput
            anchors.fill: parent
            visible: root.isVideo && root.inputUrl.length > 0
            fillMode: root.nativePassThrough ? VideoOutput.PreserveAspectCrop : VideoOutput.Stretch
        }

        // Crisp frame-0 poster overlay while videos hold at position 0 during transition or initial Eco freeze.
        Image {
            id: videoPosterImage
            anchors.fill: parent
            visible: mediaContainer.showPosterForVideo
            source: (root.isVideo && root.posterUrl.length > 0) ? root.posterUrl : ""
            asynchronous: true
            cache: false
            smooth: true
            fillMode: root.nativePassThrough ? Image.PreserveAspectCrop : Image.Stretch
            onStatusChanged: {
                if (status === Image.Ready) {
                    Qt.callLater(root.refreshStaticSnapshot)
                    if (root.waitingForPoster && root.isVideo) {
                        root.waitingForPoster = false
                        transitionAnim.duration = Math.max(100, root.configuration.TransitionDurationMs || 1100)
                        transitionAnim.restart()
                    }
                }
            }
        }
    }

    // Downsample offscreen FBO to cell-grid resolution for ASCII, or keep full screen resolution for Original transitions.
    // Live ONLY during transitions; Original idle bypasses sourceTex completely.
    ShaderEffectSource {
        id: sourceTex
        sourceItem: mediaContainer
        textureSize: root.isOriginal
            ? Qt.size(Math.min(Math.max(16, root.width), 3840), Math.min(Math.max(16, root.height), 2160))
            : root.computeGridTexSize(
                mediaContainer.width,
                mediaContainer.height,
                root.symbolStyle === "braille" ? root.gridCols * 4 : root.gridCols,
                root.symbolStyle === "braille" ? root.gridRows * 8 : root.gridRows
            )
        hideSource: !root.nativePassThrough
        live: root.transitionActive
        smooth: true
        recursive: false
    }

    // Independent outgoing-wallpaper source (unloaded when idle so zero extra GPU texture stays in RAM).
    Item {
        id: prevContainer
        visible: true
        opacity: 0.001
        width: Math.max(16, prevMediaImage.implicitWidth > 0 ? prevMediaImage.implicitWidth : 16)
        height: Math.max(16, prevMediaImage.implicitHeight > 0 ? prevMediaImage.implicitHeight : 16)

        Rectangle {
            anchors.fill: parent
            color: root.effectiveBgColor
        }

        Image {
            id: prevMediaImage
            anchors.fill: parent
            visible: root.prevIsImage
            source: root.prevIsImage ? root.prevDisplayUrl : ""
            asynchronous: false
            cache: false
            smooth: true
            fillMode: Image.Stretch
        }
    }

    ShaderEffectSource {
        id: prevSourceTex
        sourceItem: prevContainer
        textureSize: root.computeGridTexSize(
            prevContainer.width,
            prevContainer.height,
            root.symbolStyle === "braille" ? root.gridCols * 4 : root.gridCols,
            root.symbolStyle === "braille" ? root.gridRows * 8 : root.gridRows
        )
        hideSource: true
        live: root.transitionActive
        smooth: true
        recursive: false
    }

    // Pre-baked 1D glyph strip matching core-render's DejaVuSansMono.ttf atlas.
    Image {
        id: prebakedAtlas
        source: "../assets/glyph_atlas.png"
        visible: false
        smooth: true
    }

    // Dynamic procedural/custom atlas when using Pixel Blocks or custom Charset.
    Canvas {
        id: customAtlasCanvas
        visible: false
        readonly property int slotW: 16
        readonly property int slotH: 32
        readonly property string fullChars: root.activeCharset + "|-/\\"
        readonly property int totalSlots: root.effectiveGlyphCount + 4
        width: Math.max(1, totalSlots * slotW)
        height: slotH
        onFullCharsChanged: requestPaint()
        onTotalSlotsChanged: requestPaint()
        onPainted: customAtlasTex.scheduleUpdate()
        onPaint: {
            const ctx = getContext("2d")
            ctx.fillStyle = "#000000"
            ctx.fillRect(0, 0, width, height)
            ctx.fillStyle = "#ffffff"

            if (root.symbolStyle === "blocks") {
                const bayer = [
                    [0,8,2,10],
                    [12,4,14,6],
                    [3,11,1,9],
                    [15,7,13,5]
                ]
                const thresholds = [0, 4, 8, 12, 16]
                for (let lvl = 0; lvl < 5; lvl++) {
                    const th = thresholds[lvl]
                    if (th === 0) continue
                    const ox = lvl * slotW
                    for (let y = 0; y < slotH; y += 2) {
                        const by = (y >> 1) & 3
                        for (let x = 0; x < slotW; x += 2) {
                            const bx = (x >> 1) & 3
                            if (bayer[by][bx] < th) {
                                ctx.fillRect(ox + x, y, 2, 2)
                            }
                        }
                    }
                }
                ctx.font = "22px monospace"
                ctx.textAlign = "center"
                ctx.textBaseline = "middle"
                const edges = "|-/\\"
                for (let e = 0; e < 4; e++) {
                    ctx.fillText(edges[e], (5 + e) * slotW + slotW * 0.5, height * 0.54)
                }
            } else {
                ctx.font = "22px monospace"
                ctx.textAlign = "center"
                ctx.textBaseline = "middle"
                for (let i = 0; i < fullChars.length; i++) {
                    ctx.fillText(fullChars[i], i * slotW + slotW * 0.5, height * 0.54)
                }
            }
        }
    }

    ShaderEffectSource {
        id: customAtlasTex
        sourceItem: customAtlasCanvas
        hideSource: true
        live: root.useCustomAtlas
        smooth: root.symbolStyle === "classic"
    }

    ShaderEffect {
        id: asciiShader
        anchors.fill: parent
        visible: root.inputUrl.length > 0 && !root.nativePassThrough
        fragmentShader: Qt.resolvedUrl("../shaders/ascii.frag.qsb")

        readonly property variant uSourceTex: sourceTex
        readonly property variant uGlyphAtlas: root.useCustomAtlas ? customAtlasTex : prebakedAtlas
        readonly property variant uPrevTex: prevSourceTex

        readonly property vector2d uResolution: Qt.vector2d(Math.max(1, width), Math.max(1, height))
        readonly property vector2d uCellSize: Qt.vector2d(root.cellW, root.cellH)
        readonly property real uUseCustomCellSize: root.useCustomCellSize ? 1.0 : 0.0
        readonly property vector2d uMediaResolution: Qt.vector2d(
            Math.max(1, mediaContainer.width),
            Math.max(1, mediaContainer.height)
        )
        readonly property real uGlyphCount: root.effectiveGlyphCount
        readonly property real uAtlasSlotWidth: root.useCustomAtlas ? customAtlasCanvas.slotW : 16.0
        readonly property real uContrast: root.configuration.Contrast
        readonly property real uColorMode: root.colorModeInt
        readonly property real uScanlines: root.configuration.Scanlines
        readonly property real uDarkFloor: root.configuration.DarkFloor
        readonly property real uEdgeThreshold: root.effectiveEdgeThreshold
        readonly property real uBgBlend: root.configuration.BgBlend
        readonly property color uTintColor: root.effectiveTintColor
        readonly property color uBgColor: root.effectiveBgColor
        readonly property vector2d uPrevMediaResolution: Qt.vector2d(
            Math.max(1, prevContainer.width),
            Math.max(1, prevContainer.height)
        )
        readonly property real uTransitionType: root.transitionActive ? root.activeTransitionId : 0.0
        readonly property real uTransitionProgress: root.transitionProgress
        readonly property real uPrevColorMode: root.prevColorModeInt
        readonly property real uSymbolStyle: root.symbolStyleFloat
    }
}
