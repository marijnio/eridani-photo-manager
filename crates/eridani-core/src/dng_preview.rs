use std::fs::File;
use std::io::Read;
use std::path::Path;

pub const DEFAULT_MAX_BYTES_TO_SCAN: usize = 16 * 1024 * 1024;

/// Extracts the largest embedded JPEG preview (SOI 0xFFD8 .. EOI 0xFFD9)
/// from a DNG or TIFF-based RAW file without spawning external tools.
pub fn extract_embedded_jpeg_from_raw(path: &Path, max_bytes_to_scan: usize) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let length = (meta.len() as usize).min(max_bytes_to_scan);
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
