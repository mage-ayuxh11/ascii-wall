pub mod atlas;
pub mod autotune;
pub mod error;
pub mod headless;
pub mod power;
pub mod renderer;
pub mod types;

pub use atlas::GlyphAtlas;
pub use autotune::{
    analyze_frame, analyze_frames, AutoTuneParams, StylePreset, DETAILED_CHARSET, RETRO_CHARSET,
};
pub use error::RenderError;
pub use headless::render_headless_rgba;
pub use power::{detect_power_state, PowerState};
pub use renderer::{AsciiRenderer, TransitionPreviewRenderer};
pub use types::{
    encode_color_for_target, srgb_channel_to_linear, AsciiUniforms, CellSize, ColorMode,
    PerformanceMode, RenderConfig, RgbaFrame, SymbolStyle, TransitionType,
};
