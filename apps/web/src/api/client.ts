import {
  AfPointsResponse,
  AlbumDetail,
  AlbumPublishSummary,
  AlbumSummary,
  AlbumSyncComparison,
  AppConfig,
  ArchiveInspectResult,
  ArchivesOverview,
  BatchMetadataPatch,
  BatchMetadataResult,
  BatchOffloadResult,
  CloudConnectionStatus,
  CollectionDetail,
  CollectionItemRef,
  CollectionSummary,
  DeletePhotosResult,
  DetectedEditor,
  ExportPhotoItem,
  FsBrowseResponse,
  IngestDevice,
  IngestRequest,
  IngestResult,
  IngestScanResult,
  MovePhotosResult,
  OpenArchiveRequest,
  PhotoCollection,
  PhotoRatingPatch,
  PublishJobResult,
  PublishOverview,
  PublishSelectionMode,
  PublishTargetTestResult,
  QuickExportRequest,
  QuickExportResult,
  RcloneRemotesResponse,
  RenameAlbumResult,
  RenderAlbumPreviewsResult,
  SandboxStatus,
  SearchIndexStats,
  SearchQuery,
  SearchResponse,
  StorageOverview,
  SyncConflictInspection,
  SyncDiffResult,
  SyncJobResult,
  SyncResolveRequest,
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

export function albumMediaUrl(albumId: string, filename: string): string {
  const path = `/api/albums/${encodeURIComponent(albumId)}/media/${encodeURIComponent(filename)}`;
  return resolveMediaUrl(path) ?? path;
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
  getConfig: () =>
    apiJson<{ config: AppConfig; sandbox: SandboxStatus; archives?: ArchivesOverview }>(
      '/api/config',
    ),
  updateConfig: (patch: Partial<AppConfig>) =>
    apiJson<{ config: AppConfig; archives?: ArchivesOverview }>('/api/config', {
      method: 'PUT',
      body: JSON.stringify(patch),
    }),
  listArchives: () => apiJson<ArchivesOverview>('/api/archives'),
  inspectArchive: (path: string) =>
    apiJson<ArchiveInspectResult>('/api/archives/inspect', {
      method: 'POST',
      body: JSON.stringify({ path }),
    }),
  openArchive: (payload: OpenArchiveRequest) =>
    apiJson<{ config: AppConfig; archives: ArchivesOverview; sandbox: SandboxStatus }>(
      '/api/archives/open',
      {
        method: 'POST',
        body: JSON.stringify(payload),
      },
    ),
  updateArchivePrefs: (patch: { autoOpenLastArchive: boolean }) =>
    apiJson<ArchivesOverview>('/api/archives/preferences', {
      method: 'PUT',
      body: JSON.stringify(patch),
    }),
  pinArchive: (archiveId: string, pinned: boolean) =>
    apiJson<ArchivesOverview>(`/api/archives/${encodeURIComponent(archiveId)}`, {
      method: 'PUT',
      body: JSON.stringify({ pinned }),
    }),
  removeRecentArchive: (archiveId: string) =>
    apiJson<ArchivesOverview>(`/api/archives/${encodeURIComponent(archiveId)}`, {
      method: 'DELETE',
    }),
  browseDirectories: (path?: string) =>
    apiJson<FsBrowseResponse>(
      path && path.trim() ? `/api/fs/browse?path=${encodeURIComponent(path.trim())}` : '/api/fs/browse',
    ),
  createDirectory: (parentPath: string, name: string) =>
    apiJson<{ path: string }>('/api/fs/mkdir', {
      method: 'POST',
      body: JSON.stringify({ parentPath, name }),
    }),
  testCloud: () => apiJson<CloudConnectionStatus>('/api/cloud/test', { method: 'POST' }),
  listRcloneRemotes: () => apiJson<RcloneRemotesResponse>('/api/cloud/rclone-remotes'),
  detectEditors: () => apiJson<{ editors: DetectedEditor[] }>('/api/editors/detect'),
  initSandbox: () =>
    apiJson<{ config: AppConfig; status: SandboxStatus; archives?: ArchivesOverview }>(
      '/api/sandbox/init',
      {
        method: 'POST',
      },
    ),

  listAlbums: (forceRefresh = false) =>
    apiJson<{ albums: AlbumSummary[]; cloudReachable: boolean; cloudError?: string }>(
      forceRefresh ? '/api/albums?refresh=1' : '/api/albums',
    ),
  getAlbum: (albumId: string) =>
    apiJson<AlbumDetail>(`/api/albums/${encodeURIComponent(albumId)}`),
  createAlbum: (payload: { rootId?: string; relativePath?: string; albumId?: string }) =>
    apiJson<{ albumId: string; localPath: string }>('/api/albums', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  openInApp: (albumId: string, action: 'editor' | 'file_manager', filename?: string) =>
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
  getPhotoAfPoints: (albumId: string, photoId: string) =>
    apiJson<AfPointsResponse>(
      `/api/albums/${encodeURIComponent(albumId)}/photos/${encodeURIComponent(photoId)}/af-points`,
    ),
  deletePhotos: (albumId: string, photoIds: string[], permanent = false) =>
    apiJson<DeletePhotosResult>(
      `/api/albums/${encodeURIComponent(albumId)}/photos/delete`,
      {
        method: 'POST',
        body: JSON.stringify({ photoIds, permanent }),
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
  ejectDevice: (deviceId: string) =>
    apiJson<{ ok: boolean; message: string }>(
      `/api/ingest/devices/${encodeURIComponent(deviceId)}/eject`,
      { method: 'POST' },
    ),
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
  compareAlbum: (albumId: string, verifyChecksums = false) =>
    apiJson<AlbumSyncComparison>('/api/sync/compare', {
      method: 'POST',
      body: JSON.stringify({ albumId, verifyChecksums }),
    }),
  inspectSyncConflict: (albumId: string, photoId: string, relativePath?: string) =>
    apiJson<SyncConflictInspection>('/api/sync/inspect', {
      method: 'POST',
      body: JSON.stringify({ albumId, photoId, relativePath }),
    }),
  resolveSync: (payload: SyncResolveRequest) =>
    apiJson<SyncJobResult>('/api/sync/resolve', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  pushAlbum: (albumId: string, force = false) =>
    apiJson<SyncJobResult>('/api/sync/push', {
      method: 'POST',
      body: JSON.stringify({ albumId, force }),
    }),
  pullAlbum: (albumId: string, force = false) =>
    apiJson<SyncJobResult>('/api/sync/pull', {
      method: 'POST',
      body: JSON.stringify({ albumId, force }),
    }),
  offloadAlbum: (albumId: string) =>
    apiJson<SyncJobResult>('/api/sync/offload', {
      method: 'POST',
      body: JSON.stringify({ albumId }),
    }),

  getPublishStatus: (profileId?: string) =>
    apiJson<PublishOverview>(
      profileId
        ? `/api/publish/status?profileId=${encodeURIComponent(profileId)}`
        : '/api/publish/status',
    ),
  testPublishProfile: (profileId: string) =>
    apiJson<PublishTargetTestResult>(
      `/api/publish/profiles/${encodeURIComponent(profileId)}/test`,
      { method: 'POST' },
    ),
  updatePublishRule: (
    albumId: string,
    patch: { enabled?: boolean; selectionMode?: PublishSelectionMode; minRating?: number },
    profileId?: string,
  ) =>
    apiJson<AlbumPublishSummary>(
      `/api/publish/albums/${encodeURIComponent(albumId)}/rule${profileId ? `?profileId=${encodeURIComponent(profileId)}` : ''}`,
      {
        method: 'PUT',
        body: JSON.stringify(patch),
      },
    ),
  publishAlbum: (albumId: string, profileId?: string) =>
    apiJson<PublishJobResult>(
      `/api/publish/albums/${encodeURIComponent(albumId)}/run${profileId ? `?profileId=${encodeURIComponent(profileId)}` : ''}`,
      {
        method: 'POST',
      },
    ),
  unpublishAlbum: (albumId: string, deleteRemote = true, profileId?: string) =>
    apiJson<{ ok: boolean; albumId: string; message: string }>(
      `/api/publish/albums/${encodeURIComponent(albumId)}/unpublish${profileId ? `?profileId=${encodeURIComponent(profileId)}` : ''}`,
      {
        method: 'POST',
        body: JSON.stringify({ deleteRemote }),
      },
    ),
  publishAllPending: (profileId?: string) =>
    apiJson<{ jobs: PublishJobResult[] }>(
      `/api/publish/run-all${profileId ? `?profileId=${encodeURIComponent(profileId)}` : ''}`,
      {
        method: 'POST',
      },
    ),

  warmAlbumProxies: (albumId: string) =>
    apiJson<{ ok: boolean; albumId: string; proxiedCount: number }>(
      `/api/albums/${encodeURIComponent(albumId)}/warm-proxies`,
      { method: 'POST' },
    ),
  batchUpdateMetadata: (albumId: string, patch: BatchMetadataPatch) =>
    apiJson<BatchMetadataResult>(
      `/api/albums/${encodeURIComponent(albumId)}/photos/batch-metadata`,
      {
        method: 'POST',
        body: JSON.stringify(patch),
      },
    ),
  renameAlbum: (albumId: string, newFolderName: string) =>
    apiJson<RenameAlbumResult>(
      `/api/albums/${encodeURIComponent(albumId)}/rename`,
      {
        method: 'POST',
        body: JSON.stringify({ newFolderName }),
      },
    ),
  movePhotos: (albumId: string, photoIds: string[], targetAlbumId: string) =>
    apiJson<MovePhotosResult>(
      `/api/albums/${encodeURIComponent(albumId)}/photos/move`,
      {
        method: 'POST',
        body: JSON.stringify({ photoIds, targetAlbumId }),
      },
    ),
  setAlbumCover: (albumId: string, photoId: string | null) =>
    apiJson<{ ok: boolean; albumId: string; coverPhotoId?: string }>(
      `/api/albums/${encodeURIComponent(albumId)}/cover`,
      {
        method: 'PUT',
        body: JSON.stringify({ photoId }),
      },
    ),

  exportPhotos: (payload: QuickExportRequest) =>
    apiJson<QuickExportResult>('/api/export/photos', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  listCollections: () => apiJson<{ collections: CollectionSummary[] }>('/api/collections'),
  createCollection: (name: string, description?: string) =>
    apiJson<PhotoCollection>('/api/collections', {
      method: 'POST',
      body: JSON.stringify({ name, description }),
    }),
  getCollection: (collectionId: string) =>
    apiJson<CollectionDetail>(`/api/collections/${encodeURIComponent(collectionId)}`),
  updateCollection: (
    collectionId: string,
    patch: { name?: string; description?: string },
  ) =>
    apiJson<PhotoCollection>(`/api/collections/${encodeURIComponent(collectionId)}`, {
      method: 'PUT',
      body: JSON.stringify(patch),
    }),
  deleteCollection: (collectionId: string) =>
    apiJson<{ ok: boolean; id: string }>(
      `/api/collections/${encodeURIComponent(collectionId)}`,
      { method: 'DELETE' },
    ),
  addCollectionItems: (collectionId: string, items: CollectionItemRef[] | ExportPhotoItem[]) =>
    apiJson<{ collection: PhotoCollection; addedCount: number }>(
      `/api/collections/${encodeURIComponent(collectionId)}/items`,
      {
        method: 'POST',
        body: JSON.stringify({ items }),
      },
    ),
  removeCollectionItems: (collectionId: string, items: CollectionItemRef[] | ExportPhotoItem[]) =>
    apiJson<{ collection: PhotoCollection; removedCount: number }>(
      `/api/collections/${encodeURIComponent(collectionId)}/items/remove`,
      {
        method: 'POST',
        body: JSON.stringify({ items }),
      },
    ),

  getStorageOverview: () => apiJson<StorageOverview>('/api/storage/overview'),
  clearPreviewCache: () =>
    apiJson<{ ok: boolean; clearedFiles: number; freedBytes: number }>(
      '/api/storage/clear-cache',
      { method: 'POST' },
    ),
  offloadAlbumsBatch: (albumIds: string[]) =>
    apiJson<BatchOffloadResult>('/api/storage/offload-batch', {
      method: 'POST',
      body: JSON.stringify({ albumIds }),
    }),

  searchLibrary: (query: SearchQuery) => {
    const params = new URLSearchParams();
    if (query.q?.trim()) params.set('q', query.q.trim());
    if (query.rootId) params.set('rootId', query.rootId);
    if (query.year) params.set('year', query.year);
    if (query.minRating !== undefined) params.set('minRating', String(query.minRating));
    if (query.pickFlag) params.set('pickFlag', query.pickFlag);
    if (query.hasEdits !== undefined) params.set('hasEdits', String(query.hasEdits));
    if (query.hasVideo !== undefined) params.set('hasVideo', String(query.hasVideo));
    if (query.hasRaw !== undefined) params.set('hasRaw', String(query.hasRaw));
    if (query.camera) params.set('camera', query.camera);
    if (query.lens) params.set('lens', query.lens);
    if (query.label) params.set('label', query.label);
    if (query.keyword) params.set('keyword', query.keyword);
    if (query.location) params.set('location', query.location);
    if (query.limit !== undefined) params.set('limit', String(query.limit));
    if (query.offset !== undefined) params.set('offset', String(query.offset));
    const qs = params.toString();
    return apiJson<SearchResponse>(qs ? `/api/search?${qs}` : '/api/search');
  },
  rebuildSearchIndex: () =>
    apiJson<SearchIndexStats>('/api/search/rebuild', { method: 'POST' }),
};
