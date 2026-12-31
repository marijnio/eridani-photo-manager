export interface LibraryRoot {
  id: string;
  /** Relative folder path under archive root. Empty string "" means single-root archive. */
  path: string;
  label: string;
  icon: string;
  publishByDefault: boolean;
}

export type EditorKind =
  | 'rapid_raw'
  | 'darktable'
  | 'raw_therapee'
  | 'art'
  | 'generic'
  | 'custom';

export type SidecarSyncMode = 'standard_xmp' | 'dual_sync' | 'rapid_raw_native';

export interface IngestMetadataPreset {
  id: string;
  name: string;
  creator?: string;
  copyright?: string;
  usageTerms?: string;
  keywords: string[];
}

export interface EditorConfig {
  kind: EditorKind;
  name: string;
  appPath: string;
  cliPath?: string;
  sidecarExtensions: string[];
  exportCommandTemplate?: string;
  sidecarSyncMode?: SidecarSyncMode;
}

export interface EditorCliInfo {
  available: boolean;
  editorKind: EditorKind;
  editorName: string;
  binaryPath: string;
  supportsHeadlessRender: boolean;
}

export interface DetectedEditor {
  kind: EditorKind;
  name: string;
  appPath: string;
  cliPath?: string;
  cliAvailable: boolean;
}

export type AlbumSyncStatus =
  | 'local_only'
  | 'synced'
  | 'local_ahead'
  | 'cloud_ahead'
  | 'conflict'
  | 'cloud_only'
  | 'cloud_unreachable';

export interface AlbumSyncBreakdown {
  localOnlyFiles: number;
  cloudOnlyFiles: number;
  localModifiedFiles: number;
  cloudModifiedFiles: number;
  localDeletedFiles: number;
  cloudDeletedFiles: number;
  conflictFiles: number;
  identicalFiles: number;
  hasBaseline: boolean;
}

export type CloudMode = 'ssh' | 'local' | 'rclone';

export type PublishTargetKind = 'folder_local' | 'folder_ssh' | 'immich';

export type PublishSourceMode = 'auto' | 'prefer_export' | 'export_only';

export type MetadataPolicy = 'keep_all' | 'strip_gps' | 'strip_all';

export interface FolderRulesConfig {
  sourceSubfolders: string[];
  exportSubfolders: string[];
  ignoredSubfolders: string[];
  excludeExportsFromCloudSync: boolean;
}

export interface PublishProfile {
  id: string;
  name: string;
  kind: PublishTargetKind;
  localPath: string;
  sshHost: string;
  sshPort: number;
  sshUser: string;
  sshKeyPath: string;
  remotePath: string;
  immichUrl: string;
  immichApiKey: string;
  immichAlbumNameTemplate: string;
  maxEdgePx: number;
  jpegQuality: number;
  defaultSelectionMode: PublishSelectionMode;
  defaultMinRating: number;
  includedRootIds: string[];
  sourceMode: PublishSourceMode;
  preferredExportSubfolder: string;
  metadataPolicy?: MetadataPolicy;
}

export interface PublishProfileSummary {
  id: string;
  name: string;
  kind: PublishTargetKind;
  targetDisplay: string;
  configured: boolean;
  maxEdgePx: number;
  jpegQuality: number;
  metadataPolicy?: MetadataPolicy;
}

export interface PublishTargetTestResult {
  profileId: string;
  kind: PublishTargetKind;
  reachable: boolean;
  message: string;
  latencyMs?: number;
  checkedAt: string;
}

export interface RcloneRemotesResponse {
  available: boolean;
  remotes: string[];
  error?: string;
}

export interface RecentArchiveSummary {
  archiveId: string;
  path: string;
  name: string;
  lastOpenedAt: string;
  pinned: boolean;
  exists: boolean;
  hasArchiveConfig: boolean;
  isActive: boolean;
  isSandbox: boolean;
}

export interface ArchivesOverview {
  activeArchive: RecentArchiveSummary | null;
  recentArchives: RecentArchiveSummary[];
  autoOpenLastArchive: boolean;
  shouldPromptOnStartup: boolean;
  sandbox: SandboxStatus;
}

