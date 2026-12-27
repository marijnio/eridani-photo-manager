import crypto from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import sharp from 'sharp';
import {
  AlbumDetail,
  AlbumPublishRule,
  AlbumPublishStatus,
  AlbumPublishSummary,
  AppConfig,
  FileEntryMeta,
  PhotoUnit,
  PublishedPhotoRecord,
  PublishJobResult,
  PublishOverview,
  PublishSelectionMode,
} from '@eridani/shared';
import {
  getEridaniHome,
  getPublishStagingDir,
  getPublishStatePath,
  parseAndValidateAlbumId,
  resolveAlbumPath,
} from '../config.js';
import { extractEmbeddedJpegFromRaw } from '../utils/dngPreview.js';
import { checkRapidRawCli, renderWithRapidRawCli } from './rapidraw.js';
import {
  buildSshRshArg,
  getAlbumDetail,
  listMergedAlbums,
  quoteRemoteShellPath,
} from './scanner.js';

const execFileAsync = promisify(execFile);

const recentPublishJobs: PublishJobResult[] = [];

export function clearRecentPublishJobs(): void {
  recentPublishJobs.length = 0;
}

export async function loadPublishState(): Promise<Record<string, AlbumPublishRule>> {
  try {
    const raw = await fs.readFile(getPublishStatePath(), 'utf8');
    const parsed = JSON.parse(raw);
    if (parsed && typeof parsed === 'object') {
      return parsed as Record<string, AlbumPublishRule>;
    }
    return {};
  } catch {
    return {};
  }
}

export async function savePublishState(state: Record<string, AlbumPublishRule>): Promise<void> {
  await fs.mkdir(getEridaniHome(), { recursive: true });
  await fs.writeFile(getPublishStatePath(), JSON.stringify(state, null, 2) + '\n', 'utf8');
}

function defaultRule(albumId: string): AlbumPublishRule {
  return {
    albumId,
    enabled: false,
    selectionMode: 'all_non_rejected',
    minRating: 3,
    publishedPhotos: {},
  };
}

function fileSignature(meta?: FileEntryMeta): string {
  if (!meta) return '-';
  return `${meta.name}:${meta.size}:${Math.floor(meta.mtimeMs)}`;
}

/**
 * Deterministic fingerprint covering every source image + sidecar + export setting.
 * Any edit to .rrdata, rating/flag change in .xmp, replaced file, or changed export size/quality
 * alters the fingerprint and marks the album stale.
 */
export function computePhotoPublishFingerprint(
  photo: PhotoUnit,
  maxEdgePx: number,
  quality: number,
): string {
  const payload = [
    photo.id,
    fileSignature(photo.rawFile),
    fileSignature(photo.jpegFile),
    fileSignature(photo.otherImageFile),
    fileSignature(photo.rrdataFile),
    fileSignature(photo.xmpFile),
    `max=${maxEdgePx}`,
    `q=${quality}`,
  ].join('|');
  return crypto.createHash('sha1').update(payload).digest('hex').slice(0, 16);
}

export function selectEligiblePhotos(
  photos: PhotoUnit[],
  rule: Pick<AlbumPublishRule, 'selectionMode' | 'minRating'>,
): PhotoUnit[] {
  return photos.filter((photo) => {
    if (photo.xmp?.pickFlag === 'reject') return false;
    if (rule.selectionMode === 'picks_only') {
      return photo.xmp?.pickFlag === 'pick';
    }
    if (rule.selectionMode === 'min_rating') {
      return (photo.xmp?.rating ?? 0) >= rule.minRating;
    }
    return true;
  });
}

export function planAlbumPublish(
  album: AlbumDetail,
  rule: AlbumPublishRule,
  config: AppConfig,
): {
  eligible: PhotoUnit[];
  toRender: PhotoUnit[];
  unchanged: PhotoUnit[];
  toRemove: string[];
  status: AlbumPublishStatus;
  canRenderLocally: boolean;
} {
  const canRenderLocally =
    album.hasLocal ||
    (config.nasMode === 'local' && album.hasNas && Boolean(config.nasLocalPath));

  const eligible = selectEligiblePhotos(album.photos, rule);
  const eligibleIds = new Set(eligible.map((p) => p.id));

  const toRender: PhotoUnit[] = [];
  const unchanged: PhotoUnit[] = [];
  for (const photo of eligible) {
    const fp = computePhotoPublishFingerprint(
      photo,
      config.publishMaxEdgePx,
      config.publishJpegQuality,
    );
    const prev = rule.publishedPhotos[photo.id];
    if (prev && prev.fingerprint === fp) {
      unchanged.push(photo);
    } else {
      toRender.push(photo);
    }
  }

  const toRemove = Object.keys(rule.publishedPhotos).filter((id) => !eligibleIds.has(id));
  const publishedCount = Object.keys(rule.publishedPhotos).length;

  let status: AlbumPublishStatus;
  if (!rule.enabled) {
    status = 'disabled';
  } else if (toRender.length === 0 && toRemove.length === 0 && publishedCount > 0) {
    status = 'published';
  } else if (toRender.length === 0 && toRemove.length === 0 && eligible.length === 0 && publishedCount === 0) {
    status = 'unpublished';
  } else if (!canRenderLocally && toRender.length > 0) {
    status = 'needs_local_pull';
  } else if (publishedCount === 0) {
    status = 'unpublished';
  } else {
    status = 'stale';
  }

  return { eligible, toRender, unchanged, toRemove, status, canRenderLocally };
}

