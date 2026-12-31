use crate::cache_db;
use crate::dng_preview::extract_cr3_makernote_bytes;
use crate::exif::read_exif_orientation;
use crate::models::{AfPointKind, AfPointsResponse, AfRegion};
use crate::xmp::extract_embedded_xmp_xml;
use exif::{In, Reader, Tag, Value};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::OnceLock;

const AF_CACHE_SCHEMA_VERSION: u8 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AfCacheEntry {
    schema_version: u8,
    size: u64,
    mtime_ms: f64,
    response: AfPointsResponse,
}

/// Transforms a normalized (`0.0..=1.0`) region from raw sensor orientation into
/// post-EXIF-orientation display coordinates (`1..=8`).
pub fn transform_region_for_orientation(mut r: AfRegion, orientation: u32) -> AfRegion {
    let cx = r.x + r.width * 0.5;
    let cy = r.y + r.height * 0.5;
    let (ncx, ncy, nw, nh) = match orientation {
        2 => (1.0 - cx, cy, r.width, r.height),
        3 => (1.0 - cx, 1.0 - cy, r.width, r.height),
        4 => (cx, 1.0 - cy, r.width, r.height),
        5 => (cy, cx, r.height, r.width),
        6 => (1.0 - cy, cx, r.height, r.width),
        7 => (1.0 - cy, 1.0 - cx, r.height, r.width),
        8 => (cy, 1.0 - cx, r.height, r.width),
        _ => (cx, cy, r.width, r.height),
    };
    r.width = nw.clamp(0.0, 1.0);
    r.height = nh.clamp(0.0, 1.0);
    r.x = (ncx - r.width * 0.5).clamp(0.0, (1.0 - r.width).max(0.0));
    r.y = (ncy - r.height * 0.5).clamp(0.0, (1.0 - r.height).max(0.0));
    r
}

fn clamp_region(x: f32, y: f32, w: f32, h: f32, kind: AfPointKind, selected: bool, label: Option<String>) -> Option<AfRegion> {
    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
        return None;
    }
    let width = w.clamp(0.01, 1.0);
    let height = h.clamp(0.01, 1.0);
    let nx = x.clamp(0.0, (1.0 - width).max(0.0));
    let ny = y.clamp(0.0, (1.0 - height).max(0.0));
    Some(AfRegion {
        x: nx,
        y: ny,
        width,
        height,
        kind,
        selected,
        label,
    })
}

fn read_u16_e(bytes: &[u8], off: usize, le: bool) -> Option<u16> {
    let s = bytes.get(off..off + 2)?;
    Some(if le {
        u16::from_le_bytes([s[0], s[1]])
    } else {
        u16::from_be_bytes([s[0], s[1]])
    })
}

fn read_u32_e(bytes: &[u8], off: usize, le: bool) -> Option<u32> {
    let s = bytes.get(off..off + 4)?;
    Some(if le {
        u32::from_le_bytes([s[0], s[1], s[2], s[3]])
    } else {
        u32::from_be_bytes([s[0], s[1], s[2], s[3]])
    })
}

fn iter_ifd_entries(
    bytes: &[u8],
    ifd_offset: usize,
    base_offset: usize,
    le: bool,
) -> Vec<(u16, u16, u32, u32, usize)> {
    let Some(count) = read_u16_e(bytes, ifd_offset, le) else {
        return Vec::new();
    };
    let max_entries = (count as usize).min(256);
    let mut out = Vec::with_capacity(max_entries);
    for i in 0..max_entries {
        let entry_off = ifd_offset + 2 + i * 12;
        if entry_off + 12 > bytes.len() {
            break;
        }
        let Some(tag) = read_u16_e(bytes, entry_off, le) else {
            break;
        };
        let Some(ft) = read_u16_e(bytes, entry_off + 2, le) else {
            break;
        };
        let Some(cnt) = read_u32_e(bytes, entry_off + 4, le) else {
            break;
        };
        let Some(val) = read_u32_e(bytes, entry_off + 8, le) else {
            break;
        };
        let elem_size = match ft {
            1 | 2 | 6 | 7 => 1usize,
            3 | 8 => 2,
            4 | 9 | 11 => 4,
            5 | 10 | 12 => 8,
            _ => 1,
        };
        let total = (cnt as usize).saturating_mul(elem_size);
        let data_off = if total <= 4 {
            entry_off + 8
        } else {
            base_offset.saturating_add(val as usize)
        };
        out.push((tag, ft, cnt, val, data_off));
    }
    out
}

