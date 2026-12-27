export const PHOTO_CATEGORIES = ['Work', 'Personal', 'Analog'] as const;
export type PhotoCategory = (typeof PHOTO_CATEGORIES)[number];

export type AlbumSyncStatus =
  | 'local_only'
  | 'synced'
  | 'out_of_sync'
  | 'nas_only'
  | 'nas_unreachable';

export type NasMode = 'ssh' | 'local';

export interface AppConfig {
  localRoot: string;
  nasMode: NasMode;
  /** Used when nasMode === 'local' (great for mounted SMB shares or local sandbox testing) */
  nasLocalPath: string;
  /** Used when nasMode === 'ssh' (recommended Synology SSH + rsync setup) */
  nasSshHost: string;
  nasSshPort: number;
  nasSshUser: string;
  nasSshKeyPath: string;
  nasRemotePath: string;
  /** Phase 2 target: Synology Photos published root (e.g. /volume1/photo/Published) */
  synologyPhotosRemotePath: string;
  /** Used when nasMode === 'local' (mounted SMB share or local sandbox published folder) */
  synologyPhotosLocalPath: string;
  /** Max long edge in pixels for published web JPEGs (0 = full resolution) */
  publishMaxEdgePx: number;
  /** JPEG quality (60-100) for published web JPEGs */
  publishJpegQuality: number;
  /** Additional local folders to watch as ingest devices (e.g. sandbox SD card) */
  extraDevicePaths: string[];
  /** Path to RapidRAW app or binary on macOS */
  rapidRawAppPath: string;
  /** Categories recognized at root of local & NAS archive */
  categories: PhotoCategory[];
  /** Whether sandbox mode is active */
  sandboxActive: boolean;
}

export interface FileEntryMeta {
  name: string;
  size: number;
  mtimeMs: number;
  kind: 'raw' | 'jpeg' | 'image' | 'video' | 'rrdata' | 'xmp' | 'other';
}

export interface XmpMetadata {
  rating?: number;
  label?: string;
  pickFlag?: 'pick' | 'reject' | 'none';
  keywords: string[];
  title?: string;
  caption?: string;
}

export interface ExifSummary {
  capturedAt?: string;
  cameraMake?: string;
  cameraModel?: string;
  lensModel?: string;
  focalLength?: string;
  aperture?: string;
  shutterSpeed?: string;
  iso?: number;
  width?: number;
  height?: number;
}

export interface PhotoUnit {
  /** Logical filename stem (e.g. "IMG_1234") */
  id: string;
  albumId: string;
  displayName: string;
  rawFile?: FileEntryMeta;
  jpegFile?: FileEntryMeta;
  otherImageFile?: FileEntryMeta;
  rrdataFile?: FileEntryMeta;
  xmpFile?: FileEntryMeta;
  hasRapidRawEdits: boolean;
  totalBytes: number;
  capturedAt?: string;
  mtimeMs: number;
  xmp?: XmpMetadata;
  exif?: ExifSummary;
  /** Location of this photo unit */
  location: 'local' | 'nas' | 'both';
  /** URL path for thumbnail preview if available */
  thumbnailUrl?: string;
  /** URL path for RapidRAW-rendered edited preview if .rrdata exists */
  editedThumbnailUrl?: string;
  /** True when both Preview and Grid edited WebP variants are cached on disk */
  editedPreviewCached?: boolean;
}

export interface AlbumSummary {
  /** Relative path from archive root, e.g. "Personal/2026/20260821 Tschengla" */
  id: string;
  category: PhotoCategory;
  year: string;
  folderName: string;
  datePrefix?: string;
  title: string;
  syncStatus: AlbumSyncStatus;
  hasLocal: boolean;
  hasNas: boolean;
  localPhotoCount: number;
  localFileCount: number;
  localBytes: number;
  nasFileCount: number;
  nasBytes: number;
  rawCount: number;
  jpegCount: number;
  editedCount: number;
  latestMtimeMs: number;
  coverThumbnails: string[];
  /** True if local and NAS differ in file count, size, or modified timestamps */
  hasPendingChanges: boolean;
  localPath?: string;
  nasPath?: string;
}

