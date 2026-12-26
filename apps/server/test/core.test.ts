import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { parseAndValidateAlbumId } from '../src/config.js';
import { parseXmpContent } from '../src/services/xmp.js';
import {
  extractLogicalStem,
  parseAlbumFolderName,
  parseRsyncListOutput,
} from '../src/services/scanner.js';
import { parseRsyncItemizedOutput } from '../src/services/sync.js';
import { buildApp } from '../src/app.js';

describe('Domain unit tests', () => {
  it('validates album IDs and rejects traversal attempts', () => {
    const ok = parseAndValidateAlbumId('Personal/2026/20260821 Tschengla');
    expect(ok).toEqual({
      category: 'Personal',
      year: '2026',
      folderName: '20260821 Tschengla',
      normalizedId: 'Personal/2026/20260821 Tschengla',
    });

    expect(() => parseAndValidateAlbumId('Personal/2026/..')).toThrow();
    expect(() => parseAndValidateAlbumId('InvalidRoot/2026/Test')).toThrow();
    expect(() => parseAndValidateAlbumId('Work/26/ShortYear')).toThrow();
  });

  it('groups RAW, JPEG, .rrdata, and .xmp sidecars to one logical stem', () => {
    expect(extractLogicalStem('L1004210.DNG')).toBe('L1004210');
    expect(extractLogicalStem('L1004210.JPG')).toBe('L1004210');
    expect(extractLogicalStem('L1004210.DNG.rrdata')).toBe('L1004210');
    expect(extractLogicalStem('L1004210.rrdata')).toBe('L1004210');
    expect(extractLogicalStem('L1004210.DNG.xmp')).toBe('L1004210');
    expect(extractLogicalStem('L1004210.xmp')).toBe('L1004210');
  });

  it('parses YYYYMMDD and YYYY-MM-DD album folder names', () => {
    expect(parseAlbumFolderName('20260821 Tschengla')).toEqual({
      datePrefix: '2026-08-21',
      title: 'Tschengla',
    });
    expect(parseAlbumFolderName('2026-09-04 Studio Noord')).toEqual({
      datePrefix: '2026-09-04',
      title: 'Studio Noord',
    });
  });

  it('parses RapidRAW / Lightroom XMP ratings, reject flag, and keywords', () => {
    const pickXml = `<rdf:Description xmp:Rating="5" xmp:Label="Yellow" digiKam:PickLabel="3">
      <dc:subject><rdf:Bag><rdf:li>Alps</rdf:li><rdf:li>Tschengla</rdf:li></rdf:Bag></dc:subject>
    </rdf:Description>`;
    expect(parseXmpContent(pickXml)).toMatchObject({
      rating: 5,
      label: 'Yellow',
      pickFlag: 'pick',
      keywords: ['Alps', 'Tschengla'],
    });

    const rejectXml = `<rdf:Description xmp:Rating="-1" />`;
    expect(parseXmpContent(rejectXml)).toMatchObject({
      rating: undefined,
      pickFlag: 'reject',
    });
  });

  it('parses rsync --list-only output for remote Synology scanning', () => {
    const sample = [
      'drwxr-xr-x          4,096 2026/08/21 12:00:00 Personal/2026/20260821 Tschengla',
      '-rw-r--r--     24,100,000 2026/08/21 17:12:00 Personal/2026/20260821 Tschengla/L1004210.DNG',
      '-rw-r--r--      3,200,000 2026/08/21 17:12:00 Personal/2026/20260821 Tschengla/L1004210.JPG',
    ].join('\n');
    const albums = parseRsyncListOutput(sample, '/volume1/PhotoArchive', ['Work', 'Personal', 'Analog']);
    const album = albums.get('Personal/2026/20260821 Tschengla');
    expect(album).toBeDefined();
    expect(album?.files.length).toBe(2);
    expect(album?.totalBytes).toBe(27_300_000);
  });

  it('parses rsync itemized output into structured diffs', () => {
    const out = [
      '>f+++++++++ L1004213.DNG',
      '>f.st...... L1004210.DNG.rrdata',
      '.d..t...... ./',
    ].join('\n');
    const items = parseRsyncItemizedOutput(out, 'push');
    expect(items).toEqual([
      { relativePath: 'L1004213.DNG', action: 'upload', itemizeCode: '>f+++++++++' },
      { relativePath: 'L1004210.DNG.rrdata', action: 'update', itemizeCode: '>f.st......' },
    ]);
  });
});

