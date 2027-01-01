<img width="1920" height="1080" alt="Screenshot_20270101_184401" src="https://github.com/user-attachments/assets/1c4ce014-286f-4dd5-bf95-c8521ffec0e0" /><img width="1920" height="1080" alt="Screenshot_20270101_184346" src="https://github.com/user-attachments/assets/4db153ab-6cc2-422a-88e0-3318bff9993f" /><img width="1920" height="1080" alt="Screenshot_20270101_184401" src="https://github.com/user-attachments/assets/1bfd26d3-fd29-47e7-881f-76fbe0380d30" /><img width="1920" height="1080" alt="Screenshot_20261231_183028" src="https://github.com/user-attachments/assets/0a27fa84-92e4-4046-8e15-52b4841beeda" />
<p align="center">
  <img src="packaging/icons/ascii-wall.svg" width="128" alt="ASCII Wall Studio logo" />
</p>


<h1 align="center">ascii-wall</h1>

<p align="center">
  <strong>GPU-accelerated ASCII art wallpaper engine &amp; Studio manager for Linux Wayland, KDE Plasma 6, and Windows 10/11.</strong>
</p>

<p align="center">
  <a href="https://store.kde.org/p/2385970/"><img src="https://img.shields.io/badge/KDE%20Store-Plasma%206%20Plugin-1D99F3?style=flat-square&logo=kde&logoColor=white" alt="KDE Store" /></a>
</p>
---

https://github.com/user-attachments/assets/d73e0bd7-f946-4742-9057-517965c85e3a

<img width="1920" height="1080" alt="Screenshot_20261231_183028" src="https://github.com/user-attachments/assets/e694e2ba-609d-495d-bd87-632f81a6bf89" />
<img width="1920" height="1080" alt="Screenshot_20270101_154232" src="https://github.com/user-attachments/assets/e4f1e8dd-5fad-492d-8c9d-0913b9eb1a99" />
<img width="1920" height="1080" alt="Screenshot_20261231_183116" src="https://github.com/user-attachments/assets/cba42d36-e31b-490f-93ac-634e18f04e78" />
<img width="1920" height="1080" alt="Screenshot_20261231_183102" src="https://github.com/user-attachments/assets/637bad84-16a4-44b2-ac32-dfce8c91cb7f" />
<img width="1920" height="1080" alt="Screenshot_20261231_183028" src="https://github.com/user-attachments/assets/4cbba206-9b23-417e-8436-d8976c0df834" />
<img width="1920" height="1080" alt="Screenshot_20270101_184401" src="https://github.com/user-attachments/assets/8a204062-85ca-4ab0-9171-4ff394a607f9" />
<img width="1920" height="1080" alt="Screenshot_20270101_184346" src="https://github.com/user-attachments/assets/32f7b9be-8618-4856-9828-54ffe3c01098" />




**`ascii-wall`** turns images and looping videos into real-time, aspect-accurate ASCII art wallpapers rendered cleanly on the GPU via Vulkan/WGSL (Niri, Hyprland, Sway via `zwlr_layer_shell_v1`), DirectX 12/Vulkan on Windows 10/11 (`Progman` / `WorkerW` behind desktop icons), and Qt 6 RHI (`local.ascii.wall` native KDE Plasma 6 wallpaper plugin).

## Highlights (v0.2.2)

