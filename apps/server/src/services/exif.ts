import fs from 'node:fs/promises';
import path from 'node:path';
import exifr from 'exifr';
import { ExifSummary } from '@eridani/shared';
import { getCacheDir } from '../config.js';

interface ExifCacheEntry {
  size: number;
  mtimeMs: number;
  summary: ExifSummary;
}

let memoryCache: Record<string, ExifCacheEntry> | null = null;
let flushTimer: NodeJS.Timeout | null = null;

async function ensureLoaded(): Promise<Record<string, ExifCacheEntry>> {
  if (memoryCache) return memoryCache;
  const cacheFile = path.join(getCacheDir(), 'exif-cache.json');
  try {
    const raw = await fs.readFile(cacheFile, 'utf8');
    memoryCache = JSON.parse(raw) as Record<string, ExifCacheEntry>;
  } catch {
    memoryCache = {};
  }
  return memoryCache;
}

function scheduleFlush(): void {
  if (flushTimer) return;
  flushTimer = setTimeout(async () => {
    flushTimer = null;
    if (!memoryCache) return;
    try {
      const dir = getCacheDir();
      await fs.mkdir(dir, { recursive: true });
      const cacheFile = path.join(dir, 'exif-cache.json');
      await fs.writeFile(cacheFile, JSON.stringify(memoryCache), 'utf8');
    } catch {
      // Cache is disposable; ignore flush failures
    }
  }, 500);
}

export function resetExifMemoryCache(): void {
  memoryCache = null;
}

function formatShutterSpeed(exposureTime?: number): string | undefined {
  if (!exposureTime || exposureTime <= 0) return undefined;
  if (exposureTime >= 1) return `${Number(exposureTime.toFixed(1))}s`;
  const denom = Math.round(1 / exposureTime);
  return `1/${denom}s`;
}

async function readHeaderBuffer(filePath: string, maxBytes: number): Promise<Buffer> {
  const handle = await fs.open(filePath, 'r');
  try {
    const stat = await handle.stat();
    const length = Math.min(stat.size, maxBytes);
    if (length === 0) return Buffer.alloc(0);
    const buf = Buffer.allocUnsafe(length);
    const { bytesRead } = await handle.read(buf, 0, length, 0);
    return bytesRead === length ? buf : buf.subarray(0, bytesRead);
  } finally {
    await handle.close();
  }
}

export async function readExifSummary(
  filePath: string,
  size: number,
  mtimeMs: number,
): Promise<ExifSummary> {
  const cache = await ensureLoaded();
  const cached = cache[filePath];
  if (cached && cached.size === size && Math.abs(cached.mtimeMs - mtimeMs) < 1000) {
    return cached.summary;
  }

  let summary: ExifSummary = {};
  try {
    const buffer = await readHeaderBuffer(filePath, 2 * 1024 * 1024);
    const data = await exifr.parse(buffer, {
      tiff: true,
      exif: true,
      gps: false,
      xmp: false,
      pick: [
        'DateTimeOriginal',
        'CreateDate',
        'Make',
        'Model',
        'LensModel',
        'FocalLength',
        'FNumber',
        'ExposureTime',
        'ISO',
        'ExifImageWidth',
        'ExifImageHeight',
        'ImageWidth',
        'ImageHeight',
      ],
    });

    if (data) {
      const dt = data.DateTimeOriginal ?? data.CreateDate;
      summary = {
        capturedAt: dt instanceof Date && !Number.isNaN(dt.getTime()) ? dt.toISOString() : undefined,
        cameraMake: typeof data.Make === 'string' ? data.Make.trim() : undefined,
        cameraModel: typeof data.Model === 'string' ? data.Model.trim() : undefined,
        lensModel: typeof data.LensModel === 'string' ? data.LensModel.trim() : undefined,
        focalLength:
          typeof data.FocalLength === 'number' ? `${Math.round(data.FocalLength)}mm` : undefined,
        aperture:
          typeof data.FNumber === 'number' ? `f/${Number(data.FNumber.toFixed(1))}` : undefined,
        shutterSpeed:
          typeof data.ExposureTime === 'number'
            ? formatShutterSpeed(data.ExposureTime)
            : undefined,
        iso: typeof data.ISO === 'number' ? data.ISO : undefined,
        width: data.ExifImageWidth ?? data.ImageWidth,
        height: data.ExifImageHeight ?? data.ImageHeight,
      };
    }
  } catch {
    // Non-EXIF files (e.g., stripped PNGs/scans) are fine
  }

  cache[filePath] = { size, mtimeMs, summary };
  scheduleFlush();
  return summary;
}
