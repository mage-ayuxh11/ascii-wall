import QtQuick
import QtMultimedia
import org.kde.plasma.plasmoid

WallpaperItem {
    id: root

    readonly property string rawInput: (root.configuration.InputPath || "").trim()
    readonly property string inputUrl: {
        if (rawInput.length === 0)
            return ""
        if (rawInput.startsWith("file://") || rawInput.startsWith("qrc:/") || rawInput.startsWith("http"))
            return rawInput
        return "file://" + rawInput
    }
    readonly property bool isVideo: /\.(mp4|mkv|webm|mov|avi|m4v)$/i.test(rawInput)
    readonly property string activeCharset: (root.configuration.Charset && root.configuration.Charset.length > 0)
        ? root.configuration.Charset
        : " .',:;clodxkO0KXN%@"
    readonly property bool useCustomAtlas: activeCharset !== " .',:;clodxkO0KXN%@"
    readonly property int colorModeInt: root.configuration.ColorMode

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

    Rectangle {
        anchors.fill: parent
        color: root.effectiveBgColor
    }

    // Native-resolution media host rendered offscreen into ShaderEffectSource.
    Item {
        id: mediaContainer
        visible: true
        opacity: 0.001
        width: root.isVideo
            ? Math.max(1, mediaVideoOutput.sourceRect.width > 0 ? mediaVideoOutput.sourceRect.width : root.width)
            : Math.max(1, staticImage.implicitWidth > 0 ? staticImage.implicitWidth : root.width)
        height: root.isVideo
            ? Math.max(1, mediaVideoOutput.sourceRect.height > 0 ? mediaVideoOutput.sourceRect.height : root.height)
            : Math.max(1, staticImage.implicitHeight > 0 ? staticImage.implicitHeight : root.height)

        Image {
            id: staticImage
            anchors.fill: parent
            visible: !root.isVideo && root.inputUrl.length > 0
            source: (!root.isVideo && root.inputUrl.length > 0) ? root.inputUrl : ""
            asynchronous: true
            cache: false
            smooth: true
            fillMode: Image.Stretch
        }

        MediaPlayer {
            id: mediaPlayer
            source: (root.isVideo && root.inputUrl.length > 0) ? root.inputUrl : ""
            loops: MediaPlayer.Infinite
            videoOutput: mediaVideoOutput
            onSourceChanged: {
                if (root.isVideo && root.inputUrl.length > 0)
                    play()
                else
                    stop()
            }
        }

        VideoOutput {
            id: mediaVideoOutput
            anchors.fill: parent
            visible: root.isVideo && root.inputUrl.length > 0
            fillMode: VideoOutput.Stretch
        }
    }

    ShaderEffectSource {
        id: sourceTex
        sourceItem: mediaContainer
        hideSource: true
        live: true
        smooth: true
        recursive: false
    }

    // Pre-baked 1D glyph strip matching core-render's DejaVuSansMono.ttf atlas.
    // Note: keep mipmap disabled because NPOT 1D strip mipmaps can break RHI sampling on some GPUs.
    Image {
        id: prebakedAtlas
        source: "../assets/glyph_atlas.png"
        visible: false
        smooth: true
    }

    // Dynamic fallback atlas when the user customizes Charset in desktop settings.
    Canvas {
        id: customAtlasCanvas
        visible: false
        readonly property int slotW: 16
        readonly property int slotH: 32
        readonly property string fullChars: root.activeCharset + "|-/\\"
        width: Math.max(1, fullChars.length * slotW)
        height: slotH
        onFullCharsChanged: requestPaint()
        onPaint: {
            const ctx = getContext("2d")
            ctx.fillStyle = "#000000"
            ctx.fillRect(0, 0, width, height)
            ctx.fillStyle = "#ffffff"
            ctx.font = "22px monospace"
            ctx.textAlign = "center"
            ctx.textBaseline = "middle"
            for (let i = 0; i < fullChars.length; i++) {
                ctx.fillText(fullChars[i], i * slotW + slotW * 0.5, height * 0.54)
            }
        }
    }

    ShaderEffectSource {
        id: customAtlasTex
        sourceItem: customAtlasCanvas
        hideSource: true
        live: root.useCustomAtlas
        smooth: true
    }

    ShaderEffect {
        id: asciiShader
        anchors.fill: parent
        visible: root.inputUrl.length > 0
        fragmentShader: Qt.resolvedUrl("../shaders/ascii.frag.qsb")

        readonly property variant uSourceTex: sourceTex
        readonly property variant uGlyphAtlas: root.useCustomAtlas ? customAtlasTex : prebakedAtlas

        readonly property vector2d uResolution: Qt.vector2d(Math.max(1, width), Math.max(1, height))
        readonly property vector2d uCellSize: Qt.vector2d(
            Math.max(2, root.configuration.CellWidth),
            Math.max(4, root.configuration.CellHeight)
        )
        readonly property vector2d uMediaResolution: Qt.vector2d(
            Math.max(1, mediaContainer.width),
            Math.max(1, mediaContainer.height)
        )
        readonly property real uGlyphCount: Math.max(1, root.activeCharset.length)
        readonly property real uAtlasSlotWidth: root.useCustomAtlas ? customAtlasCanvas.slotW : 16.0
        readonly property real uContrast: root.configuration.Contrast
        readonly property real uColorMode: root.colorModeInt
        readonly property real uScanlines: root.configuration.Scanlines
        readonly property real uDarkFloor: root.configuration.DarkFloor
        readonly property real uEdgeThreshold: root.configuration.EdgeThreshold
        readonly property real uBgBlend: root.configuration.BgBlend
        readonly property color uTintColor: root.effectiveTintColor
        readonly property color uBgColor: root.effectiveBgColor
    }
}
