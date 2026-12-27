import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { parseAndValidateAlbumId, resolveSafeAlbumFile } from '../src/config.js';
import { mergeSidecarMetadata, parseRrdataMetadata, parseXmpContent } from '../src/services/xmp.js';
import {
  buildNasRemoteSpec,
  extractLogicalStem,
  parseAlbumFolderName,
  parseRsyncListOutput,
  quoteRemoteShellPath,
} from '../src/services/scanner.js';
import { parseRsyncItemizedOutput } from '../src/services/sync.js';
import {
  computePhotoPublishFingerprint,
  selectEligiblePhotos,
} from '../src/services/publish.js';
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
    expect(extractLogicalStem('Raw/R0001323.DNG')).toBe('R0001323');
    expect(extractLogicalStem('raw/R0001323.DNG.rrdata')).toBe('R0001323');
    expect(extractLogicalStem('RAW/R0001323.DNG.xmp')).toBe('R0001323');
  });

  it('validates album-relative file paths including Raw subfolders and rejects traversal', () => {
    const albumDir = path.join(os.tmpdir(), 'eridani-album');
    expect(resolveSafeAlbumFile(albumDir, 'R0001323.JPG')).toBe(path.join(albumDir, 'R0001323.JPG'));
    expect(resolveSafeAlbumFile(albumDir, 'Raw/R0001323.DNG')).toBe(
      path.join(albumDir, 'Raw', 'R0001323.DNG'),
    );
    expect(() => resolveSafeAlbumFile(albumDir, '../secret.txt')).toThrow();
    expect(() => resolveSafeAlbumFile(albumDir, 'Raw/../../secret.txt')).toThrow();
    expect(() => resolveSafeAlbumFile(albumDir, '')).toThrow();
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

  it('parses RapidRAW .rrdata JSON metadata and merges with XMP sidecars', () => {
    const meta = parseRrdataMetadata(
      JSON.stringify({ version: 1, rating: 4, tags: null, adjustments: {} }),
    );
    expect(meta).toMatchObject({
      rating: 4,
      pickFlag: 'none',
      keywords: [],
    });

    const rejected = parseRrdataMetadata(
      JSON.stringify({ version: 1, rating: -1, tags: ['Discard'] }),
    );
    expect(rejected).toMatchObject({
      rating: undefined,
      pickFlag: 'reject',
      keywords: ['Discard'],
    });

    expect(parseRrdataMetadata('not json')).toBeUndefined();
    expect(parseRrdataMetadata(JSON.stringify({ version: 1, tags: null }))).toBeUndefined();

    const merged = mergeSidecarMetadata(
      { rating: 3, pickFlag: 'pick', keywords: ['Family'] },
      { rating: 4, pickFlag: 'none', keywords: ['Christmas'] },
      'rrdata',
    );
    expect(merged).toMatchObject({
      rating: 4,
      pickFlag: 'pick',
      keywords: ['Christmas', 'Family'],
    });
  });

  it('parses rsync --list-only output for remote Synology scanning including Raw subfolders', () => {
    const sample = [
      'drwxr-xr-x          4,096 2026/08/21 12:00:00 Personal/2026/20260821 Tschengla',
      'drwxr-xr-x          4,096 2026/08/21 12:00:00 Personal/2026/20260821 Tschengla/Raw',
      '-rw-r--r--     24,100,000 2026/08/21 17:12:00 Personal/2026/20260821 Tschengla/Raw/L1004210.DNG',
      '-rw-r--r--      3,200,000 2026/08/21 17:12:00 Personal/2026/20260821 Tschengla/L1004210.JPG',
    ].join('\n');
    const albums = parseRsyncListOutput(sample, '/volume1/PhotoArchive', ['Work', 'Personal', 'Analog']);
    const album = albums.get('Personal/2026/20260821 Tschengla');
    expect(album).toBeDefined();
    expect(album?.files.map((f) => f.name)).toEqual(['Raw/L1004210.DNG', 'L1004210.JPG']);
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

  it('shell-quotes remote rsync paths containing spaces and single quotes', () => {
    expect(quoteRemoteShellPath("/volume1/photo/20261226 Peter's Party/")).toBe(
      "'/volume1/photo/20261226 Peter'\\''s Party/'",
    );
    const spec = buildNasRemoteSpec(
      {
        nasSshUser: 'marijn',
        nasSshHost: 'nas.local',
        nasRemotePath: '/volume1/PhotoArchive',
      } as any,
      'Personal/2026/20261226 Kerst bij Peter en Irma',
      true,
    );
    expect(spec).toBe(
      "marijn@nas.local:'/volume1/PhotoArchive/Personal/2026/20261226 Kerst bij Peter en Irma/'",
    );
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

  it('selects eligible photos and computes deterministic publish fingerprints', () => {
    const basePhoto = (id: string, rating?: number, pickFlag: 'pick' | 'reject' | 'none' = 'none') => ({
      id,
      albumId: 'Personal/2026/20260821 Tschengla',
      displayName: id,
      rawFile: { name: `${id}.DNG`, size: 1000, mtimeMs: 1000, kind: 'raw' as const },
      jpegFile: { name: `${id}.JPG`, size: 500, mtimeMs: 1000, kind: 'jpeg' as const },
      rrdataFile: { name: `${id}.DNG.rrdata`, size: 120, mtimeMs: 2000, kind: 'rrdata' as const },
      xmpFile: { name: `${id}.DNG.xmp`, size: 200, mtimeMs: 2000, kind: 'xmp' as const },
      hasRapidRawEdits: true,
      totalBytes: 1820,
      mtimeMs: 2000,
      location: 'local' as const,
      xmp: { rating, pickFlag, keywords: [] },
    });

    const photos = [
      basePhoto('P1', 5, 'pick'),
      basePhoto('P2', 4, 'pick'),
      basePhoto('P3', 2, 'none'),
      basePhoto('P4', 5, 'reject'),
    ];

    expect(selectEligiblePhotos(photos, { selectionMode: 'all_non_rejected', minRating: 3 }).map((p) => p.id)).toEqual(['P1', 'P2', 'P3']);
    expect(selectEligiblePhotos(photos, { selectionMode: 'picks_only', minRating: 3 }).map((p) => p.id)).toEqual(['P1', 'P2']);
    expect(selectEligiblePhotos(photos, { selectionMode: 'min_rating', minRating: 5 }).map((p) => p.id)).toEqual(['P1']);

    const fp1 = computePhotoPublishFingerprint(photos[0], 2560, 85);
    const edited = { ...photos[0], rrdataFile: { ...photos[0].rrdataFile!, mtimeMs: 9999 } };
    const fpEdited = computePhotoPublishFingerprint(edited, 2560, 85);
    const fpQuality = computePhotoPublishFingerprint(photos[0], 2560, 92);
    const fpSize = computePhotoPublishFingerprint(photos[0], 1920, 85);
    expect(fpEdited).not.toBe(fp1);
    expect(fpQuality).not.toBe(fp1);
    expect(fpSize).not.toBe(fp1);
  });

  it('publishes to Synology Photos target, detects stale .rrdata edits, updates incrementally, prunes via rsync --delete, and unpublishes', async () => {
    const app = await buildApp();

    // Re-init fresh sandbox with Phase 2 publish state
    const initRes = await app.inject({ method: 'POST', url: '/api/sandbox/init' });
    expect(initRes.statusCode).toBe(200);
    const cfg = initRes.json().config;
    const pubRoot = cfg.synologyPhotosLocalPath;

    // 1. Check initial seeded publish status
    const status1 = (await app.inject({ method: 'GET', url: '/api/publish/status' })).json();
    const map1 = new Map<string, any>(status1.albums.map((a: any) => [a.albumId, a]));
    expect(map1.get('Analog/2026/20260712 Portra 400 Amsterdam').status).toBe('published');
    expect(map1.get('Personal/2026/20260821 Tschengla').status).toBe('unpublished');
    expect(map1.get('Work/2026/20260904 Studio Noord').status).toBe('disabled');

    // 2. Publish Tschengla -> 4 JPEGs written
    const pubTschengla = (
      await app.inject({
        method: 'POST',
        url: `/api/publish/albums/${encodeURIComponent('Personal/2026/20260821 Tschengla')}/run`,
      })
    ).json();
    expect(pubTschengla.status).toBe('completed');
    expect(pubTschengla.renderedCount).toBe(4);
    expect(pubTschengla.skippedCount).toBe(0);

    const tschenglaPubDir = path.join(pubRoot, 'Personal/2026/20260821 Tschengla');
    const filesAfterPublish = (await fs.readdir(tschenglaPubDir)).sort();
    expect(filesAfterPublish).toEqual(['L1004210.jpg', 'L1004211.jpg', 'L1004212.jpg', 'L1004213.jpg']);

    // 3. Mutate L1004210.DNG.rrdata locally -> album must become stale with toRenderCount: 1
    const rrdataPath = path.join(cfg.localRoot, 'Personal/2026/20260821 Tschengla/L1004210.DNG.rrdata');
    const prevContent = await fs.readFile(rrdataPath, 'utf8');
    await fs.writeFile(rrdataPath, prevContent + '\n');
    const newer = new Date(Date.now() + 5000);
    await fs.utimes(rrdataPath, newer, newer);

    const status2 = (await app.inject({ method: 'GET', url: '/api/publish/status' })).json();
    const tschengla2 = status2.albums.find((a: any) => a.albumId === 'Personal/2026/20260821 Tschengla');
    expect(tschengla2.status).toBe('stale');
    expect(tschengla2.toRenderCount).toBe(1);

    // 4. Re-publish incrementally -> 1 rendered, 3 skipped
    const repub = (
      await app.inject({
        method: 'POST',
        url: `/api/publish/albums/${encodeURIComponent('Personal/2026/20260821 Tschengla')}/run`,
      })
    ).json();
    expect(repub.status).toBe('completed');
    expect(repub.renderedCount).toBe(1);
    expect(repub.skippedCount).toBe(3);

    // 5. Switch filter to min_rating: 5 -> toRemoveCount: 3 -> re-publish prunes via rsync --delete
    const ruleRes = (
      await app.inject({
        method: 'PUT',
        url: `/api/publish/albums/${encodeURIComponent('Personal/2026/20260821 Tschengla')}/rule`,
        payload: { selectionMode: 'min_rating', minRating: 5 },
      })
    ).json();
    expect(ruleRes.status).toBe('stale');
    expect(ruleRes.toRemoveCount).toBe(3);

    const pruned = (
      await app.inject({
        method: 'POST',
        url: `/api/publish/albums/${encodeURIComponent('Personal/2026/20260821 Tschengla')}/run`,
      })
    ).json();
    expect(pruned.status).toBe('completed');
    expect(pruned.removedCount).toBe(3);

    const filesAfterPrune = await fs.readdir(tschenglaPubDir);
    expect(filesAfterPrune).toEqual(['L1004210.jpg']);

    // 6. Unpublish removes target folder and disables rule
    const unpub = (
      await app.inject({
        method: 'POST',
        url: `/api/publish/albums/${encodeURIComponent('Personal/2026/20260821 Tschengla')}/unpublish`,
        payload: { deleteRemote: true },
      })
    ).json();
    expect(unpub.ok).toBe(true);
    await expect(fs.access(tschenglaPubDir)).rejects.toThrow();

    const status3 = (await app.inject({ method: 'GET', url: '/api/publish/status' })).json();
    const tschengla3 = status3.albums.find((a: any) => a.albumId === 'Personal/2026/20260821 Tschengla');
    expect(tschengla3.status).toBe('disabled');
    expect(tschengla3.publishedCount).toBe(0);

    await app.close();
  });

  it('supports DNG and sidecar files inside Raw subfolders (grouping, thumbnails, sync, offload)', async () => {
    const app = await buildApp();
    const initRes = await app.inject({ method: 'POST', url: '/api/sandbox/init' });
    expect(initRes.statusCode).toBe(200);
    const cfg = initRes.json().config;

    // Create a realistic album matching JPEGs in root + DNGs in Raw/
    const albumId = 'Personal/2026/20261226 Kerst';
    const albumDir = path.join(cfg.localRoot, albumId);
    const rawDir = path.join(albumDir, 'Raw');
    await fs.mkdir(rawDir, { recursive: true });

    // Reuse an existing sandbox DNG and JPG so thumbnails render cleanly
    const srcWorkDir = path.join(cfg.localRoot, 'Work/2026/20260904 Studio Noord');
    const srcWorkEntries = await fs.readdir(srcWorkDir);
    const sampleDng = srcWorkEntries.find((n) => n.toUpperCase().endsWith('.DNG'))!;

    const srcPersonalDir = path.join(cfg.localRoot, 'Personal/2026/20260821 Tschengla');
    const srcPersonalEntries = await fs.readdir(srcPersonalDir);
    const sampleJpg = srcPersonalEntries.find((n) => n.toUpperCase().endsWith('.JPG'))!;

    // Paired shot: R0001323.JPG in root + Raw/R0001323.DNG + Raw/R0001323.DNG.rrdata + Raw/R0001323.DNG.xmp
    await fs.copyFile(path.join(srcPersonalDir, sampleJpg), path.join(albumDir, 'R0001323.JPG'));
    await fs.copyFile(path.join(srcWorkDir, sampleDng), path.join(rawDir, 'R0001323.DNG'));
    await fs.writeFile(path.join(rawDir, 'R0001323.DNG.rrdata'), '{"edit":true}\n');
    await fs.writeFile(
      path.join(rawDir, 'R0001323.DNG.xmp'),
      '<rdf:Description xmp:Rating="4" digiKam:PickLabel="3" />',
    );

    // RAW-only shot inside Raw/: Raw/R0001324.DNG + .rrdata rating only (no .xmp)
    await fs.copyFile(path.join(srcWorkDir, sampleDng), path.join(rawDir, 'R0001324.DNG'));
    await fs.writeFile(
      path.join(rawDir, 'R0001324.DNG.rrdata'),
      JSON.stringify({ version: 1, rating: 4, tags: ['Christmas'], adjustments: {} }),
    );

    const detailRes = await app.inject({
      method: 'GET',
      url: `/api/albums/${encodeURIComponent(albumId)}`,
    });
    expect(detailRes.statusCode).toBe(200);
    const detail = detailRes.json();
    expect(detail.photos).toHaveLength(2);
    expect(detail.rawCount).toBe(2);
    expect(detail.jpegCount).toBe(1);
    expect(detail.editedCount).toBe(2);

    const paired = detail.photos.find((p: any) => p.id === 'R0001323');
    expect(paired.rawFile.name).toBe('Raw/R0001323.DNG');
    expect(paired.jpegFile.name).toBe('R0001323.JPG');
    expect(paired.rrdataFile.name).toBe('Raw/R0001323.DNG.rrdata');
    expect(paired.xmpFile.name).toBe('Raw/R0001323.DNG.xmp');
    expect(paired.hasRapidRawEdits).toBe(true);
    expect(paired.xmp.rating).toBe(4);
    expect(paired.xmp.pickFlag).toBe('pick');

    const rawOnly = detail.photos.find((p: any) => p.id === 'R0001324');
    expect(rawOnly.rawFile.name).toBe('Raw/R0001324.DNG');
    expect(rawOnly.jpegFile).toBeUndefined();
    expect(rawOnly.xmp.rating).toBe(4);
    expect(rawOnly.xmp.keywords).toEqual(['Christmas']);

    // Verify thumbnail serving works for Raw/R0001324.DNG (%2F in URL)
    const rawThumbRes = await app.inject({ method: 'GET', url: rawOnly.thumbnailUrl });
    expect(rawThumbRes.statusCode).toBe(200);
    expect(rawThumbRes.headers['content-type']).toBe('image/webp');
    expect(rawThumbRes.rawPayload.length).toBeGreaterThan(200);

    // Verify local-mode dry-run diff includes files inside Raw/
    const diffRes = await app.inject({
      method: 'POST',
      url: '/api/sync/diff',
      payload: { albumId, direction: 'push' },
    });
    expect(diffRes.statusCode).toBe(200);
    const diffPaths = diffRes.json().items.map((i: any) => i.relativePath).sort();
    expect(diffPaths).toEqual([
      'R0001323.JPG',
      'Raw/R0001323.DNG',
      'Raw/R0001323.DNG.rrdata',
      'Raw/R0001323.DNG.xmp',
      'Raw/R0001324.DNG',
      'Raw/R0001324.DNG.rrdata',
    ]);

    // Verify push + offload counts all 6 files including Raw/
    const pushRes = await app.inject({ method: 'POST', url: '/api/sync/push', payload: { albumId } });
    expect(pushRes.json().status).toBe('completed');

    const offloadRes = await app.inject({ method: 'POST', url: '/api/sync/offload', payload: { albumId } });
    expect(offloadRes.json().status).toBe('completed');
    expect(offloadRes.json().transferredCount).toBe(6);
    expect(offloadRes.json().bytesTransferred).toBeGreaterThan(0);

    await app.close();
  });
});
