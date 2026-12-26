import crypto from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';
import sharp from 'sharp';
import { getThumbsDir } from '../config.js';
import { extractEmbeddedJpegFromRaw } from '../utils/dngPreview.js';

export type ThumbnailVariant = 'grid' | 'preview';

const VARIANT_WIDTH: Record<ThumbnailVariant, number> = {
  grid: 520,
  preview: 1800,
};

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

export async function getOrCreateThumbnail(
  sourceFilePath: string,
  variant: ThumbnailVariant = 'grid',
): Promise<{ buffer: Buffer; contentType: string }> {
  const stat = await fs.stat(sourceFilePath);
  const key = crypto
    .createHash('sha256')
    .update(`${sourceFilePath}|${stat.size}|${Math.floor(stat.mtimeMs)}|${variant}`)
    .digest('hex')
    .slice(0, 32);

  const thumbsDir = getThumbsDir();
  const cachedPath = path.join(thumbsDir, `${key}.webp`);

  try {
    const cached = await fs.readFile(cachedPath);
    return { buffer: cached, contentType: 'image/webp' };
  } catch {
    // Cache miss — generate below
  }

  await fs.mkdir(thumbsDir, { recursive: true });
  const ext = path.extname(sourceFilePath).toLowerCase();
  const targetWidth = VARIANT_WIDTH[variant];

  let input: string | Buffer = sourceFilePath;
  if (RAW_EXTS.has(ext)) {
    const embedded = await extractEmbeddedJpegFromRaw(sourceFilePath);
    if (!embedded) {
      // Return a crisp generated fallback badge SVG for RAW without embedded JPEG
      const svg = makeRawPlaceholderSvg(path.basename(sourceFilePath), ext.slice(1).toUpperCase());
      return { buffer: Buffer.from(svg, 'utf8'), contentType: 'image/svg+xml' };
    }
    input = embedded;
  }

  const rendered = await sharp(input, { failOn: 'none' })
    .rotate() // Honor EXIF orientation automatically
    .resize({ width: targetWidth, withoutEnlargement: true })
    .webp({ quality: variant === 'preview' ? 88 : 80 })
    .toBuffer();

  // Write atomically so concurrent requests never read partial files
  const tmpPath = `${cachedPath}.${process.pid}.${Date.now()}.tmp`;
  await fs.writeFile(tmpPath, rendered);
  await fs.rename(tmpPath, cachedPath).catch(() => fs.unlink(tmpPath).catch(() => {}));

  return { buffer: rendered, contentType: 'image/webp' };
}

function makeRawPlaceholderSvg(filename: string, extLabel: string): string {
  const safeName = filename.replace(/[<>&"]/g, '');
  return `<svg xmlns="http://www.w3.org/2000/svg" width="520" height="360" viewBox="0 0 520 360">
    <rect width="520" height="360" fill="#18181b"/>
    <rect x="20" y="20" width="480" height="320" rx="8" fill="none" stroke="#2e2e34" stroke-dasharray="6 6"/>
    <text x="260" y="168" fill="#d99b4e" font-family="ui-monospace, monospace" font-size="24" font-weight="600" text-anchor="middle">${extLabel} RAW</text>
    <text x="260" y="202" fill="#8e8e98" font-family="system-ui, sans-serif" font-size="13" text-anchor="middle">${safeName}</text>
  </svg>`;
}
