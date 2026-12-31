use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryRoot {
    pub id: String,
    pub path: String,
    pub label: String,
    #[serde(default = "default_root_icon")]
    pub icon: String,
    #[serde(default = "default_true")]
    pub publish_by_default: bool,
}

fn default_root_icon() -> String {
    "folder".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditorKind {
    RapidRaw,
    Darktable,
    RawTherapee,
    Art,
    Generic,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SidecarSyncMode {
    #[default]
    StandardXmp,
    DualSync,
    RapidRawNative,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestMetadataPreset {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copyright: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_terms: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorConfig {
    pub kind: EditorKind,
    pub name: String,
    #[serde(default)]
    pub app_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_path: Option<String>,
    #[serde(default)]
    pub sidecar_extensions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_command_template: Option<String>,
    #[serde(default)]
    pub sidecar_sync_mode: SidecarSyncMode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorCliInfo {
    pub available: bool,
    pub editor_kind: EditorKind,
    pub editor_name: String,
    pub binary_path: String,
    pub supports_headless_render: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedEditor {
    pub kind: EditorKind,
    pub name: String,
    pub app_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cli_path: Option<String>,
    pub cli_available: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlbumSyncStatus {
    LocalOnly,
    Synced,
    LocalAhead,
    CloudAhead,
    Conflict,
    CloudOnly,
    CloudUnreachable,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumSyncBreakdown {
    pub local_only_files: usize,
    pub cloud_only_files: usize,
    pub local_modified_files: usize,
    pub cloud_modified_files: usize,
    pub local_deleted_files: usize,
    pub cloud_deleted_files: usize,
    pub conflict_files: usize,
    pub identical_files: usize,
    pub has_baseline: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CloudMode {
    Ssh,
    Local,
    Rclone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishTargetKind {
    FolderLocal,
    FolderSsh,
    Immich,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderRulesConfig {
    #[serde(default = "default_source_subfolders")]
    pub source_subfolders: Vec<String>,
    #[serde(default = "default_export_subfolders")]
    pub export_subfolders: Vec<String>,
    #[serde(default = "default_ignored_subfolders")]
    pub ignored_subfolders: Vec<String>,
    #[serde(default)]
    pub exclude_exports_from_cloud_sync: bool,
}

impl Default for FolderRulesConfig {
    fn default() -> Self {
        Self {
            source_subfolders: default_source_subfolders(),
            export_subfolders: default_export_subfolders(),
            ignored_subfolders: default_ignored_subfolders(),
            exclude_exports_from_cloud_sync: false,
        }
    }
}

fn default_source_subfolders() -> Vec<String> {
    vec![
        "Raw",
        "RAWs",
        "Originals",
        "Masters",
        "DNG",
        "JPG",
        "JPEG",
        "SOOC",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

fn default_export_subfolders() -> Vec<String> {
    vec![
        "Exports",
        "Export",
        "Edits",
        "Edited",
        "Final",
        "Finals",
        "Output",
        "Web",
        "Print",
        "Social",
        "Selects",
        "darktable_exported",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

fn default_ignored_subfolders() -> Vec<String> {
    vec![
        "CaptureOne",
        ".dtrash",
        "Lightroom",
        "Proxies",
        "Cache",
        "Trash",
        "Rejects",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PublishSourceMode {
    #[default]
    Auto,
    PreferExport,
    ExportOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MetadataPolicy {
    #[default]
    KeepAll,
    StripGps,
    StripAll,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishProfile {
    pub id: String,
    pub name: String,
    pub kind: PublishTargetKind,
    #[serde(default)]
    pub local_path: String,
    #[serde(default)]
    pub ssh_host: String,
    #[serde(default = "default_ssh_port")]
    pub ssh_port: u16,
    #[serde(default)]
    pub ssh_user: String,
    #[serde(default)]
    pub ssh_key_path: String,
    #[serde(default)]
    pub remote_path: String,
    #[serde(default)]
    pub immich_url: String,
    #[serde(default)]
    pub immich_api_key: String,
    #[serde(default = "default_immich_album_template")]
    pub immich_album_name_template: String,
    #[serde(default = "default_max_edge")]
    pub max_edge_px: u32,
    #[serde(default = "default_jpeg_quality")]
    pub jpeg_quality: u8,
    #[serde(default = "default_publish_selection_mode")]
    pub default_selection_mode: PublishSelectionMode,
    #[serde(default = "default_publish_min_rating")]
    pub default_min_rating: i32,
    #[serde(default)]
    pub included_root_ids: Vec<String>,
    #[serde(default)]
    pub source_mode: PublishSourceMode,
    #[serde(default)]
    pub preferred_export_subfolder: String,
    #[serde(default)]
    pub metadata_policy: MetadataPolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishProfileSummary {
    pub id: String,
    pub name: String,
    pub kind: PublishTargetKind,
    pub target_display: String,
    pub configured: bool,
    pub max_edge_px: u32,
    pub jpeg_quality: u8,
    #[serde(default)]
    pub metadata_policy: MetadataPolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishTargetTestResult {
    pub profile_id: String,
    pub kind: PublishTargetKind,
    pub reachable: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    pub checked_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AutoWarmEditsMode {
    Off,
    SidecarSave,
    #[default]
    OpenAlbumAndSave,
}

fn default_preview_cache_max_mb() -> u32 {
    2048
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default)]
    pub archive_id: String,
    #[serde(default)]
    pub archive_name: String,
    #[serde(default)]
    pub archive_config_path: String,
    #[serde(default = "default_true")]
    pub archive_config_writable: bool,
    #[serde(default)]
    pub auto_open_last_archive: bool,
    pub local_root: String,
    pub cloud_mode: CloudMode,
    #[serde(default = "default_cloud_label")]
    pub cloud_label: String,
    pub cloud_local_path: String,
    pub cloud_ssh_host: String,
    pub cloud_ssh_port: u16,
    pub cloud_ssh_user: String,
    pub cloud_ssh_key_path: String,
    pub cloud_remote_path: String,
    #[serde(default)]
    pub cloud_rclone_remote: String,
    #[serde(default = "default_rclone_bin")]
    pub cloud_rclone_bin: String,
    pub publish_profiles: Vec<PublishProfile>,
    #[serde(default)]
    pub extra_device_paths: Vec<String>,
    pub editor: EditorConfig,
    pub roots: Vec<LibraryRoot>,
    #[serde(default = "default_ingest_folder_template")]
    pub ingest_folder_template: String,
    #[serde(default)]
    pub ingest_raw_subfolder: String,
    #[serde(default)]
    pub ingest_filename_template: String,
    #[serde(default)]
    pub ingest_metadata_presets: Vec<IngestMetadataPreset>,
    #[serde(default)]
    pub folder_rules: FolderRulesConfig,
    #[serde(default)]
    pub sandbox_active: bool,
    #[serde(default = "default_true")]
    pub auto_warm_previews: bool,
    #[serde(default)]
    pub auto_warm_edited_previews: AutoWarmEditsMode,
    #[serde(default = "default_preview_cache_max_mb")]
    pub preview_cache_max_mb: u32,
}

fn default_cloud_label() -> String {
    "Cloud Storage".to_string()
}

fn default_rclone_bin() -> String {
    "rclone".to_string()
}

fn default_ssh_port() -> u16 {
    22
}

fn default_immich_album_template() -> String {
    "{title}".to_string()
}

fn default_publish_selection_mode() -> PublishSelectionMode {
    PublishSelectionMode::AllNonRejected
}

fn default_publish_min_rating() -> i32 {
    3
}

fn default_max_edge() -> u32 {
    2560
}

fn default_jpeg_quality() -> u8 {
    85
}

fn default_ingest_folder_template() -> String {
    "{year}/{dateCompact} {title}".to_string()
}

fn default_archive_schema_version() -> u32 {
    1
}

fn default_global_schema_version() -> u32 {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableCloudConfig {
    #[serde(default = "default_cloud_mode")]
    pub mode: CloudMode,
    #[serde(default = "default_cloud_label")]
    pub label: String,
    #[serde(default)]
    pub ssh_host: String,
    #[serde(default = "default_ssh_port")]
    pub ssh_port: u16,
    #[serde(default)]
    pub ssh_user: String,
    #[serde(default)]
    pub remote_path: String,
    #[serde(default)]
    pub rclone_remote: String,
}

fn default_cloud_mode() -> CloudMode {
    CloudMode::Ssh
}

impl Default for PortableCloudConfig {
    fn default() -> Self {
        Self {
            mode: CloudMode::Ssh,
            label: default_cloud_label(),
            ssh_host: String::new(),
            ssh_port: default_ssh_port(),
            ssh_user: String::new(),
            remote_path: String::new(),
            rclone_remote: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortablePublishProfile {
    pub id: String,
    pub name: String,
    pub kind: PublishTargetKind,
    #[serde(default)]
    pub ssh_host: String,
    #[serde(default = "default_ssh_port")]
    pub ssh_port: u16,
    #[serde(default)]
    pub ssh_user: String,
    #[serde(default)]
    pub remote_path: String,
    #[serde(default)]
    pub immich_url: String,
    #[serde(default = "default_immich_album_template")]
    pub immich_album_name_template: String,
    #[serde(default = "default_max_edge")]
    pub max_edge_px: u32,
    #[serde(default = "default_jpeg_quality")]
    pub jpeg_quality: u8,
    #[serde(default = "default_publish_selection_mode")]
    pub default_selection_mode: PublishSelectionMode,
    #[serde(default = "default_publish_min_rating")]
    pub default_min_rating: i32,
    #[serde(default)]
    pub included_root_ids: Vec<String>,
    #[serde(default)]
    pub source_mode: PublishSourceMode,
    #[serde(default)]
    pub preferred_export_subfolder: String,
    #[serde(default)]
    pub metadata_policy: MetadataPolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveConfigFile {
    #[serde(default = "default_archive_schema_version")]
    pub schema_version: u32,
    pub archive_id: String,
    pub name: String,
    pub roots: Vec<LibraryRoot>,
    #[serde(default = "default_ingest_folder_template")]
    pub ingest_folder_template: String,
    #[serde(default)]
    pub ingest_raw_subfolder: String,
    #[serde(default)]
    pub ingest_filename_template: String,
    #[serde(default)]
    pub ingest_metadata_presets: Vec<IngestMetadataPreset>,
    #[serde(default)]
    pub folder_rules: FolderRulesConfig,
    #[serde(default)]
    pub cloud: PortableCloudConfig,
    #[serde(default)]
    pub publish_profiles: Vec<PortablePublishProfile>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishProfileLocalOverride {
    #[serde(default)]
    pub local_path: String,
    #[serde(default)]
    pub ssh_key_path: String,
    #[serde(default)]
    pub immich_api_key: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveLocalOverrides {
    #[serde(default)]
    pub cloud_local_path: String,
    #[serde(default)]
    pub cloud_ssh_key_path: String,
    #[serde(default)]
    pub cloud_rclone_bin: String,
    #[serde(default)]
    pub publish_profiles: HashMap<String, PublishProfileLocalOverride>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentArchiveEntry {
    pub archive_id: String,
    pub path: String,
    pub name: String,
    pub last_opened_at: String,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalMachineConfig {
    #[serde(default = "default_global_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub auto_open_last_archive: bool,
    #[serde(default)]
    pub active_archive_path: Option<String>,
    #[serde(default)]
    pub recent_archives: Vec<RecentArchiveEntry>,
    pub editor: EditorConfig,
    #[serde(default)]
    pub extra_device_paths: Vec<String>,
    #[serde(default)]
    pub sandbox_active: bool,
    #[serde(default = "default_true")]
    pub auto_warm_previews: bool,
    #[serde(default)]
    pub auto_warm_edited_previews: AutoWarmEditsMode,
    #[serde(default = "default_preview_cache_max_mb")]
    pub preview_cache_max_mb: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentArchiveSummary {
    pub archive_id: String,
    pub path: String,
    pub name: String,
    pub last_opened_at: String,
    pub pinned: bool,
    pub exists: bool,
    pub has_archive_config: bool,
    pub is_active: bool,
    pub is_sandbox: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivesOverview {
    pub active_archive: Option<RecentArchiveSummary>,
    pub recent_archives: Vec<RecentArchiveSummary>,
    pub auto_open_last_archive: bool,
    pub should_prompt_on_startup: bool,
    pub sandbox: SandboxStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveInspectResult {
    pub path: String,
    pub exists: bool,
    pub is_dir: bool,
    pub writable: bool,
    pub has_archive_config: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub existing_archive_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub existing_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub existing_roots: Option<Vec<LibraryRoot>>,
    pub suggested_name: String,
    pub suggested_single_root: bool,
    pub suggested_roots: Vec<LibraryRoot>,
    pub detected_subfolders: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenArchiveRequest {
    pub path: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub roots: Option<Vec<LibraryRoot>>,
    #[serde(default)]
    pub create_if_missing: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FsShortcut {
    pub label: String,
    pub path: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FsBrowseEntry {
    pub name: String,
    pub path: String,
    pub has_archive_config: bool,
    pub writable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FsBrowseResponse {
    pub current_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_path: Option<String>,
    pub entries: Vec<FsBrowseEntry>,
    pub shortcuts: Vec<FsShortcut>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfigPatch {
    pub archive_name: Option<String>,
    pub auto_open_last_archive: Option<bool>,
    pub local_root: Option<String>,
    pub cloud_mode: Option<CloudMode>,
    pub cloud_label: Option<String>,
    pub cloud_local_path: Option<String>,
    pub cloud_ssh_host: Option<String>,
    pub cloud_ssh_port: Option<u16>,
    pub cloud_ssh_user: Option<String>,
    pub cloud_ssh_key_path: Option<String>,
    pub cloud_remote_path: Option<String>,
    pub cloud_rclone_remote: Option<String>,
    pub cloud_rclone_bin: Option<String>,
    pub publish_profiles: Option<Vec<PublishProfile>>,
    pub extra_device_paths: Option<Vec<String>>,
    pub editor: Option<EditorConfig>,
    pub roots: Option<Vec<LibraryRoot>>,
    pub ingest_folder_template: Option<String>,
    pub ingest_raw_subfolder: Option<String>,
    pub ingest_filename_template: Option<String>,
    pub ingest_metadata_presets: Option<Vec<IngestMetadataPreset>>,
    pub folder_rules: Option<FolderRulesConfig>,
    pub sandbox_active: Option<bool>,
    pub auto_warm_previews: Option<bool>,
    pub auto_warm_edited_previews: Option<AutoWarmEditsMode>,
    pub preview_cache_max_mb: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Raw,
    Jpeg,
    Image,
    Video,
    EditSidecar,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copyright: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_terms: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_created: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focal_length_35mm: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure_bias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metering_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub white_balance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure_program: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_space: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PhotoLocation {
    Local,
    Cloud,
    Both,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportFileEntry {
    pub file: FileEntryMeta,
    pub subfolder: String,
    pub variant_label: String,
    pub location: PhotoLocation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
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
    pub video_file: Option<FileEntryMeta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit_sidecar_file: Option<FileEntryMeta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit_sidecar_editor: Option<EditorKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xmp_file: Option<FileEntryMeta>,
    #[serde(default)]
    pub exports: Vec<ExportFileEntry>,
    #[serde(default)]
    pub is_standalone_export: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_subfolder: Option<String>,
    pub has_edits: bool,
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
    #[serde(default)]
    pub proxy_cached: bool,
    #[serde(default)]
    pub date_overridden: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumSummary {
    pub id: String,
    pub root_id: String,
    pub root_label: String,
    pub root_publish_by_default: bool,
    #[serde(default)]
    pub parent_segments: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    pub folder_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_prefix: Option<String>,
    pub title: String,
    pub sync_status: AlbumSyncStatus,
    pub has_local: bool,
    pub has_cloud: bool,
    pub local_photo_count: usize,
    pub local_file_count: usize,
    pub local_bytes: u64,
    pub cloud_file_count: usize,
    pub cloud_bytes: u64,
    pub raw_count: usize,
    pub jpeg_count: usize,
    #[serde(default)]
    pub video_count: usize,
    pub edited_count: usize,
    #[serde(default)]
    pub export_count: usize,
    #[serde(default)]
    pub export_subfolders: Vec<String>,
    pub latest_mtime_ms: f64,
    pub cover_thumbnails: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_photo_id: Option<String>,
    pub has_pending_changes: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_breakdown: Option<AlbumSyncBreakdown>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumDetail {
    #[serde(flatten)]
    pub summary: AlbumSummary,
    pub photos: Vec<PhotoUnit>,
    pub editor_cli: EditorCliInfo,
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
    pub cloud_reachable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudConnectionStatus {
    pub mode: CloudMode,
    pub reachable: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rsync_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rclone_version: Option<String>,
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
    Resolve,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_model: Option<String>,
    #[serde(default)]
    pub has_raw: bool,
    #[serde(default)]
    pub has_jpeg: bool,
    #[serde(default)]
    pub has_video: bool,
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
    pub root_id: String,
    pub relative_album_path: String,
    #[serde(default = "default_true")]
    pub skip_already_imported: bool,
    #[serde(default)]
    pub raw_subfolder: Option<String>,
    #[serde(default)]
    pub verify_checksums: bool,
    #[serde(default)]
    pub filename_template: Option<String>,
    #[serde(default)]
    pub job_code: Option<String>,
    #[serde(default)]
    pub backup_dir: Option<String>,
    #[serde(default)]
    pub auto_push_to_cloud: bool,
    #[serde(default)]
    pub metadata_preset_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub caption: Option<String>,
    #[serde(default)]
    pub creator: Option<String>,
    #[serde(default)]
    pub copyright: Option<String>,
    #[serde(default)]
    pub usage_terms: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub write_checksum_manifest: bool,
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
    #[serde(default)]
    pub verified_files: usize,
    #[serde(default)]
    pub backup_copied_files: usize,
    #[serde(default)]
    pub backup_verified_files: usize,
    #[serde(default)]
    pub backup_warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_path: Option<String>,
    #[serde(default)]
    pub auto_push_triggered: bool,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameAlbumRequest {
    pub new_folder_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameAlbumResult {
    pub old_album_id: String,
    pub new_album_id: String,
    pub local_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovePhotosRequest {
    pub photo_ids: Vec<String>,
    pub target_album_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovePhotosResult {
    pub source_album_id: String,
    pub target_album_id: String,
    pub moved_photos: usize,
    pub moved_files: usize,
    pub skipped_count: usize,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetAlbumCoverRequest {
    #[serde(default)]
    pub photo_id: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_asset_id: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_album_id: Option<String>,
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
    pub root_id: String,
    pub root_label: String,
    pub root_publish_by_default: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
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
#[serde(rename_all = "snake_case")]
pub enum PublishRenderer {
    EditorCli,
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
    pub profile_id: String,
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
pub struct PublishOverview {
    pub active_profile_id: String,
    pub active_profile_name: String,
    pub active_profile_kind: PublishTargetKind,
    pub profiles: Vec<PublishProfileSummary>,
    pub target_path: String,
    pub target_configured: bool,
    pub editor_cli: EditorCliInfo,
    pub albums: Vec<AlbumPublishSummary>,
    pub recent_jobs: Vec<PublishJobResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncBaselineFile {
    pub size: u64,
    pub local_mtime_ms: f64,
    pub cloud_mtime_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumSyncBaseline {
    pub album_id: String,
    pub cloud_key: String,
    pub updated_at: String,
    pub files: HashMap<String, SyncBaselineFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileSyncState {
    Identical,
    LocalNew,
    CloudNew,
    LocalModified,
    CloudModified,
    LocalDeleted,
    CloudDeleted,
    ConflictBothModified,
    ConflictModifyDelete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncResolutionAction {
    Noop,
    PushToCloud,
    PullToLocal,
    KeepBoth,
    MergeXmp,
    DeleteLocal,
    DeleteCloud,
    Skip,
    Unresolved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NewerSide {
    Local,
    Cloud,
    Same,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncCompareFileItem {
    pub relative_path: String,
    pub photo_id: String,
    pub file_kind: FileKind,
    pub state: FileSyncState,
    pub default_action: SyncResolutionAction,
    pub requires_decision: bool,
    pub no_baseline: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newer_side: Option<NewerSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local: Option<FileEntryMeta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud: Option<FileEntryMeta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline: Option<SyncBaselineFile>,
    pub checksum_verified: bool,
    pub can_merge_xmp: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncComparePhotoGroup {
    pub photo_id: String,
    pub display_name: String,
    pub has_conflict: bool,
    pub requires_decision: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    pub files: Vec<SyncCompareFileItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumSyncComparison {
    pub album_id: String,
    pub sync_status: AlbumSyncStatus,
    pub breakdown: AlbumSyncBreakdown,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline_updated_at: Option<String>,
    pub checksums_verified: bool,
    pub cloud_reachable: bool,
    pub groups: Vec<SyncComparePhotoGroup>,
    pub files: Vec<SyncCompareFileItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XmpFieldDiff {
    pub field: String,
    pub label: String,
    pub local_value: String,
    pub cloud_value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XmpConflictDiff {
    pub relative_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local: Option<XmpMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud: Option<XmpMetadata>,
    pub fields: Vec<XmpFieldDiff>,
    pub added_keywords_local: Vec<String>,
    pub added_keywords_cloud: Vec<String>,
    pub merged_preview: XmpMetadata,
    pub bytes_identical: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarFieldDiff {
    pub path: String,
    pub label: String,
    pub local_value: serde_json::Value,
    pub cloud_value: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarConflictDiff {
    pub relative_path: String,
    pub format: String,
    pub editor_label: String,
    pub diffs: Vec<SidecarFieldDiff>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud_updated_at: Option<String>,
    pub bytes_identical: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualCompareInfo {
    pub preview_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_preview_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud_preview_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedFileDetail {
    pub relative_path: String,
    pub file_kind: FileKind,
    pub state: FileSyncState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud_size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_mtime_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud_mtime_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_identical: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xmp_diff: Option<XmpConflictDiff>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidecar_diff: Option<SidecarConflictDiff>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConflictInspection {
    pub album_id: String,
    pub photo_id: String,
    pub files: Vec<InspectedFileDetail>,
    pub visual: VisualCompareInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncFileDecision {
    pub relative_path: String,
    pub action: SyncResolutionAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_xmp: Option<XmpMetadata>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncResolveRequest {
    pub album_id: String,
    pub decisions: Vec<SyncFileDecision>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflinePhotoMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xmp: Option<XmpMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exif: Option<ExifSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchMetadataPatch {
    pub photo_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pick_flag: Option<PickFlag>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub add_keywords: Vec<String>,
    #[serde(default)]
    pub remove_keywords: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copyright: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_terms: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_created: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_shift_seconds: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchMetadataResult {
    pub album_id: String,
    pub updated_count: usize,
    pub skipped_count: usize,
    pub updated_xmp: HashMap<String, XmpMetadata>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletePhotosRequest {
    pub photo_ids: Vec<String>,
    #[serde(default)]
    pub permanent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletePhotosResult {
    pub album_id: String,
    pub deleted_photos: usize,
    pub deleted_files: usize,
    pub freed_bytes: u64,
    pub skipped_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trash_dir: Option<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageRootBreakdown {
    pub root_id: String,
    pub root_label: String,
    pub album_count: usize,
    pub local_bytes: u64,
    pub cloud_bytes: u64,
    pub reclaimable_bytes: u64,
    pub offloaded_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReclaimableAlbumEntry {
    pub album_id: String,
    pub title: String,
    pub root_id: String,
    pub root_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_prefix: Option<String>,
    pub local_bytes: u64,
    pub photo_count: usize,
    pub raw_count: usize,
    pub video_count: usize,
    pub latest_mtime_ms: f64,
    pub age_days: u64,
    pub sync_status: AlbumSyncStatus,
    pub safe_to_offload: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_thumbnail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageOverview {
    pub total_local_bytes: u64,
    pub total_cloud_bytes: u64,
    pub reclaimable_bytes: u64,
    pub local_only_bytes: u64,
    pub offloaded_bytes: u64,
    pub cache_bytes: u64,
    #[serde(default)]
    pub thumbs_cache_bytes: u64,
    pub local_album_count: usize,
    pub synced_local_album_count: usize,
    pub offloaded_album_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_volume_free_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_volume_total_bytes: Option<u64>,
    pub by_root: Vec<StorageRootBreakdown>,
    pub reclaimable_albums: Vec<ReclaimableAlbumEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchOffloadResult {
    pub results: Vec<SyncJobResult>,
    pub total_reclaimed_bytes: u64,
    pub succeeded_count: usize,
    pub failed_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedPhotoDoc {
    pub album_id: String,
    pub album_title: String,
    pub root_id: String,
    pub root_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    pub photo_id: String,
    pub display_name: String,
    pub location: PhotoLocation,
    pub has_raw: bool,
    pub has_jpeg: bool,
    pub has_video: bool,
    pub has_edits: bool,
    pub total_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<i32>,
    pub pick_flag: PickFlag,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lens_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub proxy_cached: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchQuery {
    pub q: Option<String>,
    pub root_id: Option<String>,
    pub year: Option<String>,
    pub min_rating: Option<i32>,
    pub pick_flag: Option<PickFlag>,
    pub has_edits: Option<bool>,
    pub has_video: Option<bool>,
    pub has_raw: Option<bool>,
    pub camera: Option<String>,
    pub lens: Option<String>,
    pub label: Option<String>,
    pub keyword: Option<String>,
    pub location: Option<PhotoLocation>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchIndexStats {
    pub indexed_photos: usize,
    pub indexed_albums: usize,
    pub last_indexed_at: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub items: Vec<IndexedPhotoDoc>,
    pub total_matched: usize,
    pub indexed_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_indexed_at: Option<String>,
    pub available_cameras: Vec<String>,
    #[serde(default)]
    pub available_lenses: Vec<String>,
    pub available_keywords: Vec<String>,
    pub available_years: Vec<String>,
}

fn default_export_quality() -> u8 {
    90
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportPhotoItem {
    pub album_id: String,
    pub photo_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickExportRequest {
    pub items: Vec<ExportPhotoItem>,
    #[serde(default)]
    pub destination_dir: String,
    #[serde(default)]
    pub album_export_subfolder: Option<String>,
    #[serde(default)]
    pub max_edge_px: u32,
    #[serde(default = "default_export_quality")]
    pub jpeg_quality: u8,
    #[serde(default)]
    pub metadata_policy: MetadataPolicy,
    #[serde(default = "default_true")]
    pub use_editor_cli: bool,
    #[serde(default)]
    pub prefer_existing_export: bool,
    #[serde(default)]
    pub filename_prefix: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickExportResult {
    pub destination_dir: String,
    pub exported_count: usize,
    pub skipped_count: usize,
    pub total_bytes: u64,
    pub output_files: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionItemRef {
    pub album_id: String,
    pub photo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoCollection {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub items: Vec<CollectionItemRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub created_at: String,
    pub updated_at: String,
    pub item_count: usize,
    #[serde(default)]
    pub cover_thumbnails: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionDetail {
    #[serde(flatten)]
    pub summary: CollectionSummary,
    pub photos: Vec<PhotoUnit>,
    #[serde(default)]
    pub missing_items: Vec<CollectionItemRef>,
    pub editor_cli: EditorCliInfo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AfPointKind {
    AfPoint,
    Face,
    Eye,
    Subject,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfRegion {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub kind: AfPointKind,
    #[serde(default)]
    pub selected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfPointsResponse {
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default)]
    pub regions: Vec<AfRegion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestManifestEntry {
    pub name: String,
    pub original_name: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestManifest {
    pub album_id: String,
    pub updated_at: String,
    #[serde(default)]
    pub files: Vec<IngestManifestEntry>,
}