describe('End-to-end API workflows (sandbox, thumbnails, rsync sync, offload, ingest)', () => {
  let tmpHome: string;
  let originalHome: string | undefined;

  beforeAll(async () => {
    originalHome = process.env.ERIDANI_HOME;
    tmpHome = await fs.mkdtemp(path.join(os.tmpdir(), 'eridani-test-'));
    process.env.ERIDANI_HOME = tmpHome;
  });

  afterAll(async () => {
    if (originalHome === undefined) delete process.env.ERIDANI_HOME;
    else process.env.ERIDANI_HOME = originalHome;
    await fs.rm(tmpHome, { recursive: true, force: true });
  });

  it('initializes sandbox, groups photos, extracts DNG previews, syncs, offloads safely, and ingests from SD card', async () => {
    const app = await buildApp();

    // 1. Init sandbox
    const initRes = await app.inject({ method: 'POST', url: '/api/sandbox/init' });
    expect(initRes.statusCode).toBe(200);

    // 2. Verify all 4 album sync states
    const albumsRes = await app.inject({ method: 'GET', url: '/api/albums' });
    expect(albumsRes.statusCode).toBe(200);
    const { albums, nasReachable } = albumsRes.json();
    expect(nasReachable).toBe(true);
    expect(albums).toHaveLength(4);

    const byId = new Map<string, any>(albums.map((a: any) => [a.id, a]));
    expect(byId.get('Personal/2026/20260821 Tschengla').syncStatus).toBe('out_of_sync');
    expect(byId.get('Work/2026/20260904 Studio Noord').syncStatus).toBe('local_only');
    expect(byId.get('Analog/2026/20260712 Portra 400 Amsterdam').syncStatus).toBe('synced');
    expect(byId.get('Personal/2025/20251018 Texel Dunes').syncStatus).toBe('nas_only');

    // 3. Verify DNG-only embedded preview thumbnail generation
    const workDetailRes = await app.inject({
      method: 'GET',
      url: `/api/albums/${encodeURIComponent('Work/2026/20260904 Studio Noord')}`,
    });
    expect(workDetailRes.statusCode).toBe(200);
    const workDetail = workDetailRes.json();
    const dngOnlyPhoto = workDetail.photos.find((p: any) => p.rawFile && !p.jpegFile);
    expect(dngOnlyPhoto).toBeDefined();

    const thumbRes = await app.inject({ method: 'GET', url: dngOnlyPhoto.thumbnailUrl });
    expect(thumbRes.statusCode).toBe(200);
    expect(thumbRes.headers['content-type']).toBe('image/webp');
    expect(thumbRes.rawPayload.length).toBeGreaterThan(200);

    // 4. Dry-run diff on out_of_sync album detects edited .rrdata/.xmp + new photo
    const diffRes = await app.inject({
      method: 'POST',
      url: '/api/sync/diff',
      payload: { albumId: 'Personal/2026/20260821 Tschengla', direction: 'push' },
    });
    expect(diffRes.statusCode).toBe(200);
    expect(diffRes.json().totalChanges).toBeGreaterThanOrEqual(4);

    // 5. Safety guard: Offload MUST refuse out_of_sync album
    const badOffloadRes = await app.inject({
      method: 'POST',
      url: '/api/sync/offload',
      payload: { albumId: 'Personal/2026/20260821 Tschengla' },
    });
    expect(badOffloadRes.statusCode).toBe(200);
    expect(badOffloadRes.json().status).toBe('failed');

    // 6. Push out_of_sync album to NAS -> becomes synced -> then offload succeeds -> becomes nas_only
    const pushRes = await app.inject({
      method: 'POST',
      url: '/api/sync/push',
      payload: { albumId: 'Personal/2026/20260821 Tschengla' },
    });
    expect(pushRes.json().status).toBe('completed');

    const offloadRes = await app.inject({
      method: 'POST',
      url: '/api/sync/offload',
      payload: { albumId: 'Personal/2026/20260821 Tschengla' },
    });
    expect(offloadRes.json().status).toBe('completed');

    // 7. Pull NAS-only album back to Mac -> becomes synced
    const pullRes = await app.inject({
      method: 'POST',
      url: '/api/sync/pull',
      payload: { albumId: 'Personal/2025/20251018 Texel Dunes' },
    });
    expect(pullRes.json().status).toBe('completed');

    const afterSyncAlbums = (await app.inject({ method: 'GET', url: '/api/albums' })).json().albums;
    const afterMap = new Map<string, any>(afterSyncAlbums.map((a: any) => [a.id, a]));
    expect(afterMap.get('Personal/2026/20260821 Tschengla').syncStatus).toBe('nas_only');
    expect(afterMap.get('Personal/2025/20251018 Texel Dunes').syncStatus).toBe('synced');

    // 8. Ingest from simulated SD card with duplicate detection
    const devRes = await app.inject({ method: 'GET', url: '/api/ingest/devices' });
    const devices = devRes.json().devices;
    expect(devices.length).toBe(1);

    const scanRes = await app.inject({
      method: 'GET',
      url: `/api/ingest/devices/${devices[0].id}/scan`,
    });
    const scan = scanRes.json();
    expect(scan.totalPhotos).toBe(5);
    expect(scan.alreadyImportedPhotos).toBe(1);
    expect(scan.newPhotos).toBe(4);

    const newIds = scan.groups
      .flatMap((g: any) => g.photos)
      .filter((p: any) => !p.alreadyImported)
      .map((p: any) => p.id);

    const ingestRes = await app.inject({
      method: 'POST',
      url: '/api/ingest/run',
      payload: {
        deviceId: devices[0].id,
        photoIds: newIds.slice(0, 3),
        category: 'Personal',
        year: '2026',
        albumFolderName: '20261224 Winter Alps',
        skipAlreadyImported: true,
      },
    });
    expect(ingestRes.statusCode).toBe(200);
    expect(ingestRes.json().copiedPhotos).toBe(3);
    expect(ingestRes.json().copiedFiles).toBe(6); // 3 DNG + 3 JPG

    await app.close();
  });
});
