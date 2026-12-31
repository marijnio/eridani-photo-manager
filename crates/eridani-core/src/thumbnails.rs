use crate::cache_db;
use crate::config::{
    get_thumbs_dir, load_config, resolve_album_path, resolve_safe_album_file, validate_album_id,
};
use crate::dng_preview::{
    extract_embedded_jpeg_for_width, extract_embedded_jpeg_from_raw, DEFAULT_MAX_BYTES_TO_SCAN,
};
use crate::editors::{check_editor_cli, render_with_editor_cli_sized, resolve_edit_source};
use crate::events::{emit_library_changed, global_event_hub, JobLogEntry, ServerEvent};
use crate::exif::{read_exif_orientation, read_exif_orientation_from_bytes};
use crate::models::{
    AppConfig, AutoWarmEditsMode, CloudMode, EditorConfig, EditorKind, OfflinePhotoMeta, PhotoUnit,
    RenderAlbumPreviewsResult,
};
use crate::scanner::get_album_detail;
use anyhow::{bail, Context, Result};
use fast_image_resize::images::Image;
use fast_image_resize::{FilterType, IntoImageView, ResizeOptions, Resizer};
use image::{DynamicImage, GenericImageView, RgbImage};
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{watch, Mutex, Semaphore};
use tokio::task::JoinSet;
use uuid::Uuid;

pub const EDITED_PREVIEW_MAX_EDGE: u32 = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderPriority {
    Interactive,
    Background,
}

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
        "dng"
            | "arw"
            | "cr2"
            | "cr3"
            | "nef"
            | "nrw"
            | "raf"
            | "orf"
            | "rw2"
            | "pef"
            | "srw"
            | "3fr"
            | "x3f"
    )
}

pub fn is_video_extension(ext_lower: &str) -> bool {
    matches!(ext_lower, "mov" | "mp4" | "m4v" | "avi" | "mkv" | "webm")
}

fn extract_video_frame_jpeg(video_path: &Path) -> Option<Vec<u8>> {
    for seek in ["0.5", "0"] {
        let out = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-ss",
                seek,
                "-i",
                &video_path.to_string_lossy(),
                "-frames:v",
                "1",
                "-f",
                "image2pipe",
                "-vcodec",
                "mjpeg",
                "-",
            ])
            .output()
            .ok()?;
        if out.status.success() && !out.stdout.is_empty() {
            return Some(out.stdout);
        }
    }
    None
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

enum DecodedSource {
    Image(Arc<DynamicImage>),
    PlaceholderSvg(String),
}

fn encode_rgb_webp_fast(rgb: &RgbImage, quality: f32) -> Vec<u8> {
    let encoder = webp::Encoder::from_rgb(rgb.as_raw(), rgb.width(), rgb.height());
    if let Ok(mut cfg) = webp::WebPConfig::new() {
        cfg.quality = quality;
        cfg.method = 1;
        cfg.thread_level = 0;
        if let Ok(mem) = encoder.encode_advanced(&cfg) {
            return mem.to_vec();
        }
    }
    encoder.encode(quality).to_vec()
}

fn decode_source_image(
    source_file_path: &Path,
    min_preferred_width: u32,
) -> Result<DecodedSource> {
    let ext_lower = source_file_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let (decoded, orientation) = if is_video_extension(&ext_lower) {
        let Some(frame) = extract_video_frame_jpeg(source_file_path) else {
            let name = source_file_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("VIDEO");
            return Ok(DecodedSource::PlaceholderSvg(make_video_placeholder_svg(
                name,
                &ext_lower.to_ascii_uppercase(),
            )));
        };
        let img = image::load_from_memory(&frame)?;
        (img, 1)
    } else if is_raw_extension(&ext_lower) {
        let Some(embedded) = extract_embedded_jpeg_for_width(
            source_file_path,
            min_preferred_width,
            DEFAULT_MAX_BYTES_TO_SCAN,
        ) else {
            let name = source_file_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("RAW");
            return Ok(DecodedSource::PlaceholderSvg(make_raw_placeholder_svg(
                name,
                &ext_lower.to_ascii_uppercase(),
            )));
        };
        let mut orient = read_exif_orientation_from_bytes(&embedded);
        if orient <= 1 {
            orient = read_exif_orientation(source_file_path);
        }
        let img = image::load_from_memory(&embedded)?;
        (img, orient)
    } else {
        let orient = read_exif_orientation(source_file_path);
        let img = image::open(source_file_path)?;
        (img, orient)
    };

    Ok(DecodedSource::Image(Arc::new(apply_exif_orientation(
        decoded,
        orientation,
    ))))
}

fn encode_dynamic_variant(oriented: &DynamicImage, variant: ThumbnailVariant) -> Result<Vec<u8>> {
    let target_w = variant.target_width();
    let (_, h) = oriented.dimensions();
    let resized = resize_image_inside(oriented.clone(), target_w, h.max(target_w) * 4)?;
    let rgb = resized.to_rgb8();
    Ok(encode_rgb_webp_fast(&rgb, variant.webp_quality()))
}

fn touch_cache_file_if_stale(path: &Path) {
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    let Ok(modified) = meta.modified() else {
        return;
    };
    let stale = SystemTime::now()
        .duration_since(modified)
        .map(|d| d > Duration::from_secs(3600))
        .unwrap_or(false);
    if stale {
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
            let _ = file.set_modified(SystemTime::now());
        }
    }
}

pub fn prune_thumbs_dir_to_budget(thumbs_dir: &Path, max_bytes: u64) -> Result<usize> {
    if !thumbs_dir.is_dir() || max_bytes == 0 {
        return Ok(0);
    }
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total_bytes = 0u64;
    for entry in std::fs::read_dir(thumbs_dir)?.flatten() {
        let path = entry.path();
        let is_webp = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|e| e.eq_ignore_ascii_case("webp"))
            .unwrap_or(false);
        if !is_webp {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let size = meta.len();
        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
        total_bytes = total_bytes.saturating_add(size);
        files.push((path, size, mtime));
    }

    if total_bytes <= max_bytes {
        return Ok(0);
    }

    let target_bytes = (max_bytes.saturating_mul(85)) / 100;
    files.sort_by_key(|(_, _, mtime)| *mtime);

    let mut removed = 0usize;
    for (path, size, _) in files {
        if total_bytes <= target_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total_bytes = total_bytes.saturating_sub(size);
            removed += 1;
        }
    }
    Ok(removed)
}

pub fn clear_thumbs_dir(thumbs_dir: &Path) -> Result<(usize, u64)> {
    if !thumbs_dir.is_dir() {
        return Ok((0, 0));
    }
    let mut cleared_files = 0usize;
    let mut freed_bytes = 0u64;
    for entry in std::fs::read_dir(thumbs_dir)?.flatten() {
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if ext != "webp" && ext != "tmp" {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let size = meta.len();
        if std::fs::remove_file(&path).is_ok() {
            cleared_files += 1;
            freed_bytes = freed_bytes.saturating_add(size);
        }
    }
    Ok((cleared_files, freed_bytes))
}

pub fn clear_thumbs_cache() -> Result<(usize, u64)> {
    clear_thumbs_dir(&get_thumbs_dir())
}

fn last_prune_instant() -> &'static std::sync::Mutex<Option<Instant>> {
    static LAST: OnceLock<std::sync::Mutex<Option<Instant>>> = OnceLock::new();
    LAST.get_or_init(|| std::sync::Mutex::new(None))
}

