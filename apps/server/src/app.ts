import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import Fastify, { FastifyInstance } from 'fastify';
import cors from '@fastify/cors';
import fastifyStatic from '@fastify/static';
import { z } from 'zod';
import { PHOTO_CATEGORIES } from '@eridani/shared';
import {
  AppConfigSchema,
  loadConfig,
  parseAndValidateAlbumId,
  resolveAlbumPath,
  resolveSafeAlbumFile,
  saveConfig,
} from './config.js';
import { getAlbumDetail, listMergedAlbums } from './services/scanner.js';
import { getOrCreateThumbnail, ThumbnailVariant } from './services/thumbnails.js';
import { listIngestDevices } from './services/devices.js';
import { runIngest, scanIngestDevice } from './services/ingest.js';
import {
  listRecentSyncJobs,
  offloadAlbumFromMac,
  previewAlbumSync,
  runAlbumSync,
  testNasConnection,
} from './services/sync.js';
import { openInRapidRaw, revealInFileManager } from './services/rapidraw.js';
import { getSandboxStatus, initializeSandbox } from './services/sandbox.js';
import {
  getPublishOverview,
  publishAlbum,
  publishAllPending,
  unpublishAlbum,
  updateAlbumPublishRule,
} from './services/publish.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));

export async function buildApp(): Promise<FastifyInstance> {
  const app = Fastify({ logger: false });

  await app.register(cors, {
    origin: true,
  });

  // Health
  app.get('/api/health', async () => ({ ok: true, service: 'eridani-photo-manager' }));

  // Config & NAS test
  app.get('/api/config', async () => {
    const config = await loadConfig();
    const sandbox = await getSandboxStatus();
    return { config, sandbox };
  });

  app.put('/api/config', async (req, reply) => {
    const partialSchema = AppConfigSchema.partial();
    const parsed = partialSchema.safeParse(req.body);
    if (!parsed.success) {
      return reply.code(400).send({ error: parsed.error.flatten() });
    }
    const config = await saveConfig(parsed.data);
    return { config };
  });

  app.post('/api/nas/test', async () => {
    const config = await loadConfig();
    return testNasConnection(config);
  });

  // Sandbox
  app.get('/api/sandbox/status', async () => getSandboxStatus());

  app.post('/api/sandbox/init', async () => {
    return initializeSandbox();
  });

  // Albums
  app.get('/api/albums', async () => {
    const config = await loadConfig();
    return listMergedAlbums(config);
  });

  app.post('/api/albums', async (req, reply) => {
    const bodySchema = z.object({
      category: z.enum(PHOTO_CATEGORIES),
      year: z.string().regex(/^\d{4}$/),
      folderName: z.string().min(1).max(160),
    });
    const parsed = bodySchema.safeParse(req.body);
    if (!parsed.success) {
      return reply.code(400).send({ error: 'Invalid album parameters' });
    }
    const config = await loadConfig();
    const albumId = `${parsed.data.category}/${parsed.data.year}/${parsed.data.folderName.trim()}`;
    const { normalizedId } = parseAndValidateAlbumId(albumId);
    const localPath = resolveAlbumPath(config.localRoot, normalizedId);
    await fs.mkdir(localPath, { recursive: true });
    return { albumId: normalizedId, localPath };
  });

  app.get<{ Params: { albumId: string } }>('/api/albums/:albumId', async (req, reply) => {
    const config = await loadConfig();
    try {
      const detail = await getAlbumDetail(config, req.params.albumId);
      if (!detail) return reply.code(404).send({ error: 'Album not found' });
      return detail;
    } catch (err) {
      return reply.code(400).send({ error: err instanceof Error ? err.message : String(err) });
    }
  });

  app.get<{
    Params: { albumId: string; filename: string };
    Querystring: { variant?: string };
  }>('/api/albums/:albumId/thumb/:filename', async (req, reply) => {
    const config = await loadConfig();
    const variant: ThumbnailVariant = req.query.variant === 'preview' ? 'preview' : 'grid';

    try {
      const { normalizedId } = parseAndValidateAlbumId(req.params.albumId);
      const localAlbumDir = resolveAlbumPath(config.localRoot, normalizedId);
      const localCandidate = resolveSafeAlbumFile(localAlbumDir, req.params.filename);
      let resolvedFile: string | null = null;

      try {
        await fs.access(localCandidate);
        resolvedFile = localCandidate;
      } catch {
        if (config.nasMode === 'local' && config.nasLocalPath) {
          const nasAlbumDir = resolveAlbumPath(config.nasLocalPath, normalizedId);
          const nasCandidate = resolveSafeAlbumFile(nasAlbumDir, req.params.filename);
          try {
            await fs.access(nasCandidate);
            resolvedFile = nasCandidate;
          } catch {
            // not found
          }
        }
      }

      if (!resolvedFile) {
        return reply.code(404).send({ error: 'File not found locally' });
      }

      const { buffer, contentType } = await getOrCreateThumbnail(resolvedFile, variant);
      return reply
        .header('Content-Type', contentType)
        .header('Cache-Control', 'public, max-age=3600')
        .send(buffer);
    } catch (err) {
      return reply.code(400).send({ error: err instanceof Error ? err.message : String(err) });
    }
  });

  app.post<{
    Params: { albumId: string };
    Body: { filename?: string; action: 'rapidraw' | 'finder' };
  }>('/api/albums/:albumId/open', async (req, reply) => {
    const config = await loadConfig();
    try {
      const { normalizedId } = parseAndValidateAlbumId(req.params.albumId);
      const localDir = resolveAlbumPath(config.localRoot, normalizedId);
      const target = req.body?.filename
        ? resolveSafeAlbumFile(localDir, req.body.filename)
        : localDir;

      if (req.body?.action === 'finder') {
        return await revealInFileManager(target);
      }
      return await openInRapidRaw(config, target);
    } catch (err) {
      return reply.code(400).send({ ok: false, message: err instanceof Error ? err.message : String(err) });
    }
  });

  // Ingest
  app.get('/api/ingest/devices', async () => {
    const config = await loadConfig();
    const devices = await listIngestDevices(config);
    return { devices };
  });

  app.get<{ Params: { deviceId: string } }>('/api/ingest/devices/:deviceId/scan', async (req, reply) => {
    const config = await loadConfig();
    const devices = await listIngestDevices(config);
    const device = devices.find((d) => d.id === req.params.deviceId);
    if (!device) return reply.code(404).send({ error: 'Device not found' });
    return scanIngestDevice(config, device);
  });

  app.get<{
    Params: { deviceId: string };
    Querystring: { file?: string };
  }>('/api/ingest/devices/:deviceId/thumb', async (req, reply) => {
    const config = await loadConfig();
    const devices = await listIngestDevices(config);
    const device = devices.find((d) => d.id === req.params.deviceId);
    if (!device || !req.query.file) {
      return reply.code(404).send({ error: 'Device or file not found' });
    }
    const resolved = path.resolve(req.query.file);
    if (!resolved.startsWith(path.resolve(device.mountPath) + path.sep)) {
      return reply.code(403).send({ error: 'Path outside device rejected' });
    }
    try {
      const { buffer, contentType } = await getOrCreateThumbnail(resolved, 'grid');
      return reply.header('Content-Type', contentType).send(buffer);
    } catch (err) {
      return reply.code(404).send({ error: err instanceof Error ? err.message : String(err) });
    }
  });

  app.post('/api/ingest/run', async (req, reply) => {
    const schema = z.object({
      deviceId: z.string().min(1),
      photoIds: z.array(z.string().min(1)).min(1),
      category: z.enum(PHOTO_CATEGORIES),
      year: z.string().regex(/^\d{4}$/),
      albumFolderName: z.string().min(1).max(160),
      skipAlreadyImported: z.boolean().default(true),
    });
    const parsed = schema.safeParse(req.body);
    if (!parsed.success) {
      return reply.code(400).send({ error: parsed.error.flatten() });
    }

    const config = await loadConfig();
    const devices = await listIngestDevices(config);
    const device = devices.find((d) => d.id === parsed.data.deviceId);
    if (!device) return reply.code(404).send({ error: 'Device not found' });

    try {
      return await runIngest(config, device, parsed.data);
    } catch (err) {
      return reply.code(400).send({ error: err instanceof Error ? err.message : String(err) });
    }
  });

  // Sync
  app.get('/api/sync/jobs', async () => ({ jobs: listRecentSyncJobs() }));

  app.post('/api/sync/diff', async (req, reply) => {
    const schema = z.object({
      albumId: z.string().min(1),
      direction: z.enum(['push', 'pull']),
    });
    const parsed = schema.safeParse(req.body);
    if (!parsed.success) return reply.code(400).send({ error: 'Invalid sync diff request' });

    const config = await loadConfig();
    try {
      return await previewAlbumSync(config, parsed.data.albumId, parsed.data.direction);
    } catch (err) {
      return reply.code(400).send({ error: err instanceof Error ? err.message : String(err) });
    }
  });

  app.post('/api/sync/push', async (req, reply) => {
    const schema = z.object({ albumId: z.string().min(1) });
    const parsed = schema.safeParse(req.body);
    if (!parsed.success) return reply.code(400).send({ error: 'Invalid albumId' });
    const config = await loadConfig();
    return runAlbumSync(config, parsed.data.albumId, 'push');
  });

  app.post('/api/sync/pull', async (req, reply) => {
    const schema = z.object({ albumId: z.string().min(1) });
    const parsed = schema.safeParse(req.body);
    if (!parsed.success) return reply.code(400).send({ error: 'Invalid albumId' });
    const config = await loadConfig();
    return runAlbumSync(config, parsed.data.albumId, 'pull');
  });

  app.post('/api/sync/offload', async (req, reply) => {
    const schema = z.object({ albumId: z.string().min(1) });
    const parsed = schema.safeParse(req.body);
    if (!parsed.success) return reply.code(400).send({ error: 'Invalid albumId' });
    const config = await loadConfig();
    return offloadAlbumFromMac(config, parsed.data.albumId);
  });

  // Publish (Phase 2: One-way Synology Photos target)
  app.get('/api/publish/status', async () => {
    const config = await loadConfig();
    return getPublishOverview(config);
  });

  app.put<{ Params: { albumId: string } }>(
    '/api/publish/albums/:albumId/rule',
    async (req, reply) => {
      const schema = z.object({
        enabled: z.boolean().optional(),
        selectionMode: z.enum(['all_non_rejected', 'picks_only', 'min_rating']).optional(),
        minRating: z.number().int().min(1).max(5).optional(),
      });
      const parsed = schema.safeParse(req.body);
      if (!parsed.success) {
        return reply.code(400).send({ error: parsed.error.flatten() });
      }
      const config = await loadConfig();
      try {
        return await updateAlbumPublishRule(config, req.params.albumId, parsed.data);
      } catch (err) {
        return reply.code(400).send({ error: err instanceof Error ? err.message : String(err) });
      }
    },
  );

  app.post<{ Params: { albumId: string } }>(
    '/api/publish/albums/:albumId/run',
    async (req, reply) => {
      const config = await loadConfig();
      try {
        return await publishAlbum(config, req.params.albumId);
      } catch (err) {
        return reply.code(400).send({ error: err instanceof Error ? err.message : String(err) });
      }
    },
  );

  app.post<{ Params: { albumId: string }; Body: { deleteRemote?: boolean } }>(
    '/api/publish/albums/:albumId/unpublish',
    async (req, reply) => {
      const config = await loadConfig();
      try {
        return await unpublishAlbum(
          config,
          req.params.albumId,
          req.body?.deleteRemote !== false,
        );
      } catch (err) {
        return reply.code(400).send({ error: err instanceof Error ? err.message : String(err) });
      }
    },
  );

  app.post('/api/publish/run-all', async () => {
    const config = await loadConfig();
    return publishAllPending(config);
  });

  // Serve built web frontend in production if present
  const webDistDir = path.resolve(__dirname, '../../web/dist');
  try {
    await fs.access(webDistDir);
    await app.register(fastifyStatic, {
      root: webDistDir,
      prefix: '/',
    });
    app.setNotFoundHandler(async (req, reply) => {
      if (req.url.startsWith('/api/')) {
        return reply.code(404).send({ error: 'Not found' });
      }
      return reply.sendFile('index.html');
    });
  } catch {
    // Dev mode: Vite serves the frontend on 5173
  }

  return app;
}
