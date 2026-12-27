use crate::cache_db;
use crate::config::get_thumbs_dir;
use crate::dng_preview::{extract_embedded_jpeg_from_raw, DEFAULT_MAX_BYTES_TO_SCAN};
use crate::exif::{read_exif_orientation, read_exif_orientation_from_bytes};
use anyhow::{Context, Result};
use fast_image_resize::images::Image;
use fast_image_resize::{FilterType, IntoImageView, ResizeOptions, Resizer};
use image::{DynamicImage, GenericImageView, RgbImage};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::{watch, Mutex, Semaphore};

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

pub struct ThumbnailOutput {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
    pub etag: String,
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
/// Converts non-RGB8 sources once up front so the SIMD output is never discarded.
pub fn resize_image_inside(
    img: DynamicImage,
    max_width: u32,
    max_height: u32,
) -> Result<DynamicImage> {
    let (src_w, src_h) = img.dimensions();
    if src_w == 0 || src_h == 0 || (src_w <= max_width && src_h <= max_height) {
        return Ok(DynamicImage::ImageRgb8(img.to_rgb8()));
    }

    let scale_w = max_width as f64 / src_w as f64;
    let scale_h = max_height as f64 / src_h as f64;
    let scale = scale_w.min(scale_h).min(1.0);
    let dst_w = ((src_w as f64 * scale).round() as u32).max(1);
    let dst_h = ((src_h as f64 * scale).round() as u32).max(1);

    let rgb_src = match img {
        DynamicImage::ImageRgb8(_) => img,
        other => DynamicImage::ImageRgb8(other.to_rgb8()),
    };

    let pixel_type = rgb_src
        .pixel_type()
        .context("Unsupported image pixel type for resizing")?;
    let mut dst_image = Image::new(dst_w, dst_h, pixel_type);
    let mut resizer = Resizer::new();
    let options = ResizeOptions::new().resize_alg(fast_image_resize::ResizeAlg::Convolution(
        FilterType::CatmullRom,
    ));
    resizer.resize(&rgb_src, &mut dst_image, &options)?;

    let rgb = RgbImage::from_raw(dst_w, dst_h, dst_image.into_vec())
        .context("RGB8 buffer mismatch")?;
    Ok(DynamicImage::ImageRgb8(rgb))
}

pub fn compute_thumbnail_etag(
    source_file_path: &Path,
    variant: ThumbnailVariant,
) -> Result<String> {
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
    Ok(hex::encode(hasher.finalize())[..32].to_string())
}

pub fn get_or_create_thumbnail(
    source_file_path: &Path,
    variant: ThumbnailVariant,
) -> Result<(Vec<u8>, &'static str)> {
    let out = get_or_create_thumbnail_with_etag(source_file_path, variant)?;
    Ok((out.bytes, out.content_type))
}

pub fn get_or_create_thumbnail_with_etag(
    source_file_path: &Path,
    variant: ThumbnailVariant,
) -> Result<ThumbnailOutput> {
    let key = compute_thumbnail_etag(source_file_path, variant)?;
    let thumbs_dir = get_thumbs_dir();
    let cached_path = thumbs_dir.join(format!("{}.webp", key));
    if let Ok(cached) = std::fs::read(&cached_path) {
        return Ok(ThumbnailOutput {
            bytes: cached,
            content_type: "image/webp",
            etag: key,
        });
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
            return Ok(ThumbnailOutput {
                bytes: svg.into_bytes(),
                content_type: "image/svg+xml",
                etag: key,
            });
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
    let target_w = variant.target_width();
    let (_, h) = oriented.dimensions();
    let resized = resize_image_inside(oriented, target_w, h.max(target_w) * 4)?;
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

    Ok(ThumbnailOutput {
        bytes: rendered,
        content_type: "image/webp",
        etag: key,
    })
}

fn decode_semaphore() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| {
        let permits = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 8))
            .unwrap_or(4);
        Arc::new(Semaphore::new(permits))
    })
}

fn inflight_map() -> &'static Mutex<HashMap<String, watch::Receiver<bool>>> {
    static MAP: OnceLock<Mutex<HashMap<String, watch::Receiver<bool>>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

