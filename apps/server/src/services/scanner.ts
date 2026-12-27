import fs from 'node:fs/promises';
import path from 'node:path';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import {
  AlbumDetail,
  AlbumSummary,
  AlbumSyncStatus,
  AppConfig,
  FileEntryMeta,
  PHOTO_CATEGORIES,
  PhotoCategory,
  PhotoUnit,
} from '@eridani/shared';
import { parseAndValidateAlbumId, resolveAlbumPath } from '../config.js';
import { readExifSummary } from './exif.js';
import { mergeSidecarMetadata, readRrdataMetadata, readXmpFile } from './xmp.js';

const execFileAsync = promisify(execFile);

const RAW_EXTS = new Set([
  '.dng',
  '.arw',
  '.cr2',
  '.cr3',
  '.nef',
  '.raf',
  '.orf',
  '.rw2',
  '.pef',
  '.srw',
]);
const JPEG_EXTS = new Set(['.jpg', '.jpeg']);
const OTHER_IMAGE_EXTS = new Set(['.png', '.tif', '.tiff', '.heic', '.webp']);
const VIDEO_EXTS = new Set(['.mov', '.mp4', '.m4v', '.avi']);

export function classifyFileKind(filename: string): FileEntryMeta['kind'] {
  const lower = filename.toLowerCase();
  if (lower.endsWith('.rrdata')) return 'rrdata';
  if (lower.endsWith('.xmp')) return 'xmp';
  const ext = path.extname(lower);
  if (RAW_EXTS.has(ext)) return 'raw';
  if (JPEG_EXTS.has(ext)) return 'jpeg';
  if (OTHER_IMAGE_EXTS.has(ext)) return 'image';
  if (VIDEO_EXTS.has(ext)) return 'video';
  return 'other';
}

export function isRawSubfolder(name: string): boolean {
  return name.toLowerCase() === 'raw';
}

/**
 * Extracts logical photo stem so IMG_0001.DNG, Raw/IMG_0001.DNG, IMG_0001.JPG,
 * IMG_0001.DNG.rrdata, IMG_0001.rrdata, and IMG_0001.DNG.xmp
 * all group together as "IMG_0001".
 */
export function extractLogicalStem(filename: string): string {
  let base = path.posix.basename(filename.replace(/\\/g, '/'));
  const lower = base.toLowerCase();
  if (lower.endsWith('.rrdata')) {
    base = base.slice(0, -'.rrdata'.length);
  } else if (lower.endsWith('.xmp')) {
    base = base.slice(0, -'.xmp'.length);
  }
  const ext = path.extname(base).toLowerCase();
  if (
    RAW_EXTS.has(ext) ||
    JPEG_EXTS.has(ext) ||
    OTHER_IMAGE_EXTS.has(ext) ||
    VIDEO_EXTS.has(ext)
  ) {
    base = base.slice(0, -ext.length);
  }
  return base;
}

export function parseAlbumFolderName(folderName: string): {
  datePrefix?: string;
  title: string;
} {
  // Matches "20260821 Tschengla" or "2026-08-21 Tschengla" or "20260821_Tschengla"
  const match = folderName.match(/^(\d{4})-?(\d{2})-?(\d{2})[\s_-]+(.+)$/);
  if (match) {
    return {
      datePrefix: `${match[1]}-${match[2]}-${match[3]}`,
      title: match[4].trim(),
    };
  }
  return { title: folderName };
}

export interface ScannedAlbumFiles {
  albumId: string;
  category: PhotoCategory;
  year: string;
  folderName: string;
  dirPath: string;
  files: FileEntryMeta[];
  totalBytes: number;
  latestMtimeMs: number;
}

function isIgnoredFilename(name: string): boolean {
  return (
    name.startsWith('.') ||
    name === '@eaDir' ||
    name === 'Thumbs.db' ||
    name === 'desktop.ini'
  );
}

