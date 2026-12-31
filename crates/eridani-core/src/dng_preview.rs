use std::collections::{HashSet, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const DEFAULT_MAX_BYTES_TO_SCAN: usize = 16 * 1024 * 1024;
const MAX_IFD_VISITS: usize = 32;
const MAX_SUB_IFDS: usize = 32;
const MAX_STRIPS: usize = 512;
const MAX_PREVIEW_BYTES: u64 = 32 * 1024 * 1024;
const SOF_PEEK_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone)]
struct PreviewCandidate {
    strips: Vec<(u64, u64)>,
    total_len: u64,
    width: u32,
    height: u32,
}

/// Extracts the largest embedded JPEG preview (SOI 0xFFD8 .. EOI 0xFFD9)
/// from a DNG or TIFF-based RAW file without spawning external tools.
/// Prefers direct TIFF/DNG IFD seek (~10x less I/O) and falls back to linear scan.
pub fn extract_embedded_jpeg_from_raw(path: &Path, max_bytes_to_scan: usize) -> Option<Vec<u8>> {
    extract_embedded_jpeg_for_width(path, u32::MAX, max_bytes_to_scan)
}

/// Extracts the best decodable embedded JPEG preview for a target display width.
/// Rejects RAW CFA / LinearRaw IFDs and Lossless JPEG (SOF3) streams.
/// When multiple valid JPEG IFDs exist, selects the smallest candidate whose width
/// is at least `min_preferred_width`, falling back to the largest valid candidate.
pub fn extract_embedded_jpeg_for_width(
    path: &Path,
    min_preferred_width: u32,
    max_bytes_to_scan: usize,
) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let file_len = meta.len();
    if file_len < 128 {
        return None;
    }

    if let Some(jpeg) = extract_embedded_jpeg_via_raf_header(&mut file, file_len) {
        return Some(jpeg);
    }

    if let Some(jpeg) = extract_embedded_jpeg_via_cr3_boxes(&mut file, file_len, min_preferred_width)
    {
        return Some(jpeg);
    }

    if let Some(jpeg) = extract_embedded_jpeg_via_tiff_ifd(&mut file, file_len, min_preferred_width)
    {
        return Some(jpeg);
    }

    let _ = file.seek(SeekFrom::Start(0));
    let length = (file_len as usize).min(max_bytes_to_scan);
    if length < 128 {
        return None;
    }

    let mut buf = vec![0u8; length];
    let mut read_total = 0usize;
    while read_total < length {
        let n = file.read(&mut buf[read_total..]).ok()?;
        if n == 0 {
            break;
        }
        read_total += n;
    }
    buf.truncate(read_total);

    extract_embedded_jpeg_from_bytes(&buf)
}

fn read_u16_endian(bytes: &[u8], little_endian: bool) -> u16 {
    if little_endian {
        u16::from_le_bytes([bytes[0], bytes[1]])
    } else {
        u16::from_be_bytes([bytes[0], bytes[1]])
    }
}

fn read_u32_endian(bytes: &[u8], little_endian: bool) -> u32 {
    if little_endian {
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    } else {
        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    }
}

fn read_inline_u32(val_bytes: &[u8; 4], field_type: u16, little_endian: bool) -> Option<u32> {
    match field_type {
        // SHORT
        3 => Some(read_u16_endian(&val_bytes[0..2], little_endian) as u32),
        // LONG or IFD
        4 | 13 => Some(read_u32_endian(val_bytes, little_endian)),
        _ => None,
    }
}

fn read_u32_array(
    file: &mut File,
    file_len: u64,
    offset: u64,
    field_type: u16,
    count: u32,
    little_endian: bool,
) -> Option<Vec<u64>> {
    let elem_size: usize = match field_type {
        3 => 2,
        4 | 13 => 4,
        _ => return None,
    };
    let count_usize = count as usize;
    let byte_len = count_usize.checked_mul(elem_size)?;
    if offset.checked_add(byte_len as u64)? > file_len {
        return None;
    }
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut raw = vec![0u8; byte_len];
    file.read_exact(&mut raw).ok()?;
    let mut out = Vec::with_capacity(count_usize);
    if elem_size == 2 {
        for chunk in raw.chunks_exact(2) {
            out.push(read_u16_endian(chunk, little_endian) as u64);
        }
    } else {
        for chunk in raw.chunks_exact(4) {
            out.push(read_u32_endian(chunk, little_endian) as u64);
        }
    }
    Some(out)
}