pub fn prune_thumbs_cache_if_needed(max_mb: u32) {
    let should_run = {
        let Ok(mut guard) = last_prune_instant().try_lock() else {
            return;
        };
        let now = Instant::now();
        let due = guard
            .map(|prev| now.duration_since(prev) >= Duration::from_secs(300))
            .unwrap_or(true);
        if due {
            *guard = Some(now);
            true
        } else {
            false
        }
    };
    if !should_run {
        return;
    }
    let max_bytes = (max_mb.max(128) as u64).saturating_mul(1024 * 1024);
    let _ = prune_thumbs_dir_to_budget(&get_thumbs_dir(), max_bytes);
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
        touch_cache_file_if_stale(&cached_path);
        return Ok(ThumbnailOutput {
            bytes: cached,
            content_type: "image/webp",
            etag: key,
        });
    }

    std::fs::create_dir_all(&thumbs_dir)?;
    let oriented = match decode_source_image(source_file_path, variant.target_width())? {
        DecodedSource::PlaceholderSvg(svg) => {
            return Ok(ThumbnailOutput {
                bytes: svg.into_bytes(),
                content_type: "image/svg+xml",
                etag: key,
            });
        }
        DecodedSource::Image(img) => img,
    };

    let rendered = encode_dynamic_variant(&oriented, variant)?;
    write_webp_atomic(&thumbs_dir, &key, &rendered);

    Ok(ThumbnailOutput {
        bytes: rendered,
        content_type: "image/webp",
        etag: key,
    })
}

pub fn compute_full_image_etag(source_file_path: &Path) -> Result<String> {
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
            "{}|{}|{}|full",
            source_file_path.to_string_lossy(),
            meta.len(),
            mtime_ms
        )
        .as_bytes(),
    );
    Ok(hex::encode(hasher.finalize())[..32].to_string())
}

pub fn get_full_resolution_image(source_file_path: &Path) -> Result<ThumbnailOutput> {
    let etag = compute_full_image_etag(source_file_path)?;
    let ext_lower = source_file_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if is_video_extension(&ext_lower) {
        return get_or_create_thumbnail_with_etag(source_file_path, ThumbnailVariant::Preview);
    }

    if is_raw_extension(&ext_lower) {
        let Some(embedded) =
            extract_embedded_jpeg_from_raw(source_file_path, DEFAULT_MAX_BYTES_TO_SCAN)
        else {
            return get_or_create_thumbnail_with_etag(source_file_path, ThumbnailVariant::Preview);
        };
        let emb_orient = read_exif_orientation_from_bytes(&embedded);
        let outer_orient = read_exif_orientation(source_file_path);
        if emb_orient <= 1 && outer_orient > 1 {
            let img = image::load_from_memory(&embedded)?;
            let oriented = apply_exif_orientation(img, outer_orient).to_rgb8();
            let mut buf = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 92).encode(
                oriented.as_raw(),
                oriented.width(),
                oriented.height(),
                image::ExtendedColorType::Rgb8,
            )?;
            return Ok(ThumbnailOutput {
                bytes: buf,
                content_type: "image/jpeg",
                etag,
            });
        }
        return Ok(ThumbnailOutput {
            bytes: embedded,
            content_type: "image/jpeg",
            etag,
        });
    }

    if matches!(ext_lower.as_str(), "jpg" | "jpeg") {
        let bytes = std::fs::read(source_file_path)?;
        return Ok(ThumbnailOutput {
            bytes,
            content_type: "image/jpeg",
            etag,
        });
    }
    if ext_lower == "png" {
        let bytes = std::fs::read(source_file_path)?;
        return Ok(ThumbnailOutput {
            bytes,
            content_type: "image/png",
            etag,
        });
    }
    if ext_lower == "webp" {
        let bytes = std::fs::read(source_file_path)?;
        return Ok(ThumbnailOutput {
            bytes,
            content_type: "image/webp",
            etag,
        });
    }

    let orient = read_exif_orientation(source_file_path);
    let img = image::open(source_file_path)?;
    let oriented = apply_exif_orientation(img, orient).to_rgb8();
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 92).encode(
        oriented.as_raw(),
        oriented.width(),
        oriented.height(),
        image::ExtendedColorType::Rgb8,
    )?;
    Ok(ThumbnailOutput {
        bytes: buf,
        content_type: "image/jpeg",
        etag,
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

fn background_decode_semaphore() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| {
        let total = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 8))
            .unwrap_or(4);
        let bg = (total / 2).clamp(1, 2);
        Arc::new(Semaphore::new(bg))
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

/// Generates Grid from a decoded image and optionally piggybacks Preview encoding
/// from the same in-memory `Arc<DynamicImage>` with zero second disk read or JPEG decode.
fn spawn_piggyback_preview_encode(
    preview_key: String,
    oriented: Arc<DynamicImage>,
    thumbs_dir: PathBuf,
    max_mb: u32,
) {
    tokio::spawn(async move {
        let preview_path = thumbs_dir.join(format!("{}.webp", preview_key));
        if preview_path.is_file() {
            return;
        }
        let tx_opt = {
            let mut map = inflight_map().lock().await;
            if map.contains_key(&preview_key) {
                None
            } else {
                let (tx, rx) = watch::channel(false);
                map.insert(preview_key.clone(), rx);
                Some(tx)
            }
        };
        let Some(tx) = tx_opt else {
            return;
        };
        let _guard = InflightGuard {
            key: preview_key.clone(),
            tx,
        };
        if preview_path.is_file() {
            return;
        }
        let Ok(_bg_permit) = background_decode_semaphore().acquire().await else {
            return;
        };
        let Ok(_permit) = decode_semaphore().acquire().await else {
            return;
        };
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(bytes) = encode_dynamic_variant(&oriented, ThumbnailVariant::Preview) {
                write_webp_atomic(&thumbs_dir, &preview_key, &bytes);
                prune_thumbs_cache_if_needed(max_mb);
            }
        })
        .await;
    });
}

/// Bounded-concurrency + singleflight thumbnail generator.
/// Concurrent requests for the exact same file+mtime+variant share a single decode.
pub async fn get_or_create_thumbnail_dedup(
    source_file_path: PathBuf,
    variant: ThumbnailVariant,
) -> Result<ThumbnailOutput> {
    let warm_preview_on_grid = load_config().auto_warm_previews;
    get_or_create_thumbnail_dedup_with_priority(
        source_file_path,
        variant,
        RenderPriority::Interactive,
        warm_preview_on_grid,
    )
    .await
}