- **ASCII Wall Studio (`ascii-wall-studio`)**: Fast native Rust GUI (`eframe` / `egui`) in an obsidian & ice-cyan workspace with drag-and-drop import, cached ASCII/original previews, live GPU transition playback, 1-click presets (`Truecolor`, `Matrix`, `Amber`, `Mono`, `Retro CRT`), and full-resolution PNG export to `~/Pictures/ASCII/`.
- **Auto-Tune Analyzer**: Analyzes perceptual sRGB luminance percentiles (`p5` / `p50` / `p95`) and gradient density per wallpaper so dark scenes preserve shadow detail and bright highlights avoid clipping.
- **Ultra-Fine Cell Grid & Edge Glyphs**: Presets for **Micro `4x8`**, **Fine `5x9`**, **Crisp `5x10`**, and **Sharp `6x12`** (plus custom sizes down to `3x6`), paired with a fast 4-tap directional gradient pass (`|`, `-`, `/`, `\`) that skips extra fetches when edge overrides are disabled.
- **11 GPU-Accelerated ASCII Transitions & First-Frame Cascade**:
  - `ASCII Cascade` (signature 3-stage vertical waterfall with dark trough & ice-cyan frontier), `Matrix Rain`, `Glyph Decode`, `Radial Shockwave`, `CRT Sweep`, `Luminance Bloom`, `Ordered Dither`, `Diagonal Curtain`, `Typewriter`, `ASCII Blinds`, and `Glitch Slice` (plus `Random` / `None`) with `0.8s`, `1.1s`, `1.5s`, and `1.8s` durations.
  - **First-Frame Video Handoff**: Videos freeze cleanly on a cached frame-0 poster while cascading onto the screen and seamlessly unpause once the transition settles.
- **Zero-GPU Idle, Cell-Grid Downsampling & Smart Auto-Pause**:
  - Plasma's offscreen `ShaderEffectSource` downsamples video/images straight to the exact cell-grid resolution (`gridCols x gridRows`, e.g. ~384×108 for `5x10`), reducing FBO memory bandwidth ~30×–70× and pacing steady video updates via a lightweight `Timer` instead of over-shading above target FPS.
  - Performance profiles: **`Eco (Old GPU)`** (24 FPS, skips gradient neighbor reads), **`Balanced`** (30 FPS, default), and **`Smooth`** (60 FPS) in Studio (**Advanced (Auto)**), KDE Wallpaper settings, or `--fps 24 --no-edges` on standalone Wayland CLI.
  - Static wallpapers submit **0** frames/sec when idle, and `PauseWhenCovered` automatically pauses `MediaPlayer` / decoding whenever a non-minimized maximized or fullscreen window covers the desktop.

## Installation

### Windows 10 / 11
Download the latest **`ascii-wall-*-windows-x86_64-setup.exe`** installer or **`ascii-wall-*-windows-x86_64-portable.zip`** from **GitHub Releases** (bundled with `ffmpeg.exe` and `ffprobe.exe` for out-of-the-box video playback). Run `ascii-wall-studio.exe`, pick a wallpaper, and click **Apply Wallpaper** (supports Win32 `Progman`/`WorkerW` on Windows 10 and Windows 11 24H2+, DirectX 12/Vulkan, **Pause video when desktop is covered**, and optional Run-on-Startup in **Advanced (Auto)**).

### Linux Dependencies (Source Build)

### Arch / CachyOS
```bash
sudo pacman -S rust wayland wayland-protocols vulkan-icd-loader qt6-base qt6-declarative qt6-multimedia qt6-shadertools ffmpeg librsvg libva-mesa-driver intel-media-driver
```

### Debian / Ubuntu
```bash
sudo apt install cargo rustc libwayland-dev wayland-protocols libvulkan-dev pkg-config libavcodec-dev libavformat-dev libavutil-dev libswscale-dev librsvg2-bin intel-media-va-driver i965-va-driver mesa-va-drivers
```

### Fedora
```bash
sudo dnf install cargo rust wayland-devel wayland-protocols-devel vulkan-loader-devel pkgconf-pkg-config ffmpeg-free-devel librsvg2-tools libva-intel-driver intel-media-driver mesa-va-drivers
```

## Build & Install

```bash
cargo build --release
sh packaging/install.sh
```

`packaging/install.sh` installs `ascii-wall` and `ascii-wall-studio` to `~/.local/bin/`, installs the `ascii-wall-studio` desktop launcher and multi-size icons (`48x48`, `128x128`, `256x256`, `scalable`), refreshes KDE/desktop icon caches, and installs/upgrades the KDE Plasma 6 wallpaper plugin (`plasma-plugin/`) when `kpackagetool6` is present.

> **Note on FFmpeg in standalone CLI**: Enable `--features ffmpeg` on `cargo build --release` when building `ascii-wall` directly for `.mp4`/`.mkv`/`.webm` playback via `ffmpeg-next`. Plain `cargo build --release` builds image wallpaper support and `ascii-wall-studio` (which uses the `ffmpeg` CLI for video library thumbnails and frame-0 posters).

## Usage

### Studio GUI
```bash
ascii-wall-studio
```
Import wallpapers via **+ Add Media** or drag-and-drop, choose Style, Detail (`4x8`–`6x12`), and Transition + Duration (`0.8s`–`1.8s`), preview transitions live in the Inspector, and click **Apply Wallpaper** (updates KDE Plasma 6 over D-Bus via `qdbus6`/`gdbus`, or launches `ascii-wall` on Niri/Hyprland). Open **Advanced (Auto)** to tune sliders manually, toggle `Pause video when desktop is covered`, or select a Wayland GPU backend (`Auto`, `Radeon`, `Intel`, `NVIDIA`).

### KDE Plasma 6 Plugin
Right-click the desktop -> **Configure Desktop and Wallpaper…** -> choose **ASCII Wall** (or apply directly from `ascii-wall-studio`).

### Standalone Wayland CLI (`Niri` / `Hyprland` / `Sway`)
```bash
# Live Layer::Background wallpaper with startup transition
ascii-wall --input /path/to/wallpaper.png --mode truecolor --cell-size 4x8 --transition ascii_cascade --transition-ms 1100 --gpu auto --layer background

# Matrix mode with single-ICD Radeon lock for low RSS on hybrid laptops
ascii-wall --input /path/to/wallpaper.png --mode matrix --cell-size 5x10 --contrast 1.2 --dark-floor 0.05 --gpu radeon

# Local windowed preview
ascii-wall --input /path/to/wallpaper.png --mode truecolor --cell-size 6x12 --windowed
```

## Troubleshooting

### Hybrid AMD/Intel + NVIDIA Laptops & Older iGPUs (KDE Plasma)
- On older Intel/AMD integrated-GPU laptops, select **`Eco (Old GPU)`** in **Advanced (Auto)** (or KDE Wallpaper settings **Performance -> Eco**) and ensure your VA-API driver (`libva-intel-driver` / `intel-media-driver` on Intel, `libva-mesa-driver` on AMD) is installed so video decoding stays off the CPU.
- On hybrid AMD/Intel + NVIDIA laptops, keep Qt Multimedia decoding video wallpapers on your integrated GPU via VA-API instead of waking the NVIDIA discrete GPU with a user systemd drop-in for `plasma-plasmashell`:

```bash
mkdir -p ~/.config/systemd/user/plasma-plasmashell.service.d
cat <<'EOF' > ~/.config/systemd/user/plasma-plasmashell.service.d/vaapi.conf
[Service]
Environment=QT_FFMPEG_DECODING_HW_DEVICE_TYPES=vaapi
EOF
systemctl --user daemon-reload && systemctl --user restart plasma-plasmashell
```

## Current Platform Scope
- **Linux**: Primary Wayland support (`zwlr_layer_shell_v1` compositors such as Niri and Hyprland) and KDE Plasma 6 (`kwin_wayland` + `plasmashell`); X11 supported for `--windowed` preview and `ascii-wall-studio`.
- **Windows 10 / 11**: Native `Progman` / `WorkerW` desktop background rendering behind desktop icons (DirectX 12 & Vulkan), click-through `WS_EX_TRANSPARENT`, `PauseWhenCovered` fullscreen/maximized pause, bundled `ffmpeg.exe` support, and automated `.exe` installer / `.zip` releases via GitHub Actions.