/// Inspects a JPEG byte stream from SOI (0xFFD8) to the first SOF marker.
/// Returns `Some((width, height, is_decodable))` where `is_decodable` is true for
/// baseline/extended/progressive JPEGs (`0xFFC0`, `0xFFC1`, `0xFFC2`) and false for
/// lossless JPEG markers (`0xFFC3`, `0xFFC7`, `0xFFCB`, `0xFFCF`).
fn inspect_jpeg_sof(bytes: &[u8]) -> Option<(u32, u32, bool)> {
    if bytes.len() < 4 || bytes[0] != 0xff || bytes[1] != 0xd8 {
        return None;
    }
    let mut i = 2usize;
    let len = bytes.len();
    while i + 1 < len {
        if bytes[i] != 0xff {
            return None;
        }
        while i < len && bytes[i] == 0xff {
            i += 1;
        }
        if i >= len {
            return None;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0xd9 || marker == 0xda {
            return None;
        }
        if marker == 0x01 || (0xd0..=0xd8).contains(&marker) {
            continue;
        }
        if i + 2 > len {
            return None;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > len {
            return None;
        }
        match marker {
            0xc0 | 0xc1 | 0xc2 | 0xc3 | 0xc7 | 0xcb | 0xcf => {
                if seg_len < 7 || i + 7 > len {
                    return None;
                }
                let height = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
                let width = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                let is_decodable = matches!(marker, 0xc0 | 0xc1 | 0xc2);
                return Some((width, height, is_decodable));
            }
            _ => {
                i += seg_len;
            }
        }
    }
    None
}

fn read_candidate_bytes(file: &mut File, file_len: u64, strips: &[(u64, u64)]) -> Option<Vec<u8>> {
    let total_len: u64 = strips.iter().try_fold(0u64, |acc, &(_, l)| acc.checked_add(l))?;
    if total_len < 1024 || total_len > MAX_PREVIEW_BYTES {
        return None;
    }
    let mut buf = Vec::with_capacity(total_len as usize);
    for &(off, len) in strips {
        if off.checked_add(len)? > file_len {
            return None;
        }
        file.seek(SeekFrom::Start(off)).ok()?;
        let start = buf.len();
        buf.resize(start + len as usize, 0u8);
        file.read_exact(&mut buf[start..]).ok()?;
    }
    Some(buf)
}

fn peek_candidate_sof(
    file: &mut File,
    file_len: u64,
    strips: &[(u64, u64)],
) -> Option<(u32, u32, bool)> {
    let &(first_off, first_len) = strips.first()?;
    if first_off >= file_len || first_len < 4 {
        return None;
    }
    let mut peek = Vec::new();
    let mut remaining = SOF_PEEK_BYTES;
    for &(off, len) in strips {
        if remaining == 0 {
            break;
        }
        if off.checked_add(len)? > file_len {
            return None;
        }
        let take = (len as usize).min(remaining);
        file.seek(SeekFrom::Start(off)).ok()?;
        let start = peek.len();
        peek.resize(start + take, 0u8);
        file.read_exact(&mut peek[start..]).ok()?;
        remaining -= take;
    }
    inspect_jpeg_sof(&peek)
}

fn extract_embedded_jpeg_via_tiff_ifd(
    file: &mut File,
    file_len: u64,
    min_preferred_width: u32,
) -> Option<Vec<u8>> {
    let mut header = [0u8; 8];
    file.seek(SeekFrom::Start(0)).ok()?;
    file.read_exact(&mut header).ok()?;

    let little_endian = match &header[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let magic = read_u16_endian(&header[2..4], little_endian);
    if magic != 42 {
        return None;
    }

    let first_ifd = read_u32_endian(&header[4..8], little_endian) as u64;
    if first_ifd < 8 || first_ifd >= file_len {
        return None;
    }

    let mut queue = VecDeque::new();
    let mut visited = HashSet::new();
    queue.push_back(first_ifd);

    let mut candidates: Vec<PreviewCandidate> = Vec::new();

    while let Some(ifd_offset) = queue.pop_front() {
        if visited.len() >= MAX_IFD_VISITS || !visited.insert(ifd_offset) {
            continue;
        }
        if ifd_offset.checked_add(2)? > file_len {
            continue;
        }
        if file.seek(SeekFrom::Start(ifd_offset)).is_err() {
            continue;
        }
        let mut count_buf = [0u8; 2];
        if file.read_exact(&mut count_buf).is_err() {
            continue;
        }
        let entry_count = read_u16_endian(&count_buf, little_endian) as usize;
        let entries_bytes_len = entry_count.checked_mul(12)?;
        if ifd_offset
            .checked_add(2 + entries_bytes_len as u64)
            .map(|end| end > file_len)
            .unwrap_or(true)
        {
            continue;
        }

        let mut entries_buf = vec![0u8; entries_bytes_len];
        if file.read_exact(&mut entries_buf).is_err() {
            continue;
        }

        let mut next_ifd_buf = [0u8; 4];
        if file.read_exact(&mut next_ifd_buf).is_ok() {
            let next_ifd = read_u32_endian(&next_ifd_buf, little_endian) as u64;
            if next_ifd >= 8 && next_ifd < file_len {
                queue.push_back(next_ifd);
            }
        }

        let mut _new_subfile_type: Option<u32> = None;
        let mut image_width: u32 = 0;
        let mut image_length: u32 = 0;
        let mut compression: Option<u32> = None;
        let mut photometric: Option<u32> = None;
        let mut jpeg_offset: Option<u64> = None;
        let mut jpeg_len: Option<u64> = None;
        let mut strip_offsets_inline: Option<u64> = None;
        let mut strip_offsets_array: Option<(u64, u16, u32)> = None;
        let mut strip_offsets_pair: Option<[u64; 2]> = None;
        let mut strip_counts_inline: Option<u64> = None;
        let mut strip_counts_array: Option<(u64, u16, u32)> = None;
        let mut strip_counts_pair: Option<[u64; 2]> = None;
        let mut sub_ifds_to_read: Vec<(u64, u32)> = Vec::new();

        for idx in 0..entry_count {
            let base = idx * 12;
            let tag = read_u16_endian(&entries_buf[base..base + 2], little_endian);
            let field_type = read_u16_endian(&entries_buf[base + 2..base + 4], little_endian);
            let count = read_u32_endian(&entries_buf[base + 4..base + 8], little_endian);
            let val_bytes: [u8; 4] = entries_buf[base + 8..base + 12].try_into().ok()?;

            match tag {
                // NewSubfileType
                0x00FE if count == 1 => {
                    _new_subfile_type = read_inline_u32(&val_bytes, field_type, little_endian);
                }
                // ImageWidth
                0x0100 if count == 1 => {
                    image_width =
                        read_inline_u32(&val_bytes, field_type, little_endian).unwrap_or(0);
                }
                // ImageLength
                0x0101 if count == 1 => {
                    image_length =
                        read_inline_u32(&val_bytes, field_type, little_endian).unwrap_or(0);
                }
                // Compression
                0x0103 if count == 1 => {
                    compression = read_inline_u32(&val_bytes, field_type, little_endian);
                }
                // PhotometricInterpretation
                0x0106 if count == 1 => {
                    photometric = read_inline_u32(&val_bytes, field_type, little_endian);
                }
                // StripOffsets (single or multi-strip)
                0x0111 if count == 1 => {
                    strip_offsets_inline =
                        read_inline_u32(&val_bytes, field_type, little_endian).map(u64::from);
                }
                0x0111 if count > 1 && count as usize <= MAX_STRIPS => {
                    if field_type == 3 && count == 2 {
                        let a = read_u16_endian(&val_bytes[0..2], little_endian) as u64;
                        let b = read_u16_endian(&val_bytes[2..4], little_endian) as u64;
                        strip_offsets_pair = Some([a, b]);
                    } else {
                        let arr_off = read_u32_endian(&val_bytes, little_endian) as u64;
                        strip_offsets_array = Some((arr_off, field_type, count));
                    }
                }
                // StripByteCounts (single or multi-strip)
                0x0117 if count == 1 => {
                    strip_counts_inline =
                        read_inline_u32(&val_bytes, field_type, little_endian).map(u64::from);
                }
                0x0117 if count > 1 && count as usize <= MAX_STRIPS => {
                    if field_type == 3 && count == 2 {
                        let a = read_u16_endian(&val_bytes[0..2], little_endian) as u64;
                        let b = read_u16_endian(&val_bytes[2..4], little_endian) as u64;
                        strip_counts_pair = Some([a, b]);
                    } else {
                        let arr_off = read_u32_endian(&val_bytes, little_endian) as u64;
                        strip_counts_array = Some((arr_off, field_type, count));
                    }
                }
                // SubIFDs
                0x014A if (field_type == 4 || field_type == 13) && count > 0 => {
                    if count == 1 {
                        let sub_off = read_u32_endian(&val_bytes, little_endian) as u64;
                        if sub_off >= 8 && sub_off < file_len {
                            queue.push_back(sub_off);
                        }
                    } else if count as usize <= MAX_SUB_IFDS {
                        let table_off = read_u32_endian(&val_bytes, little_endian) as u64;
                        sub_ifds_to_read.push((table_off, count));
                    }
                }
                // JPEGInterchangeFormat
                0x0201 if count == 1 => {
                    jpeg_offset =
                        read_inline_u32(&val_bytes, field_type, little_endian).map(u64::from);
                }
                // JPEGInterchangeFormatLength
                0x0202 if count == 1 => {
                    jpeg_len =
                        read_inline_u32(&val_bytes, field_type, little_endian).map(u64::from);
                }
                _ => {}
            }
        }

        for (table_off, count) in sub_ifds_to_read {
            if let Some(sub_offsets) =
                read_u32_array(file, file_len, table_off, 4, count, little_endian)
            {
                for sub_off in sub_offsets {
                    if sub_off >= 8 && sub_off < file_len {
                        queue.push_back(sub_off);
                    }
                }
            }
        }

        // Handle JPEGInterchangeFormat (thumbnail/preview embedded JPEG).
        if let (Some(off), Some(len)) = (jpeg_offset, jpeg_len) {
            if len > 1024
                && len <= MAX_PREVIEW_BYTES
                && off.checked_add(len).map(|end| end <= file_len).unwrap_or(false)
            {
                candidates.push(PreviewCandidate {
                    strips: vec![(off, len)],
                    total_len: len,
                    width: image_width,
                    height: image_length,
                });
            }
        }

        // Reject RAW CFA (32803) and LinearRaw (34892) IFDs so lossless RAW sensor strips
        // are never mistaken for decodable JPEG previews.
        let is_raw_photometric = matches!(photometric, Some(32803) | Some(34892));
        if matches!(compression, Some(6 | 7)) && !is_raw_photometric {
            if let (Some(off), Some(len)) = (strip_offsets_inline, strip_counts_inline) {
                if len > 1024
                    && len <= MAX_PREVIEW_BYTES
                    && off.checked_add(len).map(|end| end <= file_len).unwrap_or(false)
                {
                    candidates.push(PreviewCandidate {
                        strips: vec![(off, len)],
                        total_len: len,
                        width: image_width,
                        height: image_length,
                    });
                }
            } else {
                let offs_opt = strip_offsets_pair
                    .map(|p| p.to_vec())
                    .or_else(|| {
                        strip_offsets_array.and_then(|(arr, ty, cnt)| {
                            read_u32_array(file, file_len, arr, ty, cnt, little_endian)
                        })
                    });
                let cnts_opt = strip_counts_pair
                    .map(|p| p.to_vec())
                    .or_else(|| {
                        strip_counts_array.and_then(|(arr, ty, cnt)| {
                            read_u32_array(file, file_len, arr, ty, cnt, little_endian)
                        })
                    });
                if let (Some(offs), Some(cnts)) = (offs_opt, cnts_opt) {
                    if offs.len() == cnts.len() {
                        let mut strips = Vec::with_capacity(offs.len());
                        let mut total_len = 0u64;
                        let mut valid = true;
                        for (o, l) in offs.into_iter().zip(cnts.into_iter()) {
                            if o.checked_add(l).map(|end| end > file_len).unwrap_or(true) {
                                valid = false;
                                break;
                            }
                            total_len = match total_len.checked_add(l) {
                                Some(t) => t,
                                None => {
                                    valid = false;
                                    break;
                                }
                            };
                            strips.push((o, l));
                        }
                        if valid && total_len > 1024 && total_len <= MAX_PREVIEW_BYTES {
                            candidates.push(PreviewCandidate {
                                strips,
                                total_len,
                                width: image_width,
                                height: image_length,
                            });
                        }
                    }
                }
            }
        }
    }

    if candidates.is_empty() {
        return None;
    }

    // Resolve dimensions & reject non-decodable (lossless) JPEGs via SOF header peek.
    let mut verified: Vec<PreviewCandidate> = Vec::with_capacity(candidates.len());
    for mut cand in candidates {
        match peek_candidate_sof(file, file_len, &cand.strips) {
            Some((sof_w, sof_h, true)) => {
                if cand.width == 0 {
                    cand.width = sof_w;
                }
                if cand.height == 0 {
                    cand.height = sof_h;
                }
                verified.push(cand);
            }
            Some((_, _, false)) => {
                // Lossless JPEG (e.g. SOF3 RAW CFA) — skip.
            }
            None => {
                // Unrecognized header or truncated; skip if it does not look like a valid JPEG.
            }
        }
    }

    if verified.is_empty() {
        return None;
    }

    // Smart tier selection:
    // 1. Prefer candidates meeting `min_preferred_width`, ordered smallest-first (width, total_len)
    //    so we avoid decoding a 40-60 MP JPEG when a 2K preview IFD exists.
    // 2. Fall back to remaining candidates ordered largest-first (width, total_len).
    verified.sort_by(|a, b| {
        let a_ok = a.width >= min_preferred_width;
        let b_ok = b.width >= min_preferred_width;
        match (a_ok, b_ok) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            (true, true) => a
                .width
                .cmp(&b.width)
                .then_with(|| a.total_len.cmp(&b.total_len)),
            (false, false) => b
                .width
                .cmp(&a.width)
                .then_with(|| b.total_len.cmp(&a.total_len)),
        }
    });

    for cand in verified {
        if let Some(buf) = read_candidate_bytes(file, file_len, &cand.strips) {
            if let Some((_, _, true)) = inspect_jpeg_sof(&buf) {
                return Some(buf);
            }
        }
    }

    None
}

pub fn extract_embedded_jpeg_from_bytes(buf: &[u8]) -> Option<Vec<u8>> {
    let length = buf.len();
    if length < 128 {
        return None;
    }

    let mut best_start: Option<usize> = None;
    let mut best_end: usize = 0;
    let mut best_size: usize = 0;

    let mut pos = 0usize;
    while pos + 4 < length {
        if buf[pos] == 0xff && buf[pos + 1] == 0xd8 && buf[pos + 2] == 0xff {
            let next_marker = buf[pos + 3];
            let valid = (0xe0..=0xef).contains(&next_marker)
                || next_marker == 0xdb
                || next_marker == 0xc0
                || next_marker == 0xc4;
            if valid {
                if let Some(end) = find_jpeg_end(buf, pos) {
                    if end > pos {
                        let size = end - pos;
                        if size > best_size && size > 1024 {
                            if let Some((_, _, true)) = inspect_jpeg_sof(&buf[pos..end]) {
                                best_start = Some(pos);
                                best_end = end;
                                best_size = size;
                            }
                        }
                        pos = end;
                        continue;
                    }
                }
            }
        }
        pos += 1;
    }

    best_start.map(|s| buf[s..best_end].to_vec())
}

fn find_jpeg_end(buf: &[u8], soi_offset: usize) -> Option<usize> {
    let mut i = soi_offset + 2;
    let len = buf.len();

    while i + 1 < len {
        if buf[i] != 0xff {
            return None;
        }
        while i < len && buf[i] == 0xff {
            i += 1;
        }
        if i >= len {
            return None;
        }
        let marker = buf[i];
        i += 1;

        if marker == 0xd9 {
            return Some(i);
        }
        if marker == 0x01 || (0xd0..=0xd8).contains(&marker) {
            continue;
        }

        if marker == 0xda {
            if i + 2 > len {
                return None;
            }
            let seg_len = u16::from_be_bytes([buf[i], buf[i + 1]]) as usize;
            i = i.checked_add(seg_len)?;
            while i + 1 < len {
                if buf[i] == 0xff {
                    let next = buf[i + 1];
                    if next == 0x00 || (0xd0..=0xd7).contains(&next) {
                        i += 2;
                        continue;
                    }
                    if next == 0xd9 {
                        return Some(i + 2);
                    }
                    if next == 0xff {
                        i += 1;
                        continue;
                    }
                    break;
                }
                i += 1;
            }
            continue;
        }

        if i + 2 > len {
            return None;
        }
        let seg_len = u16::from_be_bytes([buf[i], buf[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > len {
            return None;
        }
        i += seg_len;
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_fake_jpeg_with_sof(sof_marker: u8, width: u16, height: u16, total_len: usize) -> Vec<u8> {
        let mut jpeg = vec![
            0xff, 0xd8, // SOI
            0xff, 0xe0, 0x00, 0x10, // APP0 JFIF (len 16)
        ];
        jpeg.extend_from_slice(b"JFIF\0\x01\x01\x00\x00\x01\x00\x01\x00\x00");
        jpeg.extend_from_slice(&[
            0xff, sof_marker, // SOFn
            0x00, 0x0b, // length 11 (1 component)
            0x08, // precision
        ]);
        jpeg.extend_from_slice(&height.to_be_bytes());
        jpeg.extend_from_slice(&width.to_be_bytes());
        jpeg.extend_from_slice(&[
            0x01, // 1 component
            0x01, 0x11, 0x00,
        ]);
        jpeg.extend_from_slice(&[0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3f, 0x00]);
        jpeg.resize(total_len.saturating_sub(2), 0x42);
        jpeg.push(0xff);
        jpeg.push(0xd9);
        jpeg
    }

    fn write_ifd_entry(buf: &mut Vec<u8>, tag: u16, field_type: u16, count: u32, val: u32) {
        buf.extend_from_slice(&tag.to_le_bytes());
        buf.extend_from_slice(&field_type.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&val.to_le_bytes());
    }

    #[test]
    fn seeks_embedded_jpeg_via_tiff_ifd_past_scan_limit() {
        let fake_jpeg = make_fake_jpeg_with_sof(0xc0, 2048, 1365, 2048);

        // Place embedded JPEG at > 1 MB offset to ensure linear fallback with 4096 bytes could never see it.
        let pad_len: usize = 1024 * 1024;
        let sub_ifd_offset: u32 = 8 + 2 + 12 + 4; // 26
        let jpeg_offset: u32 = (sub_ifd_offset as usize + 2 + (12 * 2) + 4 + pad_len) as u32;

        let mut data = Vec::new();
        data.extend_from_slice(b"II");
        data.extend_from_slice(&42u16.to_le_bytes());
        data.extend_from_slice(&8u32.to_le_bytes());

        // IFD0: 1 entry (SubIFDs -> sub_ifd_offset)
        data.extend_from_slice(&1u16.to_le_bytes());
        write_ifd_entry(&mut data, 0x014A, 4, 1, sub_ifd_offset);
        data.extend_from_slice(&0u32.to_le_bytes());

        // SubIFD: 2 entries
        assert_eq!(data.len() as u32, sub_ifd_offset);
        data.extend_from_slice(&2u16.to_le_bytes());
        write_ifd_entry(&mut data, 0x0201, 4, 1, jpeg_offset);
        write_ifd_entry(&mut data, 0x0202, 4, 1, fake_jpeg.len() as u32);
        data.extend_from_slice(&0u32.to_le_bytes());

        data.resize(data.len() + pad_len, 0x00);
        assert_eq!(data.len() as u32, jpeg_offset);
        data.extend_from_slice(&fake_jpeg);

        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(&data).unwrap();
        tmp.flush().unwrap();

        let extracted = extract_embedded_jpeg_from_raw(tmp.path(), 4096)
            .expect("IFD seek should find JPEG past 4096-byte scan limit");
        assert_eq!(extracted, fake_jpeg);
    }

    #[test]
    fn rejects_lossless_cfa_and_selects_baseline_preview() {
        let lossless_cfa = make_fake_jpeg_with_sof(0xc3, 6000, 4000, 20_000);
        let baseline_preview = make_fake_jpeg_with_sof(0xc0, 2048, 1365, 4_000);

        let sub_ifd_cfa: u32 = 8 + 2 + (12 * 1) + 4; // 26
        let sub_ifd_prev: u32 = sub_ifd_cfa + 2 + (12 * 5) + 4;
        let sub_ifd_table: u32 = sub_ifd_prev + 2 + (12 * 2) + 4;
        let cfa_off: u32 = sub_ifd_table + 8;
        let prev_off: u32 = cfa_off + lossless_cfa.len() as u32;

        let mut data = Vec::new();
        data.extend_from_slice(b"II");
        data.extend_from_slice(&42u16.to_le_bytes());
        data.extend_from_slice(&8u32.to_le_bytes());

        // IFD0: SubIFDs pointing to 2 SubIFDs via table
        data.extend_from_slice(&1u16.to_le_bytes());
        write_ifd_entry(&mut data, 0x014A, 4, 2, sub_ifd_table);
        data.extend_from_slice(&0u32.to_le_bytes());

        // SubIFD 1: Lossless JPEG CFA strip (Compression=7, Photometric=32803)
        assert_eq!(data.len() as u32, sub_ifd_cfa);
        data.extend_from_slice(&5u16.to_le_bytes());
        write_ifd_entry(&mut data, 0x0100, 4, 1, 6000);
        write_ifd_entry(&mut data, 0x0103, 3, 1, 7);
        write_ifd_entry(&mut data, 0x0106, 3, 1, 32803);
        write_ifd_entry(&mut data, 0x0111, 4, 1, cfa_off);
        write_ifd_entry(&mut data, 0x0117, 4, 1, lossless_cfa.len() as u32);
        data.extend_from_slice(&0u32.to_le_bytes());

        // SubIFD 2: Valid baseline JPEG preview
        assert_eq!(data.len() as u32, sub_ifd_prev);
        data.extend_from_slice(&2u16.to_le_bytes());
        write_ifd_entry(&mut data, 0x0201, 4, 1, prev_off);
        write_ifd_entry(&mut data, 0x0202, 4, 1, baseline_preview.len() as u32);
        data.extend_from_slice(&0u32.to_le_bytes());

        assert_eq!(data.len() as u32, sub_ifd_table);
        data.extend_from_slice(&sub_ifd_cfa.to_le_bytes());
        data.extend_from_slice(&sub_ifd_prev.to_le_bytes());

        assert_eq!(data.len() as u32, cfa_off);
        data.extend_from_slice(&lossless_cfa);
        assert_eq!(data.len() as u32, prev_off);
        data.extend_from_slice(&baseline_preview);

        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(&data).unwrap();
        tmp.flush().unwrap();

        let extracted = extract_embedded_jpeg_for_width(tmp.path(), 1800, 4096)
            .expect("should skip lossless CFA and extract baseline preview");
        assert_eq!(extracted, baseline_preview);
    }

    #[test]
    fn selects_smallest_preview_meeting_min_width() {
        let thumb_320 = make_fake_jpeg_with_sof(0xc0, 320, 213, 1500);
        let prev_2048 = make_fake_jpeg_with_sof(0xc0, 2048, 1365, 3000);
        let full_6000 = make_fake_jpeg_with_sof(0xc0, 6000, 4000, 8000);

        let ifd0_size = 2 + (12 * 3) + 4;
        let sub1_off = 8 + ifd0_size as u32;
        let sub2_off = sub1_off + (2 + 12 * 3 + 4);
        let table_off = sub2_off + (2 + 12 * 3 + 4);
        let d1_off = table_off + 8;
        let d2_off = d1_off + prev_2048.len() as u32;
        let d3_off = d2_off + full_6000.len() as u32;

        let mut data = Vec::new();
        data.extend_from_slice(b"II");
        data.extend_from_slice(&42u16.to_le_bytes());
        data.extend_from_slice(&8u32.to_le_bytes());

        // IFD0: 320px thumb + SubIFDs
        data.extend_from_slice(&3u16.to_le_bytes());
        write_ifd_entry(&mut data, 0x014A, 4, 2, table_off);
        write_ifd_entry(&mut data, 0x0201, 4, 1, d3_off);
        write_ifd_entry(&mut data, 0x0202, 4, 1, thumb_320.len() as u32);
        data.extend_from_slice(&0u32.to_le_bytes());

        // SubIFD 1: 2048px preview
        assert_eq!(data.len() as u32, sub1_off);
        data.extend_from_slice(&3u16.to_le_bytes());
        write_ifd_entry(&mut data, 0x0100, 4, 1, 2048);
        write_ifd_entry(&mut data, 0x0201, 4, 1, d1_off);
        write_ifd_entry(&mut data, 0x0202, 4, 1, prev_2048.len() as u32);
        data.extend_from_slice(&0u32.to_le_bytes());

        // SubIFD 2: 6000px full JPEG
        assert_eq!(data.len() as u32, sub2_off);
        data.extend_from_slice(&3u16.to_le_bytes());
        write_ifd_entry(&mut data, 0x0100, 4, 1, 6000);
        write_ifd_entry(&mut data, 0x0201, 4, 1, d2_off);
        write_ifd_entry(&mut data, 0x0202, 4, 1, full_6000.len() as u32);
        data.extend_from_slice(&0u32.to_le_bytes());

        assert_eq!(data.len() as u32, table_off);
        data.extend_from_slice(&sub1_off.to_le_bytes());
        data.extend_from_slice(&sub2_off.to_le_bytes());

        data.extend_from_slice(&prev_2048);
        data.extend_from_slice(&full_6000);
        data.extend_from_slice(&thumb_320);

        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(&data).unwrap();
        tmp.flush().unwrap();

        let preview = extract_embedded_jpeg_for_width(tmp.path(), 1800, 4096).unwrap();
        assert_eq!(preview, prev_2048);

        let full = extract_embedded_jpeg_for_width(tmp.path(), u32::MAX, 4096).unwrap();
        assert_eq!(full, full_6000);
    }

    #[test]
    fn extracts_multi_strip_jpeg_preview() {
        let full_jpeg = make_fake_jpeg_with_sof(0xc0, 2000, 1333, 4096);
        let split = 1500usize;
        let strip1 = &full_jpeg[..split];
        let strip2 = &full_jpeg[split..];

        let sub_off: u32 = 8 + 2 + 12 + 4; // 26
        let offs_arr: u32 = sub_off + 2 + (12 * 5) + 4;
        let cnts_arr: u32 = offs_arr + 8;
        let s1_off: u32 = cnts_arr + 8;
        let s2_off: u32 = s1_off + strip1.len() as u32;

        let mut data = Vec::new();
        data.extend_from_slice(b"II");
        data.extend_from_slice(&42u16.to_le_bytes());
        data.extend_from_slice(&8u32.to_le_bytes());

        // IFD0 -> SubIFD
        data.extend_from_slice(&1u16.to_le_bytes());
        write_ifd_entry(&mut data, 0x014A, 4, 1, sub_off);
        data.extend_from_slice(&0u32.to_le_bytes());

        // SubIFD: multi-strip YCbCr JPEG (Compression=7, Photometric=6)
        assert_eq!(data.len() as u32, sub_off);
        data.extend_from_slice(&5u16.to_le_bytes());
        write_ifd_entry(&mut data, 0x0100, 4, 1, 2000);
        write_ifd_entry(&mut data, 0x0103, 3, 1, 7);
        write_ifd_entry(&mut data, 0x0106, 3, 1, 6);
        write_ifd_entry(&mut data, 0x0111, 4, 2, offs_arr);
        write_ifd_entry(&mut data, 0x0117, 4, 2, cnts_arr);
        data.extend_from_slice(&0u32.to_le_bytes());

        assert_eq!(data.len() as u32, offs_arr);
        data.extend_from_slice(&s1_off.to_le_bytes());
        data.extend_from_slice(&s2_off.to_le_bytes());

        assert_eq!(data.len() as u32, cnts_arr);
        data.extend_from_slice(&(strip1.len() as u32).to_le_bytes());
        data.extend_from_slice(&(strip2.len() as u32).to_le_bytes());

        assert_eq!(data.len() as u32, s1_off);
        data.extend_from_slice(strip1);
        assert_eq!(data.len() as u32, s2_off);
        data.extend_from_slice(strip2);

        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(&data).unwrap();
        tmp.flush().unwrap();

        let extracted = extract_embedded_jpeg_for_width(tmp.path(), 1800, 4096)
            .expect("should concatenate multi-strip JPEG preview");
        assert_eq!(extracted, full_jpeg);
    }

    #[test]
    fn extracts_raf_header_embedded_jpeg() {
        let fake_jpeg = make_fake_jpeg_with_sof(0xc0, 1600, 1067, 2048);
        let offset: u32 = 128;
        let len: u32 = fake_jpeg.len() as u32;
        let mut data = vec![0u8; offset as usize];
        data[0..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
        data[84..88].copy_from_slice(&offset.to_be_bytes());
        data[88..92].copy_from_slice(&len.to_be_bytes());
        data.extend_from_slice(&fake_jpeg);

        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(&data).unwrap();
        tmp.flush().unwrap();

        let extracted = extract_embedded_jpeg_for_width(tmp.path(), 1200, 64)
            .expect("should extract RAF preview via header offset without linear scan");
        assert_eq!(extracted, fake_jpeg);
    }

    #[test]
    fn extracts_cr3_prvw_jpeg_and_cmt1_cmt3() {
        fn make_box(btype: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let total = (8 + payload.len()) as u32;
            let mut out = Vec::with_capacity(total as usize);
            out.extend_from_slice(&total.to_be_bytes());
            out.extend_from_slice(btype);
            out.extend_from_slice(payload);
            out
        }

        let fake_jpeg = make_fake_jpeg_with_sof(0xc0, 1620, 1080, 2048);
        let mut prvw_payload = vec![0u8; 16];
        prvw_payload.extend_from_slice(&fake_jpeg);
        let prvw_box = make_box(b"PRVW", &prvw_payload);

        let fake_cmt1 = b"II*\0\x08\0\0\0\x00\x00\x00\x00\x00\x00";
        let cmt1_box = make_box(b"CMT1", fake_cmt1);
        let fake_cmt3 = b"II*\0\x08\0\0\0\x01\x00\x26\x00\x03\x00\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00";
        let cmt3_box = make_box(b"CMT3", fake_cmt3);

        let mut uuid_payload = Vec::new();
        uuid_payload.extend_from_slice(&CANON_CR3_UUID);
        uuid_payload.extend_from_slice(&cmt1_box);
        uuid_payload.extend_from_slice(&cmt3_box);
        let uuid_box = make_box(b"uuid", &uuid_payload);
        let moov_box = make_box(b"moov", &uuid_box);

        let mut ftyp_payload = Vec::new();
        ftyp_payload.extend_from_slice(b"crx ");
        ftyp_payload.extend_from_slice(&1u32.to_be_bytes());
        ftyp_payload.extend_from_slice(b"crx isom");
        let ftyp_box = make_box(b"ftyp", &ftyp_payload);

        let mut file_bytes = Vec::new();
        file_bytes.extend_from_slice(&ftyp_box);
        file_bytes.extend_from_slice(&moov_box);
        file_bytes.extend_from_slice(&prvw_box);

        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(&file_bytes).unwrap();
        tmp.flush().unwrap();

        let extracted = extract_embedded_jpeg_for_width(tmp.path(), 1200, 64)
            .expect("should extract CR3 PRVW JPEG");
        assert_eq!(extracted, fake_jpeg);

        assert_eq!(
            extract_cr3_exif_tiff_bytes(tmp.path()).as_deref(),
            Some(fake_cmt1.as_slice())
        );
        assert_eq!(
            extract_cr3_makernote_bytes(tmp.path()).as_deref(),
            Some(fake_cmt3.as_slice())
        );
    }
}

const CANON_CR3_UUID: [u8; 16] = [
    0x85, 0xc0, 0xb6, 0x87, 0x82, 0x0f, 0x11, 0xe0, 0x81, 0x11, 0xf4, 0xce, 0x46, 0x2b, 0x6a, 0x48,
];

fn extract_embedded_jpeg_via_raf_header(file: &mut File, file_len: u64) -> Option<Vec<u8>> {
    if file_len < 96 {
        return None;
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut header = [0u8; 96];
    file.read_exact(&mut header).ok()?;
    if &header[0..16] != b"FUJIFILMCCD-RAW " {
        return None;
    }
    let offset = u32::from_be_bytes([header[84], header[85], header[86], header[87]]) as u64;
    let length = u32::from_be_bytes([header[88], header[89], header[90], header[91]]) as u64;
    if length < 1024 || length > MAX_PREVIEW_BYTES || offset.checked_add(length)? > file_len {
        return None;
    }
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![0u8; length as usize];
    file.read_exact(&mut buf).ok()?;
    if buf.len() >= 4 && buf[0] == 0xff && buf[1] == 0xd8 {
        Some(buf)
    } else {
        None
    }
}

fn is_cr3_header(file: &mut File, file_len: u64) -> bool {
    if file_len < 16 {
        return false;
    }
    if file.seek(SeekFrom::Start(0)).is_err() {
        return false;
    }
    let mut hdr = [0u8; 12];
    if file.read_exact(&mut hdr).is_err() {
        return false;
    }
    &hdr[4..8] == b"ftyp" && &hdr[8..12] == b"crx "
}

fn read_box_header(file: &mut File, pos: u64, end: u64) -> Option<([u8; 4], u64, u64)> {
    if pos.checked_add(8)? > end {
        return None;
    }
    file.seek(SeekFrom::Start(pos)).ok()?;
    let mut hdr = [0u8; 8];
    file.read_exact(&mut hdr).ok()?;
    let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
    let btype = [hdr[4], hdr[5], hdr[6], hdr[7]];
    if size32 == 1 {
        if pos.checked_add(16)? > end {
            return None;
        }
        let mut ext = [0u8; 8];
        file.read_exact(&mut ext).ok()?;
        let size64 = u64::from_be_bytes(ext);
        if size64 < 16 {
            return None;
        }
        let box_end = pos.checked_add(size64)?;
        if box_end > end {
            return None;
        }
        Some((btype, pos + 16, box_end))
    } else if size32 == 0 {
        Some((btype, pos + 8, end))
    } else {
        if size32 < 8 {
            return None;
        }
        let box_end = pos.checked_add(size32)?;
        if box_end > end {
            return None;
        }
        Some((btype, pos + 8, box_end))
    }
}

fn collect_cr3_jpeg_candidates(
    file: &mut File,
    start: u64,
    end: u64,
    depth: u8,
    out: &mut Vec<(u64, u64, u32, u32)>,
) {
    if depth > 4 {
        return;
    }
    let mut pos = start;
    while pos + 8 <= end {
        let Some((btype, payload_start, box_end)) = read_box_header(file, pos, end) else {
            break;
        };
        if &btype == b"moov" {
            collect_cr3_jpeg_candidates(file, payload_start, box_end, depth + 1, out);
        } else if &btype == b"uuid" && payload_start + 16 <= box_end {
            if file.seek(SeekFrom::Start(payload_start)).is_ok() {
                let mut uuid = [0u8; 16];
                if file.read_exact(&mut uuid).is_ok() && uuid == CANON_CR3_UUID {
                    collect_cr3_jpeg_candidates(file, payload_start + 16, box_end, depth + 1, out);
                }
            }
        } else if &btype == b"PRVW" || &btype == b"THMB" {
            let payload_len = box_end.saturating_sub(payload_start);
            if payload_len >= 1024 && payload_len <= MAX_PREVIEW_BYTES {
                let peek_len = payload_len.min(SOF_PEEK_BYTES as u64) as usize;
                if file.seek(SeekFrom::Start(payload_start)).is_ok() {
                    let mut peek = vec![0u8; peek_len];
                    if file.read_exact(&mut peek).is_ok() {
                        let scan_lim = peek.len().min(64);
                        for off in 0..scan_lim.saturating_sub(1) {
                            if peek[off] == 0xff && peek[off + 1] == 0xd8 {
                                if let Some((w, h, ok)) = inspect_jpeg_sof(&peek[off..]) {
                                    if ok {
                                        let jpeg_start = payload_start + off as u64;
                                        let jpeg_len = box_end.saturating_sub(jpeg_start);
                                        out.push((jpeg_start, jpeg_len, w, h));
                                    }
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
        if box_end <= pos {
            break;
        }
        pos = box_end;
    }
}

fn extract_embedded_jpeg_via_cr3_boxes(
    file: &mut File,
    file_len: u64,
    min_preferred_width: u32,
) -> Option<Vec<u8>> {
    if !is_cr3_header(file, file_len) {
        return None;
    }
    let mut cands = Vec::new();
    collect_cr3_jpeg_candidates(file, 0, file_len, 0, &mut cands);
    if cands.is_empty() {
        return None;
    }
    let chosen = cands
        .iter()
        .filter(|c| c.2 >= min_preferred_width)
        .min_by_key(|c| (c.2 as u64).saturating_mul(c.3 as u64))
        .or_else(|| {
            cands
                .iter()
                .max_by_key(|c| (c.2 as u64).saturating_mul(c.3 as u64))
        })?;
    let (start, len, _, _) = *chosen;
    if len > MAX_PREVIEW_BYTES || start.checked_add(len)? > file_len {
        return None;
    }
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = vec![0u8; len as usize];
    file.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn find_cr3_canon_box(file: &mut File, start: u64, end: u64, target: &[u8; 4], depth: u8) -> Option<Vec<u8>> {
    if depth > 4 {
        return None;
    }
    let mut pos = start;
    while pos + 8 <= end {
        let (btype, payload_start, box_end) = read_box_header(file, pos, end)?;
        if &btype == target {
            let len = box_end.saturating_sub(payload_start);
            if len == 0 || len > 4 * 1024 * 1024 {
                return None;
            }
            file.seek(SeekFrom::Start(payload_start)).ok()?;
            let mut buf = vec![0u8; len as usize];
            file.read_exact(&mut buf).ok()?;
            return Some(buf);
        }
        if &btype == b"moov" {
            if let Some(found) = find_cr3_canon_box(file, payload_start, box_end, target, depth + 1) {
                return Some(found);
            }
        } else if &btype == b"uuid" && payload_start + 16 <= box_end {
            file.seek(SeekFrom::Start(payload_start)).ok()?;
            let mut uuid = [0u8; 16];
            if file.read_exact(&mut uuid).is_ok() && uuid == CANON_CR3_UUID {
                if let Some(found) =
                    find_cr3_canon_box(file, payload_start + 16, box_end, target, depth + 1)
                {
                    return Some(found);
                }
            }
        }
        if box_end <= pos {
            break;
        }
        pos = box_end;
    }
    None
}

/// Extracts Canon CR3 EXIF TIFF payload (`CMT1`, falling back to `CMT2`) inside `moov/uuid`.
pub fn extract_cr3_exif_tiff_bytes(path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    if !is_cr3_header(&mut file, file_len) {
        return None;
    }
    find_cr3_canon_box(&mut file, 0, file_len, b"CMT1", 0)
        .or_else(|| find_cr3_canon_box(&mut file, 0, file_len, b"CMT2", 0))
}

/// Extracts Canon CR3 MakerNote TIFF payload (`CMT3`) inside `moov/uuid`.
pub fn extract_cr3_makernote_bytes(path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    if !is_cr3_header(&mut file, file_len) {
        return None;
    }
    find_cr3_canon_box(&mut file, 0, file_len, b"CMT3", 0)
}

/// Extracts Adobe XMP UUID box bytes from a Canon CR3 file if present.
pub fn extract_cr3_xmp_bytes(path: &Path) -> Option<Vec<u8>> {
    const XMP_UUID: [u8; 16] = [
        0xbe, 0x7a, 0xcf, 0xcb, 0x97, 0xa9, 0x42, 0xe8, 0x9c, 0x71, 0x99, 0x94, 0x91, 0xe3, 0xaf,
        0xac,
    ];
    let mut file = File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    if !is_cr3_header(&mut file, file_len) {
        return None;
    }
    let mut pos = 0u64;
    while pos + 8 <= file_len {
        let (btype, payload_start, box_end) = read_box_header(&mut file, pos, file_len)?;
        if &btype == b"uuid" && payload_start + 16 <= box_end {
            file.seek(SeekFrom::Start(payload_start)).ok()?;
            let mut uuid = [0u8; 16];
            if file.read_exact(&mut uuid).is_ok() && uuid == XMP_UUID {
                let len = box_end.saturating_sub(payload_start + 16);
                if len > 0 && len <= 2 * 1024 * 1024 {
                    let mut buf = vec![0u8; len as usize];
                    file.read_exact(&mut buf).ok()?;
                    return Some(buf);
                }
            }
        }
        if box_end <= pos {
            break;
        }
        pos = box_end;
    }
    None
}
