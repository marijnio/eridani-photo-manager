import fs from 'node:fs/promises';

/**
 * Extracts the largest embedded JPEG preview (SOI 0xFFD8 .. EOI 0xFFD9)
 * from a DNG or TIFF-based RAW file without spawning external tools.
 *
 * Works fast by scanning JPEG Start-of-Image markers and walking JPEG segments
 * accurately to find the true End-of-Image marker.
 */
export async function extractEmbeddedJpegFromRaw(
  filePath: string,
  maxBytesToScan = 16 * 1024 * 1024,
): Promise<Buffer | null> {
  const handle = await fs.open(filePath, 'r');
  try {
    const stat = await handle.stat();
    const length = Math.min(stat.size, maxBytesToScan);
    if (length < 128) return null;

    const buf = Buffer.allocUnsafe(length);
    await handle.read(buf, 0, length, 0);

    let bestStart = -1;
    let bestEnd = -1;
    let bestSize = 0;

    let pos = 0;
    while (pos < length - 4) {
      // Look for JPEG SOI (FF D8) followed by a valid marker (FF E0..EF, FF DB, FF C0, FF C4)
      if (buf[pos] === 0xff && buf[pos + 1] === 0xd8 && buf[pos + 2] === 0xff) {
        const nextMarker = buf[pos + 3];
        if (
          (nextMarker >= 0xe0 && nextMarker <= 0xef) ||
          nextMarker === 0xdb ||
          nextMarker === 0xc0 ||
          nextMarker === 0xc4
        ) {
          const end = findJpegEnd(buf, pos);
          if (end > pos) {
            const size = end - pos;
            if (size > bestSize && size > 1024) {
              bestStart = pos;
              bestEnd = end;
              bestSize = size;
            }
            pos = end;
            continue;
          }
        }
      }
      pos += 1;
    }

    if (bestStart >= 0 && bestEnd > bestStart) {
      return Buffer.from(buf.subarray(bestStart, bestEnd));
    }
    return null;
  } finally {
    await handle.close();
  }
}

function findJpegEnd(buf: Buffer, soiOffset: number): number {
  let i = soiOffset + 2;
  const len = buf.length;

  while (i < len - 1) {
    if (buf[i] !== 0xff) {
      return -1;
    }
    // Skip fill bytes 0xFF
    while (i < len && buf[i] === 0xff) i++;
    if (i >= len) return -1;

    const marker = buf[i];
    i++;

    // EOI
    if (marker === 0xd9) {
      return i;
    }
    // Standalone markers (RST0..RST7, TEM, SOI)
    if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd8)) {
      continue;
    }

    // Start of Scan: entropy-coded data follows until next non-stuffed marker
    if (marker === 0xda) {
      if (i + 2 > len) return -1;
      const segLen = buf.readUInt16BE(i);
      i += segLen;
      while (i < len - 1) {
        if (buf[i] === 0xff) {
          const next = buf[i + 1];
          if (next === 0x00) {
            i += 2; // byte-stuffed 0xFF
            continue;
          }
          if (next >= 0xd0 && next <= 0xd7) {
            i += 2; // restart marker
            continue;
          }
          if (next === 0xd9) {
            return i + 2; // EOI found
          }
          if (next === 0xff) {
            i += 1;
            continue;
          }
          // Another marker inside/after scan
          break;
        }
        i++;
      }
      continue;
    }

    // Standard variable-length segment
    if (i + 2 > len) return -1;
    const segLen = buf.readUInt16BE(i);
    if (segLen < 2 || i + segLen > len) return -1;
    i += segLen;
  }

  return -1;
}
