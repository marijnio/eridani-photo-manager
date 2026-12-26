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
