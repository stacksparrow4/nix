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

pub struct Processed {
    pub mime_type: String,
    pub data: String,
    pub note: Option<String>,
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
    let format =
        image::guess_format(&bytes).map_err(|_| format!("{path} is not a recognised image"))?;
    let passthrough = matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
    );

    if passthrough && fits(&bytes) {
        let (width, height) = ImageReader::with_format(Cursor::new(&bytes), format)
            .into_dimensions()
            .map_err(|e| format!("Failed to decode image: {e}"))?;
        if width <= MAX_DIMENSION && height <= MAX_DIMENSION {
            return Ok(Processed {
                mime_type: format.to_mime_type().to_string(),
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
    if !passthrough {
        notes.push(format!(
            "[Image converted from {} to {}.]",
            format.to_mime_type(),
            out_format.to_mime_type()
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
        mime_type: out_format.to_mime_type().to_string(),
        data: BASE64_STANDARD.encode(&out),
        note: (!notes.is_empty()).then(|| notes.join("\n")),
    })
}
