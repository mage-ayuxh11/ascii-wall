use std::env;
use std::path::Path;

use core_render::{render_headless_rgba, CellSize, ColorMode, RenderConfig, RgbaFrame};

fn main() {
    let mut args = env::args().skip(1);
    let input_path = args.next().expect("usage: render_portrait <input_png> <output_png>");
    let output_path = args.next().expect("usage: render_portrait <input_png> <output_png>");

    let decoded = image::open(&input_path)
        .expect("open input image")
        .to_rgba8();
    let frame = RgbaFrame::new(decoded.width(), decoded.height(), decoded.into_raw())
        .expect("valid RgbaFrame");

    let shader_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/ascii.wgsl");
    let config = RenderConfig {
        cell_size: CellSize {
            width: 6,
            height: 12,
        },
        color_mode: ColorMode::Truecolor,
        shader_path,
        ..RenderConfig::default()
    };

    let output = render_headless_rgba(&frame, 1920, 1080, &config).expect("render 1920x1080 ASCII");
    let out_img = image::RgbaImage::from_raw(output.width, output.height, output.data)
        .expect("construct output image");
    out_img.save(&output_path).expect("save output PNG");
    println!("rendered {}x{} -> {}", output.width, output.height, output_path);
}