pub async fn get_or_create_thumbnail_dedup_with_priority(
    source_file_path: PathBuf,
    variant: ThumbnailVariant,
    priority: RenderPriority,
    warm_preview_on_grid: bool,
) -> Result<ThumbnailOutput> {
    let key = compute_thumbnail_etag(&source_file_path, variant)?;
    let thumbs_dir = get_thumbs_dir();
    let cached_path = thumbs_dir.join(format!("{}.webp", key));
    let cached_clone = cached_path.clone();
    if let Ok(Ok(cached)) = tokio::task::spawn_blocking(move || {
        let bytes = std::fs::read(&cached_clone)?;
        touch_cache_file_if_stale(&cached_clone);
        Ok::<Vec<u8>, std::io::Error>(bytes)
    })
    .await
    {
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
        let _bg_permit = if priority == RenderPriority::Background {
            Some(background_decode_semaphore().acquire().await?)
        } else {
            None
        };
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

    let _bg_permit = if priority == RenderPriority::Background {
        Some(background_decode_semaphore().acquire().await?)
    } else {
        None
    };
    let _permit = decode_semaphore().acquire().await?;

    let src_for_blocking = source_file_path.clone();
    let thumbs_for_blocking = thumbs_dir.clone();
    let key_for_blocking = key.clone();
    let max_mb = load_config().preview_cache_max_mb;
    let should_piggyback = variant == ThumbnailVariant::Grid && warm_preview_on_grid;
    let preview_key_opt = if should_piggyback {
        compute_thumbnail_etag(&source_file_path, ThumbnailVariant::Preview).ok()
    } else {
        None
    };

    let (out, piggyback_img) = tokio::task::spawn_blocking(move || -> Result<(ThumbnailOutput, Option<Arc<DynamicImage>>)> {
        if let Ok(cached) = std::fs::read(&thumbs_for_blocking.join(format!("{}.webp", key_for_blocking))) {
            return Ok((
                ThumbnailOutput {
                    bytes: cached,
                    content_type: "image/webp",
                    etag: key_for_blocking,
                },
                None,
            ));
        }
        std::fs::create_dir_all(&thumbs_for_blocking)?;
        let min_w = if should_piggyback {
            ThumbnailVariant::Preview.target_width()
        } else {
            variant.target_width()
        };
        let decoded = decode_source_image(&src_for_blocking, min_w)?;
        match decoded {
            DecodedSource::PlaceholderSvg(svg) => Ok((
                ThumbnailOutput {
                    bytes: svg.into_bytes(),
                    content_type: "image/svg+xml",
                    etag: key_for_blocking,
                },
                None,
            )),
            DecodedSource::Image(img) => {
                let rendered = encode_dynamic_variant(&img, variant)?;
                write_webp_atomic(&thumbs_for_blocking, &key_for_blocking, &rendered);
                prune_thumbs_cache_if_needed(max_mb);
                let piggyback = should_piggyback.then_some(img);
                Ok((
                    ThumbnailOutput {
                        bytes: rendered,
                        content_type: "image/webp",
                        etag: key_for_blocking,
                    },
                    piggyback,
                ))
            }
        }
    })
    .await??;

    // Release Grid permit & inflight guard before spawning background Preview encode.
    drop(_permit);
    drop(_bg_permit);
    drop(_guard);

    if let (Some(pk), Some(img)) = (preview_key_opt, piggyback_img) {
        if !thumbs_dir.join(format!("{}.webp", pk)).is_file() {
            spawn_piggyback_preview_encode(pk, img, thumbs_dir, max_mb);
        }
    }

    Ok(out)
}

fn write_webp_atomic(thumbs_dir: &Path, key: &str, bytes: &[u8]) {
    let cached_path = thumbs_dir.join(format!("{}.webp", key));
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = thumbs_dir.join(format!("{}.{}.{}.tmp", key, std::process::id(), stamp));
    if std::fs::write(&tmp_path, bytes).is_ok()
        && std::fs::rename(&tmp_path, &cached_path).is_err()
    {
        let _ = std::fs::remove_file(&tmp_path);
    }
}

fn file_sig_components(path: &Path) -> Result<(u64, u64)> {
    let meta = std::fs::metadata(path)?;
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Ok((meta.len(), mtime_ms))
}

fn sha256_prefix_32(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())[..32].to_string()
}

pub fn compute_edited_pair_key(
    editor_kind: EditorKind,
    source_file_path: &Path,
    sidecar_file_path: &Path,
) -> Result<String> {
    let (src_len, src_mtime_ms) = file_sig_components(source_file_path)?;
    let (sc_len, sc_mtime_ms) = file_sig_components(sidecar_file_path)?;
    Ok(sha256_prefix_32(&format!(
        "editor-edit-v2|{:?}|{}|{}|{}|{}|{}",
        editor_kind,
        source_file_path.to_string_lossy(),
        src_len,
        src_mtime_ms,
        sc_len,
        sc_mtime_ms
    )))
}

pub fn compute_edited_thumbnail_etag(
    editor_kind: EditorKind,
    source_file_path: &Path,
    sidecar_file_path: &Path,
    variant: ThumbnailVariant,
) -> Result<String> {
    let pair_key = compute_edited_pair_key(editor_kind, source_file_path, sidecar_file_path)?;
    Ok(sha256_prefix_32(&format!("{}|{}", pair_key, variant.as_str())))
}

pub fn is_edited_thumbnail_cached(
    editor_kind: EditorKind,
    source_file_path: &Path,
    sidecar_file_path: &Path,
    variant: ThumbnailVariant,
) -> bool {
    let Ok(etag) = compute_edited_thumbnail_etag(
        editor_kind,
        source_file_path,
        sidecar_file_path,
        variant,
    ) else {
        return false;
    };
    get_thumbs_dir().join(format!("{}.webp", etag)).is_file()
}

fn encode_webp_variant(oriented: &DynamicImage, variant: ThumbnailVariant) -> Result<Vec<u8>> {
    encode_dynamic_variant(oriented, variant)
}

pub fn encode_and_cache_edited_variants_in_dir(
    thumbs_dir: &Path,
    jpeg_bytes: &[u8],
    preview_etag: &str,
    grid_etag: &str,
    requested: ThumbnailVariant,
) -> Result<ThumbnailOutput> {
    std::fs::create_dir_all(thumbs_dir)?;

    let orientation = read_exif_orientation_from_bytes(jpeg_bytes);
    let img = image::load_from_memory(jpeg_bytes)?;
    let oriented = apply_exif_orientation(img, orientation);

    let preview_bytes = encode_webp_variant(&oriented, ThumbnailVariant::Preview)?;
    let grid_bytes = encode_webp_variant(&oriented, ThumbnailVariant::Grid)?;

    write_webp_atomic(thumbs_dir, preview_etag, &preview_bytes);
    write_webp_atomic(thumbs_dir, grid_etag, &grid_bytes);

    let (bytes, etag) = match requested {
        ThumbnailVariant::Preview => (preview_bytes, preview_etag.to_string()),
        ThumbnailVariant::Grid => (grid_bytes, grid_etag.to_string()),
    };

    Ok(ThumbnailOutput {
        bytes,
        content_type: "image/webp",
        etag,
    })
}