export interface ArchiveInspectResult {
  path: string;
  exists: boolean;
  isDir: boolean;
  writable: boolean;
  hasArchiveConfig: boolean;
  existingArchiveId?: string;
  existingName?: string;
  existingRoots?: LibraryRoot[];
  suggestedName: string;
  suggestedSingleRoot: boolean;
  suggestedRoots: LibraryRoot[];
  detectedSubfolders: string[];
}

export interface OpenArchiveRequest {
  path: string;
  name?: string;
  roots?: LibraryRoot[];
  createIfMissing?: boolean;
}

export interface FsShortcut {
  label: string;
  path: string;
  kind: string;
}

export interface FsBrowseEntry {
  name: string;
  path: string;
  hasArchiveConfig: boolean;
  writable: boolean;
}

export interface FsBrowseResponse {
  currentPath: string;
  parentPath?: string;
  entries: FsBrowseEntry[];
  shortcuts: FsShortcut[];
}

export type AutoWarmEditsMode = 'off' | 'sidecar_save' | 'open_album_and_save';

export interface AppConfig {
  archiveId?: string;
  archiveName?: string;
  archiveConfigPath?: string;
  archiveConfigWritable?: boolean;
  autoOpenLastArchive?: boolean;
  localRoot: string;
  cloudMode: CloudMode;
  /** User-customizable display name for the cloud storage destination */
  cloudLabel: string;
  /** Used when cloudMode === 'local' (cloud-synced folder, external drive, mounted SMB/NFS share, or sandbox) */
  cloudLocalPath: string;
  /** Used when cloudMode === 'ssh' (remote server, private cloud, or NAS over SSH + rsync) */
  cloudSshHost: string;
  cloudSshPort: number;
  cloudSshUser: string;
  cloudSshKeyPath: string;
  cloudRemotePath: string;
  /** Used when cloudMode === 'rclone' (S3, B2, R2, WebDAV, Google Drive, OneDrive, etc.) */
  cloudRcloneRemote: string;
  /** Optional path to rclone binary (defaults to "rclone" on PATH) */
  cloudRcloneBin: string;
  /** Named one-way publishing targets (folders, SSH targets, Immich API servers) */
  publishProfiles: PublishProfile[];
  /** Additional local folders to watch as ingest devices (e.g. sandbox SD card) */
  extraDevicePaths: string[];
  /** Configured RAW editor adapter & sidecar extensions */
  editor: EditorConfig;
  /** User-configured archive roots (single empty-path root or multiple top-level folders) */
  roots: LibraryRoot[];
  /** Default relative folder template for camera ingest */
  ingestFolderTemplate: string;
  /** Optional subfolder inside ingested albums for RAW files (empty = flat alongside JPEGs) */
  ingestRawSubfolder: string;
  /** Optional filename renaming template for ingest (empty = preserve camera filenames) */
  ingestFilenameTemplate?: string;
  /** Portable metadata/rights presets available during ingest */
  ingestMetadataPresets?: IngestMetadataPreset[];
  /** Role-based rules for subfolders inside album directories */
  folderRules: FolderRulesConfig;
  /** Whether sandbox mode is active */
  sandboxActive: boolean;
  /** Proactively warm 1800px Lightbox previews in the background */
  autoWarmPreviews?: boolean;
  /** Automatically render RAW edited previews in the background */
  autoWarmEditedPreviews?: AutoWarmEditsMode;
  /** Soft LRU disk budget (in MB) for disposable thumbnail & preview cache */
  previewCacheMaxMb?: number;
}

export type FileKind = 'raw' | 'jpeg' | 'image' | 'video' | 'edit_sidecar' | 'xmp' | 'other';

export interface FileEntryMeta {
  name: string;
  size: number;
  mtimeMs: number;
  kind: FileKind;
}

export interface XmpMetadata {
  rating?: number;
  label?: string;
  pickFlag?: 'pick' | 'reject' | 'none';
  keywords: string[];
  title?: string;
  caption?: string;
  creator?: string;
  copyright?: string;
  usageTerms?: string;
  dateCreated?: string;
}

