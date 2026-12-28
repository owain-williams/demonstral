//! Image files: PNGs with nothing in them but the pixels and what is needed to show them.

use std::io::Cursor;

use demonstral_policy::{MaskedArea, mask};

/// An image file with only the pixels of another one.
#[derive(Debug)]
pub struct CleanImage {
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

/// `pixels` is RGBA, 8 bits each, in sRGB, row by row without padding.
pub fn encode(width: u32, height: u32, pixels: &[u8]) -> Result<Vec<u8>, png::EncodingError> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::RelativeColorimetric);
    // Pixels stay in memory until this is done.
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(pixels)?;
    writer.finish()?;
    Ok(file)
}

/// A new file in which these areas are solid. Only pixels are taken over from the old one.
/// `None` if that is not an image as `encode` writes it.
pub fn redact(file: &[u8], areas: &[MaskedArea]) -> Option<CleanImage> {
    let mut reader = png::Decoder::new(Cursor::new(file)).read_info().ok()?;
    if reader.output_color_type() != (png::ColorType::Rgba, png::BitDepth::Eight) {
        return None;
    }
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let image = reader.next_frame(&mut pixels).ok()?;
    mask(&mut pixels, image.width, areas);
    Some(CleanImage {
        width: image.width,
        height: image.height,
        png: encode(image.width, image.height, &pixels).ok()?,
    })
}