function resolvePublishTargetInfo(config: AppConfig): { targetPath: string; targetConfigured: boolean } {
  if (config.nasMode === 'local') {
    const targetPath = config.synologyPhotosLocalPath.trim();
    return { targetPath, targetConfigured: Boolean(targetPath) };
  }
  const remotePath = config.synologyPhotosRemotePath.trim();
  const host = config.nasSshHost.trim();
  const userPrefix = config.nasSshUser ? `${config.nasSshUser}@` : '';
  const targetPath = host && remotePath ? `${userPrefix}${host}:${remotePath}` : remotePath;
  return { targetPath, targetConfigured: Boolean(host && remotePath) };
}

function buildAlbumPublishSummary(
  album: AlbumDetail,
  rule: AlbumPublishRule,
  config: AppConfig,
): AlbumPublishSummary {
  const plan = planAlbumPublish(album, rule, config);
  const publishedEntries = Object.values(rule.publishedPhotos);
  return {
    albumId: album.id,
    category: album.category,
    year: album.year,
    title: album.title,
    folderName: album.folderName,
    datePrefix: album.datePrefix,
    coverThumbnail: album.coverThumbnails[0],
    status: plan.status,
    enabled: rule.enabled,
    selectionMode: rule.selectionMode,
    minRating: rule.minRating,
    totalPhotos: album.photos.length,
    eligibleCount: plan.eligible.length,
    editedCount: album.editedCount,
    publishedCount: publishedEntries.length,
    toRenderCount: plan.toRender.length,
    toRemoveCount: plan.toRemove.length,
    publishedBytes: publishedEntries.reduce((sum, r) => sum + (r.sizeBytes || 0), 0),
    lastPublishedAt: rule.lastPublishedAt,
    lastRenderer: rule.lastRenderer,
    canRenderLocally: plan.canRenderLocally,
  };
}

export async function getPublishOverview(config: AppConfig): Promise<PublishOverview> {
  const [{ albums }, state, rapidRawCli] = await Promise.all([
    listMergedAlbums(config),
    loadPublishState(),
    checkRapidRawCli(config),
  ]);

  const summaries: AlbumPublishSummary[] = [];
  for (const albumSummary of albums) {
    const detail = await getAlbumDetail(config, albumSummary.id);
    if (!detail) continue;
    const rule = state[detail.id] ?? defaultRule(detail.id);
    summaries.push(buildAlbumPublishSummary(detail, rule, config));
  }

  const { targetPath, targetConfigured } = resolvePublishTargetInfo(config);
  return {
    targetPath,
    targetConfigured,
    rapidRawCli,
    albums: summaries,
    recentJobs: [...recentPublishJobs].slice(0, 15),
  };
}

export async function updateAlbumPublishRule(
  config: AppConfig,
  albumId: string,
  patch: {
    enabled?: boolean;
    selectionMode?: PublishSelectionMode;
    minRating?: number;
  },
): Promise<AlbumPublishSummary> {
  const { normalizedId } = parseAndValidateAlbumId(albumId);
  const detail = await getAlbumDetail(config, normalizedId);
  if (!detail) {
    throw new Error(`Album not found: ${normalizedId}`);
  }

  const state = await loadPublishState();
  const current = state[normalizedId] ?? defaultRule(normalizedId);
  const next: AlbumPublishRule = {
    ...current,
    albumId: normalizedId,
    enabled: patch.enabled ?? current.enabled,
    selectionMode: patch.selectionMode ?? current.selectionMode,
    minRating: patch.minRating ?? current.minRating,
  };
  state[normalizedId] = next;
  await savePublishState(state);
  return buildAlbumPublishSummary(detail, next, config);
}