pub fn encode_and_cache_edited_variants(
    jpeg_bytes: &[u8],
    preview_etag: &str,
    grid_etag: &str,
    requested: ThumbnailVariant,
) -> Result<ThumbnailOutput> {
    let thumbs_dir = get_thumbs_dir();
    encode_and_cache_edited_variants_in_dir(
        &thumbs_dir,
        jpeg_bytes,
        preview_etag,
        grid_etag,
        requested,
    )
}

fn editor_preview_semaphore() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| Arc::new(Semaphore::new(2)))
}

fn background_editor_semaphore() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| Arc::new(Semaphore::new(1)))
}

static WARM_GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn cancel_background_warming() {
    WARM_GENERATION.fetch_add(1, Ordering::SeqCst);
}

fn edited_inflight_map() -> &'static Mutex<HashMap<String, watch::Receiver<bool>>> {
    static MAP: OnceLock<Mutex<HashMap<String, watch::Receiver<bool>>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

struct EditedInflightGuard {
    key: String,
    tx: watch::Sender<bool>,
}

impl Drop for EditedInflightGuard {
    fn drop(&mut self) {
        let _ = self.tx.send(true);
        let key = self.key.clone();
        if let Ok(mut map) = edited_inflight_map().try_lock() {
            map.remove(&key);
        } else {
            tokio::spawn(async move {
                let mut map = edited_inflight_map().lock().await;
                map.remove(&key);
            });
        }
    }
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

struct JobRegistrationGuard {
    job_id: String,
}

impl Drop for JobRegistrationGuard {
    fn drop(&mut self) {
        global_event_hub().unregister_job(&self.job_id);
    }
}

/// Bounded-concurrency + singleflight edited preview generator.
/// Keyed by `(editor_kind, source, sidecar)` so concurrent Grid + Preview requests
/// share a single editor CLI invocation and write both WebP variants.
pub async fn get_or_create_edited_thumbnail_dedup(
    editor: EditorConfig,
    source_file_path: PathBuf,
    sidecar_file_path: PathBuf,
    variant: ThumbnailVariant,
) -> Result<ThumbnailOutput> {
    get_or_create_edited_thumbnail_dedup_with_priority(
        editor,
        source_file_path,
        sidecar_file_path,
        variant,
        RenderPriority::Interactive,
    )
    .await
}

pub async fn get_or_create_edited_thumbnail_dedup_with_priority(
    editor: EditorConfig,
    source_file_path: PathBuf,
    sidecar_file_path: PathBuf,
    variant: ThumbnailVariant,
    priority: RenderPriority,
) -> Result<ThumbnailOutput> {
    let pair_key = compute_edited_pair_key(editor.kind, &source_file_path, &sidecar_file_path)?;
    let preview_etag = sha256_prefix_32(&format!("{}|{}", pair_key, ThumbnailVariant::Preview.as_str()));
    let grid_etag = sha256_prefix_32(&format!("{}|{}", pair_key, ThumbnailVariant::Grid.as_str()));
    let requested_etag = match variant {
        ThumbnailVariant::Preview => preview_etag.clone(),
        ThumbnailVariant::Grid => grid_etag.clone(),
    };

    let thumbs_dir = get_thumbs_dir();
    let cached_path = thumbs_dir.join(format!("{}.webp", requested_etag));
    let cached_clone = cached_path.clone();
    if let Ok(Ok(cached)) = tokio::task::spawn_blocking(move || {
        let bytes = std::fs::read(&cached_clone)?;
        touch_cache_file_if_stale(&cached_clone);
        Ok::<Vec<u8>, std::io::Error>(bytes)
    })
    .await
    {
        return Ok(ThumbnailOutput {
            bytes: cached,
            content_type: "image/webp",
            etag: requested_etag,
        });
    }

    let (waiter, tx_opt) = {
        let mut map = edited_inflight_map().lock().await;
        if let Some(existing_rx) = map.get(&pair_key) {
            (Some(existing_rx.clone()), None)
        } else {
            let (tx, rx) = watch::channel(false);
            map.insert(pair_key.clone(), rx);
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
                etag: requested_etag,
            });
        }
    }

    let _guard = tx_opt.map(|tx| EditedInflightGuard {
        key: pair_key.clone(),
        tx,
    });

    let _bg_permit = if priority == RenderPriority::Background {
        Some(background_editor_semaphore().acquire().await?)
    } else {
        None
    };
    let _permit = editor_preview_semaphore().acquire().await?;

    let cached_clone = cached_path.clone();
    if let Ok(Ok(cached)) = tokio::task::spawn_blocking(move || std::fs::read(&cached_clone)).await {
        return Ok(ThumbnailOutput {
            bytes: cached,
            content_type: "image/webp",
            etag: requested_etag,
        });
    }

    std::fs::create_dir_all(&thumbs_dir)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_jpg = thumbs_dir.join(format!(
        "ed-preview-{}-{}-{}.jpg",
        pair_key,
        std::process::id(),
        stamp
    ));
    let tmp_guard = TempFileGuard(tmp_jpg);

    render_with_editor_cli_sized(
        &editor,
        &source_file_path,
        Some(&sidecar_file_path),
        &tmp_guard.0,
        90,
        Some(EDITED_PREVIEW_MAX_EDGE),
    )
    .await?;

    let max_mb = load_config().preview_cache_max_mb;
    let tmp_read_path = tmp_guard.0.clone();
    let out = tokio::task::spawn_blocking(move || -> Result<ThumbnailOutput> {
        let jpeg_bytes = std::fs::read(&tmp_read_path)?;
        let out = encode_and_cache_edited_variants(&jpeg_bytes, &preview_etag, &grid_etag, variant)?;
        prune_thumbs_cache_if_needed(max_mb);
        Ok(out)
    })
    .await??;

    Ok(out)
}

