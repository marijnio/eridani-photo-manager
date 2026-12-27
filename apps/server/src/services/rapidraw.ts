import { execFile } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';
import { AppConfig } from '@eridani/shared';

const execFileAsync = promisify(execFile);

export function resolveRapidRawCliPath(config: AppConfig): string {
  const configured = (config.rapidRawAppPath || '').trim();
  if (!configured) {
    return '/Applications/RapidRAW.app/Contents/MacOS/RapidRAW';
  }
  if (configured.toLowerCase().endsWith('.app')) {
    return path.join(configured, 'Contents', 'MacOS', 'RapidRAW');
  }
  return configured;
}

export async function checkRapidRawCli(
  config: AppConfig,
): Promise<{ available: boolean; binaryPath: string }> {
  const binaryPath = resolveRapidRawCliPath(config);
  try {
    await fs.access(binaryPath, fs.constants.X_OK);
    return { available: true, binaryPath };
  } catch {
    return { available: false, binaryPath };
  }
}

export async function renderWithRapidRawCli(
  binaryPath: string,
  sourceFile: string,
  outputFile: string,
  quality = 95,
): Promise<void> {
  await execFileAsync(
    binaryPath,
    [
      'export',
      sourceFile,
      '--output',
      outputFile,
      '--format',
      'jpg',
      '--quality',
      String(quality),
      '--color-space',
      'srgb',
      '--keep-metadata',
      '--on-conflict',
      'overwrite',
    ],
    { timeout: 120_000, maxBuffer: 16 * 1024 * 1024 },
  );
}

export async function openInRapidRaw(
  config: AppConfig,
  targetPath: string,
): Promise<{ ok: boolean; message: string }> {
  await fs.access(targetPath);

  if (os.platform() === 'darwin') {
    const appPath = config.rapidRawAppPath || '/Applications/RapidRAW.app';
    try {
      await execFileAsync('open', ['-a', appPath, targetPath], { timeout: 5000 });
      return { ok: true, message: `Opened in RapidRAW: ${targetPath}` };
    } catch (err) {
      return {
        ok: false,
        message: `Could not launch RapidRAW (${appPath}): ${
          err instanceof Error ? err.message : String(err)
        }`,
      };
    }
  }

  return {
    ok: false,
    message: `RapidRAW launch is configured for macOS (current host: ${os.platform()}). File path: ${targetPath}`,
  };
}

export async function revealInFileManager(
  targetPath: string,
): Promise<{ ok: boolean; message: string }> {
  await fs.access(targetPath);

  if (os.platform() === 'darwin') {
    await execFileAsync('open', ['-R', targetPath], { timeout: 5000 });
    return { ok: true, message: `Revealed in Finder: ${targetPath}` };
  }

  return {
    ok: true,
    message: `Path on disk: ${targetPath}`,
  };
}