export interface ExifSummary {
  capturedAt?: string;
  cameraMake?: string;
  cameraModel?: string;
  lensModel?: string;
  focalLength?: string;
  focalLength35mm?: string;
  aperture?: string;
  shutterSpeed?: string;
  iso?: number;
  width?: number;
  height?: number;
  exposureBias?: string;
  meteringMode?: string;
  whiteBalance?: string;
  flash?: string;
  exposureProgram?: string;
  colorSpace?: string;
}

export interface ExportFileEntry {
  file: FileEntryMeta;
  subfolder: string;
  variantLabel: string;
  location: 'local' | 'cloud' | 'both';
  thumbnailUrl?: string;
}

export interface PhotoUnit {
  /** Logical filename stem (e.g. "IMG_1234") */
  id: string;
  albumId: string;
  displayName: string;
  rawFile?: FileEntryMeta;
  jpegFile?: FileEntryMeta;
  otherImageFile?: FileEntryMeta;
  videoFile?: FileEntryMeta;
  editSidecarFile?: FileEntryMeta;
  editSidecarEditor?: EditorKind;
  xmpFile?: FileEntryMeta;
  exports: ExportFileEntry[];
  isStandaloneExport: boolean;
  exportSubfolder?: string;
  hasEdits: boolean;
  totalBytes: number;
  capturedAt?: string;
  mtimeMs: number;
  xmp?: XmpMetadata;
  exif?: ExifSummary;
  /** Location of this photo unit */
  location: 'local' | 'cloud' | 'both';
  /** URL path for thumbnail preview if available */
  thumbnailUrl?: string;
  /** URL path for editor-rendered edited preview if edit sidecar exists */
  editedThumbnailUrl?: string;
  /** True when both Preview and Grid edited WebP variants are cached on disk */
  editedPreviewCached?: boolean;
  /** True when an offline WebP photo proxy is cached in redb */
  proxyCached?: boolean;
  /** True when capturedAt is overridden via XMP xmp:CreateDate */
  dateOverridden?: boolean;
}

export interface AlbumSummary {
  /** Normalized relative path from archive root, e.g. "Personal/2026/20260821 Mountain Ridge" */
  id: string;
  rootId: string;
  rootLabel: string;
  rootPublishByDefault: boolean;
  parentSegments: string[];
  year?: string;
  folderName: string;
  datePrefix?: string;
  title: string;
  syncStatus: AlbumSyncStatus;
  hasLocal: boolean;
  hasCloud: boolean;
  localPhotoCount: number;
  localFileCount: number;
  localBytes: number;
  cloudFileCount: number;
  cloudBytes: number;
  rawCount: number;
  jpegCount: number;
  videoCount?: number;
  editedCount: number;
  exportCount: number;
  exportSubfolders: string[];
  latestMtimeMs: number;
  coverThumbnails: string[];
  coverPhotoId?: string;
  /** True if local and cloud differ in file count, size, or modified timestamps */
  hasPendingChanges: boolean;
  syncBreakdown?: AlbumSyncBreakdown;
  localPath?: string;
  cloudPath?: string;
}

export interface AlbumDetail extends AlbumSummary {
  photos: PhotoUnit[];
  editorCli: EditorCliInfo;
}

export interface RenderAlbumPreviewsResult {
  albumId: string;
  renderedCount: number;
  skippedCount: number;
  failedCount: number;
  cancelled: boolean;
  warnings: string[];
}

