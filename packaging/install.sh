#!/usr/bin/env sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)

BIN_DIR="$HOME/.local/bin"
DATA_ROOT="${XDG_DATA_HOME:-$HOME/.local/share}"
APP_DIR="$DATA_ROOT/applications"
DATA_DIR="$DATA_ROOT/ascii-wall"
PLASMA_WALL_DIR="$DATA_ROOT/plasma/wallpapers"
PLASMA_PLUGIN_SRC="$REPO_ROOT/plasma-plugin"
PLASMA_PLUGIN_ID="local.ascii.wall"
PLASMA_TARGET="$PLASMA_WALL_DIR/$PLASMA_PLUGIN_ID"

if [ ! -x "$REPO_ROOT/target/release/ascii-wall" ] || [ ! -x "$REPO_ROOT/target/release/ascii-wall-studio" ]; then
    echo "Release binaries not found in target/release/. Run 'cargo build --release' first." >&2
    exit 1
fi

mkdir -p "$BIN_DIR" "$APP_DIR" "$DATA_DIR/shaders" "$PLASMA_WALL_DIR" \
    "$DATA_ROOT/icons/hicolor/scalable/apps" \
    "$DATA_ROOT/icons/hicolor/48x48/apps" \
    "$DATA_ROOT/icons/hicolor/128x128/apps" \
    "$DATA_ROOT/icons/hicolor/256x256/apps"
cp -f "$REPO_ROOT/target/release/ascii-wall" "$BIN_DIR/ascii-wall"
cp -f "$REPO_ROOT/target/release/ascii-wall-studio" "$BIN_DIR/ascii-wall-studio"
chmod +x "$BIN_DIR/ascii-wall" "$BIN_DIR/ascii-wall-studio"

cp -f "$REPO_ROOT/shaders/ascii.wgsl" "$DATA_DIR/shaders/ascii.wgsl"

# Remove legacy 'ascii-wall.*' icons so KDE resolves the fresh 'ascii-wall-studio' icon name
# instead of serving an older pixmap cached inside kwin_wayland's in-memory icon loader.
rm -f \
    "$DATA_ROOT/icons/hicolor/scalable/apps/ascii-wall.svg" \
    "$DATA_ROOT/icons/hicolor/48x48/apps/ascii-wall.png" \
    "$DATA_ROOT/icons/hicolor/128x128/apps/ascii-wall.png" \
    "$DATA_ROOT/icons/hicolor/256x256/apps/ascii-wall.png"

cp -f "$SCRIPT_DIR/icons/ascii-wall.svg" "$DATA_ROOT/icons/hicolor/scalable/apps/ascii-wall-studio.svg"
cp -f "$SCRIPT_DIR/icons/ascii-wall-48.png" "$DATA_ROOT/icons/hicolor/48x48/apps/ascii-wall-studio.png"
cp -f "$SCRIPT_DIR/icons/ascii-wall-128.png" "$DATA_ROOT/icons/hicolor/128x128/apps/ascii-wall-studio.png"
cp -f "$SCRIPT_DIR/icons/ascii-wall.png" "$DATA_ROOT/icons/hicolor/256x256/apps/ascii-wall-studio.png"
cp -f "$SCRIPT_DIR/ascii-wall-studio.desktop" "$APP_DIR/ascii-wall-studio.desktop"

# Flush KDE icon & sycoca caches so taskbar/titlebar pick up the updated emblem immediately.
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

if command -v kpackagetool6 >/dev/null 2>&1; then
    # Remove any pre-existing symlink before kpackagetool6 so --upgrade never deletes repo files.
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