struct InflightGuard {
    key: String,
    tx: watch::Sender<bool>,
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        let _ = self.tx.send(true);
        let key = self.key.clone();
        if let Ok(mut map) = inflight_map().try_lock() {
            map.remove(&key);
        } else {
            tokio::spawn(async move {
                let mut map = inflight_map().lock().await;
                map.remove(&key);
            });
        }
    }
}

/// Bounded-concurrency + singleflight thumbnail generator.
/// Concurrent requests for the exact same file+mtime+variant share a single decode.
pub async fn get_or_create_thumbnail_dedup(
    source_file_path: PathBuf,
    variant: ThumbnailVariant,
) -> Result<ThumbnailOutput> {
    let key = compute_thumbnail_etag(&source_file_path, variant)?;
    let cached_path = get_thumbs_dir().join(format!("{}.webp", key));
    let cached_clone = cached_path.clone();
    if let Ok(Ok(cached)) = tokio::task::spawn_blocking(move || std::fs::read(&cached_clone)).await {
        return Ok(ThumbnailOutput {
            bytes: cached,
            content_type: "image/webp",
            etag: key,
        });
    }

    let (waiter, tx_opt) = {
        let mut map = inflight_map().lock().await;
        if let Some(existing_rx) = map.get(&key) {
            (Some(existing_rx.clone()), None)
        } else {
            let (tx, rx) = watch::channel(false);
            map.insert(key.clone(), rx);
            (None, Some(tx))
        }
    };

    if let Some(mut rx) = waiter {
        while !*rx.borrow() {
            if rx.changed().await.is_err() {
                break;
            }
        }
        let cached_clone = cached_path.clone();
        if let Ok(Ok(cached)) =
            tokio::task::spawn_blocking(move || std::fs::read(&cached_clone)).await
        {
            return Ok(ThumbnailOutput {
                bytes: cached,
                content_type: "image/webp",
                etag: key,
            });
        }
        // Fallback if leader failed without writing cache.
        let _permit = decode_semaphore().acquire().await?;
        return tokio::task::spawn_blocking(move || {
            get_or_create_thumbnail_with_etag(&source_file_path, variant)
        })
        .await?;
    }

    let _guard = tx_opt.map(|tx| InflightGuard {
        key: key.clone(),
        tx,
    });

    let _permit = decode_semaphore().acquire().await?;
    tokio::task::spawn_blocking(move || get_or_create_thumbnail_with_etag(&source_file_path, variant))
        .await?
}

/// Generates (if needed) and persists up to 3 grid WebP covers in redb so
/// offloaded NAS-only albums retain offline cover thumbnails.
pub fn warm_album_offline_covers(album_id: &str, local_dir: &Path, preview_filenames: &[String]) {
    for (idx, filename) in preview_filenames.iter().take(3).enumerate() {
        let path = local_dir.join(filename);
        if !path.is_file() {
            continue;
        }
        if let Ok(out) = get_or_create_thumbnail_with_etag(&path, ThumbnailVariant::Grid) {
            if out.content_type == "image/webp" && !out.bytes.is_empty() {
                cache_db::put_album_cover(album_id, idx, &out.bytes);
            }
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbaImage;

    #[test]
    fn resizes_rgba8_via_single_simd_pass() {
        let rgba = RgbaImage::from_fn(800, 400, |x, y| {
            image::Rgba([(x % 255) as u8, (y % 255) as u8, 128, 255])
        });
        let resized = resize_image_inside(DynamicImage::ImageRgba8(rgba), 400, 400).unwrap();
        assert_eq!(resized.dimensions(), (400, 200));
        assert!(matches!(resized, DynamicImage::ImageRgb8(_)));
    }

    #[test]
    fn computes_stable_thumbnail_etag() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), b"hello-image").unwrap();
        let e1 = compute_thumbnail_etag(tmp.path(), ThumbnailVariant::Grid).unwrap();
        let e2 = compute_thumbnail_etag(tmp.path(), ThumbnailVariant::Grid).unwrap();
        let e3 = compute_thumbnail_etag(tmp.path(), ThumbnailVariant::Preview).unwrap();
        assert_eq!(e1.len(), 32);
        assert_eq!(e1, e2);
        assert_ne!(e1, e3);
    }
}
