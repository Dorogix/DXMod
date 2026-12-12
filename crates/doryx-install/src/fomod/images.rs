//! Option and module images: decode, downscale (max 640 px wide) and encode as a data URL.
//! Broken, unsupported or huge images give `None`, never an error.

use std::collections::HashMap;
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::{ExtendedColorType, ImageEncoder, ImageReader, Limits};

/// Images are shown at most this wide in the wizard.
pub(crate) const MAX_WIDTH: u32 = 640;
/// Files bigger than this are skipped without reading them.
pub(crate) const MAX_FILE_BYTES: u64 = 24 * 1024 * 1024;
const MAX_SIDE: u32 = 16_384;
const MAX_ALLOC: u64 = 512 * 1024 * 1024;

/// One image file to a `data:image/...;base64,` URL (JPEG, or PNG when it has transparency).
pub(crate) fn to_data_url(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || bytes.len() as u64 > MAX_FILE_BYTES {
        return None;
    }
    // Some decoders panic on hostile input; an image is never worth a crash.
    catch_unwind(AssertUnwindSafe(|| convert(bytes))).ok().flatten()
}

fn convert(bytes: &[u8]) -> Option<String> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut img = reader.decode().ok()?;
    if img.width() == 0 || img.height() == 0 {
        return None;
    }
    if img.width() > MAX_WIDTH {
        let h = ((u64::from(img.height()) * u64::from(MAX_WIDTH)) / u64::from(img.width())).max(1) as u32;
        img = img.resize_exact(MAX_WIDTH, h, FilterType::Triangle);
    }
    let rgba = img.to_rgba8();
    let transparent = img.color().has_alpha() && rgba.pixels().any(|p| p[3] < 255);
    let mut out = Vec::new();
    let mime = if transparent {
        PngEncoder::new(&mut out)
            .write_image(rgba.as_raw(), rgba.width(), rgba.height(), ExtendedColorType::Rgba8)
            .ok()?;
        "png"
    } else {
        let rgb = img.to_rgb8();
        JpegEncoder::new_with_quality(&mut out, 85)
            .write_image(rgb.as_raw(), rgb.width(), rgb.height(), ExtendedColorType::Rgb8)
            .ok()?;
        "jpeg"
    };
    Some(format!("data:image/{mime};base64,{}", base64(&out)))
}

/// Converts many images on all cores. Keys are kept; failed images are left out.
pub(crate) fn convert_all(blobs: Vec<(String, Vec<u8>)>) -> HashMap<String, String> {
    if blobs.is_empty() {
        return HashMap::new();
    }
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8).min(blobs.len());
    let mut buckets: Vec<Vec<(String, Vec<u8>)>> = (0..threads).map(|_| Vec::new()).collect();
    for (i, b) in blobs.into_iter().enumerate() {
        buckets[i % threads].push(b);
    }
    std::thread::scope(|s| {
        let handles: Vec<_> = buckets
            .into_iter()
            .map(|bucket| {
                s.spawn(move || {
                    bucket
                        .into_iter()
                        .filter_map(|(k, bytes)| to_data_url(&bytes).map(|url| (k, url)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).flatten().collect()
    })
}

/// Standard base64 with padding.
pub(crate) fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn images_are_downscaled_and_broken_ones_skipped() {
        let big = image::RgbImage::from_fn(1280, 720, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 90]));
        let mut png = Vec::new();
        PngEncoder::new(&mut png).write_image(big.as_raw(), 1280, 720, ExtendedColorType::Rgb8).unwrap();
        let url = to_data_url(&png).unwrap();
        assert!(url.starts_with("data:image/jpeg;base64,"));
        assert!(to_data_url(b"not an image").is_none());
        assert!(to_data_url(&png[..png.len() / 3]).is_none());
        let out = convert_all(vec![("a".into(), png), ("b".into(), b"junk".to_vec())]);
        assert_eq!(out.len(), 1);
        assert!(out.contains_key("a"));
    }
}