fn read_u16_vec(bytes: &[u8], off: usize, count: usize, le: bool) -> Vec<u16> {
    let mut out = Vec::with_capacity(count.min(64));
    for i in 0..count.min(64) {
        if let Some(v) = read_u16_e(bytes, off + i * 2, le) {
            out.push(v);
        } else {
            break;
        }
    }
    out
}

fn read_u32_vec(bytes: &[u8], off: usize, count: usize, le: bool) -> Vec<u32> {
    let mut out = Vec::with_capacity(count.min(64));
    for i in 0..count.min(64) {
        if let Some(v) = read_u32_e(bytes, off + i * 4, le) {
            out.push(v);
        } else {
            break;
        }
    }
    out
}

fn parse_sony_makernote(mn: &[u8], le: bool) -> Vec<AfRegion> {
    // Sony MakerNote starts directly with IFD entry count (or "SONY DSC \0\0\0" header).
    let (ifd_off, base_off) = if mn.starts_with(b"SONY ") && mn.len() > 14 {
        (12, 0)
    } else {
        (0, 0)
    };
    let entries = iter_ifd_entries(mn, ifd_off, base_off, le);
    let mut regions = Vec::new();
    for (tag, ft, cnt, _val, data_off) in entries {
        // Sony FocusLocation (0x2027): [imgW, imgH, x, y] (or signed)
        if tag == 0x2027 && cnt >= 4 {
            let vals = if ft == 4 {
                read_u32_vec(mn, data_off, 4, le)
            } else {
                read_u16_vec(mn, data_off, 4, le)
                    .into_iter()
                    .map(|v| v as u32)
                    .collect()
            };
            if vals.len() >= 4 && vals[0] > 0 && vals[1] > 0 {
                let cx = vals[2] as f32 / vals[0] as f32;
                let cy = vals[3] as f32 / vals[1] as f32;
                if let Some(r) = clamp_region(cx - 0.035, cy - 0.035, 0.07, 0.07, AfPointKind::AfPoint, true, Some("AF".to_string())) {
                    regions.push(r);
                }
            }
        }
    }
    regions
}

fn parse_fuji_makernote(mn: &[u8]) -> Vec<AfRegion> {
    // Fujifilm MakerNote starts with "FUJIFILM" + 4-byte LE IFD offset
    if !mn.starts_with(b"FUJIFILM") || mn.len() < 14 {
        return Vec::new();
    }
    let Some(ifd_rel) = read_u32_e(mn, 8, true) else {
        return Vec::new();
    };
    let entries = iter_ifd_entries(mn, ifd_rel as usize, 0, true);
    let mut img_w = 0u32;
    let mut img_h = 0u32;
    let mut focus_xy: Option<(u32, u32)> = None;
    let mut face_raw: Vec<u16> = Vec::new();

    for (tag, _ft, cnt, _val, data_off) in entries {
        match tag {
            0x1023 if cnt >= 2 => {
                // FocusPixel [x, y]
                let v = read_u16_vec(mn, data_off, 2, true);
                if v.len() == 2 {
                    focus_xy = Some((v[0] as u32, v[1] as u32));
                }
            }
            0x1152 | 0x1153 => {}
            0x4103 if cnt >= 4 => {
                // FacePositions [top, left, bottom, right] per face
                face_raw = read_u16_vec(mn, data_off, cnt as usize, true);
            }
            0x1021 | 0x140b => {
                let v = read_u16_vec(mn, data_off, 2, true);
                if v.len() == 2 && v[0] > 0 && v[1] > 0 {
                    img_w = v[0] as u32;
                    img_h = v[1] as u32;
                }
            }
            _ => {}
        }
    }

    let mut regions = Vec::new();
    if img_w > 0 && img_h > 0 {
        if let Some((fx, fy)) = focus_xy {
            if fx < img_w && fy < img_h {
                let cx = fx as f32 / img_w as f32;
                let cy = fy as f32 / img_h as f32;
                if let Some(r) = clamp_region(cx - 0.035, cy - 0.035, 0.07, 0.07, AfPointKind::AfPoint, true, Some("AF".to_string())) {
                    regions.push(r);
                }
            }
        }
        for chunk in face_raw.chunks_exact(4) {
            let (top, left, bottom, right) = (chunk[0] as f32, chunk[1] as f32, chunk[2] as f32, chunk[3] as f32);
            if right > left && bottom > top && right <= img_w as f32 && bottom <= img_h as f32 {
                if let Some(r) = clamp_region(
                    left / img_w as f32,
                    top / img_h as f32,
                    (right - left) / img_w as f32,
                    (bottom - top) / img_h as f32,
                    AfPointKind::Face,
                    false,
                    Some("Face".to_string()),
                ) {
                    regions.push(r);
                }
            }
        }
    }
    regions
}