export async function scanLocalRoot(
  rootDir: string,
  categories: PhotoCategory[] = [...PHOTO_CATEGORIES],
): Promise<Map<string, ScannedAlbumFiles>> {
  const result = new Map<string, ScannedAlbumFiles>();
  if (!rootDir) return result;

  for (const category of categories) {
    const catDir = path.join(rootDir, category);
    let yearEntries;
    try {
      yearEntries = await fs.readdir(catDir, { withFileTypes: true });
    } catch {
      continue;
    }

    for (const yearEntry of yearEntries) {
      if (!yearEntry.isDirectory() || !/^\d{4}$/.test(yearEntry.name)) continue;
      const yearDir = path.join(catDir, yearEntry.name);
      let albumEntries;
      try {
        albumEntries = await fs.readdir(yearDir, { withFileTypes: true });
      } catch {
        continue;
      }

      for (const albumEntry of albumEntries) {
        if (!albumEntry.isDirectory() || isIgnoredFilename(albumEntry.name)) continue;
        const albumDir = path.join(yearDir, albumEntry.name);
        const albumId = `${category}/${yearEntry.name}/${albumEntry.name}`;
        const scanned = await scanDirectoryFiles(albumDir, albumId, category, yearEntry.name, albumEntry.name);
        result.set(albumId, scanned);
      }
    }
  }

  return result;
}

async function scanDirectoryFiles(
  dirPath: string,
  albumId: string,
  category: PhotoCategory,
  year: string,
  folderName: string,
): Promise<ScannedAlbumFiles> {
  const files: FileEntryMeta[] = [];
  let totalBytes = 0;
  let latestMtimeMs = 0;

  let entries;
  try {
    entries = await fs.readdir(dirPath, { withFileTypes: true });
  } catch {
    return { albumId, category, year, folderName, dirPath, files, totalBytes, latestMtimeMs };
  }

  for (const entry of entries) {
    if (isIgnoredFilename(entry.name)) continue;
    if (entry.isFile()) {
      try {
        const stat = await fs.stat(path.join(dirPath, entry.name));
        const kind = classifyFileKind(entry.name);
        files.push({
          name: entry.name,
          size: stat.size,
          mtimeMs: stat.mtimeMs,
          kind,
        });
        totalBytes += stat.size;
        if (stat.mtimeMs > latestMtimeMs) latestMtimeMs = stat.mtimeMs;
      } catch {
        // Skip unreadable entries
      }
    } else if (entry.isDirectory() && isRawSubfolder(entry.name)) {
      const rawDirPath = path.join(dirPath, entry.name);
      let rawEntries;
      try {
        rawEntries = await fs.readdir(rawDirPath, { withFileTypes: true });
      } catch {
        continue;
      }
      for (const rawEntry of rawEntries) {
        if (!rawEntry.isFile() || isIgnoredFilename(rawEntry.name)) continue;
        try {
          const stat = await fs.stat(path.join(rawDirPath, rawEntry.name));
          const kind = classifyFileKind(rawEntry.name);
          files.push({
            name: `${entry.name}/${rawEntry.name}`,
            size: stat.size,
            mtimeMs: stat.mtimeMs,
            kind,
          });
          totalBytes += stat.size;
          if (stat.mtimeMs > latestMtimeMs) latestMtimeMs = stat.mtimeMs;
        } catch {
          // Skip unreadable entries
        }
      }
    }
  }

  files.sort((a, b) => a.name.localeCompare(b.name));
  return { albumId, category, year, folderName, dirPath, files, totalBytes, latestMtimeMs };
}

export function buildSshRshArg(config: AppConfig): string {
  const parts = ['ssh', '-p', String(config.nasSshPort), '-o', 'BatchMode=yes', '-o', 'ConnectTimeout=6'];
  if (config.nasSshKeyPath) {
    parts.push('-i', config.nasSshKeyPath);
  }
  return parts.join(' ');
}

export function quoteRemoteShellPath(remotePath: string): string {
  return `'${remotePath.replace(/'/g, "'\\''")}'`;
}

export function buildNasRemoteSpec(config: AppConfig, subPath = '', trailingSlash = false): string {
  const cleanRemote = config.nasRemotePath.replace(/\/+$/, '');
  const full = `${subPath ? `${cleanRemote}/${subPath.replace(/^\/+/, '')}` : cleanRemote}${trailingSlash ? '/' : ''}`;
  const userPrefix = config.nasSshUser ? `${config.nasSshUser}@` : '';
  return `${userPrefix}${config.nasSshHost}:${quoteRemoteShellPath(full)}`;
}

/**
 * Scans remote NAS archive via `rsync --list-only -r` over SSH.
 * Returns null if NAS is not configured or unreachable.
 */
