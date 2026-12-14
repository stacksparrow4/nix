use std::{fs, io::Cursor, path::PathBuf};

use base64::prelude::*;
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader,
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
    imageops::FilterType,
};

const MAX_DIMENSION: u32 = 2000;
const MAX_ENCODED_BYTES: usize = 4_718_592;
const JPEG_QUALITY: u8 = 80;
const FALLBACK_JPEG_QUALITIES: [u8; 4] = [85, 70, 55, 40];
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

pub struct Processed {
    pub mime_type: String,
    pub data: String,
    pub note: Option<String>,
}

fn mime(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "image/png",
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::Gif => "image/gif",
        ImageFormat::WebP => "image/webp",
        _ => "image/bmp",
    }
}

fn read_u32_be(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn is_animated_png(bytes: &[u8]) -> bool {
    let mut offset = PNG_SIGNATURE.len();
    while let Some(len) = read_u32_be(bytes, offset) {
        match bytes.get(offset + 4..offset + 8) {
            Some(b"acTL") => return true,
            Some(b"IDAT") | None => return false,
            _ => {}
        }
        offset = match offset.checked_add(12 + len as usize) {
            Some(next) => next,
            None => return false,
        };
    }
    false
}

fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return (bytes.get(3) != Some(&0xf7)).then_some(ImageFormat::Jpeg);
    }
    if bytes.starts_with(PNG_SIGNATURE) {
        let valid = bytes.get(12..16) == Some(b"IHDR");
        return (valid && !is_animated_png(bytes)).then_some(ImageFormat::Png);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Some(ImageFormat::WebP);
    }
    if bytes.starts_with(b"BM") && bytes.len() >= 26 {
        return Some(ImageFormat::Bmp);
    }
    None
}

fn encoded_len(bytes: usize) -> usize {
    bytes.div_ceil(3) * 4
}

fn resolve(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(path),
    }
}

fn decode(bytes: &[u8], format: ImageFormat) -> Result<DynamicImage, String> {
    let fail = |e: image::ImageError| format!("Failed to decode image: {e}");
    let mut decoder = ImageReader::with_format(Cursor::new(bytes), format)
        .into_decoder()
        .map_err(fail)?;
    let orientation = decoder.orientation().map_err(fail)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(fail)?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn encode_png(image: &DynamicImage) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    image.write_with_encoder(PngEncoder::new(&mut out)).ok()?;
    Some(out)
}

fn encode_jpeg(image: &DynamicImage, quality: u8) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let rgb = DynamicImage::ImageRgb8(image.to_rgb8());
    rgb.write_with_encoder(JpegEncoder::new_with_quality(&mut out, quality))
        .ok()?;
    Some(out)
}

fn fits(bytes: &[u8]) -> bool {
    encoded_len(bytes.len()) < MAX_ENCODED_BYTES
}

fn fit_within(width: u32, height: u32) -> (u32, u32) {
    let scale = (MAX_DIMENSION as f64 / width as f64)
        .min(MAX_DIMENSION as f64 / height as f64)
        .min(1.0);
    if scale >= 1.0 {
        return (width, height);
    }
    (
        ((width as f64 * scale).round() as u32).max(1),
        ((height as f64 * scale).round() as u32).max(1),
    )
}

fn shrink(image: &DynamicImage) -> Option<(Vec<u8>, ImageFormat, u32, u32)> {
    let (mut width, mut height) = fit_within(image.width(), image.height());
    loop {
        let resized = match (width, height) == (image.width(), image.height()) {
            true => image.clone(),
            false => image.resize_exact(width, height, FilterType::Lanczos3),
        };
        let png = encode_png(&resized);
        let jpeg = encode_jpeg(&resized, JPEG_QUALITY);
        let mut preferred = [
            png.map(|b| (b, ImageFormat::Png)),
            jpeg.map(|b| (b, ImageFormat::Jpeg)),
        ];
        if let [Some((png, _)), Some((jpeg, _))] = &preferred
            && jpeg.len() < png.len()
        {
            preferred.swap(0, 1);
        }
        if let Some((bytes, format)) = preferred.into_iter().flatten().find(|(b, _)| fits(b)) {
            return Some((bytes, format, width, height));
        }
        for quality in FALLBACK_JPEG_QUALITIES {
            if let Some(bytes) = encode_jpeg(&resized, quality).filter(|b| fits(b)) {
                return Some((bytes, ImageFormat::Jpeg, width, height));
            }
        }
        if (width, height) == (1, 1) {
            return None;
        }
        width = ((width as f64 * 0.75) as u32).max(1);
        height = ((height as f64 * 0.75) as u32).max(1);
    }
}

pub fn process(path: &str) -> Result<Processed, String> {
    let bytes = fs::read(resolve(path)).map_err(|e| format!("Failed to read {path}: {e}"))?;
    let format = sniff(&bytes)
        .ok_or_else(|| format!("{path} is not a supported image (png, jpeg, gif, webp, bmp)"))?;

    if format != ImageFormat::Bmp && fits(&bytes) {
        let (width, height) = ImageReader::with_format(Cursor::new(&bytes), format)
            .into_dimensions()
            .map_err(|e| format!("Failed to decode image: {e}"))?;
        if width <= MAX_DIMENSION && height <= MAX_DIMENSION {
            return Ok(Processed {
                mime_type: mime(format).to_string(),
                data: BASE64_STANDARD.encode(&bytes),
                note: None,
            });
        }
    }

    let image = decode(&bytes, format)?;
    let (original_width, original_height) = (image.width(), image.height());
    let (out, out_format, width, height) = shrink(&image)
        .ok_or_else(|| "Image could not be reduced below the size limit".to_string())?;

    let mut notes = vec![];
    if format == ImageFormat::Bmp {
        notes.push(format!(
            "[Image converted from {} to {}.]",
            mime(format),
            mime(out_format)
        ));
    }
    if (width, height) != (original_width, original_height) {
        notes.push(format!(
            "[Image: original {original_width}x{original_height}, displayed at {width}x{height}. \
            Multiply coordinates by {:.2} to map to original image.]",
            original_width as f64 / width as f64
        ));
    }
    Ok(Processed {
        mime_type: mime(out_format).to_string(),
        data: BASE64_STANDARD.encode(&out),
        note: (!notes.is_empty()).then(|| notes.join("\n")),
    })
}
