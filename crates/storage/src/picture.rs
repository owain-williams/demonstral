//! Image files: PNGs with nothing in them but the pixels and what is needed to show them.

use std::{fmt, io::Cursor};

use demonstral_policy::{MaskedArea, mask};

/// An image in memory: RGBA, 8 bits each, in sRGB, row by row without padding.
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Pixels {
    /// A PNG file with these pixels and nothing else.
    pub fn encode(&self) -> std::io::Result<Vec<u8>> {
        encode(self.width, self.height, &self.rgba).map_err(std::io::Error::other)
    }
}

/// Leaves out the pixels, so that they cannot end up in a log.
impl fmt::Debug for Pixels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Pixels({} x {})", self.width, self.height)
    }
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

/// The pixels of a file, and nothing else that is in it, with these areas made solid. `None` if that is not an image as `encode` writes it.
pub fn redact(file: &[u8], areas: &[MaskedArea]) -> Option<Pixels> {
    let mut reader = png::Decoder::new(Cursor::new(file)).read_info().ok()?;
    if reader.output_color_type() != (png::ColorType::Rgba, png::BitDepth::Eight) {
        return None;
    }
    let mut rgba = vec![0; reader.output_buffer_size()?];
    let image = reader.next_frame(&mut rgba).ok()?;
    mask(&mut rgba, image.width, areas);
    Some(Pixels {
        width: image.width,
        height: image.height,
        rgba,
    })
}