export async function scanNasRoot(
  config: AppConfig,
): Promise<{ reachable: boolean; albums: Map<string, ScannedAlbumFiles>; error?: string }> {
  if (config.nasMode === 'local') {
    if (!config.nasLocalPath) {
      return { reachable: false, albums: new Map(), error: 'NAS local path is not configured.' };
    }
    try {
      await fs.access(config.nasLocalPath);
    } catch {
      return {
        reachable: false,
        albums: new Map(),
        error: `NAS path not accessible: ${config.nasLocalPath}`,
      };
    }
    const albums = await scanLocalRoot(config.nasLocalPath, config.categories);
    return { reachable: true, albums };
  }

  // SSH mode
  if (!config.nasSshHost || !config.nasRemotePath) {
    return { reachable: false, albums: new Map(), error: 'NAS SSH host or path not configured.' };
  }

  try {
    const remoteSpec = buildNasRemoteSpec(config, '', true);
    const { stdout } = await execFileAsync(
      'rsync',
      ['-r', '--list-only', '-e', buildSshRshArg(config), remoteSpec],
      { timeout: 15000, maxBuffer: 32 * 1024 * 1024 },
    );
    const albums = parseRsyncListOutput(stdout, config.nasRemotePath, config.categories);
    return { reachable: true, albums };
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    return { reachable: false, albums: new Map(), error: message };
  }
}

/**
 * Parses lines emitted by `rsync -r --list-only`:
 * -rw-r--r--     12,345,678 2026/08/21 14:22:10 Personal/2026/20260821 Tschengla/IMG_0001.DNG
 */
