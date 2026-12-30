use std::env;

use core_render::{CellSize, GlyphAtlas, RenderConfig, DETAILED_CHARSET};

fn main() {
    let out_path = env::args()
        .nth(1)
        .expect("usage: export_atlas <output_png>");

    let config = RenderConfig {
        cell_size: CellSize {
            width: 16,
            height: 32,
        },
        charset: DETAILED_CHARSET.to_string(),
        ..RenderConfig::default()
    };

    let atlas = GlyphAtlas::from_config(&config).expect("bake 16x32 glyph atlas");
    let img = image::GrayImage::from_raw(atlas.width, atlas.height, atlas.data)
        .expect("construct GrayImage");
    img.save(&out_path).expect("save glyph atlas PNG");
    println!(
        "exported {}x{} glyph atlas ({} ramp + 4 edge glyphs) -> {}",
        atlas.width, atlas.height, atlas.glyph_count, out_path
    );
}