/// Schedules cancellable low-priority background warming for an open or freshly ingested album.
/// Phase 1 warms missing 1800px Preview WebPs.
/// Phase 2 (when `auto_warm_edited_previews == OpenAlbumAndSave` and CLI is available) renders
/// uncached edited previews one by one and emits `ServerEvent::EditedPreviewReady`.
pub fn schedule_album_preview_warm(
    config: &AppConfig,
    album_id: &str,
    album_dir: PathBuf,
    photos: &[PhotoUnit],
) {
    let warm_previews = config.auto_warm_previews;
    let warm_edits = config.auto_warm_edited_previews == AutoWarmEditsMode::OpenAlbumAndSave;
    if !warm_previews && !warm_edits {
        return;
    }

    let my_gen = WARM_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let thumbs_dir = get_thumbs_dir();

    let preview_targets: Vec<PathBuf> = if warm_previews {
        photos
            .iter()
            .filter_map(|p| {
                if p.location == crate::models::PhotoLocation::Cloud {
                    return None;
                }
                let src = p
                    .jpeg_file
                    .as_ref()
                    .or(p.other_image_file.as_ref())
                    .or(p.raw_file.as_ref())?;
                let abs = resolve_safe_album_file(&album_dir, &src.name).ok()?;
                abs.is_file().then_some(abs)
            })
            .collect()
    } else {
        Vec::new()
    };

    let cli = if warm_edits {
        Some(check_editor_cli(&config.editor))
    } else {
        None
    };
    let can_warm_edits = cli
        .map(|c| c.supports_headless_render && c.available)
        .unwrap_or(false);

    let edit_targets: Vec<(String, PathBuf, PathBuf)> = if can_warm_edits {
        photos
            .iter()
            .filter_map(|p| {
                if p.location == crate::models::PhotoLocation::Cloud || p.edited_preview_cached {
                    return None;
                }
                let sc = p.edit_sidecar_file.as_ref()?;
                let src = resolve_edit_source(p)?;
                let src_abs = resolve_safe_album_file(&album_dir, &src.name).ok()?;
                let sc_abs = resolve_safe_album_file(&album_dir, &sc.name).ok()?;
                (src_abs.is_file() && sc_abs.is_file()).then_some((p.id.clone(), src_abs, sc_abs))
            })
            .collect()
    } else {
        Vec::new()
    };

    if preview_targets.is_empty() && edit_targets.is_empty() {
        return;
    }

    let editor = config.editor.clone();
    let album_id_owned = album_id.to_string();

    tokio::spawn(async move {
        // Phase 1: warm missing 1800px Preview WebPs at Background priority.
        for src_path in preview_targets {
            if WARM_GENERATION.load(Ordering::SeqCst) != my_gen {
                return;
            }
            let already_cached = compute_thumbnail_etag(&src_path, ThumbnailVariant::Preview)
                .map(|k| thumbs_dir.join(format!("{}.webp", k)).is_file())
                .unwrap_or(false);
            if already_cached {
                continue;
            }
            let _ = get_or_create_thumbnail_dedup_with_priority(
                src_path,
                ThumbnailVariant::Preview,
                RenderPriority::Background,
                false,
            )
            .await;
        }

        // Phase 2: warm uncached edited previews sequentially at Background priority.
        for (photo_id, src_path, sc_path) in edit_targets {
            if WARM_GENERATION.load(Ordering::SeqCst) != my_gen {
                return;
            }
            if is_edited_thumbnail_cached(
                editor.kind,
                &src_path,
                &sc_path,
                ThumbnailVariant::Preview,
            ) {
                continue;
            }
            if get_or_create_edited_thumbnail_dedup_with_priority(
                editor.clone(),
                src_path,
                sc_path,
                ThumbnailVariant::Preview,
                RenderPriority::Background,
            )
            .await
            .is_ok()
            {
                global_event_hub().publish(ServerEvent::EditedPreviewReady {
                    album_id: album_id_owned.clone(),
                    photo_id,
                });
            }
        }
    });
}

/// Schedules a single-photo Background edited preview render (triggered when a sidecar is saved).
/// Does not cancel the active album warmer.
pub fn schedule_sidecar_edit_warm(
    config: AppConfig,
    album_id: String,
    photo_id: String,
    source_path: PathBuf,
    sidecar_path: PathBuf,
) {
    tokio::spawn(async move {
        if get_or_create_edited_thumbnail_dedup_with_priority(
            config.editor,
            source_path,
            sidecar_path,
            ThumbnailVariant::Preview,
            RenderPriority::Background,
        )
        .await
        .is_ok()
        {
            global_event_hub().publish(ServerEvent::EditedPreviewReady {
                album_id,
                photo_id,
            });
        }
    });
}

