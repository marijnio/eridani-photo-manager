use crate::config::get_thumbs_dir;
use crate::dng_preview::{extract_embedded_jpeg_from_raw, DEFAULT_MAX_BYTES_TO_SCAN};
use crate::exif::{read_exif_orientation, read_exif_orientation_from_bytes};
use anyhow::{Context, Result};
use fast_image_resize::images::Image;
use fast_image_resize::{FilterType, IntoImageView, ResizeOptions, Resizer};
use image::{DynamicImage, GenericImageView, RgbImage};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThumbnailVariant {
    Grid,
    Preview,
}

impl ThumbnailVariant {
    pub fn as_str(&self) -> &'static str {
        match self {
            ThumbnailVariant::Grid => "grid",
            ThumbnailVariant::Preview => "preview",
        }
    }

    pub fn target_width(&self) -> u32 {
        match self {
            ThumbnailVariant::Grid => 520,
            ThumbnailVariant::Preview => 1800,
        }
    }

    pub fn webp_quality(&self) -> f32 {
        match self {
            ThumbnailVariant::Grid => 80.0,
            ThumbnailVariant::Preview => 88.0,
        }
    }
}

pub fn is_raw_extension(ext_lower: &str) -> bool {
    matches!(
        ext_lower,
        "dng" | "arw" | "cr2" | "cr3" | "nef" | "raf" | "orf" | "rw2" | "pef" | "srw"
    )
}

pub fn apply_exif_orientation(img: DynamicImage, orientation: u32) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

/// Resizes an image using SIMD-accelerated `fast_image_resize`, fitting inside
/// (max_width, max_height) while preserving aspect ratio and never upscaling.
pub fn resize_image_inside(
    img: DynamicImage,
    max_width: u32,
    max_height: u32,
) -> Result<DynamicImage> {
    let (src_w, src_h) = img.dimensions();
    if src_w == 0 || src_h == 0 || (src_w <= max_width && src_h <= max_height) {
        return Ok(img);
    }

    let scale_w = max_width as f64 / src_w as f64;
    let scale_h = max_height as f64 / src_h as f64;
    let scale = scale_w.min(scale_h).min(1.0);
    let dst_w = ((src_w as f64 * scale).round() as u32).max(1);
    let dst_h = ((src_h as f64 * scale).round() as u32).max(1);

    let pixel_type = img
        .pixel_type()
        .context("Unsupported image pixel type for resizing")?;
    let mut dst_image = Image::new(dst_w, dst_h, pixel_type);
    let mut resizer = Resizer::new();
    let options = ResizeOptions::new().resize_alg(fast_image_resize::ResizeAlg::Convolution(
        FilterType::CatmullRom,
    ));
    resizer.resize(&img, &mut dst_image, &options)?;

    let rgb = match img {
        DynamicImage::ImageRgb8(_) => {
            RgbImage::from_raw(dst_w, dst_h, dst_image.into_vec()).context("RGB8 buffer mismatch")?
        }
        _ => img
            .resize(dst_w, dst_h, image::imageops::FilterType::CatmullRom)
            .to_rgb8(),
    };
    Ok(DynamicImage::ImageRgb8(rgb))
}

pub fn get_or_create_thumbnail(
    source_file_path: &Path,
    variant: ThumbnailVariant,
) -> Result<(Vec<u8>, &'static str)> {
    let meta = std::fs::metadata(source_file_path)?;
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    let mut hasher = Sha256::new();
    hasher.update(
        format!(
            "{}|{}|{}|{}",
            source_file_path.to_string_lossy(),
            meta.len(),
            mtime_ms,
            variant.as_str()
        )
        .as_bytes(),
    );
    let key = hex::encode(hasher.finalize())[..32].to_string();

    let thumbs_dir = get_thumbs_dir();
    let cached_path = thumbs_dir.join(format!("{}.webp", key));
    if let Ok(cached) = std::fs::read(&cached_path) {
        return Ok((cached, "image/webp"));
    }

    std::fs::create_dir_all(&thumbs_dir)?;
    let ext_lower = source_file_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let (decoded, orientation) = if is_raw_extension(&ext_lower) {
        let Some(embedded) =
            extract_embedded_jpeg_from_raw(source_file_path, DEFAULT_MAX_BYTES_TO_SCAN)
        else {
            let name = source_file_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("RAW");
            let svg = make_raw_placeholder_svg(name, &ext_lower.to_ascii_uppercase());
            return Ok((svg.into_bytes(), "image/svg+xml"));
        };
        let orient = read_exif_orientation_from_bytes(&embedded);
        let img = image::load_from_memory(&embedded)?;
        (img, orient)
    } else {
        let orient = read_exif_orientation(source_file_path);
        let img = image::open(source_file_path)?;
        (img, orient)
    };

    let oriented = apply_exif_orientation(decoded, orientation);
    let rgb_src = DynamicImage::ImageRgb8(oriented.to_rgb8());
    let target_w = variant.target_width();
    let (_, h) = rgb_src.dimensions();
    let resized = resize_image_inside(rgb_src, target_w, h.max(target_w) * 4)?;
    let rgb = resized.to_rgb8();

    let encoder = webp::Encoder::from_rgb(rgb.as_raw(), rgb.width(), rgb.height());
    let webp_mem = encoder.encode(variant.webp_quality());
    let rendered = webp_mem.to_vec();

    // Atomic write so concurrent readers never see partial files
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = thumbs_dir.join(format!("{}.{}.{}.tmp", key, std::process::id(), stamp));
    if std::fs::write(&tmp_path, &rendered).is_ok()
        && std::fs::rename(&tmp_path, &cached_path).is_err()
    {
        let _ = std::fs::remove_file(&tmp_path);
    }

    Ok((rendered, "image/webp"))
}

fn make_raw_placeholder_svg(filename: &str, ext_label: &str) -> String {
    let safe = filename.replace(['<', '>', '&', '"'], "");
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="520" height="360" viewBox="0 0 520 360">
  <rect width="520" height="360" fill="#18181b"/>
  <rect x="20" y="20" width="480" height="320" rx="8" fill="none" stroke="#2e2e34" stroke-dasharray="6 6"/>
  <text x="260" y="168" fill="#d99b4e" font-family="ui-monospace, monospace" font-size="24" font-weight="600" text-anchor="middle">{} RAW</text>
  <text x="260" y="202" fill="#8e8e98" font-family="system-ui, sans-serif" font-size="13" text-anchor="middle">{}</text>
</svg>"##,
        ext_label, safe
    )
}
