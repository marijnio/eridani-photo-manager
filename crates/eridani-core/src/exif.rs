use crate::config::get_cache_dir;
use crate::models::ExifSummary;
use chrono::{NaiveDateTime, TimeZone, Utc};
use exif::{In, Reader, Tag, Value};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::path::Path;
use std::sync::{OnceLock, RwLock};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExifCacheEntry {
    size: u64,
    mtime_ms: f64,
    summary: ExifSummary,
}

fn cache_store() -> &'static RwLock<Option<HashMap<String, ExifCacheEntry>>> {
    static STORE: OnceLock<RwLock<Option<HashMap<String, ExifCacheEntry>>>> = OnceLock::new();
    STORE.get_or_init(|| RwLock::new(None))
}

fn ensure_loaded(guard: &mut Option<HashMap<String, ExifCacheEntry>>) {
    if guard.is_some() {
        return;
    }
    let cache_file = get_cache_dir().join("exif-cache.json");
    let loaded = std::fs::read_to_string(cache_file)
        .ok()
        .and_then(|raw| serde_json::from_str::<HashMap<String, ExifCacheEntry>>(&raw).ok())
        .unwrap_or_default();
    *guard = Some(loaded);
}

pub fn reset_exif_memory_cache() {
    if let Ok(mut guard) = cache_store().write() {
        *guard = None;
    }
}

fn flush_cache(map: &HashMap<String, ExifCacheEntry>) {
    let dir = get_cache_dir();
    if std::fs::create_dir_all(&dir).is_ok() {
        if let Ok(json) = serde_json::to_string(map) {
            let _ = std::fs::write(dir.join("exif-cache.json"), json);
        }
    }
}

fn format_shutter_speed(exposure_time: f64) -> Option<String> {
    if !exposure_time.is_finite() || exposure_time <= 0.0 {
        return None;
    }
    if exposure_time >= 1.0 {
        let rounded = (exposure_time * 10.0).round() / 10.0;
        return Some(format!("{}s", rounded));
    }
    let denom = (1.0 / exposure_time).round() as u64;
    Some(format!("1/{}s", denom.max(1)))
}

fn field_string(exif: &exif::Exif, tag: Tag) -> Option<String> {
    let field = exif.get_field(tag, In::PRIMARY)?;
    match &field.value {
        Value::Ascii(vec) => {
            let s = vec
                .first()
                .map(|b| String::from_utf8_lossy(b).trim().to_string())?;
            if s.is_empty() { None } else { Some(s) }
        }
        _ => {
            let s = field.display_value().to_string();
            let trimmed = s.trim().trim_matches('"').trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
    }
}

fn field_f64(exif: &exif::Exif, tag: Tag) -> Option<f64> {
    let field = exif.get_field(tag, In::PRIMARY)?;
    match &field.value {
        Value::Rational(v) => v.first().and_then(|r| {
            if r.denom == 0 {
                None
            } else {
                Some(r.num as f64 / r.denom as f64)
            }
        }),
        Value::SRational(v) => v.first().and_then(|r| {
            if r.denom == 0 {
                None
            } else {
                Some(r.num as f64 / r.denom as f64)
            }
        }),
        _ => field.value.get_uint(0).map(|u| u as f64),
    }
}

fn parse_exif_datetime(raw: &str) -> Option<String> {
    let cleaned = raw.trim().trim_matches('"');
    let naive = NaiveDateTime::parse_from_str(cleaned, "%Y:%m:%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(cleaned, "%Y-%m-%d %H:%M:%S"))
        .ok()?;
    Some(Utc.from_utc_datetime(&naive).to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

pub fn read_exif_orientation_from_bytes(bytes: &[u8]) -> u32 {
    let mut cursor = Cursor::new(bytes);
    Reader::new()
        .read_from_container(&mut cursor)
        .ok()
        .and_then(|e| e.get_field(Tag::Orientation, In::PRIMARY).and_then(|f| f.value.get_uint(0)))
        .unwrap_or(1)
}

pub fn read_exif_orientation(path: &Path) -> u32 {
    let Ok(file) = File::open(path) else {
        return 1;
    };
    let mut reader = BufReader::new(file);
    Reader::new()
        .read_from_container(&mut reader)
        .ok()
        .and_then(|e| e.get_field(Tag::Orientation, In::PRIMARY).and_then(|f| f.value.get_uint(0)))
        .unwrap_or(1)
}

pub fn read_exif_summary(path: &Path, size: u64, mtime_ms: f64) -> ExifSummary {
    let key = path.to_string_lossy().into_owned();
    if let Ok(mut guard) = cache_store().write() {
        ensure_loaded(&mut guard);
        if let Some(map) = guard.as_ref() {
            if let Some(entry) = map.get(&key) {
                if entry.size == size && (entry.mtime_ms - mtime_ms).abs() < 1000.0 {
                    return entry.summary.clone();
                }
            }
        }
    }

    const EXIF_HEADER_MAX_BYTES: u64 = 2 * 1024 * 1024;
    let header_buf = File::open(path).ok().and_then(|file| {
        let mut buf = Vec::new();
        file.take(EXIF_HEADER_MAX_BYTES).read_to_end(&mut buf).ok()?;
        Some(buf)
    });

    let summary = header_buf
        .as_deref()
        .and_then(|buf| {
            let mut cursor = Cursor::new(buf);
            Reader::new().read_from_container(&mut cursor).ok()
        })
        .map(|exif| {
            let dt = field_string(&exif, Tag::DateTimeOriginal)
                .or_else(|| field_string(&exif, Tag::DateTimeDigitized))
                .and_then(|s| parse_exif_datetime(&s));

            let focal_length =
                field_f64(&exif, Tag::FocalLength).map(|f| format!("{}mm", f.round() as i64));
            let aperture = field_f64(&exif, Tag::FNumber).map(|f| {
                let rounded = (f * 10.0).round() / 10.0;
                format!("f/{}", rounded)
            });
            let shutter_speed = field_f64(&exif, Tag::ExposureTime).and_then(format_shutter_speed);
            let iso = exif
                .get_field(Tag::PhotographicSensitivity, In::PRIMARY)
                .and_then(|f| f.value.get_uint(0));
            let width = exif
                .get_field(Tag::PixelXDimension, In::PRIMARY)
                .or_else(|| exif.get_field(Tag::ImageWidth, In::PRIMARY))
                .and_then(|f| f.value.get_uint(0));
            let height = exif
                .get_field(Tag::PixelYDimension, In::PRIMARY)
                .or_else(|| exif.get_field(Tag::ImageLength, In::PRIMARY))
                .and_then(|f| f.value.get_uint(0));

            ExifSummary {
                captured_at: dt,
                camera_make: field_string(&exif, Tag::Make),
                camera_model: field_string(&exif, Tag::Model),
                lens_model: field_string(&exif, Tag::LensModel),
                focal_length,
                aperture,
                shutter_speed,
                iso,
                width,
                height,
            }
        })
        .unwrap_or_default();

    if let Ok(mut guard) = cache_store().write() {
        ensure_loaded(&mut guard);
        if let Some(map) = guard.as_mut() {
            map.insert(
                key,
                ExifCacheEntry {
                    size,
                    mtime_ms,
                    summary: summary.clone(),
                },
            );
            // Flush periodically (cheap for small-medium maps)
            if map.len() % 16 == 1 {
                flush_cache(map);
            }
        }
    }

    summary
}
