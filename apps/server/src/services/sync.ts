import crypto from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import {
  AppConfig,
  NasConnectionStatus,
  SyncDiffItem,
  SyncDiffResult,
  SyncJobResult,
} from '@eridani/shared';
import { parseAndValidateAlbumId, resolveAlbumPath } from '../config.js';
import { buildNasRemoteSpec, buildSshRshArg, isRawSubfolder } from './scanner.js';

const execFileAsync = promisify(execFile);

const recentJobs = new Map<string, SyncJobResult>();

export function listRecentSyncJobs(): SyncJobResult[] {
  return Array.from(recentJobs.values()).sort((a, b) => b.startedAt.localeCompare(a.startedAt));
}

export async function testNasConnection(config: AppConfig): Promise<NasConnectionStatus> {
  const started = Date.now();
  const checkedAt = new Date().toISOString();

  let rsyncVersion: string | undefined;
  try {
    const { stdout } = await execFileAsync('rsync', ['--version'], { timeout: 4000 });
    rsyncVersion = stdout.split('\n')[0]?.trim();
  } catch {
    return {
      mode: config.nasMode,
      reachable: false,
      message: 'rsync binary was not found on PATH.',
      checkedAt,
    };
  }

  if (config.nasMode === 'local') {
    if (!config.nasLocalPath) {
      return {
        mode: 'local',
        reachable: false,
        message: 'NAS local / mounted path is not set.',
        rsyncVersion,
        checkedAt,
      };
    }
    try {
      const stat = await fs.stat(config.nasLocalPath);
      if (!stat.isDirectory()) {
        return {
          mode: 'local',
          reachable: false,
          message: `Path is not a directory: ${config.nasLocalPath}`,
          rsyncVersion,
          checkedAt,
        };
      }
      return {
        mode: 'local',
        reachable: true,
        message: `Connected to local NAS path (${config.nasLocalPath})`,
        latencyMs: Date.now() - started,
        rsyncVersion,
        checkedAt,
      };
    } catch {
      return {
        mode: 'local',
        reachable: false,
        message: `Path does not exist or is unmounted: ${config.nasLocalPath}`,
        rsyncVersion,
        checkedAt,
      };
    }
  }

  // SSH mode
  if (!config.nasSshHost || !config.nasRemotePath) {
    return {
      mode: 'ssh',
      reachable: false,
      message: 'Enter your Synology NAS hostname/IP and remote archive path.',
      rsyncVersion,
      checkedAt,
    };
  }

  try {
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
    // Validate directory access and rsync presence on Synology
    const safeRemote = config.nasRemotePath.replace(/'/g, "'\\''");
    sshArgs.push(target, `test -d '${safeRemote}' && which rsync`);

    await execFileAsync('ssh', sshArgs, { timeout: 8000 });
    return {
      mode: 'ssh',
      reachable: true,
      message: `Connected to ${target}:${config.nasRemotePath} over SSH + rsync`,
      latencyMs: Date.now() - started,
      rsyncVersion,
      checkedAt,
    };
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    return {
      mode: 'ssh',
      reachable: false,
      message: `SSH connection failed: ${msg}`,
      latencyMs: Date.now() - started,
      rsyncVersion,
      checkedAt,
    };
  }
}

/**
 * Parses `rsync -i` (`--itemize-changes`) output into structured SyncDiffItem entries.
 * Works across GNU rsync 3.x, macOS rsync 2.6.9, and Apple openrsync.
 */
export function parseRsyncItemizedOutput(
  stdout: string,
  direction: 'push' | 'pull',
): SyncDiffItem[] {
  const items: SyncDiffItem[] = [];
  for (const rawLine of stdout.split('\n')) {
    const line = rawLine.trimEnd();
    if (!line) continue;

    if (line.startsWith('*deleting ')) {
      const rel = line.slice('*deleting '.length).trim();
      if (rel && !rel.endsWith('/')) {
        items.push({
          relativePath: rel,
          action: 'delete',
          itemizeCode: '*deleting',
        });
      }
      continue;
    }

    // Standard rsync itemize format: 9-11 char code + space + relative path
    // Example (GNU rsync): >f+++++++++ IMG_0001.DNG
    // Example (Apple openrsync): >f+++++++ Raw/IMG_0001.DNG
    // Example: >f.st...... IMG_0001.DNG.rrdata
    // Example: <f+++++++++ IMG_0002.JPG
    const m = line.match(/^([<>ch.*][fdLDS][.+a-zA-Z?]{7,9})\s+(.+)$/);
    if (!m) continue;
    const code = m[1];
    const relPath = m[2].trim();

    // Only report regular files (index 1 === 'f')
    if (code[1] !== 'f') continue;
    if (relPath.startsWith('.') || relPath.includes('/.')) continue;

    const isNew = code.includes('+++++++');
    let action: SyncDiffItem['action'];
    if (direction === 'pull') {
      action = 'download';
    } else {
      action = isNew ? 'upload' : 'update';
    }

    items.push({
      relativePath: relPath,
      action,
      itemizeCode: code,
    });
  }
  return items;
}

function buildRsyncEndpoints(
  config: AppConfig,
  albumId: string,
  direction: 'push' | 'pull',
): { src: string; dst: string; extraArgs: string[]; localAlbumDir: string; nasAlbumDir: string } {
  const { normalizedId } = parseAndValidateAlbumId(albumId);
  const localAlbumDir = resolveAlbumPath(config.localRoot, normalizedId);

  if (config.nasMode === 'local') {
    const nasAlbumDir = resolveAlbumPath(config.nasLocalPath, normalizedId);
    const src = direction === 'push' ? `${localAlbumDir}/` : `${nasAlbumDir}/`;
    const dst = direction === 'push' ? `${nasAlbumDir}/` : `${localAlbumDir}/`;
    return { src, dst, extraArgs: [], localAlbumDir, nasAlbumDir };
  }

  const nasAlbumDir = `${config.nasRemotePath.replace(/\/+$/, '')}/${normalizedId}`;
  const remoteSpec = buildNasRemoteSpec(config, normalizedId, true);
  const src = direction === 'push' ? `${localAlbumDir}/` : remoteSpec;
  const dst = direction === 'push' ? remoteSpec : `${localAlbumDir}/`;
  return {
    src,
    dst,
    extraArgs: ['-z', '-e', buildSshRshArg(config)],
    localAlbumDir,
    nasAlbumDir,
  };
}

const COMMON_EXCLUDES = [
  '--exclude=.DS_Store',
  '--exclude=@eaDir',
  '--exclude=._*',
  '--exclude=Thumbs.db',
];

async function ensureDestinationDirectory(
  config: AppConfig,
  albumId: string,
  direction: 'push' | 'pull',
): Promise<void> {
  const { normalizedId } = parseAndValidateAlbumId(albumId);
  if (direction === 'pull') {
    const localDir = resolveAlbumPath(config.localRoot, normalizedId);
    await fs.mkdir(localDir, { recursive: true });
    return;
  }

  // direction === 'push'
  if (config.nasMode === 'local') {
    const nasDir = resolveAlbumPath(config.nasLocalPath, normalizedId);
    await fs.mkdir(nasDir, { recursive: true });
    return;
  }

  // Ensure remote directory hierarchy exists via ssh mkdir -p
  const remoteDir = `${config.nasRemotePath.replace(/\/+$/, '')}/${normalizedId}`;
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

export async function previewAlbumSync(
  config: AppConfig,
  albumId: string,
  direction: 'push' | 'pull',
  useChecksum = false,
): Promise<SyncDiffResult> {
  const { normalizedId } = parseAndValidateAlbumId(albumId);
  const { src, dst, extraArgs } = buildRsyncEndpoints(config, normalizedId, direction);

  const args = [
    '-a',
    '-i',
    '--dry-run',
    ...(useChecksum ? ['--checksum'] : []),
    ...COMMON_EXCLUDES,
    ...extraArgs,
    src,
    dst,
  ];

  // If destination parent doesn't exist locally in dry-run, rsync still lists all files as new
  // except when local destination parent dir is missing in local mode; handle gracefully!
  let stdout = '';
  try {
    const res = await execFileAsync('rsync', args, { timeout: 30000, maxBuffer: 16 * 1024 * 1024 });
    stdout = res.stdout;
  } catch (err) {
    // In local mode, if destination album doesn't exist yet during dry-run, fallback to comparing against an empty temp dir
    if (config.nasMode === 'local') {
      const localSrcDir = direction === 'push'
        ? resolveAlbumPath(config.localRoot, normalizedId)
        : resolveAlbumPath(config.nasLocalPath, normalizedId);
      const entries = await fs.readdir(localSrcDir, { withFileTypes: true }).catch(() => []);
      const items: SyncDiffItem[] = [];
      for (const e of entries) {
        if (e.name.startsWith('.')) continue;
        if (e.isFile()) {
          items.push({
            relativePath: e.name,
            action: direction === 'push' ? 'upload' : 'download',
            itemizeCode: direction === 'push' ? '>f+++++++++' : '<f+++++++++',
          });
        } else if (e.isDirectory() && isRawSubfolder(e.name)) {
          const rawEntries = await fs
            .readdir(path.join(localSrcDir, e.name), { withFileTypes: true })
            .catch(() => []);
          for (const re of rawEntries) {
            if (!re.isFile() || re.name.startsWith('.')) continue;
            items.push({
              relativePath: `${e.name}/${re.name}`,
              action: direction === 'push' ? 'upload' : 'download',
              itemizeCode: direction === 'push' ? '>f+++++++++' : '<f+++++++++',
            });
          }
        }
      }
      return {
        albumId: normalizedId,
        direction,
        commandPreview: `rsync ${args.join(' ')}`,
        items,
        totalChanges: items.length,
        rawOutput: items.map((i) => `${i.itemizeCode} ${i.relativePath}`).join('\n'),
      };
    }
    throw err;
  }

  const items = parseRsyncItemizedOutput(stdout, direction);
  return {
    albumId: normalizedId,
    direction,
    commandPreview: `rsync ${args.join(' ')}`,
    items,
    totalChanges: items.length,
    rawOutput: stdout.trim(),
  };
}

export async function runAlbumSync(
  config: AppConfig,
  albumId: string,
  direction: 'push' | 'pull',
): Promise<SyncJobResult> {
  const { normalizedId } = parseAndValidateAlbumId(albumId);
  const jobId = crypto.randomUUID().slice(0, 8);
  const job: SyncJobResult = {
    jobId,
    albumId: normalizedId,
    action: direction,
    status: 'running',
    startedAt: new Date().toISOString(),
    transferredCount: 0,
    bytesTransferred: 0,
    message: direction === 'push' ? 'Syncing album to NAS...' : 'Pulling album to Mac...',
    output: '',
  };
  recentJobs.set(jobId, job);

  try {
    await ensureDestinationDirectory(config, normalizedId, direction);
    const { src, dst, extraArgs } = buildRsyncEndpoints(config, normalizedId, direction);
    const args = ['-a', '-i', ...COMMON_EXCLUDES, ...extraArgs, src, dst];

    const { stdout, stderr } = await execFileAsync('rsync', args, {
      timeout: 10 * 60 * 1000,
      maxBuffer: 32 * 1024 * 1024,
    });

    const items = parseRsyncItemizedOutput(stdout, direction);
    job.status = 'completed';
    job.finishedAt = new Date().toISOString();
    job.transferredCount = items.length;
    job.output = [stdout, stderr].filter(Boolean).join('\n').trim();
    job.message =
      items.length === 0
        ? 'Already up to date.'
        : direction === 'push'
          ? `Synced ${items.length} file${items.length === 1 ? '' : 's'} to NAS.`
          : `Pulled ${items.length} file${items.length === 1 ? '' : 's'} to Mac.`;
    return job;
  } catch (err) {
    job.status = 'failed';
    job.finishedAt = new Date().toISOString();
    job.message = err instanceof Error ? err.message : String(err);
    job.output = job.message;
    return job;
  }
}

/**
 * Safely offloads a local album from the Mac ONLY after verifying via
 * `rsync --checksum --dry-run` that every single local file exists identically on the NAS.
 */
export async function offloadAlbumFromMac(
  config: AppConfig,
  albumId: string,
): Promise<SyncJobResult> {
  const { normalizedId } = parseAndValidateAlbumId(albumId);
  const jobId = crypto.randomUUID().slice(0, 8);
  const job: SyncJobResult = {
    jobId,
    albumId: normalizedId,
    action: 'offload',
    status: 'running',
    startedAt: new Date().toISOString(),
    transferredCount: 0,
    bytesTransferred: 0,
    message: 'Verifying checksums against NAS before offloading...',
    output: '',
  };
  recentJobs.set(jobId, job);

  try {
    const localDir = resolveAlbumPath(config.localRoot, normalizedId);
    // Ensure local directory exists
    await fs.access(localDir);

    // 1. Verify NAS copy exists and matches every local file by checksum
    const verify = await previewAlbumSync(config, normalizedId, 'push', true);
    if (verify.totalChanges > 0) {
      job.status = 'failed';
      job.finishedAt = new Date().toISOString();
      job.message = `Cannot offload: ${verify.totalChanges} file(s) are not yet synced identically to the NAS. Push to NAS first.`;
      job.output = verify.rawOutput;
      return job;
    }

    // 2. Calculate reclaimed bytes before removal (including Raw/ subfolders)
    let reclaimedBytes = 0;
    let removedFiles = 0;
    const countDir = async (dir: string) => {
      const entries = await fs.readdir(dir, { withFileTypes: true });
      for (const e of entries) {
        const full = path.join(dir, e.name);
        if (e.isFile()) {
          const s = await fs.stat(full);
          reclaimedBytes += s.size;
          removedFiles += 1;
        } else if (e.isDirectory()) {
          await countDir(full);
        }
      }
    };
    await countDir(localDir);

    // 3. Remove local album folder safely
    await fs.rm(localDir, { recursive: true, force: false });

    // Clean up empty year directory if no other local albums remain in that year
    const yearDir = path.dirname(localDir);
    const remainingInYear = await fs.readdir(yearDir).catch(() => ['keep']);
    if (remainingInYear.length === 0) {
      await fs.rmdir(yearDir).catch(() => {});
    }

    job.status = 'completed';
    job.finishedAt = new Date().toISOString();
    job.transferredCount = removedFiles;
    job.bytesTransferred = reclaimedBytes;
    job.message = `Verified on NAS and offloaded ${removedFiles} local file(s) from Mac.`;
    job.output = `Removed local copy: ${localDir}`;
    return job;
  } catch (err) {
    job.status = 'failed';
    job.finishedAt = new Date().toISOString();
    job.message = err instanceof Error ? err.message : String(err);
    job.output = job.message;
    return job;
  }
}
