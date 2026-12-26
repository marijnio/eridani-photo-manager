import crypto from 'node:crypto';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { AppConfig, IngestDevice } from '@eridani/shared';

const IGNORED_MACOS_VOLUMES = new Set([
  'Macintosh HD',
  'Macintosh HD - Data',
  'Preboot',
  'Recovery',
  'VM',
  'Update',
  'Time Machine Backups',
  'com.apple.TimeMachine.localsnapshots',
]);

function makeDeviceId(mountPath: string): string {
  return crypto.createHash('sha1').update(path.resolve(mountPath)).digest('hex').slice(0, 12);
}

async function hasDcimDirectory(dirPath: string): Promise<boolean> {
  try {
    const stat = await fs.stat(path.join(dirPath, 'DCIM'));
    return stat.isDirectory();
  } catch {
    return false;
  }
}

async function getDiskStats(dirPath: string): Promise<{ freeBytes?: number; totalBytes?: number }> {
  try {
    const s = await fs.statfs(dirPath);
    return {
      freeBytes: Number(s.bavail) * Number(s.bsize),
      totalBytes: Number(s.blocks) * Number(s.bsize),
    };
  } catch {
    return {};
  }
}

export async function listIngestDevices(config: AppConfig): Promise<IngestDevice[]> {
  const devices: IngestDevice[] = [];
  const seen = new Set<string>();

  const addCandidate = async (
    mountPath: string,
    kind: IngestDevice['kind'],
    overrideName?: string,
  ) => {
    const resolved = path.resolve(mountPath);
    if (seen.has(resolved)) return;
    // Never list the archive roots themselves as camera devices
    if (
      resolved === path.resolve(config.localRoot) ||
      (config.nasLocalPath && resolved === path.resolve(config.nasLocalPath))
    ) {
      return;
    }

    try {
      const stat = await fs.stat(resolved);
      if (!stat.isDirectory()) return;
    } catch {
      return;
    }

    seen.add(resolved);
    const hasDcim = await hasDcimDirectory(resolved);
    const disk = await getDiskStats(resolved);
    devices.push({
      id: makeDeviceId(resolved),
      name: overrideName ?? path.basename(resolved),
      mountPath: resolved,
      kind: hasDcim && kind === 'folder' ? 'sd_card' : kind,
      hasDcim,
      freeBytes: disk.freeBytes,
      totalBytes: disk.totalBytes,
    });
  };

  // 1. Explicitly configured extra device paths (and sandbox SD card)
  for (const extra of config.extraDevicePaths) {
    const isSandbox = config.sandboxActive && extra.includes('sandbox');
    await addCandidate(
      extra,
      isSandbox ? 'sandbox' : 'folder',
      isSandbox ? 'SD Card — LEICA Q3 (Sandbox)' : undefined,
    );
  }

  // 2. macOS /Volumes detection
  if (os.platform() === 'darwin') {
    try {
      const entries = await fs.readdir('/Volumes', { withFileTypes: true });
      for (const entry of entries) {
        if (entry.name.startsWith('.') || IGNORED_MACOS_VOLUMES.has(entry.name)) continue;
        const volPath = path.join('/Volumes', entry.name);
        const dcim = await hasDcimDirectory(volPath);
        await addCandidate(volPath, dcim ? 'sd_card' : 'camera', entry.name);
      }
    } catch {
      // /Volumes unavailable
    }
  }

  // 3. Linux removable media mounts (/media/<user>/*)
  if (os.platform() === 'linux') {
    const user = os.userInfo().username;
    for (const base of [`/media/${user}`, `/run/media/${user}`]) {
      try {
        const entries = await fs.readdir(base, { withFileTypes: true });
        for (const entry of entries) {
          if (!entry.isDirectory() || entry.name.startsWith('.')) continue;
          const volPath = path.join(base, entry.name);
          const dcim = await hasDcimDirectory(volPath);
          await addCandidate(volPath, dcim ? 'sd_card' : 'camera', entry.name);
        }
      } catch {
        // Not present
      }
    }
  }

  return devices;
}
