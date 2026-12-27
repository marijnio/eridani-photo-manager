use std::collections::{HashSet, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const DEFAULT_MAX_BYTES_TO_SCAN: usize = 16 * 1024 * 1024;
const MAX_IFD_VISITS: usize = 32;
const MAX_PREVIEW_BYTES: u64 = 32 * 1024 * 1024;

/// Extracts the largest embedded JPEG preview (SOI 0xFFD8 .. EOI 0xFFD9)
/// from a DNG or TIFF-based RAW file without spawning external tools.
/// Prefers direct TIFF/DNG IFD seek (~10x less I/O) and falls back to linear scan.
pub fn extract_embedded_jpeg_from_raw(path: &Path, max_bytes_to_scan: usize) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let file_len = meta.len();
    if file_len < 128 {
        return None;
    }

    if let Some(jpeg) = extract_embedded_jpeg_via_tiff_ifd(&mut file, file_len) {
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

fn extract_embedded_jpeg_via_tiff_ifd(file: &mut File, file_len: u64) -> Option<Vec<u8>> {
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

    let mut best_offset: Option<u64> = None;
    let mut best_len: u64 = 0;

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

        let mut jpeg_offset: Option<u64> = None;
        let mut jpeg_len: Option<u64> = None;
        let mut compression: Option<u32> = None;
        let mut strip_offset: Option<u64> = None;
        let mut strip_count: Option<u64> = None;
        let mut sub_ifds_to_read: Vec<(u64, u32)> = Vec::new();

        for idx in 0..entry_count {
            let base = idx * 12;
            let tag = read_u16_endian(&entries_buf[base..base + 2], little_endian);
            let field_type = read_u16_endian(&entries_buf[base + 2..base + 4], little_endian);
            let count = read_u32_endian(&entries_buf[base + 4..base + 8], little_endian);
            let val_bytes: [u8; 4] = entries_buf[base + 8..base + 12].try_into().ok()?;

            match tag {
                // Compression
                0x0103 if count == 1 => {
                    compression = read_inline_u32(&val_bytes, field_type, little_endian);
                }
                // StripOffsets (single strip)
                0x0111 if count == 1 => {
                    strip_offset =
                        read_inline_u32(&val_bytes, field_type, little_endian).map(u64::from);
                }
                // StripByteCounts (single strip)
                0x0117 if count == 1 => {
                    strip_count =
                        read_inline_u32(&val_bytes, field_type, little_endian).map(u64::from);
                }
                // SubIFDs
                0x014A if (field_type == 4 || field_type == 13) && count > 0 => {
                    if count == 1 {
                        let sub_off = read_u32_endian(&val_bytes, little_endian) as u64;
                        if sub_off >= 8 && sub_off < file_len {
                            queue.push_back(sub_off);
                        }
                    } else if count <= 16 {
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
            let byte_len = (count as usize) * 4;
            if table_off
                .checked_add(byte_len as u64)
                .map(|end| end <= file_len)
                .unwrap_or(false)
                && file.seek(SeekFrom::Start(table_off)).is_ok()
            {
                let mut raw = vec![0u8; byte_len];
                if file.read_exact(&mut raw).is_ok() {
                    for chunk in raw.as_chunks::<4>().0 {
                        let sub_off = read_u32_endian(chunk, little_endian) as u64;
                        if sub_off >= 8 && sub_off < file_len {
                            queue.push_back(sub_off);
                        }
                    }
                }
            }
        }

        let mut consider = |off: u64, len: u64| {
            if len > 1024
                && len <= MAX_PREVIEW_BYTES
                && len > best_len
                && off.checked_add(len).map(|end| end <= file_len).unwrap_or(false)
            {
                best_offset = Some(off);
                best_len = len;
            }
        };

        if let (Some(off), Some(len)) = (jpeg_offset, jpeg_len) {
            consider(off, len);
        }
        if matches!(compression, Some(6 | 7)) {
            if let (Some(off), Some(len)) = (strip_offset, strip_count) {
                consider(off, len);
            }
        }
    }

    let (off, len) = (best_offset?, best_len);
    file.seek(SeekFrom::Start(off)).ok()?;
    let mut buf = vec![0u8; len as usize];
    file.read_exact(&mut buf).ok()?;
    if buf.len() >= 4 && buf[0] == 0xff && buf[1] == 0xd8 {
        Some(buf)
    } else {
        None
    }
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
                            best_start = Some(pos);
                            best_end = end;
                            best_size = size;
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

    #[test]
    fn seeks_embedded_jpeg_via_tiff_ifd_past_scan_limit() {
        let mut fake_jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
        fake_jpeg.extend_from_slice(b"JFIF\0\x01\x01\x00\x00\x01\x00\x01\x00\x00");
        fake_jpeg.resize(2048, 0x42);
        fake_jpeg.push(0xff);
        fake_jpeg.push(0xd9);

        // Place embedded JPEG at > 1 MB offset to ensure linear fallback with 4096 bytes could never see it.
        let pad_len: usize = 1024 * 1024;
        let sub_ifd_offset: u32 = 8 + 2 + 12 + 4; // 26
        let jpeg_offset: u32 = (sub_ifd_offset as usize + 2 + (12 * 2) + 4 + pad_len) as u32;

        let mut data = Vec::new();
        // TIFF header (LE, magic 42, IFD0 = 8)
        data.extend_from_slice(b"II");
        data.extend_from_slice(&42u16.to_le_bytes());
        data.extend_from_slice(&8u32.to_le_bytes());

        // IFD0: 1 entry (SubIFDs -> sub_ifd_offset)
        data.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(&0x014Au16.to_le_bytes()); // SubIFDs
        data.extend_from_slice(&4u16.to_le_bytes()); // LONG
        data.extend_from_slice(&1u32.to_le_bytes()); // count
        data.extend_from_slice(&sub_ifd_offset.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes()); // next IFD

        // SubIFD: 2 entries (JPEGInterchangeFormat + JPEGInterchangeFormatLength)
        assert_eq!(data.len() as u32, sub_ifd_offset);
        data.extend_from_slice(&2u16.to_le_bytes());
        data.extend_from_slice(&0x0201u16.to_le_bytes());
        data.extend_from_slice(&4u16.to_le_bytes());
        data.extend_from_slice(&1u32.to_le_bytes());
        data.extend_from_slice(&jpeg_offset.to_le_bytes());

        data.extend_from_slice(&0x0202u16.to_le_bytes());
        data.extend_from_slice(&4u16.to_le_bytes());
        data.extend_from_slice(&1u32.to_le_bytes());
        data.extend_from_slice(&(fake_jpeg.len() as u32).to_le_bytes());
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
}
