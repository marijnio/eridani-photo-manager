import { execFile } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import { promisify } from 'node:util';
import { AppConfig } from '@eridani/shared';

const execFileAsync = promisify(execFile);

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