fn parse_nikon_makernote(mn: &[u8]) -> Vec<AfRegion> {
    if !mn.starts_with(b"Nikon\0") || mn.len() < 20 {
        return Vec::new();
    }
    let tiff_start = 10usize;
    let tiff = &mn[tiff_start..];
    if tiff.len() < 8 {
        return Vec::new();
    }
    let le = &tiff[0..2] == b"II";
    let Some(ifd_off) = read_u32_e(tiff, 4, le) else {
        return Vec::new();
    };
    let entries = iter_ifd_entries(tiff, ifd_off as usize, 0, le);
    for (tag, _ft, cnt, _val, data_off) in entries {
        // AFInfo2 (0x00b7): bytes contain AFImageWidth, AFImageHeight, AFAreaX, AFAreaY, AFAreaW, AFAreaH (at version 0100/0200/0300)
        if tag == 0x00b7 && cnt >= 30 {
            let Some(af_slice) = tiff.get(data_off..data_off + (cnt as usize).min(64)) else {
                continue;
            };
            if af_slice.len() >= 28 {
                let version = &af_slice[0..4];
                if version == b"0100" || version == b"0200" || version == b"0300" {
                    let iw = read_u16_e(af_slice, 16, le).unwrap_or(0) as f32;
                    let ih = read_u16_e(af_slice, 18, le).unwrap_or(0) as f32;
                    let ax = read_u16_e(af_slice, 20, le).unwrap_or(0) as f32;
                    let ay = read_u16_e(af_slice, 22, le).unwrap_or(0) as f32;
                    let aw = read_u16_e(af_slice, 24, le).unwrap_or(0) as f32;
                    let ah = read_u16_e(af_slice, 26, le).unwrap_or(0) as f32;
                    if iw > 0.0 && ih > 0.0 && aw > 0.0 && ah > 0.0 {
                        let cx = ax / iw;
                        let cy = ay / ih;
                        let rw = (aw / iw).clamp(0.03, 0.5);
                        let rh = (ah / ih).clamp(0.03, 0.5);
                        if let Some(r) = clamp_region(cx - rw * 0.5, cy - rh * 0.5, rw, rh, AfPointKind::AfPoint, true, Some("AF".to_string())) {
                            return vec![r];
                        }
                    }
                }
            }
        }
    }
    Vec::new()
}