export interface CloudConnectionStatus {
  mode: CloudMode;
  reachable: boolean;
  message: string;
  latencyMs?: number;
  rsyncVersion?: string;
  rcloneVersion?: string;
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
  action: 'push' | 'pull' | 'offload' | 'resolve';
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
    kind: FileKind;
  }[];
  capturedDate: string; // YYYY-MM-DD
  capturedDateCompact: string; // YYYYMMDD
  capturedAt?: string;
  totalBytes: number;
  alreadyImported: boolean;
  existingAlbumId?: string;
  previewPath?: string;
  cameraModel?: string;
  lensModel?: string;
  hasRaw?: boolean;
  hasJpeg?: boolean;
  hasVideo?: boolean;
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
  rootId: string;
  relativeAlbumPath: string;
  skipAlreadyImported: boolean;
  rawSubfolder?: string;
  verifyChecksums?: boolean;
  filenameTemplate?: string;
  jobCode?: string;
  backupDir?: string;
  autoPushToCloud?: boolean;
  metadataPresetId?: string;
  title?: string;
  caption?: string;
  creator?: string;
  copyright?: string;
  usageTerms?: string;
  keywords?: string[];
  writeChecksumManifest?: boolean;
}

export interface IngestResult {
  albumId: string;
  destinationPath: string;
  copiedFiles: number;
  copiedPhotos: number;
  skippedPhotos: number;
  bytesCopied: number;
  verifiedFiles?: number;
  backupCopiedFiles?: number;
  backupVerifiedFiles?: number;
  backupWarnings?: string[];
  manifestPath?: string;
  autoPushTriggered?: boolean;
  errors: string[];
}

export interface RenameAlbumResult {
  oldAlbumId: string;
  newAlbumId: string;
  localPath: string;
}

export interface MovePhotosResult {
  sourceAlbumId: string;
  targetAlbumId: string;
  movedPhotos: number;
  movedFiles: number;
  skippedCount: number;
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
  lastRenderer?: 'editor_cli' | 'fallback' | 'mixed';
  publishedPhotos: Record<string, PublishedPhotoRecord>;
}

export interface AlbumPublishSummary {
  albumId: string;
  rootId: string;
  rootLabel: string;
  rootPublishByDefault: boolean;
  year?: string;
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
  lastRenderer?: 'editor_cli' | 'fallback' | 'mixed';
  canRenderLocally: boolean;
}

export interface PublishJobResult {
  jobId: string;
  profileId: string;
  albumId: string;
  status: 'completed' | 'failed';
  startedAt: string;
  finishedAt: string;
  renderedCount: number;
  skippedCount: number;
  removedCount: number;
  bytesPublished: number;
  renderer: 'editor_cli' | 'fallback' | 'mixed' | 'none';
  targetPath: string;
  message: string;
  warnings: string[];
}

export interface PublishOverview {
  activeProfileId: string;
  activeProfileName: string;
  activeProfileKind: PublishTargetKind;
  profiles: PublishProfileSummary[];
  targetPath: string;
  targetConfigured: boolean;
  editorCli: EditorCliInfo;
  albums: AlbumPublishSummary[];
  recentJobs: PublishJobResult[];
}