export interface AlbumDetail extends AlbumSummary {
  photos: PhotoUnit[];
  rapidRawCliAvailable?: boolean;
}

export interface RenderAlbumPreviewsResult {
  albumId: string;
  renderedCount: number;
  skippedCount: number;
  failedCount: number;
  cancelled: boolean;
  warnings: string[];
}

export interface NasConnectionStatus {
  mode: NasMode;
  reachable: boolean;
  message: string;
  latencyMs?: number;
  rsyncVersion?: string;
  checkedAt: string;
}

export interface SyncDiffItem {
  relativePath: string;
  action: 'upload' | 'update' | 'delete' | 'download' | 'unchanged';
  itemizeCode: string;
  sizeBytes?: number;
}

export interface SyncDiffResult {
  albumId: string;
  direction: 'push' | 'pull';
  commandPreview: string;
  items: SyncDiffItem[];
  totalChanges: number;
  totalBytes?: number;
  rawOutput: string;
}

export interface SyncJobResult {
  jobId: string;
  albumId: string;
  action: 'push' | 'pull' | 'offload';
  status: 'running' | 'completed' | 'failed';
  startedAt: string;
  finishedAt?: string;
  transferredCount: number;
  bytesTransferred: number;
  durationMs?: number;
  averageSpeedBps?: number;
  message: string;
  output: string;
}

export interface IngestDevice {
  id: string;
  name: string;
  mountPath: string;
  kind: 'sd_card' | 'camera' | 'folder' | 'sandbox';
  hasDcim: boolean;
  freeBytes?: number;
  totalBytes?: number;
}

export interface IngestCandidatePhoto {
  id: string;
  stem: string;
  sourceDir: string;
  files: {
    name: string;
    absolutePath: string;
    size: number;
    mtimeMs: number;
    kind: 'raw' | 'jpeg' | 'image' | 'video' | 'rrdata' | 'xmp' | 'other';
  }[];
  capturedDate: string; // YYYY-MM-DD
  capturedDateCompact: string; // YYYYMMDD
  capturedAt?: string;
  totalBytes: number;
  alreadyImported: boolean;
  existingAlbumId?: string;
  previewPath?: string;
}

export interface IngestDateGroup {
  date: string; // YYYY-MM-DD
  dateCompact: string; // YYYYMMDD
  photoCount: number;
  newCount: number;
  alreadyImportedCount: number;
  totalBytes: number;
  photos: IngestCandidatePhoto[];
}

export interface IngestScanResult {
  device: IngestDevice;
  totalPhotos: number;
  newPhotos: number;
  alreadyImportedPhotos: number;
  totalBytes: number;
  groups: IngestDateGroup[];
}

export interface IngestRequest {
  deviceId: string;
  photoIds: string[];
  category: PhotoCategory;
  year: string;
  albumFolderName: string;
  skipAlreadyImported: boolean;
}

export interface IngestResult {
  albumId: string;
  destinationPath: string;
  copiedFiles: number;
  copiedPhotos: number;
  skippedPhotos: number;
  bytesCopied: number;
  errors: string[];
}

export interface SandboxStatus {
  active: boolean;
  sandboxRoot: string;
  exists: boolean;
}

export type PublishSelectionMode = 'all_non_rejected' | 'picks_only' | 'min_rating';

export type AlbumPublishStatus =
  | 'disabled'
  | 'unpublished'
  | 'stale'
  | 'published'
  | 'needs_local_pull';

export interface PublishedPhotoRecord {
  outputFileName: string;
  fingerprint: string;
  sizeBytes: number;
}

export interface AlbumPublishRule {
  albumId: string;
  enabled: boolean;
  selectionMode: PublishSelectionMode;
  minRating: number;
  lastPublishedAt?: string;
  lastRenderer?: 'rapidraw' | 'fallback' | 'mixed';
  publishedPhotos: Record<string, PublishedPhotoRecord>;
}

