use crate::cache_db;
use crate::models::ExifSummary;
use chrono::{NaiveDateTime, TimeZone, Utc};
use exif::{In, Reader, Tag, Value};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::path::Path;
use std::sync::{OnceLock, RwLock};

const EXIF_CACHE_SCHEMA_VERSION: u8 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExifCacheEntry {
    #[serde(default)]
    schema_version: u8,
    size: u64,
    mtime_ms: f64,
    summary: ExifSummary,
}

fn cache_store() -> &'static RwLock<HashMap<String, ExifCacheEntry>> {
    static STORE: OnceLock<RwLock<HashMap<String, ExifCacheEntry>>> = OnceLock::new();
    STORE.get_or_init(|| RwLock::new(HashMap::new()))
}

pub fn reset_exif_memory_cache() {
    if let Ok(mut guard) = cache_store().write() {
        guard.clear();
    }
}

fn entry_matches(entry: &ExifCacheEntry, size: u64, mtime_ms: f64) -> bool {
    entry.schema_version == EXIF_CACHE_SCHEMA_VERSION
        && entry.size == size
        && (entry.mtime_ms - mtime_ms).abs() < 1000.0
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

fn format_exposure_bias(ev: f64) -> Option<String> {
    if !ev.is_finite() {
        return None;
    }
    let rounded = (ev * 10.0).round() / 10.0;
    if rounded.abs() < 0.05 {
        return Some("0 EV".to_string());
    }
    let abs = rounded.abs();
    let sign = if rounded > 0.0 { "+" } else { "-" };
    if (abs - abs.round()).abs() < 0.05 {
        Some(format!("{}{} EV", sign, abs.round() as i64))
    } else {
        Some(format!("{}{:.1} EV", sign, abs))
    }
}

fn format_metering_mode(code: u32) -> Option<String> {
    let label = match code {
        1 => "Average",
        2 => "Center-weighted",
        3 => "Spot",
        4 => "Multi-spot",
        5 => "Pattern",
        6 => "Partial",
        _ => return None,
    };
    Some(label.to_string())
}

fn format_white_balance(code: u32) -> Option<String> {
    match code {
        0 => Some("Auto".to_string()),
        1 => Some("Manual".to_string()),
        _ => None,
    }
}

fn format_flash(code: u32) -> Option<String> {
    if code == 0 {
        return Some("Did not fire".to_string());
    }
    let fired = (code & 0x01) != 0;
    if fired {
        Some("Fired".to_string())
    } else {
        Some("Off".to_string())
    }
}

fn format_exposure_program(code: u32) -> Option<String> {
    let label = match code {
        1 => "Manual",
        2 => "Program AE",
        3 => "Aperture Priority",
        4 => "Shutter Priority",
        5 => "Creative",
        6 => "Action",
        7 => "Portrait",
        8 => "Landscape",
        _ => return None,
    };
    Some(label.to_string())
}

fn format_color_space(code: u32) -> Option<String> {
    match code {
        1 => Some("sRGB".to_string()),
        2 => Some("Adobe RGB".to_string()),
        0xFFFF => Some("Uncalibrated".to_string()),
        _ => None,
    }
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
    if let Ok(guard) = cache_store().read() {
        if let Some(entry) = guard.get(&key) {
            if entry_matches(entry, size, mtime_ms) {
                return entry.summary.clone();
            }
        }
    }

    if let Some(bytes) = cache_db::get_exif_entry(&key) {
        if let Ok(entry) = serde_json::from_slice::<ExifCacheEntry>(&bytes) {
            if entry_matches(&entry, size, mtime_ms) {
                if let Ok(mut guard) = cache_store().write() {
                    guard.insert(key, entry.clone());
                }
                return entry.summary;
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
        .or_else(|| {
            crate::dng_preview::extract_cr3_exif_tiff_bytes(path)
                .and_then(|tiff| Reader::new().read_raw(tiff).ok())
        })
        .map(|exif| {
            let dt = field_string(&exif, Tag::DateTimeOriginal)
                .or_else(|| field_string(&exif, Tag::DateTimeDigitized))
                .and_then(|s| parse_exif_datetime(&s));

            let focal_length =
                field_f64(&exif, Tag::FocalLength).map(|f| format!("{}mm", f.round() as i64));
            let focal_length_35mm = exif
                .get_field(Tag::FocalLengthIn35mmFilm, In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
                .filter(|&v| v > 0)
                .map(|v| format!("{}mm", v));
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

            let exposure_bias =
                field_f64(&exif, Tag::ExposureBiasValue).and_then(format_exposure_bias);
            let metering_mode = exif
                .get_field(Tag::MeteringMode, In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
                .and_then(format_metering_mode);
            let white_balance = exif
                .get_field(Tag::WhiteBalance, In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
                .and_then(format_white_balance);
            let flash = exif
                .get_field(Tag::Flash, In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
                .and_then(format_flash);
            let exposure_program = exif
                .get_field(Tag::ExposureProgram, In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
                .and_then(format_exposure_program);
            let color_space = exif
                .get_field(Tag::ColorSpace, In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
                .and_then(format_color_space);

            ExifSummary {
                captured_at: dt,
                camera_make: field_string(&exif, Tag::Make),
                camera_model: field_string(&exif, Tag::Model),
                lens_model: field_string(&exif, Tag::LensModel),
                focal_length,
                focal_length_35mm,
                aperture,
                shutter_speed,
                iso,
                width,
                height,
                exposure_bias,
                metering_mode,
                white_balance,
                flash,
                exposure_program,
                color_space,
            }
        })
        .unwrap_or_default();

    let entry = ExifCacheEntry {
        schema_version: EXIF_CACHE_SCHEMA_VERSION,
        size,
        mtime_ms,
        summary: summary.clone(),
    };
    if let Ok(bytes) = serde_json::to_vec(&entry) {
        cache_db::put_exif_entry(&key, &bytes);
    }
    if let Ok(mut guard) = cache_store().write() {
        guard.insert(key, entry);
    }

    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_exposure_bias_and_metering_mode() {
        assert_eq!(format_exposure_bias(0.0).as_deref(), Some("0 EV"));
        assert_eq!(format_exposure_bias(0.666).as_deref(), Some("+0.7 EV"));
        assert_eq!(format_exposure_bias(-1.0).as_deref(), Some("-1 EV"));
        assert_eq!(format_exposure_bias(-0.333).as_deref(), Some("-0.3 EV"));
        assert_eq!(format_exposure_bias(f64::NAN), None);

        assert_eq!(format_metering_mode(1).as_deref(), Some("Average"));
        assert_eq!(format_metering_mode(2).as_deref(), Some("Center-weighted"));
        assert_eq!(format_metering_mode(3).as_deref(), Some("Spot"));
        assert_eq!(format_metering_mode(4).as_deref(), Some("Multi-spot"));
        assert_eq!(format_metering_mode(5).as_deref(), Some("Pattern"));
        assert_eq!(format_metering_mode(6).as_deref(), Some("Partial"));
        assert_eq!(format_metering_mode(0), None);
        assert_eq!(format_metering_mode(255), None);

        assert_eq!(format_white_balance(0).as_deref(), Some("Auto"));
        assert_eq!(format_white_balance(1).as_deref(), Some("Manual"));
        assert_eq!(format_flash(0).as_deref(), Some("Did not fire"));
        assert_eq!(format_flash(0x09).as_deref(), Some("Fired"));
        assert_eq!(format_flash(0x10).as_deref(), Some("Off"));
        assert_eq!(format_exposure_program(3).as_deref(), Some("Aperture Priority"));
        assert_eq!(format_color_space(1).as_deref(), Some("sRGB"));
        assert_eq!(format_color_space(2).as_deref(), Some("Adobe RGB"));
    }

    #[test]
    fn persists_exif_cache_in_redb_across_memory_reset() {
        let _env_guard = crate::config::tests::env_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let prev = std::env::var("ERIDANI_HOME").ok();
        std::env::set_var("ERIDANI_HOME", tmp.path());
        cache_db::reset_cache_handles();
        reset_exif_memory_cache();

        let fake_path = tmp.path().join("shot.jpg");
        let entry = ExifCacheEntry {
            schema_version: EXIF_CACHE_SCHEMA_VERSION,
            size: 42_000,
            mtime_ms: 1_700_000_000_000.0,
            summary: ExifSummary {
                camera_model: Some("Leica Q3".to_string()),
                iso: Some(400),
                color_space: Some("sRGB".to_string()),
                ..ExifSummary::default()
            },
        };
        let key = fake_path.to_string_lossy().into_owned();
        cache_db::put_exif_entry(&key, &serde_json::to_vec(&entry).unwrap());

        reset_exif_memory_cache();
        cache_db::reset_cache_handles();

        let loaded = read_exif_summary(&fake_path, 42_000, 1_700_000_000_000.0);
        assert_eq!(loaded.camera_model.as_deref(), Some("Leica Q3"));
        assert_eq!(loaded.iso, Some(400));
        assert_eq!(loaded.color_space.as_deref(), Some("sRGB"));

        // Older schema_version must be invalidated on read
        let stale = ExifCacheEntry {
            schema_version: 0,
            size: 42_000,
            mtime_ms: 1_700_000_000_000.0,
            summary: ExifSummary {
                camera_model: Some("Stale".to_string()),
                ..ExifSummary::default()
            },
        };
        assert!(!entry_matches(&stale, 42_000, 1_700_000_000_000.0));

        if let Some(p) = prev {
            std::env::set_var("ERIDANI_HOME", p);
        } else {
            std::env::remove_var("ERIDANI_HOME");
        }
    }
}