export interface PhotoRatingPatch {
  rating?: number | null;
  pickFlag?: 'pick' | 'reject' | 'none';
  label?: string;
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
      type: 'edited_preview_ready';
      albumId: string;
      photoId: string;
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

export interface SyncBaselineFile {
  size: number;
  localMtimeMs: number;
  cloudMtimeMs: number;
  contentSha256?: string;
}

export type FileSyncState =
  | 'identical'
  | 'local_new'
  | 'cloud_new'
  | 'local_modified'
  | 'cloud_modified'
  | 'local_deleted'
  | 'cloud_deleted'
  | 'conflict_both_modified'
  | 'conflict_modify_delete';

export type SyncResolutionAction =
  | 'noop'
  | 'push_to_cloud'
  | 'pull_to_local'
  | 'keep_both'
  | 'merge_xmp'
  | 'delete_local'
  | 'delete_cloud'
  | 'skip'
  | 'unresolved';

export type NewerSide = 'local' | 'cloud' | 'same';

export interface SyncCompareFileItem {
  relativePath: string;
  photoId: string;
  fileKind: FileEntryMeta['kind'];
  state: FileSyncState;
  defaultAction: SyncResolutionAction;
  requiresDecision: boolean;
  noBaseline: boolean;
  newerSide?: NewerSide;
  local?: FileEntryMeta;
  cloud?: FileEntryMeta;
  baseline?: SyncBaselineFile;
  checksumVerified: boolean;
  canMergeXmp: boolean;
}

export interface SyncComparePhotoGroup {
  photoId: string;
  displayName: string;
  hasConflict: boolean;
  requiresDecision: boolean;
  thumbnailUrl?: string;
  files: SyncCompareFileItem[];
}

export interface AlbumSyncComparison {
  albumId: string;
  syncStatus: AlbumSyncStatus;
  breakdown: AlbumSyncBreakdown;
  baselineUpdatedAt?: string;
  checksumsVerified: boolean;
  cloudReachable: boolean;
  groups: SyncComparePhotoGroup[];
  files: SyncCompareFileItem[];
}

export interface XmpFieldDiff {
  field: string;
  label: string;
  localValue: string;
  cloudValue: string;
}

export interface XmpConflictDiff {
  relativePath: string;
  local?: XmpMetadata;
  cloud?: XmpMetadata;
  fields: XmpFieldDiff[];
  addedKeywordsLocal: string[];
  addedKeywordsCloud: string[];
  mergedPreview: XmpMetadata;
  bytesIdentical: boolean;
}

export interface SidecarFieldDiff {
  path: string;
  label: string;
  localValue: unknown;
  cloudValue: unknown;
}

export interface SidecarConflictDiff {
  relativePath: string;
  format: 'json' | 'ini' | 'darktable_xmp' | string;
  editorLabel: string;
  diffs: SidecarFieldDiff[];
  localUpdatedAt?: string;
  cloudUpdatedAt?: string;
  bytesIdentical: boolean;
}

export interface VisualCompareInfo {
  previewKind: 'edited_editor' | 'image' | 'unavailable';
  localPreviewUrl?: string;
  cloudPreviewUrl?: string;
  note?: string;
}

export interface InspectedFileDetail {
  relativePath: string;
  fileKind: FileEntryMeta['kind'];
  state: FileSyncState;
  localSize?: number;
  cloudSize?: number;
  localMtimeMs?: number;
  cloudMtimeMs?: number;
  localSha256?: string;
  cloudSha256?: string;
  bytesIdentical?: boolean;
  xmpDiff?: XmpConflictDiff;
  sidecarDiff?: SidecarConflictDiff;
}

export interface SyncConflictInspection {
  albumId: string;
  photoId: string;
  files: InspectedFileDetail[];
  visual: VisualCompareInfo;
}

export interface SyncFileDecision {
  relativePath: string;
  action: SyncResolutionAction;
  mergedXmp?: XmpMetadata;
}

export interface SyncResolveRequest {
  albumId: string;
  decisions: SyncFileDecision[];
}

export interface BatchMetadataPatch {
  photoIds: string[];
  rating?: number;
  pickFlag?: 'pick' | 'reject' | 'none';
  label?: string;
  addKeywords?: string[];
  removeKeywords?: string[];
  title?: string;
  caption?: string;
  creator?: string;
  copyright?: string;
  usageTerms?: string;
  dateCreated?: string;
  dateShiftSeconds?: number;
}

export type AfPointKind = 'af_point' | 'face' | 'eye' | 'subject';

export interface AfRegion {
  x: number;
  y: number;
  width: number;
  height: number;
  kind: AfPointKind;
  selected: boolean;
  label?: string;
}

export interface AfPointsResponse {
  available: boolean;
  source?: string;
  regions: AfRegion[];
}

export interface BatchMetadataResult {
  albumId: string;
  updatedCount: number;
  skippedCount: number;
  updatedXmp: Record<string, XmpMetadata>;
  errors: string[];
}

export interface DeletePhotosRequest {
  photoIds: string[];
  permanent?: boolean;
}

export interface DeletePhotosResult {
  albumId: string;
  deletedPhotos: number;
  deletedFiles: number;
  freedBytes: number;
  skippedCount: number;
  trashDir?: string;
  errors: string[];
}

export interface StorageRootBreakdown {
  rootId: string;
  rootLabel: string;
  albumCount: number;
  localBytes: number;
  cloudBytes: number;
  reclaimableBytes: number;
  offloadedBytes: number;
}

export interface ReclaimableAlbumEntry {
  albumId: string;
  title: string;
  rootId: string;
  rootLabel: string;
  year?: string;
  datePrefix?: string;
  localBytes: number;
  photoCount: number;
  rawCount: number;
  videoCount: number;
  latestMtimeMs: number;
  ageDays: number;
  syncStatus: AlbumSyncStatus;
  safeToOffload: boolean;
  coverThumbnail?: string;
}

export interface StorageOverview {
  totalLocalBytes: number;
  totalCloudBytes: number;
  reclaimableBytes: number;
  localOnlyBytes: number;
  offloadedBytes: number;
  cacheBytes: number;
  thumbsCacheBytes?: number;
  localAlbumCount: number;
  syncedLocalAlbumCount: number;
  offloadedAlbumCount: number;
  localVolumeFreeBytes?: number;
  localVolumeTotalBytes?: number;
  byRoot: StorageRootBreakdown[];
  reclaimableAlbums: ReclaimableAlbumEntry[];
}

export interface BatchOffloadResult {
  results: SyncJobResult[];
  totalReclaimedBytes: number;
  succeededCount: number;
  failedCount: number;
}

export interface IndexedPhotoDoc {
  albumId: string;
  albumTitle: string;
  rootId: string;
  rootLabel: string;
  year?: string;
  photoId: string;
  displayName: string;
  location: 'local' | 'cloud' | 'both';
  hasRaw: boolean;
  hasJpeg: boolean;
  hasVideo: boolean;
  hasEdits: boolean;
  totalBytes: number;
  capturedAt?: string;
  rating?: number;
  pickFlag: 'pick' | 'reject' | 'none';
  label?: string;
  keywords: string[];
  title?: string;
  caption?: string;
  cameraModel?: string;
  lensModel?: string;
  thumbnailUrl?: string;
  proxyCached: boolean;
}

export interface SearchQuery {
  q?: string;
  rootId?: string;
  year?: string;
  minRating?: number;
  pickFlag?: 'pick' | 'reject' | 'none';
  hasEdits?: boolean;
  hasVideo?: boolean;
  hasRaw?: boolean;
  camera?: string;
  lens?: string;
  label?: string;
  keyword?: string;
  location?: 'local' | 'cloud' | 'both';
  limit?: number;
  offset?: number;
}

export interface SearchIndexStats {
  indexedPhotos: number;
  indexedAlbums: number;
  lastIndexedAt: string;
  durationMs: number;
}

export interface SearchResponse {
  items: IndexedPhotoDoc[];
  totalMatched: number;
  indexedCount: number;
  lastIndexedAt?: string;
  availableCameras: string[];
  availableLenses?: string[];
  availableKeywords: string[];
  availableYears: string[];
}

export interface ExportPhotoItem {
  albumId: string;
  photoId: string;
}

export interface QuickExportRequest {
  items: ExportPhotoItem[];
  destinationDir?: string;
  albumExportSubfolder?: string;
  maxEdgePx?: number;
  jpegQuality?: number;
  metadataPolicy?: MetadataPolicy;
  useEditorCli?: boolean;
  preferExistingExport?: boolean;
  filenamePrefix?: string;
}

export interface QuickExportResult {
  destinationDir: string;
  exportedCount: number;
  skippedCount: number;
  totalBytes: number;
  outputFiles: string[];
  warnings: string[];
  errors: string[];
}

export interface CollectionItemRef {
  albumId: string;
  photoId: string;
  addedAt?: string;
}

export interface PhotoCollection {
  id: string;
  name: string;
  description: string;
  createdAt: string;
  updatedAt: string;
  items: CollectionItemRef[];
}

export interface CollectionSummary {
  id: string;
  name: string;
  description: string;
  createdAt: string;
  updatedAt: string;
  itemCount: number;
  coverThumbnails: string[];
}

export interface CollectionDetail extends CollectionSummary {
  photos: PhotoUnit[];
  missingItems: CollectionItemRef[];
  editorCli: EditorCliInfo;
}