/// Batch-renders all uncached edited previews in an album using up to 2
/// concurrent CLI workers, streaming progress/cancellation via the global SSE hub.
pub async fn render_album_edited_previews(
    config: &AppConfig,
    album_id: &str,
) -> Result<RenderAlbumPreviewsResult> {
    let parsed = validate_album_id(album_id)?;
    let cli = check_editor_cli(&config.editor);
    if !cli.supports_headless_render {
        bail!(
            "Configured editor \"{}\" does not support headless preview rendering",
            config.editor.name
        );
    }
    if !cli.available {
        bail!(
            "{} CLI is not available at {}",
            config.editor.name,
            cli.binary_path
        );
    }

    let Some(detail) = get_album_detail(config, &parsed.normalized_id).await? else {
        bail!("Album not found: {}", parsed.normalized_id);
    };

    let album_dir = if detail.summary.has_local {
        resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?
    } else if config.cloud_mode == CloudMode::Local && !config.cloud_local_path.trim().is_empty() {
        resolve_album_path(Path::new(&config.cloud_local_path), &parsed.normalized_id)?
    } else {
        bail!("Album is not accessible locally: {}", parsed.normalized_id);
    };

    let mut skipped_count = 0usize;
    let mut tasks: Vec<(String, PathBuf, PathBuf)> = Vec::new();

    for photo in &detail.photos {
        let (Some(ref sc_meta), Some(src_meta)) =
            (&photo.edit_sidecar_file, resolve_edit_source(photo))
        else {
            continue;
        };
        let Ok(src_path) = resolve_safe_album_file(&album_dir, &src_meta.name) else {
            continue;
        };
        let Ok(sc_path) = resolve_safe_album_file(&album_dir, &sc_meta.name) else {
            continue;
        };
        if !src_path.is_file() || !sc_path.is_file() {
            continue;
        }
        let both_cached = is_edited_thumbnail_cached(
            config.editor.kind,
            &src_path,
            &sc_path,
            ThumbnailVariant::Preview,
        ) && is_edited_thumbnail_cached(
            config.editor.kind,
            &src_path,
            &sc_path,
            ThumbnailVariant::Grid,
        );
        if both_cached {
            skipped_count += 1;
        } else {
            tasks.push((photo.display_name.clone(), src_path, sc_path));
        }
    }

    let total = tasks.len();
    if total == 0 {
        return Ok(RenderAlbumPreviewsResult {
            album_id: parsed.normalized_id,
            rendered_count: 0,
            skipped_count,
            failed_count: 0,
            cancelled: false,
            warnings: Vec::new(),
        });
    }

    let job_id = format!("render-previews-{}", Uuid::new_v4());
    let hub = global_event_hub();
    let cancel_flag = hub.register_job(&job_id);
    let _reg_guard = JobRegistrationGuard {
        job_id: job_id.clone(),
    };
    let job_started = Instant::now();
    let norm_id = parsed.normalized_id.clone();

    hub.publish(ServerEvent::JobProgress {
        job_id: job_id.clone(),
        kind: "render_previews".to_string(),
        album_id: Some(norm_id.clone()),
        status: "running".to_string(),
        phase: Some("rendering".to_string()),
        indeterminate: false,
        percent: 0,
        current_file: None,
        completed: 0,
        total,
        bytes_transferred: None,
        bytes_total: None,
        speed_bps: None,
        eta_seconds: None,
        elapsed_seconds: Some(0),
        current_file_bytes: None,
        current_file_total: None,
        current_file_percent: None,
        message: format!("Rendering {} edited preview(s) via {}...", total, config.editor.name),
        log_entry: Some(JobLogEntry::now(
            "info",
            None,
            format!("Queued {} edited preview(s) in {}", total, norm_id),
            None,
            None,
            "info",
        )),
    });

    let sem = Arc::new(Semaphore::new(2));
    let done_counter = Arc::new(AtomicUsize::new(0));
    let cancelled_hit = Arc::new(AtomicBool::new(false));
    let mut join_set = JoinSet::new();

    for (display_name, src_path, sc_path) in tasks {
        let sem_c = Arc::clone(&sem);
        let cancel_c = Arc::clone(&cancel_flag);
        let cancelled_hit_c = Arc::clone(&cancelled_hit);
        let done_c = Arc::clone(&done_counter);
        let editor_c = config.editor.clone();
        let job_id_c = job_id.clone();
        let norm_c = norm_id.clone();

        join_set.spawn(async move {
            let _permit = sem_c.acquire().await.map_err(|e| (display_name.clone(), e.to_string()))?;
            if cancel_c.load(Ordering::SeqCst) {
                cancelled_hit_c.store(true, Ordering::SeqCst);
                return Ok::<Option<String>, (String, String)>(None);
            }

            let res = get_or_create_edited_thumbnail_dedup(
                editor_c,
                src_path,
                sc_path,
                ThumbnailVariant::Preview,
            )
            .await;

            let done = done_c.fetch_add(1, Ordering::SeqCst) + 1;
            let pct = ((done as f64 / total as f64) * 100.0).round() as u8;
            let elapsed = job_started.elapsed().as_secs_f64();
            let eta_seconds = if done > 0 && total > done && elapsed > 0.2 {
                let rate = done as f64 / elapsed;
                Some(((total - done) as f64 / rate).ceil() as u64)
            } else {
                None
            };

            match res {
                Ok(out) => {
                    let sz = out.bytes.len() as u64;
                    global_event_hub().publish(ServerEvent::JobProgress {
                        job_id: job_id_c,
                        kind: "render_previews".to_string(),
                        album_id: Some(norm_c),
                        status: "running".to_string(),
                        phase: Some("rendering".to_string()),
                        indeterminate: false,
                        percent: pct,
                        current_file: Some(display_name.clone()),
                        completed: done,
                        total,
                        bytes_transferred: None,
                        bytes_total: None,
                        speed_bps: None,
                        eta_seconds,
                        elapsed_seconds: Some(elapsed.floor() as u64),
                        current_file_bytes: Some(sz),
                        current_file_total: Some(sz),
                        current_file_percent: Some(100),
                        message: format!("Rendered {}/{} edited preview(s)", done, total),
                        log_entry: Some(JobLogEntry::now(
                            "render",
                            Some(display_name.clone()),
                            format!("Rendered edited preview for {}", display_name),
                            Some(sz),
                            None,
                            "done",
                        )),
                    });
                    Ok(Some(display_name))
                }
                Err(err) => {
                    let err_msg = err.to_string();
                    global_event_hub().publish(ServerEvent::JobProgress {
                        job_id: job_id_c,
                        kind: "render_previews".to_string(),
                        album_id: Some(norm_c),
                        status: "running".to_string(),
                        phase: Some("rendering".to_string()),
                        indeterminate: false,
                        percent: pct,
                        current_file: Some(display_name.clone()),
                        completed: done,
                        total,
                        bytes_transferred: None,
                        bytes_total: None,
                        speed_bps: None,
                        eta_seconds,
                        elapsed_seconds: Some(elapsed.floor() as u64),
                        current_file_bytes: None,
                        current_file_total: None,
                        current_file_percent: None,
                        message: format!("Failed {} ({}/{})", display_name, done, total),
                        log_entry: Some(JobLogEntry::now(
                            "error",
                            Some(display_name.clone()),
                            format!("Failed to render {}: {}", display_name, err_msg),
                            None,
                            None,
                            "error",
                        )),
                    });
                    Err((display_name, err_msg))
                }
            }
        });
    }

    let mut rendered_count = 0usize;
    let mut failed_count = 0usize;
    let mut warnings = Vec::new();

    while let Some(joined) = join_set.join_next().await {
        match joined {
            Ok(Ok(Some(_))) => rendered_count += 1,
            Ok(Ok(None)) => {}
            Ok(Err((name, err))) => {
                failed_count += 1;
                warnings.push(format!("Failed to render {}: {}", name, err));
            }
            Err(join_err) => {
                failed_count += 1;
                warnings.push(format!("Render task failed: {}", join_err));
            }
        }
    }

    let cancelled = cancelled_hit.load(Ordering::SeqCst) || cancel_flag.load(Ordering::SeqCst);
    let duration_ms = job_started.elapsed().as_millis() as u64;
    let status = if cancelled || (failed_count > 0 && rendered_count == 0) {
        "failed"
    } else {
        "completed"
    };
    let message = if cancelled {
        format!(
            "Cancelled after rendering {} of {} edited preview(s).",
            rendered_count, total
        )
    } else if failed_count > 0 {
        format!(
            "Rendered {} preview(s) ({} failed, {} cached).",
            rendered_count, failed_count, skipped_count
        )
    } else {
        format!(
            "Rendered {} edited preview(s) ({} already cached).",
            rendered_count, skipped_count
        )
    };

    hub.publish(ServerEvent::JobFinished {
        job_id,
        kind: "render_previews".to_string(),
        album_id: Some(norm_id.clone()),
        status: status.to_string(),
        message,
        transferred_count: Some(rendered_count),
        bytes_transferred: None,
        duration_ms: Some(duration_ms),
        average_speed_bps: None,
    });

    emit_library_changed("edited_previews_rendered", Some(norm_id.clone()));

    Ok(RenderAlbumPreviewsResult {
        album_id: norm_id,
        rendered_count,
        skipped_count,
        failed_count,
        cancelled,
        warnings,
    })
}

/// Generates (if needed) and persists up to 3 grid WebP covers in redb so
/// offloaded cloud-only albums retain offline cover thumbnails.
pub fn warm_album_offline_covers(album_id: &str, local_dir: &Path, preview_filenames: &[String]) {
    let entries: Vec<(String, Option<String>)> = preview_filenames
        .iter()
        .take(3)
        .map(|name| (name.clone(), None))
        .collect();
    warm_album_offline_covers_with_edits(EditorKind::Generic, album_id, local_dir, &entries);
}

