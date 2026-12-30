# ASCII Wallpaper Engine - Agent Rules

## Target Environment
- OS: Linux Wayland (zwlr_layer_shell_v1 Layer::Background for Niri / Hyprland)
- Language: Rust (Cargo workspace) + wgpu (Vulkan backend) + WGSL
- Memory Budget: Keep background daemon RSS under 50 MB for static/video ASCII playback. No heavy GUI toolkits or CPU per-frame text rasterization.

## Crate Architecture
1. crates/core-render
   - wgpu renderer using shaders/ascii.wgsl (fullscreen triangle vertex shader + provided fragment shader).
   - Bake a 1D monospace glyph atlas ONCE at startup with fontdue (embed a lightweight monospace TTF or load system JetBrains Mono / DejaVu Sans Mono).
   - Hot-reload shaders/ascii.wgsl on file change via notify crate.
   - Expose an offline headless render function + integration test that converts a generated test pattern PNG into output_check.png for visual verification.
2. crates/media-decode
   - Static images (.png, .jpg, .webp, .gif) via image crate uploaded once to GPU.
   - Looping video (.mp4, .mkv, .webm) decoded on a background worker thread via ffmpeg-next (prefer hardware decode with software fallback) into a bounded 2-frame channel synced to target FPS.
3. crates/desktop-surface
   - Attach wgpu surface directly to Wayland zwlr_layer_shell_v1 on Layer::Background spanning the output (anchor all edges, exclusive_zone -1, no keyboard interactivity).
   - Provide a --windowed preview flag using winit for fast local testing.
4. crates/cli
   - Binary name: ascii-wall
   - Flags: --input <path>, --cell-size 8x16, --fps 30, --mode truecolor|matrix|amber, --contrast 1.2, --scanlines 0.1, --charset " .:-=+*#%@", --windowed.

## Verification Loop
- Always run `cargo check --workspace` after structural edits.
- Run `cargo test -p core-render` and confirm output_check.png is generated cleanly before wiring desktop-surface.
- Never hardcode absolute paths outside the repo.
