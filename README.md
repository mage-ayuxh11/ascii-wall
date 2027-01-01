<p align="center">
  <img src="packaging/icons/ascii-wall.svg" width="128" alt="ASCII Wall Studio logo" />
</p>

<h1 align="center">ascii-wall</h1>

<p align="center">
  <strong>GPU-accelerated ASCII art wallpaper engine &amp; Studio manager for Linux Wayland, KDE Plasma 6, and Windows 10/11.</strong>
</p>

<p align="center">
  <a href="https://store.kde.org/p/2385970/"><img src="https://img.shields.io/badge/KDE%20Store-Plasma%206%20Plugin-1D99F3?style=flat-square&logo=kde&logoColor=white" alt="KDE Store" /></a>
  <a href="https://github.com/mage-ayuxh11/ascii-wall/releases/latest"><img src="https://img.shields.io/github/v/release/mage-ayuxh11/ascii-wall?label=Download%20Latest&style=flat-square&logo=github" alt="Download Latest Release" /></a>
</p>

---

https://github.com/user-attachments/assets/d73e0bd7-f946-4742-9057-517965c85e3a

<details open>
<summary><strong>Screenshots</strong></summary>

<img width="1920" height="1080" alt="Screenshot_20261231_183028" src="https://github.com/user-attachments/assets/e694e2ba-609d-495d-bd87-632f81a6bf89" />
<img width="1920" height="1080" alt="Screenshot_20270101_154232" src="https://github.com/user-attachments/assets/e4f1e8dd-5fad-492d-8c9d-0913b9eb1a99" />
<img width="1920" height="1080" alt="Screenshot_20270101_184401" src="https://github.com/user-attachments/assets/8a204062-85ca-4ab0-9171-4ff394a607f9" />
<img width="1920" height="1080" alt="Screenshot_20270101_184346" src="https://github.com/user-attachments/assets/32f7b9be-8618-4856-9828-54ffe3c01098" />
<img width="1920" height="1080" alt="Screenshot_20261231_183116" src="https://github.com/user-attachments/assets/cba42d36-e31b-490f-93ac-634e18f04e78" />
<img width="1920" height="1080" alt="Screenshot_20261231_183102" src="https://github.com/user-attachments/assets/637bad84-16a4-44b2-ac32-dfce8c91cb7f" />

</details>

**`ascii-wall`** turns images and looping videos into real-time, aspect-accurate ASCII art wallpapers rendered cleanly on the GPU via Vulkan/WGSL (Niri, Hyprland, Sway via `zwlr_layer_shell_v1`), DirectX 12/Vulkan on Windows 10/11 (`Progman` / `WorkerW` behind desktop icons), and Qt 6 RHI (`local.ascii.wall` native KDE Plasma 6 wallpaper plugin).

## What's New in v0.3.0

- **Community Wallpaper Packs**: Browse curated packs right inside Studio's **Community** tab (including the built-in Zen Wallpaper Collection by `@zenyxsa`), preview thumbnails before downloading, cache wallpapers on demand for offline use, or add any public GitHub repository URL.
- **4 Render Modes (`Symbol Style`)**: Choose between **Classic ASCII**, **Braille Dots** (true 2×4 sub-cell sampling with subtle ordered dithering), **Pixel Blocks** (`░▒▓█` retro shaded pixel blocks), and native full-resolution **Original** passthrough for crisp 1080p/4K images and videos.
- **Per-Style Detail Tiers & Custom `W × H`**: Switch cleanly between **`Fine`**, **`Normal`**, **`Large`**, and **`Bold`** with style-tuned defaults (**Classic `4×8`**, **Braille `8×16`**, **Blocks `6×6`**), or choose **`Custom`** to dial in exact **`W × H`** cell dimensions (`2..=24` × `2..=32`) with aspect ratio lock.
- **Auto-Cycle Playlists & System Tray**: Automatically rotate through your Library (All / Images / Videos, Sequential or Shuffle, 5m–1h intervals) with a cross-platform wizard-penguin system tray menu (**Open Studio**, **Next Wallpaper**, **Pause/Resume**, **Power Mode**, **Quit**) compiled without GTK dependencies.
- **Eco Battery Freeze & Non-Blocking Studio UI**: Automatically detects laptop battery/power-saver state across Linux and Windows to freeze looping videos on a single static frame (0% GPU idle), paired with a 1-click unfreeze/switch banner near **Apply Wallpaper** and lock-free background worker threads so clicks stay instant.
- **Built-In Update Checker**: Zero-telemetry daily check against GitHub Releases (with an opt-out toggle in **Settings & Advanced** and an unobtrusive top-bar notification pill).
- **KDE Plasma 6 Plugin `v0.3.0`**: Rebuilt 6-target `ascii.frag.qsb`, full-resolution **Original** passthrough bypassing the downsampled ASCII FBO, Eco/manual pause config sync, and hardened video load/reload playback stability.

