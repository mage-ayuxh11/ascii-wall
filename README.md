# ascii-wall

GPU-accelerated ASCII art wallpaper engine and Studio manager for Linux Wayland (`zwlr_layer_shell_v1`) and KDE Plasma 6.

## Overview

- **`ascii-wall-studio`**: Native Rust GUI (`eframe` / `egui`) with a visual wallpaper library, automatic per-media tuning (sRGB luminance percentiles + Sobel edge density), 1-click presets (`Truecolor`, `Matrix`, `Amber`, `Mono`, `Retro CRT`), ultra-fine detail sizes (`4x8`, `5x9`, `5x10`, `6x12`, down to `3x6`), one-click **Apply Wallpaper**, and full-res **Export ASCII PNG**.
- **`ascii-wall`**: Lightweight Vulkan/WGSL Wayland `Layer::Background` daemon (click-through empty `wl_region`, hot-reloaded `shaders/ascii.wgsl`, single-startup `fontdue` glyph atlas, `--windowed` preview mode).
- **KDE Plasma 6 Plugin (`plasma-plugin/`)**: Native `Plasma/Wallpaper` QML + compiled `.qsb` shader plugin (`local.ascii.wall`) that renders inside `plasmashell` underneath desktop icons and in Overview.

## Screenshots

> _Screenshots placeholder: add Studio library view, `4x8` Truecolor portrait render, and Matrix desktop wallpaper captures here._

## Dependencies

### Arch / CachyOS
```bash
sudo pacman -S rust wayland wayland-protocols vulkan-icd-loader qt6-base qt6-declarative qt6-multimedia qt6-shadertools ffmpeg
```

### Debian / Ubuntu
```bash
sudo apt install cargo rustc libwayland-dev wayland-protocols libvulkan-dev pkg-config libavcodec-dev libavformat-dev libavutil-dev libswscale-dev
```

### Fedora
```bash
sudo dnf install cargo rust wayland-devel wayland-protocols-devel vulkan-loader-devel pkgconf-pkg-config ffmpeg-free-devel
```

## Build & Install

```bash
cargo build --release
sh packaging/install.sh
```

This installs `ascii-wall` and `ascii-wall-studio` to `~/.local/bin/`, copies the desktop launcher to `~/.local/share/applications/ascii-wall-studio.desktop`, and installs/upgrades the KDE Plasma 6 wallpaper plugin when `kpackagetool6` is present.

> **Note on FFmpeg video decoding**: The `ffmpeg` Cargo feature (`--features ffmpeg`) compiles `ffmpeg-next` support into `ascii-wall` for `.mp4`/`.mkv`/`.webm` playback. If your system `libavcodec` has a mismatched codec dependency, plain `cargo build --release` builds image wallpaper support cleanly and `ascii-wall-studio` uses the `ffmpeg` CLI when available for video library thumbnails.

## Usage

### Studio GUI
```bash
ascii-wall-studio
```
Import images/videos via `+ Add Media` or drag-and-drop, pick a Style & Detail level, click **Apply Wallpaper**, or export a PNG to `~/Pictures/ASCII/`. On hybrid laptops, open **Advanced (Auto)** to lock the Wayland GPU backend (`Auto`, `Radeon`, `Intel`, `NVIDIA`).

### KDE Plasma 6 Plugin
Right-click the desktop -> **Configure Desktop and Wallpaper…** -> choose **ASCII Wall** (or click **Apply Wallpaper** inside `ascii-wall-studio`, which configures `local.ascii.wall` over D-Bus via `qdbus6`/`gdbus`).

### Wayland CLI (`Niri` / `Hyprland` / `Sway`)
```bash
# Live Layer::Background wallpaper
ascii-wall --input /path/to/wallpaper.png --mode truecolor --cell-size 4x8 --gpu auto --layer background

# Matrix mode with custom tuning and single-ICD Radeon lock for lower RSS on hybrid laptops
ascii-wall --input /path/to/wallpaper.png --mode matrix --cell-size 5x10 --contrast 1.2 --dark-floor 0.05 --gpu radeon

# Local windowed preview
ascii-wall --input /path/to/wallpaper.png --mode truecolor --cell-size 6x12 --windowed
```

## Current Platform Scope
- Primary targets: Linux Wayland (`zwlr_layer_shell_v1` compositors such as Niri and Hyprland) and KDE Plasma 6 (`kwin_wayland` + `plasmashell`).
- X11 is supported only for local `--windowed` preview and `ascii-wall-studio`.
