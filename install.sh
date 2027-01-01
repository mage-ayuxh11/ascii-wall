#!/usr/bin/env sh
set -eu

REPO="mage-ayuxh11/ascii-wall"
API_URL="https://api.github.com/repos/$REPO/releases/latest"

for cmd in curl tar mktemp; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
        echo "Error: '$cmd' is required to install ascii-wall." >&2
        exit 1
    fi
done

TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/ascii-wall-install.XXXXXX")
cleanup() {
    rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

echo "Fetching latest $REPO release metadata..."
RELEASE_JSON=$(curl -fsSL --proto '=https' --tlsv1.2 -H "Accept: application/vnd.github+json" "$API_URL")
ASSET_URL=$(printf '%s\n' "$RELEASE_JSON" \
    | grep -o "https://github\.com/$REPO/releases/download/[^\"]*linux-x86_64\.tar\.gz" \
    | head -n 1 || true)

if [ -z "$ASSET_URL" ]; then
    echo "Error: No linux-x86_64 release tarball found in latest release for $REPO." >&2
    echo "Check https://github.com/$REPO/releases/latest or build from source." >&2
    exit 1
fi

ARCHIVE_PATH="$TMP_DIR/ascii-wall-linux-x86_64.tar.gz"
EXTRACT_DIR="$TMP_DIR/extract"
mkdir -p "$EXTRACT_DIR"

echo "Downloading $ASSET_URL..."
curl -fsSL --proto '=https' --tlsv1.2 "$ASSET_URL" -o "$ARCHIVE_PATH"

echo "Extracting release archive..."
tar -xzf "$ARCHIVE_PATH" -C "$EXTRACT_DIR"

SRC_ROOT="$EXTRACT_DIR"
if [ ! -f "$SRC_ROOT/target/release/ascii-wall-studio" ]; then
    for cand in "$EXTRACT_DIR"/*; do
        if [ -f "$cand/target/release/ascii-wall-studio" ]; then
            SRC_ROOT="$cand"
            break
        fi
    done
fi

if [ ! -f "$SRC_ROOT/target/release/ascii-wall" ] || [ ! -f "$SRC_ROOT/target/release/ascii-wall-studio" ]; then
    echo "Error: Extracted archive is missing expected release binaries." >&2
    exit 1
fi

BIN_DIR="$HOME/.local/bin"
DATA_ROOT="${XDG_DATA_HOME:-$HOME/.local/share}"
APP_DIR="$DATA_ROOT/applications"
DATA_DIR="$DATA_ROOT/ascii-wall"
PLASMA_WALL_DIR="$DATA_ROOT/plasma/wallpapers"
PLASMA_PLUGIN_SRC="$SRC_ROOT/plasma-plugin"
PLASMA_PLUGIN_ID="local.ascii.wall"
PLASMA_TARGET="$PLASMA_WALL_DIR/$PLASMA_PLUGIN_ID"

mkdir -p "$BIN_DIR" "$APP_DIR" "$DATA_DIR/shaders" "$PLASMA_WALL_DIR" \
    "$DATA_ROOT/icons/hicolor/scalable/apps" \
    "$DATA_ROOT/icons/hicolor/48x48/apps" \
    "$DATA_ROOT/icons/hicolor/128x128/apps" \
    "$DATA_ROOT/icons/hicolor/256x256/apps"

cp -f "$SRC_ROOT/target/release/ascii-wall" "$BIN_DIR/ascii-wall"
cp -f "$SRC_ROOT/target/release/ascii-wall-studio" "$BIN_DIR/ascii-wall-studio"
chmod +x "$BIN_DIR/ascii-wall" "$BIN_DIR/ascii-wall-studio"

cp -f "$SRC_ROOT/shaders/ascii.wgsl" "$DATA_DIR/shaders/ascii.wgsl"

# Remove legacy 'ascii-wall.*' icons so KDE resolves the fresh 'ascii-wall-studio' icon name.
rm -f \
    "$DATA_ROOT/icons/hicolor/scalable/apps/ascii-wall.svg" \
    "$DATA_ROOT/icons/hicolor/48x48/apps/ascii-wall.png" \
    "$DATA_ROOT/icons/hicolor/128x128/apps/ascii-wall.png" \
    "$DATA_ROOT/icons/hicolor/256x256/apps/ascii-wall.png"

cp -f "$SRC_ROOT/packaging/icons/ascii-wall.svg" "$DATA_ROOT/icons/hicolor/scalable/apps/ascii-wall-studio.svg"
cp -f "$SRC_ROOT/packaging/icons/ascii-wall-48.png" "$DATA_ROOT/icons/hicolor/48x48/apps/ascii-wall-studio.png"
cp -f "$SRC_ROOT/packaging/icons/ascii-wall-128.png" "$DATA_ROOT/icons/hicolor/128x128/apps/ascii-wall-studio.png"
cp -f "$SRC_ROOT/packaging/icons/ascii-wall.png" "$DATA_ROOT/icons/hicolor/256x256/apps/ascii-wall-studio.png"
cp -f "$SRC_ROOT/packaging/ascii-wall-studio.desktop" "$APP_DIR/ascii-wall-studio.desktop"

rm -f "${XDG_CACHE_HOME:-$HOME/.cache}/icon-cache.kcache"

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$DATA_ROOT/icons/hicolor" >/dev/null 2>&1 || true
fi

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
fi

if command -v kbuildsycoca6 >/dev/null 2>&1; then
    kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
fi

if command -v kpackagetool6 >/dev/null 2>&1 && [ -d "$PLASMA_PLUGIN_SRC" ]; then
    if [ -L "$PLASMA_TARGET" ]; then
        rm -f "$PLASMA_TARGET"
    fi

    if kpackagetool6 --type Plasma/Wallpaper --show "$PLASMA_PLUGIN_ID" >/dev/null 2>&1; then
        kpackagetool6 --type Plasma/Wallpaper --upgrade "$PLASMA_PLUGIN_SRC"
    else
        kpackagetool6 --type Plasma/Wallpaper --install "$PLASMA_PLUGIN_SRC"
    fi
fi

echo "Installed ascii-wall and ascii-wall-studio to $BIN_DIR"

case ":${PATH:-}:" in
    *":$BIN_DIR:"*) ;;
    *)
        echo "Note: $BIN_DIR is not currently in your PATH. Add 'export PATH=\"\$HOME/.local/bin:\$PATH\"' to your shell profile."
        ;;
esac

if ! command -v ffmpeg >/dev/null 2>&1; then
    echo "Note: 'ffmpeg' was not found in PATH. Static image wallpapers work out of the box; install ffmpeg for video wallpaper thumbnails/playback."
fi