fn parse_canon_makernote(mn: &[u8]) -> Vec<AfRegion> {
    if mn.len() < 8 {
        return Vec::new();
    }
    // Accept either raw TIFF (CR3 CMT3) or bare MakerNote IFD
    let (base, ifd_off, le) = if mn.starts_with(b"II") || mn.starts_with(b"MM") {
        let is_le = mn.starts_with(b"II");
        let off = read_u32_e(mn, 4, is_le).unwrap_or(8) as usize;
        (mn, off, is_le)
    } else {
        (mn, 0, true)
    };
    let entries = iter_ifd_entries(base, ifd_off, 0, le);
    for (tag, _ft, cnt, _val, data_off) in entries {
        // Canon AFInfo2 (0x0026) / AFInfo3 (0x0038)
        if (tag == 0x0026 || tag == 0x0038) && cnt >= 12 {
            let vals = read_u16_vec(base, data_off, cnt.min(64) as usize, le);
            if vals.len() >= 10 {
                let num_points = vals[2] as usize;
                let iw = vals[4] as f32;
                let ih = vals[5] as f32;
                if num_points == 0 || num_points > 65 || iw <= 0.0 || ih <= 0.0 {
                    continue;
                }
                // Simplified single-point center fallback from AFInfo2 header layout
                if vals.len() >= 6 + num_points * 4 {
                    let w_start = 6;
                    let h_start = w_start + num_points;
                    let x_start = h_start + num_points;
                    let y_start = x_start + num_points;
                    if let (Some(&aw), Some(&ah), Some(&ax_u), Some(&ay_u)) = (
                        vals.get(w_start),
                        vals.get(h_start),
                        vals.get(x_start),
                        vals.get(y_start),
                    ) {
                        let ax = ax_u as i16 as f32 + iw * 0.5;
                        let ay = ih * 0.5 - ay_u as i16 as f32;
                        let rw = (aw as f32 / iw).clamp(0.03, 0.4);
                        let rh = (ah as f32 / ih).clamp(0.03, 0.4);
                        if let Some(r) = clamp_region(
                            ax / iw - rw * 0.5,
                            ay / ih - rh * 0.5,
                            rw,
                            rh,
                            AfPointKind::AfPoint,
                            true,
                            Some("AF".to_string()),
                        ) {
                            return vec![r];
                        }
                    }
                }
            }
        }
    }
    Vec::new()
}

fn parse_panasonic_makernote(mn: &[u8]) -> Vec<AfRegion> {
    // Panasonic MakerNote starts with "Panasonic\0\0\0" (12 bytes) then LE IFD
    if !mn.starts_with(b"Panasonic") || mn.len() < 16 {
        return Vec::new();
    }
    let entries = iter_ifd_entries(mn, 12, 0, true);
    for (tag, ft, cnt, _val, data_off) in entries {
        // AFPointPosition (0x004d): 2 rationals [x, y] in 0.0..1.0
        if tag == 0x004d && ft == 5 && cnt >= 2 {
            let Some(xn) = read_u32_e(mn, data_off, true) else { continue };
            let Some(xd) = read_u32_e(mn, data_off + 4, true) else { continue };
            let Some(yn) = read_u32_e(mn, data_off + 8, true) else { continue };
            let Some(yd) = read_u32_e(mn, data_off + 12, true) else { continue };
            if xd > 0 && yd > 0 {
                let cx = xn as f32 / xd as f32;
                let cy = yn as f32 / yd as f32;
                if let Some(r) = clamp_region(cx - 0.04, cy - 0.04, 0.08, 0.08, AfPointKind::AfPoint, true, Some("AF".to_string())) {
                    return vec![r];
                }
            }
        }
    }
    Vec::new()
}

fn parse_olympus_makernote(mn: &[u8]) -> Vec<AfRegion> {
    // Olympus / OM System "OLYMPUS\0II" header
    let Some((ifd_off, base_off, le)) = (if mn.starts_with(b"OLYMPUS\0II") && mn.len() > 14 {
        Some((12usize, 0usize, true))
    } else {
        None
    }) else {
        return Vec::new();
    };
    let entries = iter_ifd_entries(mn, ifd_off, base_off, le);
    for (tag, _ft, cnt, _val, data_off) in entries {
        // AFPointSelected (0x0305)
        if tag == 0x0305 && cnt >= 3 {
            let Some(cx) = read_u16_e(mn, data_off + 2, le) else { continue };
            let Some(cy) = read_u16_e(mn, data_off + 4, le) else { continue };
            if cx <= 100 && cy <= 100 {
                let nx = cx as f32 / 100.0;
                let ny = cy as f32 / 100.0;
                if let Some(r) = clamp_region(nx - 0.04, ny - 0.04, 0.08, 0.08, AfPointKind::AfPoint, true, Some("AF".to_string())) {
                    return vec![r];
                }
            }
        }
    }
    Vec::new()
}

