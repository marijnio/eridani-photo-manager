use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const PHOTO_CATEGORIES: [PhotoCategory; 3] = [
    PhotoCategory::Work,
    PhotoCategory::Personal,
    PhotoCategory::Analog,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PhotoCategory {
    Work,
    Personal,
    Analog,
}

impl PhotoCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            PhotoCategory::Work => "Work",
            PhotoCategory::Personal => "Personal",
            PhotoCategory::Analog => "Analog",
        }
    }

    pub fn from_str_exact(s: &str) -> Option<Self> {
        match s {
            "Work" => Some(PhotoCategory::Work),
            "Personal" => Some(PhotoCategory::Personal),
            "Analog" => Some(PhotoCategory::Analog),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlbumSyncStatus {
    LocalOnly,
    Synced,
    OutOfSync,
    NasOnly,
    NasUnreachable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NasMode {
    Ssh,
    Local,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    pub local_root: String,
    pub nas_mode: NasMode,
    pub nas_local_path: String,
    pub nas_ssh_host: String,
    pub nas_ssh_port: u16,
    pub nas_ssh_user: String,
    pub nas_ssh_key_path: String,
    pub nas_remote_path: String,
    pub synology_photos_remote_path: String,
    #[serde(default)]
    pub synology_photos_local_path: String,
    #[serde(default = "default_max_edge")]
    pub publish_max_edge_px: u32,
    #[serde(default = "default_jpeg_quality")]
    pub publish_jpeg_quality: u8,
    #[serde(default)]
    pub extra_device_paths: Vec<String>,
    pub rapid_raw_app_path: String,
    #[serde(default = "default_categories")]
    pub categories: Vec<PhotoCategory>,
    #[serde(default)]
    pub sandbox_active: bool,
}

fn default_max_edge() -> u32 {
    2560
}

fn default_jpeg_quality() -> u8 {
    85
}

fn default_categories() -> Vec<PhotoCategory> {
    PHOTO_CATEGORIES.to_vec()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfigPatch {
    pub local_root: Option<String>,
    pub nas_mode: Option<NasMode>,
    pub nas_local_path: Option<String>,
    pub nas_ssh_host: Option<String>,
    pub nas_ssh_port: Option<u16>,
    pub nas_ssh_user: Option<String>,
    pub nas_ssh_key_path: Option<String>,
    pub nas_remote_path: Option<String>,
    pub synology_photos_remote_path: Option<String>,
    pub synology_photos_local_path: Option<String>,
    pub publish_max_edge_px: Option<u32>,
    pub publish_jpeg_quality: Option<u8>,
    pub extra_device_paths: Option<Vec<String>>,
    pub rapid_raw_app_path: Option<String>,
    pub categories: Option<Vec<PhotoCategory>>,
    pub sandbox_active: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    Raw,
    Jpeg,
    Image,
    Video,
    Rrdata,
    Xmp,
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntryMeta {
    pub name: String,
    pub size: u64,
    pub mtime_ms: f64,
    pub kind: FileKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PickFlag {
    Pick,
    Reject,
    #[default]
    None,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XmpMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pick_flag: Option<PickFlag>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExifSummary {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera_make: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lens_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focal_length: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aperture: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shutter_speed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iso: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PhotoLocation {
    Local,
    Nas,
    Both,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoUnit {
    pub id: String,
    pub album_id: String,
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_file: Option<FileEntryMeta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jpeg_file: Option<FileEntryMeta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other_image_file: Option<FileEntryMeta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rrdata_file: Option<FileEntryMeta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xmp_file: Option<FileEntryMeta>,
    pub has_rapid_raw_edits: bool,
    pub total_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<String>,
    pub mtime_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xmp: Option<XmpMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exif: Option<ExifSummary>,
    pub location: PhotoLocation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edited_thumbnail_url: Option<String>,
    #[serde(default)]
    pub edited_preview_cached: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumSummary {
    pub id: String,
    pub category: PhotoCategory,
    pub year: String,
    pub folder_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_prefix: Option<String>,
    pub title: String,
    pub sync_status: AlbumSyncStatus,
    pub has_local: bool,
    pub has_nas: bool,
    pub local_photo_count: usize,
    pub local_file_count: usize,
    pub local_bytes: u64,
    pub nas_file_count: usize,
    pub nas_bytes: u64,
    pub raw_count: usize,
    pub jpeg_count: usize,
    pub edited_count: usize,
    pub latest_mtime_ms: f64,
    pub cover_thumbnails: Vec<String>,
    pub has_pending_changes: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nas_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumDetail {
    #[serde(flatten)]
    pub summary: AlbumSummary,
    pub photos: Vec<PhotoUnit>,
    #[serde(default)]
    pub rapid_raw_cli_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderAlbumPreviewsResult {
    pub album_id: String,
    pub rendered_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub cancelled: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergedAlbumsResponse {
    pub albums: Vec<AlbumSummary>,
    pub nas_reachable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nas_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NasConnectionStatus {
    pub mode: NasMode,
    pub reachable: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rsync_version: Option<String>,
    pub checked_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncAction {
    Upload,
    Update,
    Delete,
    Download,
    Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncDirection {
    Push,
    Pull,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDiffItem {
    pub relative_path: String,
    pub action: SyncAction,
    pub itemize_code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDiffResult {
    pub album_id: String,
    pub direction: SyncDirection,
    pub command_preview: String,
    pub items: Vec<SyncDiffItem>,
    pub total_changes: usize,
    #[serde(default)]
    pub total_bytes: u64,
    pub raw_output: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncJobAction {
    Push,
    Pull,
    Offload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncJobStatus {
    Running,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncJobResult {
    pub job_id: String,
    pub album_id: String,
    pub action: SyncJobAction,
    pub status: SyncJobStatus,
    pub started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    pub transferred_count: usize,
    pub bytes_transferred: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub average_speed_bps: Option<u64>,
    pub message: String,
    pub output: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IngestDeviceKind {
    SdCard,
    Camera,
    Folder,
    Sandbox,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestDevice {
    pub id: String,
    pub name: String,
    pub mount_path: String,
    pub kind: IngestDeviceKind,
    pub has_dcim: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestCandidateFile {
    pub name: String,
    pub absolute_path: String,
    pub size: u64,
    pub mtime_ms: f64,
    pub kind: FileKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestCandidatePhoto {
    pub id: String,
    pub stem: String,
    pub source_dir: String,
    pub files: Vec<IngestCandidateFile>,
    pub captured_date: String,
    pub captured_date_compact: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<String>,
    pub total_bytes: u64,
    pub already_imported: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub existing_album_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestDateGroup {
    pub date: String,
    pub date_compact: String,
    pub photo_count: usize,
    pub new_count: usize,
    pub already_imported_count: usize,
    pub total_bytes: u64,
    pub photos: Vec<IngestCandidatePhoto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestScanResult {
    pub device: IngestDevice,
    pub total_photos: usize,
    pub new_photos: usize,
    pub already_imported_photos: usize,
    pub total_bytes: u64,
    pub groups: Vec<IngestDateGroup>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestRequest {
    pub device_id: String,
    pub photo_ids: Vec<String>,
    pub category: PhotoCategory,
    pub year: String,
    pub album_folder_name: String,
    #[serde(default = "default_true")]
    pub skip_already_imported: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestResult {
    pub album_id: String,
    pub destination_path: String,
    pub copied_files: usize,
    pub copied_photos: usize,
    pub skipped_photos: usize,
    pub bytes_copied: u64,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxStatus {
    pub active: bool,
    pub sandbox_root: String,
    pub exists: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishSelectionMode {
    AllNonRejected,
    PicksOnly,
    MinRating,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlbumPublishStatus {
    Disabled,
    Unpublished,
    Stale,
    Published,
    NeedsLocalPull,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishedPhotoRecord {
    pub output_file_name: String,
    pub fingerprint: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumPublishRule {
    pub album_id: String,
    pub enabled: bool,
    pub selection_mode: PublishSelectionMode,
    pub min_rating: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_published_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_renderer: Option<PublishRenderer>,
    #[serde(default)]
    pub published_photos: HashMap<String, PublishedPhotoRecord>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishRulePatch {
    pub enabled: Option<bool>,
    pub selection_mode: Option<PublishSelectionMode>,
    pub min_rating: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumPublishSummary {
    pub album_id: String,
    pub category: PhotoCategory,
    pub year: String,
    pub title: String,
    pub folder_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_prefix: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_thumbnail: Option<String>,
    pub status: AlbumPublishStatus,
    pub enabled: bool,
    pub selection_mode: PublishSelectionMode,
    pub min_rating: i32,
    pub total_photos: usize,
    pub eligible_count: usize,
    pub edited_count: usize,
    pub published_count: usize,
    pub to_render_count: usize,
    pub to_remove_count: usize,
    pub published_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_published_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_renderer: Option<PublishRenderer>,
    pub can_render_locally: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PublishRenderer {
    Rapidraw,
    Fallback,
    Mixed,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PublishJobStatus {
    Completed,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishJobResult {
    pub job_id: String,
    pub album_id: String,
    pub status: PublishJobStatus,
    pub started_at: String,
    pub finished_at: String,
    pub rendered_count: usize,
    pub skipped_count: usize,
    pub removed_count: usize,
    pub bytes_published: u64,
    pub renderer: PublishRenderer,
    pub target_path: String,
    pub message: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RapidRawCliInfo {
    pub available: bool,
    pub binary_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishOverview {
    pub target_path: String,
    pub target_configured: bool,
    pub rapid_raw_cli: RapidRawCliInfo,
    pub albums: Vec<AlbumPublishSummary>,
    pub recent_jobs: Vec<PublishJobResult>,
}