/// Like `warm_album_offline_covers`, preferring an already-cached edited
/// grid WebP when `(source_name, Some(sidecar_name))` has one on disk. Never spawns CLI.
pub fn warm_album_offline_covers_with_edits(
    editor_kind: EditorKind,
    album_id: &str,
    local_dir: &Path,
    covers: &[(String, Option<String>)],
) {
    let thumbs_dir = get_thumbs_dir();
    for (idx, (filename, sc_name)) in covers.iter().take(3).enumerate() {
        let path = local_dir.join(filename);
        if !path.is_file() {
            continue;
        }
        if let Some(sc_name) = sc_name {
            let sc_path = local_dir.join(sc_name);
            if sc_path.is_file() {
                if let Ok(etag) = compute_edited_thumbnail_etag(
                    editor_kind,
                    &path,
                    &sc_path,
                    ThumbnailVariant::Grid,
                ) {
                    if let Ok(bytes) = std::fs::read(thumbs_dir.join(format!("{}.webp", etag))) {
                        if !bytes.is_empty() {
                            cache_db::put_album_cover(album_id, idx, &bytes);
                            continue;
                        }
                    }
                }
            }
        }
        if let Ok(out) = get_or_create_thumbnail_with_etag(&path, ThumbnailVariant::Grid) {
            if out.content_type == "image/webp" && !out.bytes.is_empty() {
                cache_db::put_album_cover(album_id, idx, &out.bytes);
            }
        }
    }
}

