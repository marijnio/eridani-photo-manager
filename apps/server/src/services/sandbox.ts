import fs from 'node:fs/promises';
import path from 'node:path';
import sharp from 'sharp';
import { AppConfig, SandboxStatus } from '@eridani/shared';
import {
  getPublishStagingDir,
  getPublishStatePath,
  getSandboxRoot,
  loadConfig,
  saveConfig,
} from '../config.js';
import { resetExifMemoryCache } from './exif.js';
import {
  clearRecentPublishJobs,
  publishAlbum,
  updateAlbumPublishRule,
} from './publish.js';

interface SceneSpec {
  skyTop: string;
  skyMid: string;
  skyLow: string;
  sunColor: string;
  sunX: number;
  sunY: number;
  ridge1: string;
  ridge2: string;
  ridge3: string;
  mode: 'alpine' | 'architectural' | 'analog' | 'coastal';
  seed: number;
}

function buildSceneSvg(spec: SceneSpec, w = 1200, h = 800): string {
  const s = spec.seed;
  if (spec.mode === 'architectural') {
    const x1 = 160 + (s % 5) * 35;
    const x2 = 520 + (s % 4) * 45;
    return `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}">
      <defs>
        <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stop-color="${spec.skyTop}"/>
          <stop offset="55%" stop-color="${spec.skyMid}"/>
          <stop offset="100%" stop-color="${spec.skyLow}"/>
        </linearGradient>
        <linearGradient id="beam" x1="0" y1="0" x2="0.8" y2="1">
          <stop offset="0%" stop-color="${spec.sunColor}" stop-opacity="0.48"/>
          <stop offset="100%" stop-color="${spec.sunColor}" stop-opacity="0"/>
        </linearGradient>
      </defs>
      <rect width="${w}" height="${h}" fill="url(#bg)"/>
      <polygon points="0,0 ${x2 + 260},0 ${x2 - 120},${h} 0,${h}" fill="url(#beam)"/>
      <rect x="${x1}" y="120" width="240" height="680" fill="${spec.ridge1}"/>
      <rect x="${x1 + 240}" y="120" width="22" height="680" fill="${spec.sunColor}" opacity="0.5"/>
      <rect x="${x2}" y="220" width="380" height="580" fill="${spec.ridge2}"/>
      <rect x="${x2 + 52}" y="280" width="110" height="190" fill="${spec.skyMid}" opacity="0.7"/>
      <rect x="${x2 + 195}" y="280" width="110" height="190" fill="${spec.skyMid}" opacity="0.55"/>
      <rect x="0" y="650" width="${w}" height="150" fill="${spec.ridge3}"/>
    </svg>`;
  }

  if (spec.mode === 'analog') {
    const shift = (s % 4) * 30;
    return `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}">
      <defs>
        <linearGradient id="sky" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stop-color="${spec.skyTop}"/>
          <stop offset="55%" stop-color="${spec.skyMid}"/>
          <stop offset="100%" stop-color="${spec.skyLow}"/>
        </linearGradient>
        <radialGradient id="glow" cx="${spec.sunX}%" cy="${spec.sunY}%" r="48%">
          <stop offset="0%" stop-color="${spec.sunColor}" stop-opacity="0.72"/>
          <stop offset="100%" stop-color="${spec.sunColor}" stop-opacity="0"/>
        </radialGradient>
      </defs>
      <rect width="${w}" height="${h}" fill="url(#sky)"/>
      <rect width="${w}" height="${h}" fill="url(#glow)"/>
      <rect x="${120 + shift}" y="240" width="170" height="340" fill="${spec.ridge1}"/>
      <polygon points="${120 + shift},240 ${205 + shift},165 ${290 + shift},240" fill="${spec.ridge1}"/>
      <rect x="${310 + shift}" y="200" width="210" height="380" fill="${spec.ridge2}"/>
      <polygon points="${310 + shift},200 ${415 + shift},125 ${520 + shift},200" fill="${spec.ridge2}"/>
      <rect x="${545 + shift}" y="265" width="180" height="315" fill="${spec.ridge1}"/>
      <rect x="0" y="545" width="${w}" height="255" fill="${spec.ridge3}"/>
      <line x1="0" y1="560" x2="${w}" y2="560" stroke="${spec.sunColor}" stroke-opacity="0.35" stroke-width="3"/>
      <line x1="0" y1="600" x2="${w}" y2="600" stroke="${spec.sunColor}" stroke-opacity="0.18" stroke-width="2"/>
    </svg>`;
  }

  // Alpine or Coastal layered ridgelines
  const offset = (s % 5) * 28;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}">
    <defs>
      <linearGradient id="sky" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0%" stop-color="${spec.skyTop}"/>
        <stop offset="52%" stop-color="${spec.skyMid}"/>
        <stop offset="100%" stop-color="${spec.skyLow}"/>
      </linearGradient>
      <radialGradient id="sun" cx="${spec.sunX}%" cy="${spec.sunY}%" r="42%">
        <stop offset="0%" stop-color="${spec.sunColor}" stop-opacity="0.88"/>
        <stop offset="45%" stop-color="${spec.sunColor}" stop-opacity="0.22"/>
        <stop offset="100%" stop-color="${spec.sunColor}" stop-opacity="0"/>
      </radialGradient>
    </defs>
    <rect width="${w}" height="${h}" fill="url(#sky)"/>
    <rect width="${w}" height="${h}" fill="url(#sun)"/>
    <path d="M0 540 L${180 + offset} 340 L${370 + offset} 445 L${590 - offset} 275 L${820 + offset} 410 L${1030 - offset} 320 L1200 470 L1200 800 L0 800 Z" fill="${spec.ridge1}"/>
    <path d="M0 610 L${230 - offset} 440 L${480 + offset} 535 L${740 - offset} 395 L${990 + offset} 515 L1200 465 L1200 800 L0 800 Z" fill="${spec.ridge2}"/>
    <path d="M0 685 Q${300 + offset} 620 ${600} 675 T1200 660 L1200 800 L0 800 Z" fill="${spec.ridge3}"/>
  </svg>`;
}

async function renderSampleJpeg(spec: SceneSpec): Promise<Buffer> {
  const svg = buildSceneSvg(spec);
  return sharp(Buffer.from(svg))
    .jpeg({ quality: 86, mozjpeg: true })
    .toBuffer();
}

/**
 * Builds a minimal TIFF/DNG-like binary container wrapping a real embedded JPEG preview
 * so our DNG preview extractor and RAW+JPEG pairing work realistically in sandbox mode.
 */
function wrapJpegAsSyntheticDng(jpegBuffer: Buffer): Buffer {
  // Little-endian TIFF header ("II", 42, offset 8) + small padding + embedded JPEG
  const header = Buffer.alloc(64, 0);
  header.write('II', 0, 'ascii');
  header.writeUInt16LE(42, 2);
  header.writeUInt32LE(8, 4);
  header.write('ERIDANI_SANDBOX_DNG_PREVIEW', 16, 'ascii');
  return Buffer.concat([header, jpegBuffer]);
}

function makeXmp(rating: number, pick: 'pick' | 'reject' | 'none', keywords: string[], label?: string): string {
  const effectiveRating = pick === 'reject' ? -1 : rating;
  const pickTag =
    pick === 'pick' ? ' digiKam:PickLabel="3"' : pick === 'reject' ? ' digiKam:PickLabel="1"' : '';
  const labelAttr = label ? ` xmp:Label="${label}"` : '';
  const kwLis = keywords.map((k) => `        <rdf:li>${k}</rdf:li>`).join('\n');
  return `<?xml version="1.0" encoding="UTF-8"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    <rdf:Description rdf:about=""
      xmlns:xmp="http://ns.adobe.com/xap/1.0/"
      xmlns:dc="http://purl.org/dc/elements/1.1/"
      xmlns:digiKam="http://www.digikam.org/ns/1.0/"
      xmp:Rating="${effectiveRating}"${labelAttr}${pickTag}>
      <dc:subject>
        <rdf:Bag>