export interface AlbumPublishSummary {
  albumId: string;
  category: PhotoCategory;
  year: string;
  title: string;
  folderName: string;
  datePrefix?: string;
  coverThumbnail?: string;
  status: AlbumPublishStatus;
  enabled: boolean;
  selectionMode: PublishSelectionMode;
  minRating: number;
  totalPhotos: number;
  eligibleCount: number;
  editedCount: number;
  publishedCount: number;
  toRenderCount: number;
  toRemoveCount: number;
  publishedBytes: number;
  lastPublishedAt?: string;
  lastRenderer?: 'rapidraw' | 'fallback' | 'mixed';
  canRenderLocally: boolean;
}

export interface PublishJobResult {
  jobId: string;
  albumId: string;
  status: 'completed' | 'failed';
  startedAt: string;
  finishedAt: string;
  renderedCount: number;
  skippedCount: number;
  removedCount: number;
  bytesPublished: number;
  renderer: 'rapidraw' | 'fallback' | 'mixed' | 'none';
  targetPath: string;
  message: string;
  warnings: string[];
}

export interface PublishOverview {
  targetPath: string;
  targetConfigured: boolean;
  rapidRawCli: {
    available: boolean;
    binaryPath: string;
  };
  albums: AlbumPublishSummary[];
  recentJobs: PublishJobResult[];
}

export interface PhotoRatingPatch {
  rating?: number | null;
  pickFlag?: 'pick' | 'reject' | 'none';
}

export type JobPhase =
  | 'scanning'
  | 'transferring'
  | 'verifying'
  | 'rendering'
  | 'removing'
  | 'finalizing';

export interface JobLogEntry {
  timestamp: string;
  action: string;
  path?: string;
  detail: string;
  sizeBytes?: number;
  speedBps?: number;
  status: 'info' | 'done' | 'error';
}

export interface ActiveJobSnapshot {
  jobId: string;
  kind: string;
  albumId?: string;
  status: string;
  phase?: JobPhase | string;
  indeterminate: boolean;
  percent: number;
  currentFile?: string;
  completed: number;
  total: number;
  bytesTransferred?: number;
  bytesTotal?: number;
  speedBps?: number;
  etaSeconds?: number;
  elapsedSeconds?: number;
  currentFileBytes?: number;
  currentFileTotal?: number;
  currentFilePercent?: number;
  message: string;
  logs: JobLogEntry[];
}

export type ServerEvent =
  | {
      type: 'library_changed';
      reason: string;
      albumId?: string;
    }
  | {
      type: 'devices_changed';
      devices: IngestDevice[];
    }
  | {
      type: 'job_progress';
      jobId: string;
      kind: string;
      albumId?: string;
      status: string;
      phase?: JobPhase | string;
      indeterminate?: boolean;
      percent: number;
      currentFile?: string;
      completed: number;
      total: number;
      bytesTransferred?: number;
      bytesTotal?: number;
      speedBps?: number;
      etaSeconds?: number;
      elapsedSeconds?: number;
      currentFileBytes?: number;
      currentFileTotal?: number;
      currentFilePercent?: number;
      message: string;
      logEntry?: JobLogEntry;
    }
  | {
      type: 'job_finished';
      jobId: string;
      kind: string;
      albumId?: string;
      status: string;
      message: string;
      transferredCount?: number;
      bytesTransferred?: number;
      durationMs?: number;
      averageSpeedBps?: number;
    }
  | {
      type: 'job_snapshot';
      jobs: ActiveJobSnapshot[];
    };

export interface LiveJobState {
  jobId: string;
  kind: string;
  albumId?: string;
  status: string;
  phase?: JobPhase | string;
  indeterminate?: boolean;
  percent: number;
  currentFile?: string;
  completed: number;
  total: number;
  bytesTransferred?: number;
  bytesTotal?: number;
  speedBps?: number;
  etaSeconds?: number;
  elapsedSeconds?: number;
  currentFileBytes?: number;
  currentFileTotal?: number;
  currentFilePercent?: number;
  message: string;
  logs: JobLogEntry[];
  completedPaths: Record<string, 'done' | 'error'>;
  finishedAt?: number;
  transferredCount?: number;
  durationMs?: number;
  averageSpeedBps?: number;
}