/// Generates and persists photo-level WebP proxies (grid + preview) and offline
/// EXIF/XMP metadata in redb so offloaded cloud-only albums remain browsable offline.
/// Returns the number of photos with cached proxies.
pub fn warm_album_offline_proxies(
    editor_kind: EditorKind,
    album_id: &str,
    local_dir: &Path,
    units: &[PhotoUnit],
) -> usize {
    type WarmProxyUnitResult = (Vec<(String, Vec<u8>)>, Option<(String, Vec<u8>)>);
    let thumbs_dir = get_thumbs_dir();
    let results: Vec<WarmProxyUnitResult> = units
        .par_iter()
        .filter_map(|unit| {
            let src_file = unit
                .jpeg_file
                .as_ref()
                .or(unit.other_image_file.as_ref())
                .or(unit.raw_file.as_ref())
                .or(unit.video_file.as_ref())?;
            let src_path = local_dir.join(&src_file.name);
            if !src_path.is_file() {
                return None;
            }
            let edit_sc_path = unit
                .edit_sidecar_file
                .as_ref()
                .map(|sc| local_dir.join(&sc.name))
                .filter(|p| p.is_file());
            let edit_src_path = resolve_edit_source(unit)
                .map(|f| local_dir.join(&f.name))
                .filter(|p| p.is_file());

            let mut proxy_entries = Vec::with_capacity(2);
            for variant in [ThumbnailVariant::Grid, ThumbnailVariant::Preview] {
                let mut bytes_opt: Option<Vec<u8>> = None;
                if let (Some(ref esrc), Some(ref esc)) = (&edit_src_path, &edit_sc_path) {
                    if let Ok(etag) =
                        compute_edited_thumbnail_etag(editor_kind, esrc, esc, variant)
                    {
                        if let Ok(bytes) = std::fs::read(thumbs_dir.join(format!("{}.webp", etag)))
                        {
                            if !bytes.is_empty() {
                                bytes_opt = Some(bytes);
                            }
                        }
                    }
                }
                if bytes_opt.is_none() {
                    if let Ok(out) = get_or_create_thumbnail_with_etag(&src_path, variant) {
                        if out.content_type == "image/webp" && !out.bytes.is_empty() {
                            bytes_opt = Some(out.bytes);
                        }
                    }
                }
                if let Some(bytes) = bytes_opt {
                    proxy_entries.push((
                        cache_db::photo_proxy_key(album_id, &unit.id, variant.as_str()),
                        bytes,
                    ));
                }
            }

            let meta_entry = if unit.xmp.is_some()
                || unit.exif.is_some()
                || unit.captured_at.is_some()
            {
                let meta = OfflinePhotoMeta {
                    xmp: unit.xmp.clone(),
                    exif: unit.exif.clone(),
                    captured_at: unit.captured_at.clone(),
                };
                serde_json::to_vec(&meta)
                    .ok()
                    .map(|bytes| (cache_db::offline_photo_meta_key(album_id, &unit.id), bytes))
            } else {
                None
            };

            if proxy_entries.is_empty() && meta_entry.is_none() {
                None
            } else {
                Some((proxy_entries, meta_entry))
            }
        })
        .collect();

    let mut all_proxies = Vec::new();
    let mut all_metas = Vec::new();
    let mut proxied_count = 0usize;
    for (p_entries, m_entry) in results {
        if !p_entries.is_empty() {
            proxied_count += 1;
            all_proxies.extend(p_entries);
        }
        if let Some(m) = m_entry {
            all_metas.push(m);
        }
    }

    cache_db::put_photo_proxies_batch(&all_proxies, &all_metas);
    proxied_count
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

fn make_video_placeholder_svg(filename: &str, ext_label: &str) -> String {
    let safe = filename.replace(['<', '>', '&', '"'], "");
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="520" height="360" viewBox="0 0 520 360">
  <rect width="520" height="360" fill="#18181b"/>
  <rect x="20" y="20" width="480" height="320" rx="8" fill="none" stroke="#2e2e34"/>
  <circle cx="260" cy="160" r="34" fill="#27272a" stroke="#52525b"/>
  <polygon points="251,145 251,175 277,160" fill="#e4a951"/>
  <text x="260" y="224" fill="#d99b4e" font-family="ui-monospace, monospace" font-size="14" font-weight="600" text-anchor="middle">{}</text>
  <text x="260" y="246" fill="#8e8e98" font-family="system-ui, sans-serif" font-size="12" text-anchor="middle">{}</text>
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

    #[test]
    fn edited_etag_invalidates_on_source_sidecar_or_editor_change() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("IMG_001.DNG");
        let rr = dir.path().join("IMG_001.DNG.rrdata");
        std::fs::write(&src, b"raw-bytes-v1").unwrap();
        std::fs::write(&rr, br#"{"exposure":0}"#).unwrap();

        let p1 = compute_edited_thumbnail_etag(
            EditorKind::RapidRaw,
            &src,
            &rr,
            ThumbnailVariant::Preview,
        )
        .unwrap();
        let g1 = compute_edited_thumbnail_etag(
            EditorKind::RapidRaw,
            &src,
            &rr,
            ThumbnailVariant::Grid,
        )
        .unwrap();
        assert_eq!(p1.len(), 32);
        assert_ne!(p1, g1);

        let p_dt = compute_edited_thumbnail_etag(
            EditorKind::Darktable,
            &src,
            &rr,
            ThumbnailVariant::Preview,
        )
        .unwrap();
        assert_ne!(p1, p_dt);

        std::fs::write(&rr, br#"{"exposure":1.25}"#).unwrap();
        let p2 = compute_edited_thumbnail_etag(
            EditorKind::RapidRaw,
            &src,
            &rr,
            ThumbnailVariant::Preview,
        )
        .unwrap();
        assert_ne!(p1, p2);

        std::fs::write(&src, b"raw-bytes-v2-longer").unwrap();
        let p3 = compute_edited_thumbnail_etag(
            EditorKind::RapidRaw,
            &src,
            &rr,
            ThumbnailVariant::Preview,
        )
        .unwrap();
        assert_ne!(p2, p3);
    }

    #[test]
    fn encodes_and_caches_both_edited_variants_from_single_jpeg() {
        let thumbs_dir = tempfile::tempdir().unwrap();
        let img_dir = tempfile::tempdir().unwrap();
        let src = img_dir.path().join("IMG_002.DNG");
        let rr = img_dir.path().join("IMG_002.DNG.rrdata");
        std::fs::write(&src, b"src-placeholder").unwrap();
        std::fs::write(&rr, br#"{"edit":true}"#).unwrap();

        let preview_etag = compute_edited_thumbnail_etag(
            EditorKind::RapidRaw,
            &src,
            &rr,
            ThumbnailVariant::Preview,
        )
        .unwrap();
        let grid_etag = compute_edited_thumbnail_etag(
            EditorKind::RapidRaw,
            &src,
            &rr,
            ThumbnailVariant::Grid,
        )
        .unwrap();

        let preview_path = thumbs_dir.path().join(format!("{}.webp", preview_etag));
        let grid_path = thumbs_dir.path().join(format!("{}.webp", grid_etag));
        assert!(!preview_path.is_file());
        assert!(!grid_path.is_file());

        let rgb = RgbImage::from_fn(200, 120, |_, _| image::Rgb([220, 40, 180]));
        let mut jpeg_bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg_bytes, 90)
            .encode(rgb.as_raw(), 200, 120, image::ExtendedColorType::Rgb8)
            .unwrap();

        let out = encode_and_cache_edited_variants_in_dir(
            thumbs_dir.path(),
            &jpeg_bytes,
            &preview_etag,
            &grid_etag,
            ThumbnailVariant::Preview,
        )
        .unwrap();
        assert_eq!(out.content_type, "image/webp");
        assert_eq!(out.etag, preview_etag);
        assert!(preview_path.is_file());
        assert!(grid_path.is_file());

        let grid_bytes = std::fs::read(&grid_path).unwrap();
        assert!(grid_bytes.len() > 20);
    }

    #[test]
    fn returns_full_resolution_jpeg_with_stable_etag() {
        let tmp = tempfile::tempdir().unwrap();
        let jpg_path = tmp.path().join("full.jpg");
        let rgb = RgbImage::from_fn(2200, 1200, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        let mut raw_bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut raw_bytes, 90)
            .encode(rgb.as_raw(), 2200, 1200, image::ExtendedColorType::Rgb8)
            .unwrap();
        std::fs::write(&jpg_path, &raw_bytes).unwrap();

        let e1 = compute_full_image_etag(&jpg_path).unwrap();
        let e2 = compute_full_image_etag(&jpg_path).unwrap();
        assert_eq!(e1, e2);
        let grid_etag = compute_thumbnail_etag(&jpg_path, ThumbnailVariant::Preview).unwrap();
        assert_ne!(e1, grid_etag);

        let out = get_full_resolution_image(&jpg_path).unwrap();
        assert_eq!(out.content_type, "image/jpeg");
        assert_eq!(out.etag, e1);
        assert_eq!(out.bytes, raw_bytes);
        let decoded = image::load_from_memory(&out.bytes).unwrap();
        assert_eq!(decoded.dimensions(), (2200, 1200));
    }

    #[test]
    fn prunes_oldest_webp_files_to_budget_and_clears_only_thumbs() {
        let dir = tempfile::tempdir().unwrap();
        let old_file = dir.path().join("old.webp");
        let mid_file = dir.path().join("mid.webp");
        let new_file = dir.path().join("new.webp");
        let redb_file = dir.path().join("keep.redb");

        std::fs::write(&old_file, vec![0u8; 500]).unwrap();
        std::fs::write(&mid_file, vec![0u8; 500]).unwrap();
        std::fs::write(&new_file, vec![0u8; 500]).unwrap();
        std::fs::write(&redb_file, vec![0u8; 500]).unwrap();

        let base = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&old_file)
            .unwrap()
            .set_modified(base)
            .unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&mid_file)
            .unwrap()
            .set_modified(base + Duration::from_secs(100))
            .unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&new_file)
            .unwrap()
            .set_modified(base + Duration::from_secs(200))
            .unwrap();

        // Budget 1000 bytes -> target 850 bytes -> removes old (500) and mid (500), keeps new (500) + keep.redb
        let removed = prune_thumbs_dir_to_budget(dir.path(), 1000).unwrap();
        assert_eq!(removed, 2);
        assert!(!old_file.exists());
        assert!(!mid_file.exists());
        assert!(new_file.exists());
        assert!(redb_file.exists());

        let (cleared, freed) = clear_thumbs_dir(dir.path()).unwrap();
        assert_eq!(cleared, 1);
        assert_eq!(freed, 500);
        assert!(!new_file.exists());
        assert!(redb_file.exists());
    }

    #[tokio::test]
    async fn grid_decode_piggybacks_preview_webp() {
        let _env_guard = crate::config::tests::env_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp_home = tempfile::tempdir().unwrap();
        let prev = std::env::var("ERIDANI_HOME").ok();
        std::env::set_var("ERIDANI_HOME", tmp_home.path());

        let img_dir = tempfile::tempdir().unwrap();
        let jpg_path = img_dir.path().join("sample.jpg");
        let rgb = RgbImage::from_fn(2000, 1200, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 100])
        });
        let mut raw_bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut raw_bytes, 85)
            .encode(rgb.as_raw(), 2000, 1200, image::ExtendedColorType::Rgb8)
            .unwrap();
        std::fs::write(&jpg_path, &raw_bytes).unwrap();

        let preview_key = compute_thumbnail_etag(&jpg_path, ThumbnailVariant::Preview).unwrap();
        let preview_path = get_thumbs_dir().join(format!("{}.webp", preview_key));
        assert!(!preview_path.exists());

        let out = get_or_create_thumbnail_dedup_with_priority(
            jpg_path.clone(),
            ThumbnailVariant::Grid,
            RenderPriority::Interactive,
            true,
        )
        .await
        .unwrap();
        assert_eq!(out.content_type, "image/webp");

        // Wait for the spawned piggyback Preview encode to finish (generous budget for debug builds).
        let mut found = false;
        for _ in 0..160 {
            if preview_path.is_file() {
                found = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(found, "background piggyback should write preview WebP");

        if let Some(p) = prev {
            std::env::set_var("ERIDANI_HOME", p);
        } else {
            std::env::remove_var("ERIDANI_HOME");
        }
    }
}
