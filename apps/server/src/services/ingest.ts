import crypto from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';
import {
  AppConfig,
  IngestCandidatePhoto,
  IngestDateGroup,
  IngestDevice,
  IngestRequest,
  IngestResult,
  IngestScanResult,
} from '@eridani/shared';
import { parseAndValidateAlbumId, resolveAlbumPath } from '../config.js';
import { readExifSummary } from './exif.js';
import {
  classifyFileKind,
  extractLogicalStem,
  scanLocalRoot,
  scanNasRoot,
} from './scanner.js';

interface DiscoveredFile {
  name: string;
  absolutePath: string;
  dirPath: string;
  size: number;
  mtimeMs: number;
  kind: 'raw' | 'jpeg' | 'image' | 'video' | 'rrdata' | 'xmp' | 'other';
}

async function walkMediaFiles(rootDir: string, depth = 0): Promise<DiscoveredFile[]> {
  if (depth > 4) return [];
  let entries;
  try {
    entries = await fs.readdir(rootDir, { withFileTypes: true });
  } catch {
    return [];
  }

  const out: DiscoveredFile[] = [];
  for (const entry of entries) {
    if (entry.name.startsWith('.') || entry.name === 'System Volume Information') continue;
    const full = path.join(rootDir, entry.name);
    if (entry.isDirectory()) {
      const nested = await walkMediaFiles(full, depth + 1);
      out.push(...nested);
    } else if (entry.isFile()) {
      const kind = classifyFileKind(entry.name);
      if (kind === 'other') continue;
      try {
        const stat = await fs.stat(full);
        out.push({
          name: entry.name,
          absolutePath: full,
          dirPath: rootDir,
          size: stat.size,
          mtimeMs: stat.mtimeMs,
          kind,
        });
      } catch {
        // skip
      }
    }
  }
  return out;
}

/**
 * Builds a signature map of already-archived files ("LOWER_FILENAME|SIZE" -> albumId)
 * across both Local Mac archive and reachable NAS archive so re-imports are detected accurately.
 */
async function buildImportedSignatureIndex(config: AppConfig): Promise<Map<string, string>> {
  const index = new Map<string, string>();
  const [localAlbums, nasScan] = await Promise.all([
    scanLocalRoot(config.localRoot, config.categories),
    scanNasRoot(config),
  ]);

  for (const [albumId, album] of nasScan.albums) {
    for (const f of album.files) {
      index.set(`${path.posix.basename(f.name).toLowerCase()}|${f.size}`, albumId);
    }
  }
  for (const [albumId, album] of localAlbums) {
    for (const f of album.files) {
      index.set(`${path.posix.basename(f.name).toLowerCase()}|${f.size}`, albumId);
    }
  }
  return index;
}

function toDateParts(isoOrMs: string | number): { date: string; compact: string } {
  const d = typeof isoOrMs === 'string' ? new Date(isoOrMs) : new Date(isoOrMs);
  if (Number.isNaN(d.getTime())) {
    const now = new Date();
    const y = now.getFullYear();
    const m = String(now.getMonth() + 1).padStart(2, '0');
    const day = String(now.getDate()).padStart(2, '0');
    return { date: `${y}-${m}-${day}`, compact: `${y}${m}${day}` };
  }
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, '0');
  const day = String(d.getDate()).padStart(2, '0');
  return { date: `${y}-${m}-${day}`, compact: `${y}${m}${day}` };
}