/// Parses XMP `mwg-rs:Regions` blocks (used by Lightroom, digiKam, Apple Photos, and modern cameras).
pub fn parse_xmp_mwg_regions(xml: &str) -> Vec<AfRegion> {
    static LI_RE: OnceLock<Regex> = OnceLock::new();
    static X_RE: OnceLock<Regex> = OnceLock::new();
    static Y_RE: OnceLock<Regex> = OnceLock::new();
    static W_RE: OnceLock<Regex> = OnceLock::new();
    static H_RE: OnceLock<Regex> = OnceLock::new();

    if !xml.contains("mwg-rs:") && !xml.contains("stArea:") {
        return Vec::new();
    }

    static TYPE_ATTR_RE: OnceLock<Regex> = OnceLock::new();
    static TYPE_ELEM_RE: OnceLock<Regex> = OnceLock::new();
    static NAME_ATTR_RE: OnceLock<Regex> = OnceLock::new();
    static NAME_ELEM_RE: OnceLock<Regex> = OnceLock::new();

    let li_re = LI_RE.get_or_init(|| Regex::new(r"(?is)<rdf:li\b[^>]*>(.*?)</rdf:li>").unwrap());
    let type_attr_re =
        TYPE_ATTR_RE.get_or_init(|| Regex::new(r#"(?i)mwg-rs:Type\s*=\s*"([^"]*)""#).unwrap());
    let type_elem_re = TYPE_ELEM_RE
        .get_or_init(|| Regex::new(r"(?is)<mwg-rs:Type\b[^>]*>(.*?)</mwg-rs:Type>").unwrap());
    let name_attr_re =
        NAME_ATTR_RE.get_or_init(|| Regex::new(r#"(?i)mwg-rs:Name\s*=\s*"([^"]*)""#).unwrap());
    let name_elem_re = NAME_ELEM_RE
        .get_or_init(|| Regex::new(r"(?is)<mwg-rs:Name\b[^>]*>(.*?)</mwg-rs:Name>").unwrap());
    let x_re = X_RE.get_or_init(|| Regex::new(r#"(?i)stArea:x\s*=\s*"([0-9.+-eE]+)""#).unwrap());
    let y_re = Y_RE.get_or_init(|| Regex::new(r#"(?i)stArea:y\s*=\s*"([0-9.+-eE]+)""#).unwrap());
    let w_re = W_RE.get_or_init(|| Regex::new(r#"(?i)stArea:w\s*=\s*"([0-9.+-eE]+)""#).unwrap());
    let h_re = H_RE.get_or_init(|| Regex::new(r#"(?i)stArea:h\s*=\s*"([0-9.+-eE]+)""#).unwrap());

    let mut regions = Vec::new();
    for cap in li_re.captures_iter(xml) {
        let block = &cap[1];
        if !block.contains("stArea:x") {
            continue;
        }
        let Some(cx) = x_re.captures(block).and_then(|c| c[1].parse::<f32>().ok()) else {
            continue;
        };
        let Some(cy) = y_re.captures(block).and_then(|c| c[1].parse::<f32>().ok()) else {
            continue;
        };
        let w = w_re
            .captures(block)
            .and_then(|c| c[1].parse::<f32>().ok())
            .unwrap_or(0.06);
        let h = h_re
            .captures(block)
            .and_then(|c| c[1].parse::<f32>().ok())
            .unwrap_or(0.06);
        let rtype = type_attr_re
            .captures(block)
            .or_else(|| type_elem_re.captures(block))
            .map(|c| c[1].trim().to_ascii_lowercase())
            .unwrap_or_default();
        let kind = if rtype.contains("eye") {
            AfPointKind::Eye
        } else if rtype.contains("face") {
            AfPointKind::Face
        } else if rtype.contains("focus") {
            AfPointKind::AfPoint
        } else {
            AfPointKind::Subject
        };
        let label = name_attr_re
            .captures(block)
            .or_else(|| name_elem_re.captures(block))
            .map(|c| c[1].trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(r) = clamp_region(cx - w * 0.5, cy - h * 0.5, w, h, kind, kind == AfPointKind::AfPoint, label) {
            regions.push(r);
        }
    }
    regions
}

fn extract_subject_area_region(exif: &exif::Exif) -> Option<AfRegion> {
    let field = exif.get_field(Tag::SubjectArea, In::PRIMARY)?;
    let w = exif
        .get_field(Tag::PixelXDimension, In::PRIMARY)
        .or_else(|| exif.get_field(Tag::ImageWidth, In::PRIMARY))
        .and_then(|f| f.value.get_uint(0))? as f32;
    let h = exif
        .get_field(Tag::PixelYDimension, In::PRIMARY)
        .or_else(|| exif.get_field(Tag::ImageLength, In::PRIMARY))
        .and_then(|f| f.value.get_uint(0))? as f32;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let Value::Short(vals) = &field.value else {
        return None;
    };
    match vals.as_slice() {
        [x, y] => {
            let cx = *x as f32 / w;
            let cy = *y as f32 / h;
            clamp_region(cx - 0.04, cy - 0.04, 0.08, 0.08, AfPointKind::AfPoint, true, Some("AF".to_string()))
        }
        [x, y, d] => {
            let cx = *x as f32 / w;
            let cy = *y as f32 / h;
            let rw = (*d as f32 / w).clamp(0.03, 0.6);
            let rh = (*d as f32 / h).clamp(0.03, 0.6);
            clamp_region(cx - rw * 0.5, cy - rh * 0.5, rw, rh, AfPointKind::AfPoint, true, Some("AF".to_string()))
        }
        [x, y, rw_px, rh_px] => {
            let cx = *x as f32 / w;
            let cy = *y as f32 / h;
            let rw = (*rw_px as f32 / w).clamp(0.03, 0.8);
            let rh = (*rh_px as f32 / h).clamp(0.03, 0.8);
            clamp_region(cx - rw * 0.5, cy - rh * 0.5, rw, rh, AfPointKind::Subject, true, Some("Subject".to_string()))
        }
        _ => None,
    }
}

fn extract_af_points_uncached(photo_path: &Path, xmp_path: Option<&Path>) -> AfPointsResponse {
    // 1. Check companion XMP for mwg-rs:Regions
    if let Some(xp) = xmp_path {
        if let Ok(xml) = std::fs::read_to_string(xp) {
            let regions = parse_xmp_mwg_regions(&xml);
            if !regions.is_empty() {
                return AfPointsResponse {
                    available: true,
                    source: Some("xmp_regions".to_string()),
                    regions,
                };
            }
        }
    }

    let orientation = read_exif_orientation(photo_path);

    // 2. Check EXIF MakerNotes & SubjectArea
    const MAX_EXIF_BYTES: u64 = 2 * 1024 * 1024;
    let buf = File::open(photo_path).ok().and_then(|f| {
        let mut v = Vec::new();
        f.take(MAX_EXIF_BYTES).read_to_end(&mut v).ok()?;
        Some(v)
    });

    if let Some(bytes) = buf {
        let mut cursor = Cursor::new(bytes.as_slice());
        if let Ok(exif_data) = Reader::new().read_from_container(&mut cursor) {
            let make = exif_data
                .get_field(Tag::Make, In::PRIMARY)
                .map(|f| f.display_value().to_string().to_ascii_lowercase())
                .unwrap_or_default();

            if let Some(mn_field) = exif_data.get_field(Tag::MakerNote, In::PRIMARY) {
                let mn_bytes: &[u8] = match &mn_field.value {
                    Value::Undefined(b, _) | Value::Byte(b) => b.as_slice(),
                    _ => &[],
                };
                if !mn_bytes.is_empty() {
                    let le = exif_data.little_endian();
                    let raw_regions = if make.contains("sony") {
                        parse_sony_makernote(mn_bytes, le)
                    } else if make.contains("fuji") {
                        parse_fuji_makernote(mn_bytes)
                    } else if make.contains("nikon") {
                        parse_nikon_makernote(mn_bytes)
                    } else if make.contains("canon") {
                        parse_canon_makernote(mn_bytes)
                    } else if make.contains("panasonic") || make.contains("lumix") {
                        parse_panasonic_makernote(mn_bytes)
                    } else if make.contains("olympus") || make.contains("om digital") {
                        parse_olympus_makernote(mn_bytes)
                    } else {
                        Vec::new()
                    };
                    if !raw_regions.is_empty() {
                        let regions = raw_regions
                            .into_iter()
                            .map(|r| transform_region_for_orientation(r, orientation))
                            .collect();
                        return AfPointsResponse {
                            available: true,
                            source: Some("makernote".to_string()),
                            regions,
                        };
                    }
                }
            }

            if let Some(subj) = extract_subject_area_region(&exif_data) {
                return AfPointsResponse {
                    available: true,
                    source: Some("exif_subject_area".to_string()),
                    regions: vec![transform_region_for_orientation(subj, orientation)],
                };
            }
        }
    }

    // 3. Canon CR3 CMT3 MakerNote box fallback
    if photo_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("cr3"))
        .unwrap_or(false)
    {
        if let Some(cmt3) = extract_cr3_makernote_bytes(photo_path) {
            let raw_regions = parse_canon_makernote(&cmt3);
            if !raw_regions.is_empty() {
                return AfPointsResponse {
                    available: true,
                    source: Some("cr3_cmt3".to_string()),
                    regions: raw_regions
                        .into_iter()
                        .map(|r| transform_region_for_orientation(r, orientation))
                        .collect(),
                };
            }
        }
    }

    // 4. Embedded XMP mwg-rs:Regions fallback
    if let Some(xml) = extract_embedded_xmp_xml(photo_path) {
        let regions = parse_xmp_mwg_regions(&xml);
        if !regions.is_empty() {
            return AfPointsResponse {
                available: true,
                source: Some("embedded_xmp_regions".to_string()),
                regions,
            };
        }
    }

    AfPointsResponse::default()
}

/// Extracts AF points, face/eye regions, and subject areas with persistent `redb` caching.
pub fn extract_af_points(
    photo_path: &Path,
    xmp_path: Option<&Path>,
    size: u64,
    mtime_ms: f64,
) -> AfPointsResponse {
    let key = format!(
        "{}|{}",
        photo_path.to_string_lossy(),
        xmp_path
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    );
    if let Some(bytes) = cache_db::get_af_points_entry(&key) {
        if let Ok(entry) = serde_json::from_slice::<AfCacheEntry>(&bytes) {
            if entry.schema_version == AF_CACHE_SCHEMA_VERSION
                && entry.size == size
                && (entry.mtime_ms - mtime_ms).abs() < 1000.0
            {
                return entry.response;
            }
        }
    }

    let response = extract_af_points_uncached(photo_path, xmp_path);
    let entry = AfCacheEntry {
        schema_version: AF_CACHE_SCHEMA_VERSION,
        size,
        mtime_ms,
        response: response.clone(),
    };
    if let Ok(bytes) = serde_json::to_vec(&entry) {
        cache_db::put_af_points_entry(&key, &bytes);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transforms_af_region_for_all_8_exif_orientations() {
        let base = AfRegion {
            x: 0.1,
            y: 0.2,
            width: 0.2,
            height: 0.1,
            kind: AfPointKind::AfPoint,
            selected: true,
            label: None,
        };
        // Center is (0.2, 0.25)
        let o1 = transform_region_for_orientation(base.clone(), 1);
        assert!((o1.x - 0.1).abs() < 1e-4 && (o1.y - 0.2).abs() < 1e-4);

        let o2 = transform_region_for_orientation(base.clone(), 2);
        assert!(((o2.x + o2.width * 0.5) - 0.8).abs() < 1e-4);

        let o3 = transform_region_for_orientation(base.clone(), 3);
        assert!(((o3.x + o3.width * 0.5) - 0.8).abs() < 1e-4);
        assert!(((o3.y + o3.height * 0.5) - 0.75).abs() < 1e-4);

        let o4 = transform_region_for_orientation(base.clone(), 4);
        assert!(((o4.y + o4.height * 0.5) - 0.75).abs() < 1e-4);

        let o5 = transform_region_for_orientation(base.clone(), 5);
        assert!(((o5.x + o5.width * 0.5) - 0.25).abs() < 1e-4);
        assert!((o5.width - 0.1).abs() < 1e-4);

        let o6 = transform_region_for_orientation(base.clone(), 6);
        assert!(((o6.x + o6.width * 0.5) - 0.75).abs() < 1e-4);
        assert!(((o6.y + o6.height * 0.5) - 0.2).abs() < 1e-4);

        let o7 = transform_region_for_orientation(base.clone(), 7);
        assert!(((o7.x + o7.width * 0.5) - 0.75).abs() < 1e-4);
        assert!(((o7.y + o7.height * 0.5) - 0.8).abs() < 1e-4);

        let o8 = transform_region_for_orientation(base, 8);
        assert!(((o8.x + o8.width * 0.5) - 0.25).abs() < 1e-4);
        assert!(((o8.y + o8.height * 0.5) - 0.8).abs() < 1e-4);
    }

    #[test]
    fn parses_xmp_mwg_regions() {
        let xml = r#"
        <rdf:Description xmlns:mwg-rs="http://www.metadataworkinggroup.com/schemas/regions/"
                         xmlns:stArea="http://ns.adobe.com/xmp/sType/Area#">
          <mwg-rs:Regions>
            <mwg-rs:RegionList>
              <rdf:Bag>
                <rdf:li rdf:parseType="Resource">
                  <mwg-rs:Area stArea:x="0.5" stArea:y="0.4" stArea:w="0.1" stArea:h="0.12" stArea:unit="normalized"/>
                  <mwg-rs:Type>Face</mwg-rs:Type>
                  <mwg-rs:Name>Ada</mwg-rs:Name>
                </rdf:li>
                <rdf:li rdf:parseType="Resource">
                  <mwg-rs:Area stArea:x="0.2" stArea:y="0.3" stArea:w="0.04" stArea:h="0.04"/>
                  <mwg-rs:Type>Focus</mwg-rs:Type>
                </rdf:li>
              </rdf:Bag>
            </mwg-rs:RegionList>
          </mwg-rs:Regions>
        </rdf:Description>"#;
        let regions = parse_xmp_mwg_regions(xml);
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].kind, AfPointKind::Face);
        assert_eq!(regions[0].label.as_deref(), Some("Ada"));
        assert_eq!(regions[1].kind, AfPointKind::AfPoint);
    }

    #[test]
    fn parses_synthetic_sony_and_fuji_makernotes() {
        // Sony IFD: 1 entry tag 0x2027, type LONG(4), count 4, offset 18
        let mut sony = Vec::new();
        sony.extend_from_slice(&1u16.to_le_bytes());
        sony.extend_from_slice(&0x2027u16.to_le_bytes());
        sony.extend_from_slice(&4u16.to_le_bytes());
        sony.extend_from_slice(&4u32.to_le_bytes());
        sony.extend_from_slice(&18u32.to_le_bytes());
        sony.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(sony.len(), 18);
        for v in [6000u32, 4000, 3000, 2000] {
            sony.extend_from_slice(&v.to_le_bytes());
        }
        let s_reg = parse_sony_makernote(&sony, true);
        assert_eq!(s_reg.len(), 1);
        assert!(((s_reg[0].x + s_reg[0].width * 0.5) - 0.5).abs() < 0.01);

        // Fujifilm MakerNote: "FUJIFILM" + ifd_off=12; 2 entries (0x1021 dims, 0x1023 FocusPixel)
        let mut fuji = Vec::new();
        fuji.extend_from_slice(b"FUJIFILM");
        fuji.extend_from_slice(&12u32.to_le_bytes());
        fuji.extend_from_slice(&2u16.to_le_bytes());
        // 0x1021 inline 2 shorts [1000, 800]
        fuji.extend_from_slice(&0x1021u16.to_le_bytes());
        fuji.extend_from_slice(&3u16.to_le_bytes());
        fuji.extend_from_slice(&2u32.to_le_bytes());
        fuji.extend_from_slice(&1000u16.to_le_bytes());
        fuji.extend_from_slice(&800u16.to_le_bytes());
        // 0x1023 inline 2 shorts [250, 400]
        fuji.extend_from_slice(&0x1023u16.to_le_bytes());
        fuji.extend_from_slice(&3u16.to_le_bytes());
        fuji.extend_from_slice(&2u32.to_le_bytes());
        fuji.extend_from_slice(&250u16.to_le_bytes());
        fuji.extend_from_slice(&400u16.to_le_bytes());
        fuji.extend_from_slice(&0u32.to_le_bytes());

        let f_reg = parse_fuji_makernote(&fuji);
        assert_eq!(f_reg.len(), 1);
        assert!(((f_reg[0].x + f_reg[0].width * 0.5) - 0.25).abs() < 0.01);
        assert!(((f_reg[0].y + f_reg[0].height * 0.5) - 0.5).abs() < 0.01);
    }
}
