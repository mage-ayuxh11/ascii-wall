use std::path::Path;

use core_render::RgbaFrame;
use image::ImageReader;

use crate::error::MediaError;

/// Decodes a static image file (`.png`, `.jpg`, `.jpeg`, `.webp`, `.gif`) into an RGBA8 frame.
pub fn decode_image(path: &Path) -> Result<RgbaFrame, MediaError> {
    let image = ImageReader::open(path)?
        .with_guessed_format()?
        .decode()?;

    let rgba = image.into_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return Err(MediaError::InvalidFrame("image dimensions must be non-zero"));
    }

    RgbaFrame::new(width, height, rgba.into_raw()).map_err(MediaError::InvalidFrame)
}