## Core Features

- **ASCII Wall Studio (`ascii-wall-studio`)**: Fast native Rust GUI (`eframe` / `egui`) in an obsidian & ice-cyan workspace with built-in starter wallpapers, drag-and-drop import, instant GPU preview rendering, live transition playback, 1-click style presets (`Truecolor`, `Matrix`, `Amber`, `Mono`, `Retro CRT`), and full-resolution PNG export to `~/Pictures/ASCII/`.
- **Auto-Tune Analyzer**: Analyzes perceptual sRGB luminance percentiles (`p5` / `p50` / `p95`) and gradient density per wallpaper so dark scenes preserve shadow detail and bright highlights avoid clipping.
- **11 GPU-Accelerated ASCII Transitions & First-Frame Cascade**:
  - `ASCII Cascade` (signature 3-stage vertical waterfall with dark trough & ice-cyan frontier), `Matrix Rain`, `Glyph Decode`, `Radial Shockwave`, `CRT Sweep`, `Luminance Bloom`, `Ordered Dither`, `Diagonal Curtain`, `Typewriter`, `ASCII Blinds`, and `Glitch Slice` (plus `Random` / `None`) with `0.8s`, `1.1s`, `1.5s`, and `1.8s` durations.
  - **First-Frame Video Handoff**: Videos freeze cleanly on a cached frame-0 poster while cascading onto the screen and seamlessly unpause once the transition settles.
- **Zero-GPU Idle & Smart Auto-Pause**:
  - Static wallpapers submit **0** frames/sec when idle, `PauseWhenCovered` automatically pauses video playback whenever a non-minimized maximized or fullscreen window covers the desktop, and **`Eco (Freeze)`** / **`Balanced`** (30 FPS) / **`Smooth`** (60 FPS) profiles tune playback per device.

## Installation

### Linux (Zero-Dependency One-Line Install — Prebuilt x86_64)
No Rust toolchain or compiler needed:
```bash
curl -fsSL https://raw.githubusercontent.com/mage-ayuxh11/ascii-wall/main/install.sh | sh
```
Installs `ascii-wall` and `ascii-wall-studio` to `~/.local/bin/`, desktop icon/launcher and `shaders/ascii.wgsl` to `~/.local/share/`, and installs/upgrades the KDE Plasma 6 plugin (`plasma-plugin/`) automatically when `kpackagetool6` is present.

### Quick Download Links & PowerShell (Windows / Plasma)