async function ensureSshDir(config: AppConfig, remoteDir: string): Promise<void> {
  const safeRemote = remoteDir.replace(/'/g, "'\\''");
  const sshArgs = [
    '-p',
    String(config.nasSshPort),
    '-o',
    'BatchMode=yes',
    '-o',
    'ConnectTimeout=6',
  ];
  if (config.nasSshKeyPath) sshArgs.push('-i', config.nasSshKeyPath);
  const target = config.nasSshUser
    ? `${config.nasSshUser}@${config.nasSshHost}`
    : config.nasSshHost;
  sshArgs.push(target, `mkdir -p '${safeRemote}'`);
  await execFileAsync('ssh', sshArgs, { timeout: 10000 });
}

function buildPhotosRemoteSpec(
  config: AppConfig,
  normalizedAlbumId: string,
  trailingSlash = false,
): { spec: string; display: string } {
  const cleanRemote = config.synologyPhotosRemotePath.replace(/\/+$/, '');
  const userPrefix = config.nasSshUser ? `${config.nasSshUser}@` : '';
  const remotePath = `${cleanRemote}/${normalizedAlbumId}${trailingSlash ? '/' : ''}`;
  return {
    spec: `${userPrefix}${config.nasSshHost}:${quoteRemoteShellPath(remotePath)}`,
    display: `${userPrefix}${config.nasSshHost}:${remotePath}`,
  };
}

export async function publishAlbum(
  config: AppConfig,
  albumId: string,
): Promise<PublishJobResult> {
  const startedAt = new Date().toISOString();
  const jobId = crypto.randomUUID().slice(0, 8);
  const { normalizedId } = parseAndValidateAlbumId(albumId);
  const { targetPath, targetConfigured } = resolvePublishTargetInfo(config);

  const fail = (message: string, warnings: string[] = []): PublishJobResult => {
    const job: PublishJobResult = {
      jobId,
      albumId: normalizedId,
      status: 'failed',
      startedAt,
      finishedAt: new Date().toISOString(),
      renderedCount: 0,
      skippedCount: 0,
      removedCount: 0,
      bytesPublished: 0,
      renderer: 'none',
      targetPath,
      message,
      warnings,
    };
    recentPublishJobs.unshift(job);
    return job;
  };

  if (!targetConfigured) {
    return fail('Synology Photos publish target is not configured. Set it in Settings.');
  }

  const album = await getAlbumDetail(config, normalizedId);
  if (!album) {
    return fail(`Album not found: ${normalizedId}`);
  }

  const state = await loadPublishState();
  const existingRule = state[normalizedId] ?? defaultRule(normalizedId);
  const rule: AlbumPublishRule = { ...existingRule, enabled: true };
  const plan = planAlbumPublish(album, rule, config);

  const sourceDir = album.hasLocal
    ? resolveAlbumPath(config.localRoot, normalizedId)
    : config.nasMode === 'local' && album.hasNas && config.nasLocalPath
      ? resolveAlbumPath(config.nasLocalPath, normalizedId)
      : null;

  if (!sourceDir && plan.toRender.length > 0) {
    return fail(
      'Album is only on the remote NAS. Pull it to your Mac before publishing to Synology Photos.',
    );
  }

  const stagingDir = resolveAlbumPath(getPublishStagingDir(), normalizedId);
  await fs.mkdir(stagingDir, { recursive: true });

  const rapidRawCli = await checkRapidRawCli(config);
  const warnings: string[] = [];
  let warnedNoCli = false;
  let usedRapidRaw = false;
  let usedFallback = false;
  let renderedCount = 0;
  let skippedCount = 0;

  const eligibleOutputNames = new Set(plan.eligible.map((p) => `${p.id}.jpg`));

  // Clean up any staged outputs that are no longer eligible
  const existingStaged = await fs.readdir(stagingDir, { withFileTypes: true }).catch(() => []);
  for (const entry of existingStaged) {
    if (entry.isFile() && !eligibleOutputNames.has(entry.name)) {
      await fs.unlink(path.join(stagingDir, entry.name)).catch(() => {});
    }
  }

  const unchangedIds = new Set(plan.unchanged.map((p) => p.id));
  const nextPublished: Record<string, PublishedPhotoRecord> = {};

  for (const photo of plan.eligible) {
    const outputFileName = `${photo.id}.jpg`;
    const stagedPath = path.join(stagingDir, outputFileName);
    const fingerprint = computePhotoPublishFingerprint(
      photo,
      config.publishMaxEdgePx,
      config.publishJpegQuality,
    );

    if (unchangedIds.has(photo.id)) {
      try {
        const stat = await fs.stat(stagedPath);
        skippedCount += 1;
        nextPublished[photo.id] = {
          outputFileName,
          fingerprint,
          sizeBytes: stat.size,
        };
        continue;
      } catch {
        // Staged file missing (e.g. cache cleared) — re-render below
      }
    }

    if (!sourceDir) {
      return fail(`Source directory unavailable for ${photo.id}`);
    }

    const preferRapidRaw =
      rapidRawCli.available &&
      (photo.hasRapidRawEdits || (!photo.jpegFile && !photo.otherImageFile && Boolean(photo.rawFile)));

    const resizeOpts =
      config.publishMaxEdgePx > 0
        ? {
            width: config.publishMaxEdgePx,
            height: config.publishMaxEdgePx,
            fit: 'inside' as const,
            withoutEnlargement: true,
          }
        : undefined;

    if (preferRapidRaw) {
      const srcMeta = photo.rawFile ?? photo.jpegFile ?? photo.otherImageFile;
      if (!srcMeta) continue;
      const srcPath = path.join(sourceDir, srcMeta.name);
      const rrTmp = `${stagedPath}.rrtmp.jpg`;
      try {
        await renderWithRapidRawCli(rapidRawCli.binaryPath, srcPath, rrTmp, 95);
        let pipeline = sharp(rrTmp, { failOn: 'none' }).rotate();
        if (resizeOpts) pipeline = pipeline.resize(resizeOpts);
        await pipeline
          .withMetadata()
          .jpeg({ quality: config.publishJpegQuality, mozjpeg: true })
          .toFile(stagedPath);
        usedRapidRaw = true;
      } catch (err) {
        return fail(
          `RapidRAW CLI failed for ${srcMeta.name}: ${err instanceof Error ? err.message : String(err)}`,
          warnings,
        );
      } finally {
        await fs.unlink(rrTmp).catch(() => {});
      }
    } else {
      const previewMeta = photo.jpegFile ?? photo.otherImageFile;
      let input: string | Buffer | null = null;
      if (previewMeta) {
        input = path.join(sourceDir, previewMeta.name);
      } else if (photo.rawFile) {
        const embedded = await extractEmbeddedJpegFromRaw(path.join(sourceDir, photo.rawFile.name));
        if (!embedded) {
          warnings.push(`Skipped ${photo.displayName}: no embedded JPEG preview found in RAW.`);
          continue;
        }
        input = embedded;
      }
      if (!input) continue;

      if (photo.hasRapidRawEdits) {
        usedFallback = true;
        if (!warnedNoCli) {
          warnedNoCli = true;
          warnings.push(
            'RapidRAW CLI was not found on this host — published preview JPEGs without .rrdata edit rendering.',
          );
        }
      }

      try {
        let pipeline = sharp(input, { failOn: 'none' }).rotate();
        if (resizeOpts) pipeline = pipeline.resize(resizeOpts);
        await pipeline
          .withMetadata()
          .jpeg({ quality: config.publishJpegQuality, mozjpeg: true })
          .toFile(stagedPath);
      } catch (err) {
        return fail(
          `Failed to render ${photo.displayName}: ${err instanceof Error ? err.message : String(err)}`,
          warnings,
        );
      }
    }

    // Preserve original capture / file timestamp for Synology Photos timeline ordering
    const tsDate = photo.capturedAt ? new Date(photo.capturedAt) : new Date(photo.mtimeMs);
    if (!Number.isNaN(tsDate.getTime())) {
      await fs.utimes(stagedPath, tsDate, tsDate).catch(() => {});
    }

    const stat = await fs.stat(stagedPath);
    renderedCount += 1;
    nextPublished[photo.id] = {
      outputFileName,
      fingerprint,
      sizeBytes: stat.size,
    };
  }

  // Sync staging directory one-way to Synology Photos target with rsync --delete
  let albumTargetPath: string;
  try {
    if (config.nasMode === 'local') {
      const localTargetDir = resolveAlbumPath(config.synologyPhotosLocalPath, normalizedId);
      await fs.mkdir(localTargetDir, { recursive: true });
      await execFileAsync('rsync', ['-a', '--delete', `${stagingDir}/`, `${localTargetDir}/`], {
        timeout: 10 * 60 * 1000,
      });
      albumTargetPath = localTargetDir;
    } else {
      const remoteDir = `${config.synologyPhotosRemotePath.replace(/\/+$/, '')}/${normalizedId}`;
      await ensureSshDir(config, remoteDir);
      const remoteTarget = buildPhotosRemoteSpec(config, normalizedId, true);
      await execFileAsync(
        'rsync',
        ['-a', '-z', '--delete', '-e', buildSshRshArg(config), `${stagingDir}/`, remoteTarget.spec],
        { timeout: 10 * 60 * 1000 },
      );
      albumTargetPath = remoteTarget.display;
    }
  } catch (err) {
    return fail(
      `Failed to sync published JPEGs to Synology Photos: ${err instanceof Error ? err.message : String(err)}`,
      warnings,
    );
  }

  const bytesPublished = Object.values(nextPublished).reduce((sum, r) => sum + r.sizeBytes, 0);
  const removedCount = plan.toRemove.length;
  const renderer: PublishJobResult['renderer'] =
    usedRapidRaw && usedFallback
      ? 'mixed'
      : usedRapidRaw
        ? 'rapidraw'
        : usedFallback
          ? 'fallback'
          : renderedCount > 0
            ? rapidRawCli.available
              ? 'rapidraw'
              : 'fallback'
            : rule.lastRenderer ?? 'none';

  rule.lastPublishedAt = new Date().toISOString();
  rule.lastRenderer = renderer === 'none' ? rule.lastRenderer : renderer;
  rule.publishedPhotos = nextPublished;
  state[normalizedId] = rule;
  await savePublishState(state);

  const parts: string[] = [];
  if (renderedCount > 0) parts.push(`${renderedCount} rendered`);
  if (skippedCount > 0) parts.push(`${skippedCount} unchanged`);
  if (removedCount > 0) parts.push(`${removedCount} removed`);

  const job: PublishJobResult = {
    jobId,
    albumId: normalizedId,
    status: 'completed',
    startedAt,
    finishedAt: new Date().toISOString(),
    renderedCount,
    skippedCount,
    removedCount,
    bytesPublished,
    renderer,
    targetPath: albumTargetPath,
    message:
      parts.length > 0
        ? `Published ${album.title} (${parts.join(', ')}).`
        : `${album.title} is already up to date.`,
    warnings,
  };
  recentPublishJobs.unshift(job);
  return job;
}

export async function unpublishAlbum(
  config: AppConfig,
  albumId: string,
  deleteRemote = true,
): Promise<{ ok: boolean; albumId: string; message: string }> {
  const { normalizedId } = parseAndValidateAlbumId(albumId);
  const stagingDir = resolveAlbumPath(getPublishStagingDir(), normalizedId);
  await fs.rm(stagingDir, { recursive: true, force: true }).catch(() => {});

  if (deleteRemote) {
    if (config.nasMode === 'local' && config.synologyPhotosLocalPath) {
      const localTargetDir = resolveAlbumPath(config.synologyPhotosLocalPath, normalizedId);
      await fs.rm(localTargetDir, { recursive: true, force: true }).catch(() => {});
      const yearDir = path.dirname(localTargetDir);
      const remaining = await fs.readdir(yearDir).catch(() => ['keep']);
      if (remaining.length === 0) await fs.rmdir(yearDir).catch(() => {});
    } else if (config.nasMode === 'ssh' && config.nasSshHost && config.synologyPhotosRemotePath) {
      const remoteDir = `${config.synologyPhotosRemotePath.replace(/\/+$/, '')}/${normalizedId}`;
      const safeRemote = remoteDir.replace(/'/g, "'\\''");
      const sshArgs = [
        '-p',
        String(config.nasSshPort),
        '-o',
        'BatchMode=yes',
        '-o',
        'ConnectTimeout=6',
      ];
      if (config.nasSshKeyPath) sshArgs.push('-i', config.nasSshKeyPath);
      const target = config.nasSshUser
        ? `${config.nasSshUser}@${config.nasSshHost}`
        : config.nasSshHost;
      sshArgs.push(target, `rm -rf '${safeRemote}'`);
      await execFileAsync('ssh', sshArgs, { timeout: 10000 }).catch(() => {});
    }
  }

  const state = await loadPublishState();
  state[normalizedId] = {
    ...(state[normalizedId] ?? defaultRule(normalizedId)),
    albumId: normalizedId,
    enabled: false,
    publishedPhotos: {},
    lastPublishedAt: undefined,
  };
  await savePublishState(state);

  return {
    ok: true,
    albumId: normalizedId,
    message: `Unpublished ${normalizedId}${deleteRemote ? ' and removed published copy.' : '.'}`,
  };
}

export async function publishAllPending(config: AppConfig): Promise<{ jobs: PublishJobResult[] }> {
  const overview = await getPublishOverview(config);
  const pending = overview.albums.filter(
    (a) => a.enabled && (a.status === 'unpublished' || a.status === 'stale'),
  );
  const jobs: PublishJobResult[] = [];
  for (const album of pending) {
    const job = await publishAlbum(config, album.albumId);
    jobs.push(job);
  }
  return { jobs };
}