export async function scanIngestDevice(
  config: AppConfig,
  device: IngestDevice,
): Promise<IngestScanResult> {
  const scanRoot = device.hasDcim ? path.join(device.mountPath, 'DCIM') : device.mountPath;
  const [discovered, importedIndex] = await Promise.all([
    walkMediaFiles(scanRoot),
    buildImportedSignatureIndex(config),
  ]);

  // Group files in the same directory by logical stem (e.g., L1001234.DNG + L1001234.JPG)
  const unitMap = new Map<string, { stem: string; dirPath: string; files: DiscoveredFile[] }>();
  for (const f of discovered) {
    const stem = extractLogicalStem(f.name);
    const key = `${f.dirPath}::${stem.toLowerCase()}`;
    let entry = unitMap.get(key);
    if (!entry) {
      entry = { stem, dirPath: f.dirPath, files: [] };
      unitMap.set(key, entry);
    }
    entry.files.push(f);
  }

  const candidates: IngestCandidatePhoto[] = [];

  for (const grp of unitMap.values()) {
    const primary =
      grp.files.find((f) => f.kind === 'jpeg') ??
      grp.files.find((f) => f.kind === 'raw') ??
      grp.files.find((f) => f.kind === 'image') ??
      grp.files[0];
    if (!primary) continue;

    const exif = await readExifSummary(primary.absolutePath, primary.size, primary.mtimeMs);
    const dateParts = toDateParts(exif.capturedAt ?? primary.mtimeMs);

    let existingAlbumId: string | undefined;
    let allImported = true;
    for (const f of grp.files) {
      if (f.kind === 'rrdata' || f.kind === 'xmp') continue;
      const found = importedIndex.get(`${f.name.toLowerCase()}|${f.size}`);
      if (found) {
        existingAlbumId = found;
      } else {
        allImported = false;
      }
    }

    const totalBytes = grp.files.reduce((sum, f) => sum + f.size, 0);
    const id = crypto
      .createHash('sha1')
      .update(`${grp.dirPath}/${grp.stem}`)
      .digest('hex')
      .slice(0, 14);

    candidates.push({
      id,
      stem: grp.stem,
      sourceDir: path.relative(device.mountPath, grp.dirPath) || '.',
      files: grp.files.map((f) => ({
        name: f.name,
        absolutePath: f.absolutePath,
        size: f.size,
        mtimeMs: f.mtimeMs,
        kind: f.kind,
      })),
      capturedDate: dateParts.date,
      capturedDateCompact: dateParts.compact,
      capturedAt: exif.capturedAt,
      totalBytes,
      alreadyImported: allImported && Boolean(existingAlbumId),
      existingAlbumId,
      previewPath: primary.absolutePath,
    });
  }

  candidates.sort((a, b) => a.stem.localeCompare(b.stem));

  const groupsMap = new Map<string, IngestDateGroup>();
  for (const photo of candidates) {
    let g = groupsMap.get(photo.capturedDate);
    if (!g) {
      g = {
        date: photo.capturedDate,
        dateCompact: photo.capturedDateCompact,
        photoCount: 0,
        newCount: 0,
        alreadyImportedCount: 0,
        totalBytes: 0,
        photos: [],
      };
      groupsMap.set(photo.capturedDate, g);
    }
    g.photos.push(photo);
    g.photoCount += 1;
    g.totalBytes += photo.totalBytes;
    if (photo.alreadyImported) g.alreadyImportedCount += 1;
    else g.newCount += 1;
  }

  const groups = Array.from(groupsMap.values()).sort((a, b) => b.date.localeCompare(a.date));

  return {
    device,
    totalPhotos: candidates.length,
    newPhotos: candidates.filter((p) => !p.alreadyImported).length,
    alreadyImportedPhotos: candidates.filter((p) => p.alreadyImported).length,
    totalBytes: candidates.reduce((s, p) => s + p.totalBytes, 0),
    groups,
  };
}

export async function runIngest(
  config: AppConfig,
  device: IngestDevice,
  request: IngestRequest,
): Promise<IngestResult> {
  const albumId = `${request.category}/${request.year}/${request.albumFolderName.trim()}`;
  const { normalizedId } = parseAndValidateAlbumId(albumId);
  const destinationPath = resolveAlbumPath(config.localRoot, normalizedId);

  const scan = await scanIngestDevice(config, device);
  const byId = new Map<string, IngestCandidatePhoto>();
  for (const group of scan.groups) {
    for (const p of group.photos) byId.set(p.id, p);
  }

  await fs.mkdir(destinationPath, { recursive: true });

  let copiedFiles = 0;
  let copiedPhotos = 0;
  let skippedPhotos = 0;
  let bytesCopied = 0;
  const errors: string[] = [];

  for (const photoId of request.photoIds) {
    const candidate = byId.get(photoId);
    if (!candidate) continue;
    if (request.skipAlreadyImported && candidate.alreadyImported) {
      skippedPhotos += 1;
      continue;
    }

    let photoCopiedAny = false;
    for (const f of candidate.files) {
      const targetFile = path.join(destinationPath, f.name);
      try {
        // Avoid clobbering an identical existing file
        try {
          const existing = await fs.stat(targetFile);
          if (existing.size === f.size) {
            continue;
          }
        } catch {
          // Target doesn't exist yet — good
        }

        await fs.copyFile(f.absolutePath, targetFile);
        // Preserve original file timestamp so EXIF/rsync mtime stay accurate
        const mtimeDate = new Date(f.mtimeMs);
        await fs.utimes(targetFile, mtimeDate, mtimeDate);
        copiedFiles += 1;
        bytesCopied += f.size;
        photoCopiedAny = true;
      } catch (err) {
        errors.push(`Failed to copy ${f.name}: ${err instanceof Error ? err.message : String(err)}`);
      }
    }

    if (photoCopiedAny) copiedPhotos += 1;
    else skippedPhotos += 1;
  }

  return {
    albumId: normalizedId,
    destinationPath,
    copiedFiles,
    copiedPhotos,
    skippedPhotos,
    bytesCopied,
    errors,
  };
}