1. **Direct Downloads:**
   - **Linux (`*linux-x86_64.tar.gz`) & Windows 10 / 11 (`*setup.exe` / `*portable.zip`):** [**GitHub Releases (Latest)**](https://github.com/mage-ayuxh11/ascii-wall/releases/latest)
   - **KDE Plasma 6 Plugin (`local.ascii.wall`):** [**KDE Store**](https://store.kde.org/p/2385970/)

2. **Windows PowerShell (Auto-Download Latest Assets):**
```powershell
# Latest Windows installer (*setup.exe)
$u=(irm https://api.github.com/repos/mage-ayuxh11/ascii-wall/releases/latest).assets|? name -like '*setup.exe'|select -First 1 -Expand browser_download_url; iwr $u -OutFile ascii-wall-setup.exe

# Latest Windows portable archive (*portable.zip)
$u=(irm https://api.github.com/repos/mage-ayuxh11/ascii-wall/releases/latest).assets|? name -like '*portable.zip'|select -First 1 -Expand browser_download_url; iwr $u -OutFile ascii-wall-portable.zip
```

### Windows 10 / 11
Download the latest **`ascii-wall-*-windows-x86_64-setup.exe`** installer or **`ascii-wall-*-windows-x86_64-portable.zip`** from [**GitHub Releases**](https://github.com/mage-ayuxh11/ascii-wall/releases/latest) (bundled with `ffmpeg.exe` and `ffprobe.exe` for out-of-the-box video playback). Run `ascii-wall-studio.exe`, pick a wallpaper, and click **Apply Wallpaper** (supports Win32 `Progman`/`WorkerW` on Windows 10 and Windows 11 24H2+, DirectX 12/Vulkan, **Pause video when desktop is covered**, **Auto Eco freeze on battery**, and optional Run-on-Startup in **Settings & Advanced**).

### KDE Plasma 6 Plugin Only
Install or update directly from the [**KDE Store**](https://store.kde.org/p/2385970/) (`Wallpaper -> Get New Plugins -> Search "ASCII Wall"`), or install from source with `kpackagetool6 --type Plasma/Wallpaper --upgrade plasma-plugin`.

## Build from Source (Optional)

### Linux Dependencies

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

### Clone, Compile & Install

```bash
git clone https://github.com/mage-ayuxh11/ascii-wall.git && cd ascii-wall && cargo build --release && sh packaging/install.sh
```

Or download & extract the `v0.3.0` source tarball:
```bash
curl -L https://github.com/mage-ayuxh11/ascii-wall/archive/refs/tags/v0.3.0.tar.gz -o ascii-wall-v0.3.0.tar.gz && tar -xzf ascii-wall-v0.3.0.tar.gz && cd ascii-wall-0.3.0
```

`packaging/install.sh` installs `ascii-wall` and `ascii-wall-studio` to `~/.local/bin/`, installs the `ascii-wall-studio` desktop launcher and multi-size icons (`48x48`, `128x128`, `256x256`, `scalable`), refreshes KDE/desktop icon caches, and installs/upgrades the KDE Plasma 6 wallpaper plugin (`plasma-plugin/`) when `kpackagetool6` is present. (For Windows prebuilt installers and portable builds, visit [**GitHub Releases**](https://github.com/mage-ayuxh11/ascii-wall/releases/latest).)

> **Note on FFmpeg in standalone CLI**: Enable `--features ffmpeg` on `cargo build --release` when building `ascii-wall` directly for `.mp4`/`.mkv`/`.webm` playback via `ffmpeg-next`. Plain `cargo build --release` builds image wallpaper support and `ascii-wall-studio` (which uses the `ffmpeg` CLI for video library thumbnails and frame-0 posters).

## Usage

### Studio GUI
```bash
ascii-wall-studio
```
Import wallpapers via **+ Add Media** or drag-and-drop, or browse remote repositories in the **Community** tab. Pick **Style** (`Truecolor`, `Matrix`, `Amber`, `Mono`, `Retro CRT`), **Symbol Style** (`Classic`, `Braille`, `Blocks`, `Original`), and **Detail** (`Fine`, `Normal`, `Large`, `Bold`, or `Custom` `W × H` with `Lock ratio`), inspect live GPU/1:1 previews, and click **Apply Wallpaper** (updates KDE Plasma 6 over D-Bus via `qdbus6`/`gdbus`, or launches `ascii-wall` cleanly on Wayland/Windows). Expand **Transition**, **Playlist (Auto-Cycle)**, or **Settings & Advanced** for manual sliders, **Performance Profile** (`Eco (Freeze)`, `Balanced`, `Smooth`), **Auto Eco freeze on battery**, **Minimize to tray on close**, **Check for Updates**, and Wayland GPU backend (`Auto`, `Radeon`, `Intel`, `NVIDIA`).

### KDE Plasma 6 Plugin
Right-click the desktop -> **Configure Desktop and Wallpaper…** -> choose **ASCII Wall** (or apply directly from `ascii-wall-studio`), or get it via [**KDE Store**](https://store.kde.org/p/2385970/).

### Standalone Wayland CLI (`Niri` / `Hyprland` / `Sway`)
```bash
# Live Layer::Background wallpaper with startup transition
ascii-wall --input /path/to/wallpaper.png --mode truecolor --symbol-style classic --cell-size 4x8 --transition ascii_cascade --transition-ms 1100 --gpu auto --layer background

# Braille Dots mode in Matrix palette at 8x16 with single-ICD Radeon lock
ascii-wall --input /path/to/wallpaper.png --mode matrix --symbol-style braille --cell-size 5x10 --contrast 1.2 --dark-floor 0.05 --gpu radeon

# Exact custom cell size bypassing preset scaling, or full-resolution Original passthrough
ascii-wall --input /path/to/wallpaper.png --symbol-style blocks --cell-width 9 --cell-height 14 --custom-cell-size
ascii-wall --input /path/to/wallpaper.mp4 --symbol-style original --fps 30

# Local windowed preview
ascii-wall --input /path/to/wallpaper.png --mode truecolor --cell-size 6x12 --windowed
```

## Troubleshooting

### Hybrid AMD/Intel + NVIDIA Laptops & Older iGPUs (KDE Plasma)
- On older Intel/AMD integrated-GPU laptops, select **`Eco (Freeze)`** in **Settings & Advanced** (or KDE Wallpaper settings **Performance -> Eco**) and ensure your VA-API driver (`libva-intel-driver` / `intel-media-driver` on Intel, `libva-mesa-driver` on AMD) is installed so video decoding stays off the CPU.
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
- **Windows 10 / 11**: Native `Progman` / `WorkerW` desktop background rendering behind desktop icons (DirectX 12 & Vulkan), click-through `WS_EX_TRANSPARENT`, `PauseWhenCovered` fullscreen/maximized pause, Eco battery freeze, system tray, bundled `ffmpeg.exe` support, and automated `.exe` installer / `.zip` releases via [**GitHub Releases**](https://github.com/mage-ayuxh11/ascii-wall/releases/latest).
