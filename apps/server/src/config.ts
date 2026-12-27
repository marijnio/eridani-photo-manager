import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { z } from 'zod';
import { AppConfig, PHOTO_CATEGORIES, PhotoCategory } from '@eridani/shared';

export function getEridaniHome(): string {
  return process.env.ERIDANI_HOME || path.join(os.homedir(), '.eridani');
}

export function getConfigPath(): string {
  return path.join(getEridaniHome(), 'config.json');
}

export function getCacheDir(): string {
  return path.join(getEridaniHome(), 'cache');
}

export function getThumbsDir(): string {
  return path.join(getCacheDir(), 'thumbs');
}

export function getSandboxRoot(): string {
  return path.join(getEridaniHome(), 'sandbox');
}

export function getPublishStatePath(): string {
  return path.join(getEridaniHome(), 'publish-state.json');
}

export function getPublishStagingDir(): string {
  return path.join(getCacheDir(), 'publish-staging');
}

export function defaultConfig(): AppConfig {
  return {
    localRoot: path.join(os.homedir(), 'Pictures', 'EridaniArchive'),
    nasMode: 'ssh',
    nasLocalPath: '',
    nasSshHost: '',
    nasSshPort: 22,
    nasSshUser: '',
    nasSshKeyPath: path.join(os.homedir(), '.ssh', 'id_ed25519'),
    nasRemotePath: '/volume1/PhotoArchive',
    synologyPhotosRemotePath: '/volume1/photo/Published',
    synologyPhotosLocalPath: '',
    publishMaxEdgePx: 2560,
    publishJpegQuality: 85,
    extraDevicePaths: [],
    rapidRawAppPath: '/Applications/RapidRAW.app',
    categories: [...PHOTO_CATEGORIES],
    sandboxActive: false,
  };
}

export const AppConfigSchema = z.object({
  localRoot: z.string().min(1),
  nasMode: z.enum(['ssh', 'local']),
  nasLocalPath: z.string(),
  nasSshHost: z.string(),
  nasSshPort: z.number().int().min(1).max(65535),
  nasSshUser: z.string(),
  nasSshKeyPath: z.string(),
  nasRemotePath: z.string(),
  synologyPhotosRemotePath: z.string(),
  synologyPhotosLocalPath: z.string().default(''),
  publishMaxEdgePx: z.number().int().min(0).max(12000).default(2560),
  publishJpegQuality: z.number().int().min(60).max(100).default(85),
  extraDevicePaths: z.array(z.string()),
  rapidRawAppPath: z.string(),
  categories: z.array(z.enum(['Work', 'Personal', 'Analog'])).min(1),
  sandboxActive: z.boolean(),
});

export function expandTilde(inputPath: string): string {
  if (!inputPath) return inputPath;
  if (inputPath === '~') return os.homedir();
  if (inputPath.startsWith('~/')) {
    return path.join(os.homedir(), inputPath.slice(2));
  }
  return inputPath;
}

export async function loadConfig(): Promise<AppConfig> {
  const configPath = getConfigPath();
  try {
    const raw = await fs.readFile(configPath, 'utf8');
    const parsed = JSON.parse(raw);
    const merged = { ...defaultConfig(), ...parsed };
    const validated = AppConfigSchema.parse(merged);
    return {
      ...validated,
      localRoot: expandTilde(validated.localRoot),
      nasLocalPath: expandTilde(validated.nasLocalPath),
      synologyPhotosLocalPath: expandTilde(validated.synologyPhotosLocalPath),
      nasSshKeyPath: expandTilde(validated.nasSshKeyPath),
      extraDevicePaths: validated.extraDevicePaths.map(expandTilde),
    };
  } catch {
    const fallback = defaultConfig();
    return fallback;
  }
}

export async function saveConfig(next: Partial<AppConfig>): Promise<AppConfig> {
  const current = await loadConfig();
  const merged = AppConfigSchema.parse({
    ...current,
    ...next,
  });
  const home = getEridaniHome();
  await fs.mkdir(home, { recursive: true });
  await fs.writeFile(getConfigPath(), JSON.stringify(merged, null, 2) + '\n', 'utf8');
  return {
    ...merged,
    localRoot: expandTilde(merged.localRoot),
    nasLocalPath: expandTilde(merged.nasLocalPath),
    synologyPhotosLocalPath: expandTilde(merged.synologyPhotosLocalPath),
    nasSshKeyPath: expandTilde(merged.nasSshKeyPath),
    extraDevicePaths: merged.extraDevicePaths.map(expandTilde),
  };
}

/**
 * Validates an albumId like "Personal/2026/20260821 Tschengla" and ensures
 * it cannot traverse outside the archive root.
 */
export function parseAndValidateAlbumId(albumId: string): {
  category: PhotoCategory;
  year: string;
  folderName: string;
  normalizedId: string;
} {
  const cleaned = albumId.replace(/\\/g, '/').replace(/^\/+|\/+$/g, '');
  const parts = cleaned.split('/');
  if (parts.length !== 3) {
    throw new Error(`Invalid album ID "${albumId}": expected Category/Year/AlbumName`);
  }
  const [categoryRaw, year, folderName] = parts;
  if (!PHOTO_CATEGORIES.includes(categoryRaw as PhotoCategory)) {
    throw new Error(`Invalid category "${categoryRaw}"`);
  }
  if (!/^\d{4}$/.test(year)) {
    throw new Error(`Invalid year "${year}"`);
  }
  if (
    !folderName ||
    folderName === '.' ||
    folderName === '..' ||
    folderName.includes('\0') ||
    folderName.includes('/') ||
    folderName.includes('\\')
  ) {
    throw new Error(`Invalid album folder name "${folderName}"`);
  }
  return {
    category: categoryRaw as PhotoCategory,
    year,
    folderName,
    normalizedId: `${categoryRaw}/${year}/${folderName}`,
  };
}

export function resolveAlbumPath(rootDir: string, albumId: string): string {
  const { category, year, folderName } = parseAndValidateAlbumId(albumId);
  const resolvedRoot = path.resolve(rootDir);
  const target = path.resolve(resolvedRoot, category, year, folderName);
  if (!target.startsWith(resolvedRoot + path.sep)) {
    throw new Error('Path traversal rejected');
  }
  return target;
}

/**
 * Safely resolves an album-relative file path (e.g. "IMG_0001.JPG" or "Raw/IMG_0001.DNG")
 * inside the given album directory, rejecting traversal or absolute paths.
 */
export function resolveSafeAlbumFile(albumDir: string, relativePath: string): string {
  const normalized = relativePath.replace(/\\/g, '/').replace(/^\/+/, '');
  if (!normalized || normalized.includes('\0')) {
    throw new Error(`Invalid file path "${relativePath}"`);
  }
  const parts = normalized.split('/');
  if (parts.some((p) => !p || p === '.' || p === '..')) {
    throw new Error(`Invalid file path "${relativePath}"`);
  }
  const resolvedAlbumDir = path.resolve(albumDir);
  const target = path.resolve(resolvedAlbumDir, ...parts);
  if (!target.startsWith(resolvedAlbumDir + path.sep)) {
    throw new Error('Path traversal rejected');
  }
  return target;
}
