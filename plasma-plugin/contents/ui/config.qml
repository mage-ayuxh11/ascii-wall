import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Kirigami.FormLayout {
    id: root
    twinFormLayouts: parentLayout

    property var configDialog
    property var wallpaperConfiguration
    property var parentLayout

    property alias cfg_InputPath: inputField.text
    property alias cfg_CellWidth: cellWidthSpin.value
    property alias cfg_CellHeight: cellHeightSpin.value
    property alias cfg_UseCustomCellSize: customCellCheck.checked
    property alias cfg_ColorMode: modeCombo.currentIndex
    property alias cfg_Contrast: contrastSlider.value
    property alias cfg_Scanlines: scanlineSlider.value
    property alias cfg_DarkFloor: darkFloorSlider.value
    property alias cfg_EdgeThreshold: edgeThresholdSlider.value
    property alias cfg_BgBlend: bgBlendSlider.value
    property alias cfg_Charset: charsetField.text
    property string cfg_TransitionType: "ascii_cascade"
    property alias cfg_TransitionDurationMs: transitionDurSpin.value
    property alias cfg_PauseWhenCovered: pauseCoveredCheck.checked
    property alias cfg_AutoEcoOnBattery: autoEcoCheck.checked
    property string cfg_PerformanceMode: "balanced"
    property string cfg_SymbolStyle: "classic"

    property alias formLayout: root

    readonly property var transitionSlugs: [
        "ascii_cascade",
        "matrix_rain",
        "glyph_decode",
        "radial_shockwave",
        "crt_sweep",
        "luminance_bloom",
        "ordered_dither",
        "diagonal_curtain",
        "typewriter",
        "ascii_blinds",
        "glitch_slice",
        "random",
        "none"
    ]

    FileDialog {
        id: fileDialog
        title: "Select Wallpaper Image or Video"
        nameFilters: [
            "Media files (*.png *.jpg *.jpeg *.webp *.gif *.mp4 *.mkv *.webm *.mov)",
            "Images (*.png *.jpg *.jpeg *.webp *.gif)",
            "Videos (*.mp4 *.mkv *.webm *.mov)",
            "All files (*)"
        ]
        onAccepted: {
            const url = selectedFile.toString()
            inputField.text = url.startsWith("file://") ? url.slice(7) : url
        }
    }

    RowLayout {
        Kirigami.FormData.label: "Input File:"
        Layout.fillWidth: true

        QQC2.TextField {
            id: inputField
            Layout.fillWidth: true
            placeholderText: "/path/to/image.png or video.mp4"
        }

        QQC2.Button {
            text: "Browse…"
            icon.name: "document-open"
            onClicked: fileDialog.open()
        }
    }

    RowLayout {
        Kirigami.FormData.label: "Cell Size (WxH):"
        enabled: root.cfg_SymbolStyle !== "original"

        QQC2.SpinBox {
            id: cellWidthSpin
            from: 2
            to: 24
        }

        QQC2.Label {
            text: "×"
        }

        QQC2.SpinBox {
            id: cellHeightSpin
            from: 2
            to: 32
        }

        QQC2.CheckBox {
            id: customCellCheck
            text: "Custom exact"
        }
    }

    QQC2.ComboBox {
        id: modeCombo
        Kirigami.FormData.label: "Mode:"
        enabled: root.cfg_SymbolStyle !== "original"
        model: ["truecolor", "matrix", "amber", "mono"]
        onActivated: function(idx) {
            if (idx === 0 && bgBlendSlider.value === 0.0) {
                bgBlendSlider.value = 0.05
            } else if (idx !== 0 && Math.abs(bgBlendSlider.value - 0.05) < 0.01) {
                bgBlendSlider.value = 0.0
            }
        }
    }

    QQC2.ComboBox {
        id: symbolStyleCombo
        Kirigami.FormData.label: "Symbol Style:"
        readonly property var symbolSlugs: ["classic", "braille", "blocks", "original"]
        model: [
            "Classic ASCII",
            "Braille Dots (2x4)",
            "Pixel Blocks",
            "Original (Full Res)"
        ]
        currentIndex: Math.max(0, symbolSlugs.indexOf(root.cfg_SymbolStyle))
        onActivated: function(idx) {
            root.cfg_SymbolStyle = symbolSlugs[idx]
        }
    }

    RowLayout {
        Kirigami.FormData.label: "Transition:"

        QQC2.ComboBox {
            id: transitionCombo
            model: [
                "ASCII Cascade",
                "Matrix Rain",
                "Glyph Decode",
                "Radial Shockwave",
                "CRT Sweep",
                "Luminance Bloom",
                "Ordered Dither",
                "Diagonal Curtain",
                "Typewriter",
                "ASCII Blinds",
                "Glitch Slice",
                "Random",
                "None"
            ]
            currentIndex: Math.max(0, root.transitionSlugs.indexOf(root.cfg_TransitionType))
            onActivated: function(idx) {
                root.cfg_TransitionType = root.transitionSlugs[idx]
            }
        }

        QQC2.SpinBox {
            id: transitionDurSpin
            from: 0
            to: 3000
            stepSize: 100
        }

        QQC2.Label {
            text: "ms"
        }
    }

    QQC2.ComboBox {
        id: perfCombo
        Kirigami.FormData.label: "Performance:"
        readonly property var perfSlugs: ["eco", "balanced", "smooth"]
        model: [
            "Eco — Static Video Freeze (0% GPU Idle)",
            "Balanced (30 FPS)",
            "Smooth (60 FPS)"
        ]
        currentIndex: Math.max(0, perfSlugs.indexOf(root.cfg_PerformanceMode))
        onActivated: function(idx) {
            root.cfg_PerformanceMode = perfSlugs[idx]
        }
    }

    QQC2.CheckBox {
        id: pauseCoveredCheck
        Kirigami.FormData.label: "Power Saver:"
        text: "Pause video when desktop is covered"
    }

    QQC2.CheckBox {
        id: autoEcoCheck
        Kirigami.FormData.label: ""
        text: "Auto Eco freeze on battery or power saver"
    }

    QQC2.ToolButton {
        id: advancedToggle
        Kirigami.FormData.label: ""
        checkable: true
        checked: false
        text: (checked ? "▾ " : "▸ ") + "Advanced (Manual Override)"
    }

    RowLayout {
        visible: advancedToggle.checked
        Kirigami.FormData.label: "Contrast:"

        QQC2.Slider {
            id: contrastSlider
            from: 0.5
            to: 2.5
            stepSize: 0.05
            Layout.preferredWidth: Kirigami.Units.gridUnit * 10
        }

        QQC2.Label {
            text: contrastSlider.value.toFixed(2)
        }
    }

    RowLayout {
        visible: advancedToggle.checked
        Kirigami.FormData.label: "Dark Floor:"

        QQC2.Slider {
            id: darkFloorSlider
            from: 0.0
            to: 0.30
            stepSize: 0.01
            Layout.preferredWidth: Kirigami.Units.gridUnit * 10
        }

        QQC2.Label {
            text: darkFloorSlider.value.toFixed(2)
        }
    }

    RowLayout {
        visible: advancedToggle.checked
        Kirigami.FormData.label: "BG Blend:"

        QQC2.Slider {
            id: bgBlendSlider
            from: 0.0
            to: 0.50
            stepSize: 0.01
            Layout.preferredWidth: Kirigami.Units.gridUnit * 10
        }

        QQC2.Label {
            text: bgBlendSlider.value.toFixed(2)
        }
    }

    RowLayout {
        visible: advancedToggle.checked
        Kirigami.FormData.label: "Scanlines:"

        QQC2.Slider {
            id: scanlineSlider
            from: 0.0
            to: 0.50
            stepSize: 0.02
            Layout.preferredWidth: Kirigami.Units.gridUnit * 10
        }

        QQC2.Label {
            text: scanlineSlider.value.toFixed(2)
        }
    }

    RowLayout {
        visible: advancedToggle.checked
        Kirigami.FormData.label: "Edge Threshold:"

        QQC2.Slider {
            id: edgeThresholdSlider
            from: 0.10
            to: 1.00
            stepSize: 0.02
            Layout.preferredWidth: Kirigami.Units.gridUnit * 10
        }

        QQC2.Label {
            text: edgeThresholdSlider.value.toFixed(2)
        }
    }

    QQC2.TextField {
        id: charsetField
        visible: advancedToggle.checked
        Kirigami.FormData.label: "Charset:"
        Layout.preferredWidth: Kirigami.Units.gridUnit * 12
    }

    Kirigami.Separator {
        Kirigami.FormData.isSection: true
    }

    RowLayout {
        Kirigami.FormData.label: ""
        Layout.topMargin: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.mediumSpacing

        QQC2.Label {
            text: "Want a wallpaper library, Community Packs & auto-cycle?"
            font.pointSize: 11
            Layout.alignment: Qt.AlignVCenter
        }

        QQC2.Button {
            text: "Get ASCII Wall Studio"
            highlighted: true
            icon.name: "download"
            font.pointSize: 11
            Layout.alignment: Qt.AlignVCenter
            onClicked: Qt.openUrlExternally("https://github.com/mage-ayuxh11/ascii-wall#installation")
        }
    }
}