export function parseRsyncListOutput(
  stdout: string,
  remoteRoot: string,
  categories: PhotoCategory[],
): Map<string, ScannedAlbumFiles> {
  const result = new Map<string, ScannedAlbumFiles>();
  const allowed = new Set<string>(categories);
  const lineRegex = /^([drwxstSTl-]{10})\s+([\d,]+)\s+(\d{4}\/\d{2}\/\d{2}\s+\d{2}:\d{2}:\d{2})\s+(.+)$/;

  for (const rawLine of stdout.split('\n')) {
    const line = rawLine.trim();
    const m = line.match(lineRegex);
    if (!m) continue;
    const perms = m[1];
    const size = Number(m[2].replace(/,/g, ''));
    const dateStr = m[3].replace(/\//g, '-');
    const relPath = m[4];

    const parts = relPath.split('/');
    if (parts.length < 3) continue;
    const [category, year, folderName, ...rest] = parts;
    if (!allowed.has(category) || !/^\d{4}$/.test(year) || isIgnoredFilename(folderName)) {
      continue;
    }

    const albumId = `${category}/${year}/${folderName}`;
    let album = result.get(albumId);
    if (!album) {
      album = {
        albumId,
        category: category as PhotoCategory,
        year,
        folderName,
        dirPath: `${remoteRoot.replace(/\/+$/, '')}/${albumId}`,
        files: [],
        totalBytes: 0,
        latestMtimeMs: 0,
      };
      result.set(albumId, album);
    }

    // Track direct files inside the album directory and inside Raw/ subfolders
    if (perms.startsWith('-')) {
      let fileName: string | null = null;
      if (rest.length === 1 && !isIgnoredFilename(rest[0])) {
        fileName = rest[0];
      } else if (
        rest.length === 2 &&
        isRawSubfolder(rest[0]) &&
        !isIgnoredFilename(rest[1])
      ) {
        fileName = `${rest[0]}/${rest[1]}`;
      }
      if (!fileName) continue;
      const mtimeMs = Date.parse(dateStr.replace(' ', 'T')) || 0;
      const kind = classifyFileKind(fileName);
      album.files.push({
        name: fileName,
        size,
        mtimeMs,
        kind,
      });
      album.totalBytes += size;
      if (mtimeMs > album.latestMtimeMs) album.latestMtimeMs = mtimeMs;
    }
  }

  return result;
}

export function groupFilesIntoPhotoUnits(
  albumId: string,
  localFiles: FileEntryMeta[],
  nasFiles: FileEntryMeta[],
  hasLocal: boolean,
  nasReadableLocally: boolean,
): PhotoUnit[] {
  const localMap = new Map<string, FileEntryMeta>();
  for (const f of localFiles) localMap.set(f.name, f);

  const nasMap = new Map<string, FileEntryMeta>();
  for (const f of nasFiles) nasMap.set(f.name, f);

  const allFileNames = new Set<string>([...localMap.keys(), ...nasMap.keys()]);
  const groups = new Map<
    string,
    {
      stem: string;
      files: { meta: FileEntryMeta; inLocal: boolean; inNas: boolean }[];
    }
  >();

  for (const name of allFileNames) {
    const localMeta = localMap.get(name);
    const nasMeta = nasMap.get(name);
    const meta = localMeta ?? nasMeta!;
    if (meta.kind === 'other') continue;
    const stem = extractLogicalStem(name);
    let grp = groups.get(stem);
    if (!grp) {
      grp = { stem, files: [] };
      groups.set(stem, grp);
    }
    grp.files.push({ meta, inLocal: Boolean(localMeta), inNas: Boolean(nasMeta) });
  }

  const units: PhotoUnit[] = [];
  for (const grp of groups.values()) {
    let rawFile: FileEntryMeta | undefined;
    let jpegFile: FileEntryMeta | undefined;
    let otherImageFile: FileEntryMeta | undefined;
    let rrdataFile: FileEntryMeta | undefined;
    let xmpFile: FileEntryMeta | undefined;
    let totalBytes = 0;
    let mtimeMs = 0;
    let anyLocal = false;
    let anyNas = false;

    for (const item of grp.files) {
      const f = item.meta;
      if (item.inLocal) anyLocal = true;
      if (item.inNas) anyNas = true;
      totalBytes += f.size;
      if (f.mtimeMs > mtimeMs) mtimeMs = f.mtimeMs;

      if (f.kind === 'raw' && !rawFile) rawFile = f;
      else if (f.kind === 'jpeg' && !jpegFile) jpegFile = f;
      else if (f.kind === 'image' && !otherImageFile) otherImageFile = f;
      else if (f.kind === 'rrdata' && !rrdataFile) rrdataFile = f;
      else if (f.kind === 'xmp' && !xmpFile) xmpFile = f;
    }

    // Ignore orphaned sidecars with no media file
    if (!rawFile && !jpegFile && !otherImageFile) continue;

    const previewSource = jpegFile ?? otherImageFile ?? rawFile;
    const canServeThumb = Boolean(previewSource && (anyLocal || (nasReadableLocally && anyNas)));
    const location: PhotoUnit['location'] =
      anyLocal && anyNas ? 'both' : anyLocal ? 'local' : 'nas';

    units.push({
      id: grp.stem,
      albumId,
      displayName: grp.stem,
      rawFile,
      jpegFile,
      otherImageFile,
      rrdataFile,
      xmpFile,
      hasRapidRawEdits: Boolean(rrdataFile),
      totalBytes,
      mtimeMs,
      location,
      thumbnailUrl:
        canServeThumb && previewSource
          ? `/api/albums/${encodeURIComponent(albumId)}/thumb/${encodeURIComponent(previewSource.name)}`
          : undefined,
    });
  }

  units.sort((a, b) => a.displayName.localeCompare(b.displayName));
  return units;
}

function filesDiffer(localFiles: FileEntryMeta[], nasFiles: FileEntryMeta[]): boolean {
  if (localFiles.length !== nasFiles.length) return true;
  const nasByName = new Map(nasFiles.map((f) => [f.name, f]));
  for (const lf of localFiles) {
    const nf = nasByName.get(lf.name);
    if (!nf) return true;
    if (lf.size !== nf.size) return true;
    // Allow 2s filesystem timestamp granularity difference (FAT/SMB/rsync)
    if (Math.abs(lf.mtimeMs - nf.mtimeMs) > 2500) return true;
  }
  return false;
}

export async function listMergedAlbums(config: AppConfig): Promise<{
  albums: AlbumSummary[];
  nasReachable: boolean;
  nasError?: string;
}> {
  const [localAlbums, nasScan] = await Promise.all([
    scanLocalRoot(config.localRoot, config.categories),
    scanNasRoot(config),
  ]);

  const allIds = new Set<string>([...localAlbums.keys(), ...nasScan.albums.keys()]);
  const summaries: AlbumSummary[] = [];
  const nasReadableLocally = config.nasMode === 'local' && nasScan.reachable;

  for (const albumId of allIds) {
    const local = localAlbums.get(albumId);
    const nas = nasScan.albums.get(albumId);
    const meta = local ?? nas!;
    const hasLocal = Boolean(local);
    const hasNas = Boolean(nas);

    let syncStatus: AlbumSyncStatus;
    let hasPendingChanges = false;
    if (!nasScan.reachable) {
      syncStatus = hasLocal ? 'nas_unreachable' : 'nas_only';
    } else if (hasLocal && !hasNas) {
      syncStatus = 'local_only';
      hasPendingChanges = true;
    } else if (!hasLocal && hasNas) {
      syncStatus = 'nas_only';
    } else {
      hasPendingChanges = filesDiffer(local!.files, nas!.files);
      syncStatus = hasPendingChanges ? 'out_of_sync' : 'synced';
    }

    const units = groupFilesIntoPhotoUnits(
      albumId,
      local?.files ?? [],
      nas?.files ?? [],
      hasLocal,
      nasReadableLocally,
    );

    const coverThumbnails = units
      .map((u) => u.thumbnailUrl)
      .filter((url): url is string => Boolean(url))
      .slice(0, 4);

    const { datePrefix, title } = parseAlbumFolderName(meta.folderName);

    summaries.push({
      id: albumId,
      category: meta.category,
      year: meta.year,
      folderName: meta.folderName,
      datePrefix,
      title,
      syncStatus,
      hasLocal,
      hasNas,
      localPhotoCount: units.length,
      localFileCount: local?.files.length ?? 0,
      localBytes: local?.totalBytes ?? 0,
      nasFileCount: nas?.files.length ?? 0,
      nasBytes: nas?.totalBytes ?? 0,
      rawCount: units.filter((u) => Boolean(u.rawFile)).length,
      jpegCount: units.filter((u) => Boolean(u.jpegFile || u.otherImageFile)).length,
      editedCount: units.filter((u) => u.hasRapidRawEdits).length,
      latestMtimeMs: Math.max(local?.latestMtimeMs ?? 0, nas?.latestMtimeMs ?? 0),
      coverThumbnails,
      hasPendingChanges,
      localPath: local?.dirPath,
      nasPath: nas?.dirPath,
    });
  }

  // Sort newest albums first (by datePrefix/folderName descending)
  summaries.sort((a, b) => {
    const keyA = `${a.year}/${a.folderName}`;
    const keyB = `${b.year}/${b.folderName}`;
    return keyB.localeCompare(keyA);
  });

  return {
    albums: summaries,
    nasReachable: nasScan.reachable,
    nasError: nasScan.error,
  };
}

export async function getAlbumDetail(config: AppConfig, albumId: string): Promise<AlbumDetail | null> {
  const { normalizedId, category, year, folderName } = parseAndValidateAlbumId(albumId);
  const { albums, nasReachable } = await listMergedAlbums(config);
  const summary = albums.find((a) => a.id === normalizedId);
  if (!summary) return null;

  const localDir = resolveAlbumPath(config.localRoot, normalizedId);
  const localScanned = summary.hasLocal
    ? await scanDirectoryFiles(localDir, normalizedId, category, year, folderName)
    : undefined;

  let nasFiles: FileEntryMeta[] = [];
  const nasReadableLocally = config.nasMode === 'local' && nasReachable && Boolean(config.nasLocalPath);
  let nasDir: string | undefined;
  if (nasReadableLocally && summary.hasNas) {
    nasDir = resolveAlbumPath(config.nasLocalPath, normalizedId);
    const nasScanned = await scanDirectoryFiles(nasDir, normalizedId, category, year, folderName);
    nasFiles = nasScanned.files;
  } else if (config.nasMode === 'ssh' && summary.hasNas) {
    const nasScan = await scanNasRoot(config);
    nasFiles = nasScan.albums.get(normalizedId)?.files ?? [];
  }

  const units = groupFilesIntoPhotoUnits(
    normalizedId,
    localScanned?.files ?? [],
    nasFiles,
    Boolean(localScanned),
    nasReadableLocally,
  );

  // Enrich with XMP / RapidRAW .rrdata ratings/flags and cached EXIF metadata for locally readable files
  const readableDir = localScanned ? localDir : nasDir;
  if (readableDir) {
    await Promise.all(
      units.map(async (unit) => {
        const [xmpMeta, rrdataMeta] = await Promise.all([
          unit.xmpFile ? readXmpFile(path.join(readableDir, unit.xmpFile.name)) : Promise.resolve(undefined),
          unit.rrdataFile ? readRrdataMetadata(path.join(readableDir, unit.rrdataFile.name)) : Promise.resolve(undefined),
        ]);
        const prefer =
          unit.rrdataFile && unit.xmpFile && unit.rrdataFile.mtimeMs > unit.xmpFile.mtimeMs
            ? 'rrdata'
            : 'xmp';
        unit.xmp = mergeSidecarMetadata(xmpMeta, rrdataMeta, prefer);
        const exifSource = unit.jpegFile ?? unit.rawFile ?? unit.otherImageFile;
        if (exifSource) {
          const exif = await readExifSummary(
            path.join(readableDir, exifSource.name),
            exifSource.size,
            exifSource.mtimeMs,
          );
          unit.exif = exif;
          if (exif.capturedAt) unit.capturedAt = exif.capturedAt;
        }
      }),
    );
  }

  return {
    ...summary,
    photos: units,
  };
}
