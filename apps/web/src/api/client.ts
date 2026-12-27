import {
  AlbumDetail,
  AlbumPublishSummary,
  AlbumSummary,
  AppConfig,
  IngestDevice,
  IngestRequest,
  IngestResult,
  IngestScanResult,
  NasConnectionStatus,
  PhotoCategory,
  PhotoRatingPatch,
  PublishJobResult,
  PublishOverview,
  PublishSelectionMode,
  RenderAlbumPreviewsResult,
  SandboxStatus,
  SyncDiffResult,
  SyncJobResult,
  XmpMetadata,
} from '@eridani/shared';

let apiBaseUrl = '';

export function setApiBaseUrl(base: string) {
  apiBaseUrl = base.replace(/\/+$/, '');
}

export function getApiBaseUrl(): string {
  return apiBaseUrl;
}

export function resolveMediaUrl(path?: string): string | undefined {
  if (!path) return undefined;
  if (/^https?:\/\//i.test(path)) return path;
  return apiBaseUrl ? `${apiBaseUrl}${path}` : path;
}

async function apiJson<T>(url: string, init?: RequestInit): Promise<T> {
  const fullUrl = resolveMediaUrl(url) ?? url;
  const res = await fetch(fullUrl, {
    ...init,
    headers: {
      ...(init?.body ? { 'Content-Type': 'application/json' } : {}),
      ...(init?.headers ?? {}),
    },
  });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) {
    const msg =
      typeof data?.error === 'string'
        ? data.error
        : typeof data?.message === 'string'
          ? data.message
          : `Request failed (${res.status})`;
    throw new Error(msg);
  }
  return data as T;
}

export const api = {
  getConfig: () => apiJson<{ config: AppConfig; sandbox: SandboxStatus }>('/api/config'),
  updateConfig: (patch: Partial<AppConfig>) =>
    apiJson<{ config: AppConfig }>('/api/config', {
      method: 'PUT',
      body: JSON.stringify(patch),
    }),
  testNas: () => apiJson<NasConnectionStatus>('/api/nas/test', { method: 'POST' }),
  initSandbox: () =>
    apiJson<{ config: AppConfig; status: SandboxStatus }>('/api/sandbox/init', {
      method: 'POST',
    }),

  listAlbums: (forceRefresh = false) =>
    apiJson<{ albums: AlbumSummary[]; nasReachable: boolean; nasError?: string }>(
      forceRefresh ? '/api/albums?refresh=1' : '/api/albums',
    ),
  getAlbum: (albumId: string) =>
    apiJson<AlbumDetail>(`/api/albums/${encodeURIComponent(albumId)}`),
  createAlbum: (payload: { category: PhotoCategory; year: string; folderName: string }) =>
    apiJson<{ albumId: string; localPath: string }>('/api/albums', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  openInApp: (albumId: string, action: 'rapidraw' | 'finder', filename?: string) =>
    apiJson<{ ok: boolean; message: string }>(`/api/albums/${encodeURIComponent(albumId)}/open`, {
      method: 'POST',
      body: JSON.stringify({ action, filename }),
    }),
  ratePhoto: (albumId: string, photoId: string, patch: PhotoRatingPatch) =>
    apiJson<{ ok: boolean; albumId: string; photoId: string; xmp: XmpMetadata }>(
      `/api/albums/${encodeURIComponent(albumId)}/photos/${encodeURIComponent(photoId)}/rating`,
      {
        method: 'POST',
        body: JSON.stringify(patch),
      },
    ),
  renderAlbumPreviews: (albumId: string) =>
    apiJson<RenderAlbumPreviewsResult>(
      `/api/albums/${encodeURIComponent(albumId)}/render-previews`,
      { method: 'POST' },
    ),

  cancelJob: (jobId: string) =>
    apiJson<{ ok: boolean; jobId: string }>(`/api/jobs/${encodeURIComponent(jobId)}/cancel`, {
      method: 'POST',
    }),

  listDevices: () => apiJson<{ devices: IngestDevice[] }>('/api/ingest/devices'),
  scanDevice: (deviceId: string) =>
    apiJson<IngestScanResult>(`/api/ingest/devices/${encodeURIComponent(deviceId)}/scan`),
  runIngest: (payload: IngestRequest) =>
    apiJson<IngestResult>('/api/ingest/run', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  listSyncJobs: () => apiJson<{ jobs: SyncJobResult[] }>('/api/sync/jobs'),
  previewDiff: (albumId: string, direction: 'push' | 'pull') =>
    apiJson<SyncDiffResult>('/api/sync/diff', {
      method: 'POST',
      body: JSON.stringify({ albumId, direction }),
    }),
  pushAlbum: (albumId: string) =>
    apiJson<SyncJobResult>('/api/sync/push', {
      method: 'POST',
      body: JSON.stringify({ albumId }),
    }),
  pullAlbum: (albumId: string) =>
    apiJson<SyncJobResult>('/api/sync/pull', {
      method: 'POST',
      body: JSON.stringify({ albumId }),
    }),
  offloadAlbum: (albumId: string) =>
    apiJson<SyncJobResult>('/api/sync/offload', {
      method: 'POST',
      body: JSON.stringify({ albumId }),
    }),

  getPublishStatus: () => apiJson<PublishOverview>('/api/publish/status'),
  updatePublishRule: (
    albumId: string,
    patch: { enabled?: boolean; selectionMode?: PublishSelectionMode; minRating?: number },
  ) =>
    apiJson<AlbumPublishSummary>(`/api/publish/albums/${encodeURIComponent(albumId)}/rule`, {
      method: 'PUT',
      body: JSON.stringify(patch),
    }),
  publishAlbum: (albumId: string) =>
    apiJson<PublishJobResult>(`/api/publish/albums/${encodeURIComponent(albumId)}/run`, {
      method: 'POST',
    }),
  unpublishAlbum: (albumId: string, deleteRemote = true) =>
    apiJson<{ ok: boolean; albumId: string; message: string }>(
      `/api/publish/albums/${encodeURIComponent(albumId)}/unpublish`,
      {
        method: 'POST',
        body: JSON.stringify({ deleteRemote }),
      },
    ),
  publishAllPending: () =>
    apiJson<{ jobs: PublishJobResult[] }>('/api/publish/run-all', {
      method: 'POST',
    }),
};