${kwLis}
        </rdf:Bag>
      </dc:subject>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>
`;
}

function makeRrdata(exposure: number, contrast: number, temp: number): string {
  return JSON.stringify(
    {
      version: 1,
      editor: 'RapidRAW',
      adjustments: { exposure, contrast, temperature: temp, highlights: -18, shadows: 24 },
      updatedAt: new Date().toISOString(),
    },
    null,
    2,
  );
}

async function writeWithTime(filePath: string, data: Buffer | string, isoDate: string): Promise<void> {
  await fs.mkdir(path.dirname(filePath), { recursive: true });
  await fs.writeFile(filePath, data);
  const d = new Date(isoDate);
  await fs.utimes(filePath, d, d);
}

export async function getSandboxStatus(): Promise<SandboxStatus> {
  const config = await loadConfig();
  const sandboxRoot = getSandboxRoot();
  let exists = false;
  try {
    await fs.access(sandboxRoot);
    exists = true;
  } catch {
    exists = false;
  }
  return {
    active: config.sandboxActive,
    sandboxRoot,
    exists,
  };
}

/**
 * Seeds a realistic, completely self-contained local sandbox under ~/.eridani/sandbox
 * containing a mock Mac local workspace, mock Synology NAS archive, and mock SD card,
 * then switches config to point at it so users can test every feature risk-free.
 */
export async function initializeSandbox(): Promise<{ config: AppConfig; status: SandboxStatus }> {
  const sandboxRoot = getSandboxRoot();
  const localRoot = path.join(sandboxRoot, 'local');
  const nasRoot = path.join(sandboxRoot, 'nas');
  const sdRoot = path.join(sandboxRoot, 'sdcard');

  await fs.rm(sandboxRoot, { recursive: true, force: true });
  await fs.mkdir(localRoot, { recursive: true });
  await fs.mkdir(nasRoot, { recursive: true });
  await fs.mkdir(path.join(sdRoot, 'DCIM', '100LEICA'), { recursive: true });

  // 1. Personal/2026/20260821 Tschengla — OUT OF SYNC (both local & NAS, with 2 RapidRAW edits + 1 extra local shot)
  const alpinePalettes: SceneSpec[] = [
    {
      skyTop: '#162032',
      skyMid: '#374c67',
      skyLow: '#c9885b',
      sunColor: '#f6c07c',
      sunX: 72,
      sunY: 42,
      ridge1: '#283649',
      ridge2: '#1b2430',
      ridge3: '#10151c',
      mode: 'alpine',
      seed: 1,
    },
    {
      skyTop: '#1d293b',
      skyMid: '#4f647a',
      skyLow: '#dfb28c',
      sunColor: '#ffd399',
      sunX: 30,
      sunY: 38,
      ridge1: '#354558',
      ridge2: '#222d3a',
      ridge3: '#141a21',
      mode: 'alpine',
      seed: 2,
    },
    {
      skyTop: '#101824',
      skyMid: '#24374f',
      skyLow: '#798da3',
      sunColor: '#c7d9ec',
      sunX: 55,
      sunY: 30,
      ridge1: '#243140',
      ridge2: '#18212c',
      ridge3: '#0d1218',
      mode: 'alpine',
      seed: 3,
    },
    {
      skyTop: '#241b25',
      skyMid: '#68444e',
      skyLow: '#df9965',
      sunColor: '#ffbe7d',
      sunX: 65,
      sunY: 48,
      ridge1: '#382a35',
      ridge2: '#231b23',
      ridge3: '#130f14',
      mode: 'alpine',
      seed: 4,
    },
  ];

  const tschenglaRel = 'Personal/2026/20260821 Tschengla';
  for (let i = 0; i < alpinePalettes.length; i++) {
    const stem = `L1004${210 + i}`;
    const jpg = await renderSampleJpeg(alpinePalettes[i]);
    const dng = wrapJpegAsSyntheticDng(jpg);
    const ts = `2026-08-21T17:${12 + i * 7}:00.000Z`;

    await writeWithTime(path.join(localRoot, tschenglaRel, `${stem}.DNG`), dng, ts);
    await writeWithTime(path.join(localRoot, tschenglaRel, `${stem}.JPG`), jpg, ts);

    if (i < 3) {
      // Already on NAS too
      await writeWithTime(path.join(nasRoot, tschenglaRel, `${stem}.DNG`), dng, ts);
      await writeWithTime(path.join(nasRoot, tschenglaRel, `${stem}.JPG`), jpg, ts);
    }
    if (i === 0 || i === 1) {
      // Edited locally in RapidRAW -> creates Out-of-Sync diff!
      await writeWithTime(
        path.join(localRoot, tschenglaRel, `${stem}.DNG.rrdata`),
        makeRrdata(0.35 + i * 0.15, 14, 5600),
        '2026-08-22T09:15:00.000Z',
      );
      await writeWithTime(
        path.join(localRoot, tschenglaRel, `${stem}.DNG.xmp`),
        makeXmp(5 - i, 'pick', ['Alps', 'Tschengla', 'Vorarlberg'], 'Yellow'),
        '2026-08-22T09:15:00.000Z',
      );
    }
    if (i === 0) {
      // Also put this same shot on the SD card to demonstrate "Already imported" dedup!
      await writeWithTime(path.join(sdRoot, 'DCIM', '100LEICA', `${stem}.DNG`), dng, ts);
      await writeWithTime(path.join(sdRoot, 'DCIM', '100LEICA', `${stem}.JPG`), jpg, ts);
    }
  }

  // 2. Work/2026/20260904 Studio Noord — LOCAL ONLY (DNG-only + DNG/JPG pairs, not yet synced to NAS)
  const workRel = 'Work/2026/20260904 Studio Noord';
  const workPalettes: SceneSpec[] = [
    {
      skyTop: '#1d1e21',
      skyMid: '#2e3136',
      skyLow: '#4a4d54',
      sunColor: '#e7c697',
      sunX: 25,
      sunY: 20,
      ridge1: '#151618',
      ridge2: '#23262b',
      ridge3: '#0e0f11',
      mode: 'architectural',
      seed: 11,
    },
    {
      skyTop: '#242220',
      skyMid: '#3d3935',
      skyLow: '#665e55',
      sunColor: '#f3d2a2',
      sunX: 70,
      sunY: 25,
      ridge1: '#191816',
      ridge2: '#2c2926',
      ridge3: '#100f0e',
      mode: 'architectural',
      seed: 12,
    },
    {
      skyTop: '#161b20',
      skyMid: '#29343e',
      skyLow: '#495a69',
      sunColor: '#cde0ee',
      sunX: 40,
      sunY: 18,
      ridge1: '#11161a',
      ridge2: '#1f2830',
      ridge3: '#0b0e11',
      mode: 'architectural',
      seed: 13,
    },
  ];
  for (let i = 0; i < workPalettes.length; i++) {
    const stem = `DSC09${100 + i}`;
    const jpg = await renderSampleJpeg(workPalettes[i]);
    const dng = wrapJpegAsSyntheticDng(jpg);
    const ts = `2026-09-04T11:${20 + i * 9}:00.000Z`;
    await writeWithTime(path.join(localRoot, workRel, `${stem}.DNG`), dng, ts);
    // Keep photo #1 DNG-only to exercise DNG embedded preview extraction!
    if (i !== 1) {
      await writeWithTime(path.join(localRoot, workRel, `${stem}.JPG`), jpg, ts);
    }
    await writeWithTime(
      path.join(localRoot, workRel, `${stem}.DNG.xmp`),
      makeXmp(i === 2 ? 0 : 4, i === 2 ? 'reject' : 'pick', ['Client', 'Architecture', 'Amsterdam']),
      ts,
    );
  }

  // 3. Analog/2026/20260712 Portra 400 Amsterdam — SYNCED (identical on Mac & NAS -> ready to Offload!)
  const analogRel = 'Analog/2026/20260712 Portra 400 Amsterdam';
  const analogPalettes: SceneSpec[] = [
    {
      skyTop: '#3e4e5c',
      skyMid: '#b99c7a',
      skyLow: '#e5be93',
      sunColor: '#ffe0b0',
      sunX: 68,
      sunY: 36,
      ridge1: '#4d3a33',
      ridge2: '#332722',
      ridge3: '#1e1917',
      mode: 'analog',
      seed: 21,
    },
    {
      skyTop: '#4c575c',
      skyMid: '#c4a682',
      skyLow: '#e8c499',
      sunColor: '#ffdfb0',
      sunX: 32,
      sunY: 40,
      ridge1: '#594238',
      ridge2: '#3a2c26',
      ridge3: '#211c1a',
      mode: 'analog',
      seed: 22,
    },
    {
      skyTop: '#35404b',
      skyMid: '#9a8470',
      skyLow: '#d7b08a',
      sunColor: '#ffd4a0',
      sunX: 52,
      sunY: 32,
      ridge1: '#41322c',
      ridge2: '#29201d',
      ridge3: '#171312',
      mode: 'analog',
      seed: 23,
    },
  ];
  for (let i = 0; i < analogPalettes.length; i++) {
    const stem = `ROLL042_0${i + 1}`;
    const jpg = await renderSampleJpeg(analogPalettes[i]);
    const ts = `2026-07-12T18:${10 + i * 5}:00.000Z`;
    await writeWithTime(path.join(localRoot, analogRel, `${stem}.JPG`), jpg, ts);
    await writeWithTime(path.join(nasRoot, analogRel, `${stem}.JPG`), jpg, ts);
  }

  // 4. Personal/2025/20251018 Texel Dunes — NAS ONLY (already offloaded from Mac -> ready to Pull!)
  const nasOnlyRel = 'Personal/2025/20251018 Texel Dunes';
  const coastalPalettes: SceneSpec[] = [
    {
      skyTop: '#162534',
      skyMid: '#3a5d73',
      skyLow: '#c29f7e',
      sunColor: '#f5d2a4',
      sunX: 48,
      sunY: 46,
      ridge1: '#494e4c',
      ridge2: '#2e3636',
      ridge3: '#192022',
      mode: 'coastal',
      seed: 31,
    },
    {
      skyTop: '#1b2c3b',
      skyMid: '#486c82',
      skyLow: '#d3ae8a',
      sunColor: '#ffddb2',
      sunX: 60,
      sunY: 42,
      ridge1: '#535754',
      ridge2: '#333b3b',
      ridge3: '#1d2426',
      mode: 'coastal',
      seed: 32,
    },
  ];
  for (let i = 0; i < coastalPalettes.length; i++) {
    const stem = `L1002${800 + i}`;
    const jpg = await renderSampleJpeg(coastalPalettes[i]);
    const dng = wrapJpegAsSyntheticDng(jpg);
    const ts = `2025-10-18T07:${42 + i * 6}:00.000Z`;
    await writeWithTime(path.join(nasRoot, nasOnlyRel, `${stem}.DNG`), dng, ts);
    await writeWithTime(path.join(nasRoot, nasOnlyRel, `${stem}.JPG`), jpg, ts);
  }

  // 5. SD Card — 4 brand new shots across two dates (ready to ingest!)
  const sdNewShots: { stem: string; date: string; spec: SceneSpec }[] = [
    {
      stem: 'L1005101',
      date: '2026-12-24T15:30:00.000Z',
      spec: {
        skyTop: '#141e2e',
        skyMid: '#2d4766',
        skyLow: '#d99660',
        sunColor: '#ffd194',
        sunX: 50,
        sunY: 44,
        ridge1: '#233245',
        ridge2: '#17212e',
        ridge3: '#0d131a',
        mode: 'alpine',
        seed: 41,
      },
    },
    {
      stem: 'L1005102',
      date: '2026-12-24T15:36:00.000Z',
      spec: {
        skyTop: '#1a2334',
        skyMid: '#3a5473',
        skyLow: '#e5a46d',
        sunColor: '#ffd9a3',
        sunX: 38,
        sunY: 42,
        ridge1: '#2a3a4d',
        ridge2: '#1b2633',
        ridge3: '#0f161e',
        mode: 'alpine',
        seed: 42,
      },
    },
    {
      stem: 'L1005103',
      date: '2026-12-24T15:48:00.000Z',
      spec: {
        skyTop: '#131c29',
        skyMid: '#31445c',
        skyLow: '#c2835a',
        sunColor: '#f5be85',
        sunX: 66,
        sunY: 45,
        ridge1: '#222f3f',
        ridge2: '#161f2a',
        ridge3: '#0c1118',
        mode: 'alpine',
        seed: 43,
      },
    },
    {
      stem: 'L1005201',
      date: '2026-12-26T10:15:00.000Z',
      spec: {
        skyTop: '#212224',
        skyMid: '#3c3e42',
        skyLow: '#696c72',
        sunColor: '#f0cf9f',
        sunX: 28,
        sunY: 24,
        ridge1: '#17181a',
        ridge2: '#27292d',
        ridge3: '#101113',
        mode: 'architectural',
        seed: 44,
      },
    },
  ];

  for (const shot of sdNewShots) {
    const jpg = await renderSampleJpeg(shot.spec);
    const dng = wrapJpegAsSyntheticDng(jpg);
    await writeWithTime(path.join(sdRoot, 'DCIM', '100LEICA', `${shot.stem}.DNG`), dng, shot.date);
    await writeWithTime(path.join(sdRoot, 'DCIM', '100LEICA', `${shot.stem}.JPG`), jpg, shot.date);
  }

  const synologyPhotosRoot = path.join(sandboxRoot, 'synology-photos', 'Published');
  await fs.mkdir(synologyPhotosRoot, { recursive: true });
  await fs.rm(getPublishStatePath(), { force: true }).catch(() => {});
  await fs.rm(getPublishStagingDir(), { recursive: true, force: true }).catch(() => {});
  clearRecentPublishJobs();

  resetExifMemoryCache();

  const updated = await saveConfig({
    localRoot,
    nasMode: 'local',
    nasLocalPath: nasRoot,
    synologyPhotosLocalPath: synologyPhotosRoot,
    extraDevicePaths: [sdRoot],
    sandboxActive: true,
  });

  // Seed Phase 2 publish state:
  // - Analog/2026/20260712 Portra 400 Amsterdam: already published (3 JPEGs)
  // - Personal/2026/20260821 Tschengla: enabled & ready to publish (4 eligible, 2 edited .rrdata)
  // - Work/2026/20260904 Studio Noord: left disabled (private by default)
  await updateAlbumPublishRule(updated, 'Analog/2026/20260712 Portra 400 Amsterdam', {
    enabled: true,
    selectionMode: 'all_non_rejected',
  });
  await publishAlbum(updated, 'Analog/2026/20260712 Portra 400 Amsterdam');

  await updateAlbumPublishRule(updated, 'Personal/2026/20260821 Tschengla', {
    enabled: true,
    selectionMode: 'all_non_rejected',
  });

  return {
    config: updated,
    status: {
      active: true,
      sandboxRoot,
      exists: true,
    },
  };
}
