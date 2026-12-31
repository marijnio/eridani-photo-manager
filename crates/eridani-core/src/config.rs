use crate::editors::default_editor_config;
use crate::models::{
    AppConfig, AppConfigPatch, ArchiveConfigFile, ArchiveInspectResult, ArchiveLocalOverrides,
    ArchivesOverview, CloudMode, FolderRulesConfig, FsBrowseEntry, FsBrowseResponse, FsShortcut,
    GlobalMachineConfig, LibraryRoot, MetadataPolicy, OpenArchiveRequest, PortableCloudConfig,
    PortablePublishProfile, PublishProfile, PublishProfileLocalOverride, PublishSelectionMode,
    PublishSourceMode, PublishTargetKind, RecentArchiveEntry, RecentArchiveSummary, SandboxStatus,
};
use anyhow::{bail, Result};
use chrono::Utc;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use uuid::Uuid;

pub const MAX_ALBUM_DEPTH: usize = 6;
pub const ARCHIVE_META_DIR: &str = ".eridani";
pub const ARCHIVE_CONFIG_FILE: &str = "archive.json";
pub const SANDBOX_ARCHIVE_ID: &str = "sandbox";

const MAX_RECENT_ARCHIVES: usize = 25;

static SESSION_ARCHIVE_CONFIRMED: AtomicBool = AtomicBool::new(false);

pub fn mark_session_archive_confirmed(confirmed: bool) {
    SESSION_ARCHIVE_CONFIRMED.store(confirmed, Ordering::SeqCst);
}

pub fn is_session_archive_confirmed() -> bool {
    SESSION_ARCHIVE_CONFIRMED.load(Ordering::SeqCst)
}

pub fn should_prompt_on_startup(global: &GlobalMachineConfig) -> bool {
    if is_session_archive_confirmed() {
        return false;
    }
    if global.auto_open_last_archive {
        if let Some(ref p) = global.active_archive_path {
            let expanded = expand_tilde(p);
            if !expanded.trim().is_empty() && Path::new(&expanded).is_dir() {
                return false;
            }
        }
    }
    true
}

pub fn default_publish_profiles() -> Vec<PublishProfile> {
    vec![PublishProfile {
        id: "default".to_string(),
        name: "Published Gallery".to_string(),
        kind: PublishTargetKind::FolderLocal,
        local_path: String::new(),
        ssh_host: String::new(),
        ssh_port: 22,
        ssh_user: String::new(),
        ssh_key_path: String::new(),
        remote_path: String::new(),
        immich_url: String::new(),
        immich_api_key: String::new(),
        immich_album_name_template: "{title}".to_string(),
        max_edge_px: 2560,
        jpeg_quality: 85,
        default_selection_mode: PublishSelectionMode::AllNonRejected,
        default_min_rating: 3,
        included_root_ids: Vec::new(),
        source_mode: PublishSourceMode::Auto,
        preferred_export_subfolder: String::new(),
        metadata_policy: MetadataPolicy::KeepAll,
    }]
}

pub fn resolve_publish_profile<'a>(
    cfg: &'a AppConfig,
    profile_id: Option<&str>,
) -> Option<&'a PublishProfile> {
    if let Some(id) = profile_id {
        if !id.trim().is_empty() {
            if let Some(found) = cfg.publish_profiles.iter().find(|p| p.id == id) {
                return Some(found);
            }
        }
    }
    cfg.publish_profiles.first()
}

pub fn get_eridani_home() -> PathBuf {
    if let Ok(custom) = std::env::var("ERIDANI_HOME") {
        if !custom.trim().is_empty() {
            return PathBuf::from(custom);
        }
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".eridani")
}

pub fn get_config_path() -> PathBuf {
    get_eridani_home().join("config.json")
}

pub fn get_sandbox_root() -> PathBuf {
    get_eridani_home().join("sandbox")
}

pub fn get_archive_config_path(archive_root: &Path) -> PathBuf {
    archive_root.join(ARCHIVE_META_DIR).join(ARCHIVE_CONFIG_FILE)
}

pub fn get_archives_dir() -> PathBuf {
    get_eridani_home().join("archives")
}

pub fn sanitize_archive_id(id: &str) -> String {
    let cleaned: String = id
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if cleaned.is_empty() {
        "default".to_string()
    } else {
        cleaned
    }
}

pub fn get_archive_state_dir(archive_id: &str) -> PathBuf {
    get_archives_dir().join(sanitize_archive_id(archive_id))
}

pub fn get_archive_overrides_path(archive_id: &str) -> PathBuf {
    get_archive_state_dir(archive_id).join("local-overrides.json")
}

fn get_archive_fallback_path(archive_id: &str) -> PathBuf {
    get_archive_state_dir(archive_id).join("archive-fallback.json")
}

pub fn is_sandbox_archive_path(path: &Path) -> bool {
    let sandbox_root = get_sandbox_root();
    let abs_sandbox =
        std::path::absolute(&sandbox_root).unwrap_or_else(|_| sandbox_root.clone());
    let abs_path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    abs_path == abs_sandbox || abs_path.starts_with(&abs_sandbox)
}

fn normalize_path_string(raw: &str) -> String {
    let expanded = expand_tilde(raw.trim());
    if expanded.is_empty() {
        return String::new();
    }
    let path = PathBuf::from(&expanded);
    let resolved = if path.exists() {
        let canon = std::fs::canonicalize(&path).unwrap_or(path);
        #[cfg(target_os = "windows")]
        {
            let s = canon.to_string_lossy();
            if let Some(stripped) = s.strip_prefix(r"\\?\") {
                PathBuf::from(stripped)
            } else {
                canon
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            canon
        }
    } else {
        std::path::absolute(&path).unwrap_or(path)
    };
    let s = resolved.to_string_lossy().into_owned();
    if s.len() > 1 {
        s.trim_end_matches(['/', '\\']).to_string()
    } else {
        s
    }
}

pub fn derive_fallback_archive_id(archive_root: &Path) -> String {
    if is_sandbox_archive_path(archive_root) {
        return SANDBOX_ARCHIVE_ID.to_string();
    }
    let norm = normalize_path_string(&archive_root.to_string_lossy());
    if norm.is_empty() {
        return "default".to_string();
    }
    let mut hasher = Sha256::new();
    hasher.update(norm.as_bytes());
    let digest = hasher.finalize();
    format!("dir-{}", hex::encode(&digest[..8]))
}

pub fn default_archive_root_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Pictures")
        .join("EridaniArchive")
}

pub fn active_archive_id() -> String {
    let global = load_global_config();
    if global.sandbox_active {
        return SANDBOX_ARCHIVE_ID.to_string();
    }
    let Some(raw_root) = global
        .active_archive_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return "default".to_string();
    };
    let root = PathBuf::from(expand_tilde(raw_root));
    if is_sandbox_archive_path(&root) {
        return SANDBOX_ARCHIVE_ID.to_string();
    }
    if let Some(cfg) = load_archive_config_file(&root) {
        if !cfg.archive_id.trim().is_empty() {
            return sanitize_archive_id(&cfg.archive_id);
        }
    }
    let norm = normalize_path_string(raw_root);
    if let Some(entry) = global
        .recent_archives
        .iter()
        .find(|e| normalize_path_string(&e.path) == norm)
    {
        if !entry.archive_id.trim().is_empty() {
            return sanitize_archive_id(&entry.archive_id);
        }
    }
    derive_fallback_archive_id(&root)
}

pub fn get_cache_dir() -> PathBuf {
    get_archive_state_dir(&active_archive_id()).join("cache")
}

pub fn get_thumbs_dir() -> PathBuf {
    get_cache_dir().join("thumbs")
}

pub fn get_publish_state_path() -> PathBuf {
    get_archive_state_dir(&active_archive_id()).join("publish-state.json")
}

pub fn get_publish_staging_dir() -> PathBuf {
    get_cache_dir().join("publish-staging")
}

pub fn get_sync_state_db_path() -> PathBuf {
    get_archive_state_dir(&active_archive_id()).join("sync-state.redb")
}

pub fn get_compare_staging_dir() -> PathBuf {
    get_cache_dir().join("compare-staging")
}

pub fn default_roots() -> Vec<LibraryRoot> {
    vec![
        LibraryRoot {
            id: "library".to_string(),
            path: "Library".to_string(),
            label: "Library".to_string(),
            icon: "camera".to_string(),
            publish_by_default: true,
        },
        LibraryRoot {
            id: "private".to_string(),
            path: "Private".to_string(),
            label: "Private".to_string(),
            icon: "briefcase".to_string(),
            publish_by_default: false,
        },
    ]
}

pub fn default_global_config() -> GlobalMachineConfig {
    GlobalMachineConfig {
        schema_version: 2,
        auto_open_last_archive: false,
        active_archive_path: None,
        recent_archives: Vec::new(),
        editor: default_editor_config(),
        extra_device_paths: Vec::new(),
        sandbox_active: false,
        auto_warm_previews: true,
        auto_warm_edited_previews: crate::models::AutoWarmEditsMode::OpenAlbumAndSave,
        preview_cache_max_mb: 2048,
    }
}

pub fn default_config() -> AppConfig {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let local_root = default_archive_root_path();
    AppConfig {
        archive_id: "default".to_string(),
        archive_name: "Eridani Archive".to_string(),
        archive_config_path: get_archive_config_path(&local_root)
            .to_string_lossy()
            .into_owned(),
        archive_config_writable: true,
        auto_open_last_archive: false,
        local_root: local_root.to_string_lossy().into_owned(),
        cloud_mode: CloudMode::Ssh,
        cloud_label: "Cloud Storage".to_string(),
        cloud_local_path: String::new(),
        cloud_ssh_host: String::new(),
        cloud_ssh_port: 22,
        cloud_ssh_user: String::new(),
        cloud_ssh_key_path: home
            .join(".ssh")
            .join("id_ed25519")
            .to_string_lossy()
            .into_owned(),
        cloud_remote_path: String::new(),
        cloud_rclone_remote: String::new(),
        cloud_rclone_bin: "rclone".to_string(),
        publish_profiles: default_publish_profiles(),
        extra_device_paths: Vec::new(),
        editor: default_editor_config(),
        roots: default_roots(),
        ingest_folder_template: "{year}/{dateCompact} {title}".to_string(),
        ingest_raw_subfolder: String::new(),
        ingest_filename_template: String::new(),
        ingest_metadata_presets: Vec::new(),
        folder_rules: FolderRulesConfig::default(),
        sandbox_active: false,
        auto_warm_previews: true,
        auto_warm_edited_previews: crate::models::AutoWarmEditsMode::OpenAlbumAndSave,
        preview_cache_max_mb: 2048,
    }
}

pub fn expand_tilde(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    if input == "~" {
        return dirs::home_dir()
            .map(|h| h.to_string_lossy().into_owned())
            .unwrap_or_else(|| "~".to_string());
    }
    if let Some(rest) = input.strip_prefix("~/").or_else(|| input.strip_prefix("~\\")) {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest).to_string_lossy().into_owned();
        }
    }
    input.to_string()
}

fn expand_config_paths(mut cfg: AppConfig) -> AppConfig {
    cfg.local_root = expand_tilde(&cfg.local_root);
    cfg.cloud_local_path = expand_tilde(&cfg.cloud_local_path);
    cfg.cloud_ssh_key_path = expand_tilde(&cfg.cloud_ssh_key_path);
    cfg.cloud_rclone_bin = expand_tilde(&cfg.cloud_rclone_bin);
    cfg.publish_profiles = cfg
        .publish_profiles
        .into_iter()
        .map(|mut p| {
            p.local_path = expand_tilde(&p.local_path);
            p.ssh_key_path = expand_tilde(&p.ssh_key_path);
            p
        })
        .collect();
    cfg.editor.app_path = expand_tilde(&cfg.editor.app_path);
    cfg.editor.cli_path = cfg.editor.cli_path.map(|p| expand_tilde(&p));
    cfg.extra_device_paths = cfg
        .extra_device_paths
        .into_iter()
        .map(|p| expand_tilde(&p))
        .collect();
    cfg
}

fn write_json_atomic(path: &Path, content: &str, private: bool) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.json");
    let tmp_name = format!(
        ".{}.tmp.{}.{}",
        file_name,
        std::process::id(),
        Uuid::new_v4().simple()
    );
    let tmp_path = parent.join(tmp_name);
    if let Err(err) = std::fs::write(&tmp_path, content) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = private;
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(())
}

pub fn is_dir_writable(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let meta_dir = dir.join(ARCHIVE_META_DIR);
    let probe_dir = if meta_dir.is_dir() {
        meta_dir.as_path()
    } else {
        dir
    };
    let probe_path = probe_dir.join(format!(
        ".eridani-write-test.{}.{}",
        std::process::id(),
        Uuid::new_v4().simple()
    ));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe_path)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe_path);
            true
        }
        Err(_) => false,
    }
}

fn folder_display_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| "Eridani Archive".to_string())
}

pub fn is_valid_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && !seg.starts_with('.')
        && seg != "@eaDir"
        && !seg.contains('\0')
        && !seg.contains('/')
        && !seg.contains('\\')
}

pub fn is_four_digit_year(seg: &str) -> bool {
    if seg.len() != 4 || !seg.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    matches!(seg.parse::<u16>(), Ok(1900..=2199))
}

fn is_valid_root_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn validate_roots(roots: &[LibraryRoot]) -> Result<()> {
    if roots.is_empty() {
        bail!("roots must contain at least one library root");
    }
    let mut seen_ids = HashSet::new();
    for root in roots {
        if !is_valid_root_id(&root.id) {
            bail!(
                "Invalid library root id \"{}\": use letters, digits, '-' or '_'",
                root.id
            );
        }
        if !seen_ids.insert(root.id.as_str()) {
            bail!("Duplicate library root id \"{}\"", root.id);
        }
        if root.label.trim().is_empty() {
            bail!("Library root \"{}\" label cannot be empty", root.id);
        }
    }

    if roots.len() == 1 && roots[0].path.trim().is_empty() {
        return Ok(());
    }

    let mut seen_paths = HashSet::new();
    for root in roots {
        let p = root.path.trim();
        if p.is_empty() {
            bail!("In multi-root mode, every library root must specify a non-empty folder path");
        }
        if !is_valid_segment(p) {
            bail!(
                "Invalid library root path \"{}\": must be a single safe folder name",
                p
            );
        }
        if !seen_paths.insert(p) {
            bail!("Duplicate library root path \"{}\"", p);
        }
    }
    Ok(())
}

pub fn validate_publish_profiles(profiles: &[PublishProfile]) -> Result<()> {
    if profiles.is_empty() {
        bail!("publishProfiles must contain at least one publish profile");
    }
    let mut seen_ids = HashSet::new();
    for p in profiles {
        if !is_valid_root_id(&p.id) {
            bail!(
                "Invalid publish profile id \"{}\": use letters, digits, '-' or '_'",
                p.id
            );
        }
        if !seen_ids.insert(p.id.as_str()) {
            bail!("Duplicate publish profile id \"{}\"", p.id);
        }
        if p.name.trim().is_empty() {
            bail!("Publish profile \"{}\" name cannot be empty", p.id);
        }
        if p.ssh_port == 0 {
            bail!("Publish profile \"{}\" sshPort must be between 1 and 65535", p.id);
        }
        if p.max_edge_px > 12000 {
            bail!("Publish profile \"{}\" maxEdgePx must be between 0 and 12000", p.id);
        }
        if !(60..=100).contains(&p.jpeg_quality) {
            bail!("Publish profile \"{}\" jpegQuality must be between 60 and 100", p.id);
        }
    }
    Ok(())
}

fn is_valid_ignored_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && !seg.contains('\0')
        && !seg.contains('/')
        && !seg.contains('\\')
}

fn dedupe_segments_ci(list: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in list {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_ascii_lowercase()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

pub fn normalize_folder_rules(rules: &mut FolderRulesConfig) {
    rules.source_subfolders = dedupe_segments_ci(&rules.source_subfolders);
    rules.export_subfolders = dedupe_segments_ci(&rules.export_subfolders);
    rules.ignored_subfolders = dedupe_segments_ci(&rules.ignored_subfolders);
}

pub fn validate_folder_rules(rules: &FolderRulesConfig) -> Result<()> {
    let mut source_set = HashSet::new();
    for seg in &rules.source_subfolders {
        if !is_valid_segment(seg) {
            bail!(
                "Invalid source subfolder name \"{}\": must be a single safe folder name",
                seg
            );
        }
        source_set.insert(seg.to_ascii_lowercase());
    }
    for seg in &rules.export_subfolders {
        if !is_valid_segment(seg) {
            bail!(
                "Invalid export subfolder name \"{}\": must be a single safe folder name",
                seg
            );
        }
        if source_set.contains(&seg.to_ascii_lowercase()) {
            bail!(
                "Subfolder \"{}\" cannot appear in both source and export subfolder lists",
                seg
            );
        }
    }
    for seg in &rules.ignored_subfolders {
        if !is_valid_ignored_segment(seg) {
            bail!(
                "Invalid ignored subfolder name \"{}\": must be a single folder name without path separators",
                seg
            );
        }
    }
    Ok(())
}

pub fn validate_config(cfg: &AppConfig) -> Result<()> {
    if cfg.local_root.trim().is_empty() {
        bail!("localRoot cannot be empty");
    }
    if cfg.cloud_ssh_port == 0 {
        bail!("cloudSshPort must be between 1 and 65535");
    }
    if cfg.editor.name.trim().is_empty() {
        bail!("editor.name cannot be empty");
    }
    let raw_sub = cfg.ingest_raw_subfolder.trim();
    if !raw_sub.is_empty() && !is_valid_segment(raw_sub) {
        bail!(
            "Invalid ingestRawSubfolder \"{}\": must be empty or a single safe folder name",
            raw_sub
        );
    }
    validate_folder_rules(&cfg.folder_rules)?;
    validate_publish_profiles(&cfg.publish_profiles)?;
    validate_roots(&cfg.roots)?;
    Ok(())
}

pub fn parse_config_str(raw: &str) -> AppConfig {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(raw) else {
        return default_config();
    };
    let mut base = match serde_json::to_value(default_config()) {
        Ok(v) => v,
        Err(_) => return default_config(),
    };
    if let (Some(base_obj), Some(parsed_obj)) = (base.as_object_mut(), parsed.as_object()) {
        for (k, v) in parsed_obj {
            base_obj.insert(k.clone(), v.clone());
        }
    }
    match serde_json::from_value::<AppConfig>(base) {
        Ok(cfg) if validate_config(&cfg).is_ok() => expand_config_paths(cfg),
        _ => default_config(),
    }
}

fn default_portable_publish_profiles() -> Vec<PortablePublishProfile> {
    default_publish_profiles()
        .into_iter()
        .map(|p| PortablePublishProfile {
            id: p.id,
            name: p.name,
            kind: p.kind,
            ssh_host: p.ssh_host,
            ssh_port: p.ssh_port,
            ssh_user: p.ssh_user,
            remote_path: p.remote_path,
            immich_url: p.immich_url,
            immich_album_name_template: p.immich_album_name_template,
            max_edge_px: p.max_edge_px,
            jpeg_quality: p.jpeg_quality,
            default_selection_mode: p.default_selection_mode,
            default_min_rating: p.default_min_rating,
            included_root_ids: p.included_root_ids,
            source_mode: p.source_mode,
            preferred_export_subfolder: p.preferred_export_subfolder,
            metadata_policy: p.metadata_policy,
        })
        .collect()
}

pub fn default_archive_config_file(archive_id: String, name: String) -> ArchiveConfigFile {
    ArchiveConfigFile {
        schema_version: 1,
        archive_id,
        name,
        roots: default_roots(),
        ingest_folder_template: "{year}/{dateCompact} {title}".to_string(),
        ingest_raw_subfolder: String::new(),
        ingest_filename_template: String::new(),
        ingest_metadata_presets: Vec::new(),
        folder_rules: FolderRulesConfig::default(),
        cloud: PortableCloudConfig::default(),
        publish_profiles: default_portable_publish_profiles(),
    }
}

pub fn split_app_config(cfg: &AppConfig) -> (ArchiveConfigFile, ArchiveLocalOverrides) {
    let mut profile_overrides = HashMap::new();
    let mut portable_profiles = Vec::with_capacity(cfg.publish_profiles.len());
    for p in &cfg.publish_profiles {
        portable_profiles.push(PortablePublishProfile {
            id: p.id.clone(),
            name: p.name.clone(),
            kind: p.kind,
            ssh_host: p.ssh_host.clone(),
            ssh_port: p.ssh_port,
            ssh_user: p.ssh_user.clone(),
            remote_path: p.remote_path.clone(),
            immich_url: p.immich_url.clone(),
            immich_album_name_template: p.immich_album_name_template.clone(),
            max_edge_px: p.max_edge_px,
            jpeg_quality: p.jpeg_quality,
            default_selection_mode: p.default_selection_mode,
            default_min_rating: p.default_min_rating,
            included_root_ids: p.included_root_ids.clone(),
            source_mode: p.source_mode,
            preferred_export_subfolder: p.preferred_export_subfolder.clone(),
            metadata_policy: p.metadata_policy,
        });
        let ov = PublishProfileLocalOverride {
            local_path: p.local_path.clone(),
            ssh_key_path: p.ssh_key_path.clone(),
            immich_api_key: p.immich_api_key.clone(),
        };
        if !ov.local_path.is_empty()
            || !ov.ssh_key_path.is_empty()
            || !ov.immich_api_key.is_empty()
        {
            profile_overrides.insert(p.id.clone(), ov);
        }
    }

    let archive_name = if cfg.archive_name.trim().is_empty() {
        folder_display_name(Path::new(&cfg.local_root))
    } else {
        cfg.archive_name.trim().to_string()
    };

    let archive_id = if cfg.archive_id.trim().is_empty() {
        derive_fallback_archive_id(Path::new(&cfg.local_root))
    } else {
        sanitize_archive_id(&cfg.archive_id)
    };

    let archive_cfg = ArchiveConfigFile {
        schema_version: 1,
        archive_id,
        name: archive_name,
        roots: cfg.roots.clone(),
        ingest_folder_template: cfg.ingest_folder_template.clone(),
        ingest_raw_subfolder: cfg.ingest_raw_subfolder.clone(),
        ingest_filename_template: cfg.ingest_filename_template.clone(),
        ingest_metadata_presets: cfg.ingest_metadata_presets.clone(),
        folder_rules: cfg.folder_rules.clone(),
        cloud: PortableCloudConfig {
            mode: cfg.cloud_mode,
            label: cfg.cloud_label.clone(),
            ssh_host: cfg.cloud_ssh_host.clone(),
            ssh_port: cfg.cloud_ssh_port,
            ssh_user: cfg.cloud_ssh_user.clone(),
            remote_path: cfg.cloud_remote_path.clone(),
            rclone_remote: cfg.cloud_rclone_remote.clone(),
        },
        publish_profiles: portable_profiles,
    };

    let overrides = ArchiveLocalOverrides {
        cloud_local_path: cfg.cloud_local_path.clone(),
        cloud_ssh_key_path: cfg.cloud_ssh_key_path.clone(),
        cloud_rclone_bin: cfg.cloud_rclone_bin.clone(),
        publish_profiles: profile_overrides,
    };

    (archive_cfg, overrides)
}

fn merge_to_app_config(
    global: &GlobalMachineConfig,
    local_root: String,
    archive_cfg: ArchiveConfigFile,
    overrides: ArchiveLocalOverrides,
    writable: bool,
) -> AppConfig {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let default_ssh_key = home
        .join(".ssh")
        .join("id_ed25519")
        .to_string_lossy()
        .into_owned();
    let root_path = PathBuf::from(expand_tilde(&local_root));
    let archive_config_path = get_archive_config_path(&root_path)
        .to_string_lossy()
        .into_owned();

    let publish_profiles = if archive_cfg.publish_profiles.is_empty() {
        default_publish_profiles()
    } else {
        archive_cfg
            .publish_profiles
            .into_iter()
            .map(|p| {
                let ov = overrides.publish_profiles.get(&p.id);
                PublishProfile {
                    id: p.id,
                    name: p.name,
                    kind: p.kind,
                    local_path: ov.map(|o| o.local_path.clone()).unwrap_or_default(),
                    ssh_host: p.ssh_host,
                    ssh_port: p.ssh_port,
                    ssh_user: p.ssh_user,
                    ssh_key_path: ov.map(|o| o.ssh_key_path.clone()).unwrap_or_default(),
                    remote_path: p.remote_path,
                    immich_url: p.immich_url,
                    immich_api_key: ov.map(|o| o.immich_api_key.clone()).unwrap_or_default(),
                    immich_album_name_template: p.immich_album_name_template,
                    max_edge_px: p.max_edge_px,
                    jpeg_quality: p.jpeg_quality,
                    default_selection_mode: p.default_selection_mode,
                    default_min_rating: p.default_min_rating,
                    included_root_ids: p.included_root_ids,
                    source_mode: p.source_mode,
                    preferred_export_subfolder: p.preferred_export_subfolder,
                    metadata_policy: p.metadata_policy,
                }
            })
            .collect()
    };

    let cloud_ssh_key_path = if overrides.cloud_ssh_key_path.trim().is_empty() {
        default_ssh_key
    } else {
        overrides.cloud_ssh_key_path
    };
    let cloud_rclone_bin = if overrides.cloud_rclone_bin.trim().is_empty() {
        "rclone".to_string()
    } else {
        overrides.cloud_rclone_bin
    };

    let archive_name = if archive_cfg.name.trim().is_empty() {
        folder_display_name(&root_path)
    } else {
        archive_cfg.name
    };

    expand_config_paths(AppConfig {
        archive_id: sanitize_archive_id(&archive_cfg.archive_id),
        archive_name,
        archive_config_path,
        archive_config_writable: writable,
        auto_open_last_archive: global.auto_open_last_archive,
        local_root,
        cloud_mode: archive_cfg.cloud.mode,
        cloud_label: if archive_cfg.cloud.label.trim().is_empty() {
            "Cloud Storage".to_string()
        } else {
            archive_cfg.cloud.label
        },
        cloud_local_path: overrides.cloud_local_path,
        cloud_ssh_host: archive_cfg.cloud.ssh_host,
        cloud_ssh_port: archive_cfg.cloud.ssh_port,
        cloud_ssh_user: archive_cfg.cloud.ssh_user,
        cloud_ssh_key_path,
        cloud_remote_path: archive_cfg.cloud.remote_path,
        cloud_rclone_remote: archive_cfg.cloud.rclone_remote,
        cloud_rclone_bin,
        publish_profiles,
        extra_device_paths: global.extra_device_paths.clone(),
        editor: global.editor.clone(),
        roots: if archive_cfg.roots.is_empty() {
            default_roots()
        } else {
            archive_cfg.roots
        },
        ingest_folder_template: if archive_cfg.ingest_folder_template.trim().is_empty() {
            "{year}/{dateCompact} {title}".to_string()
        } else {
            archive_cfg.ingest_folder_template
        },
        ingest_raw_subfolder: archive_cfg.ingest_raw_subfolder,
        ingest_filename_template: archive_cfg.ingest_filename_template,
        ingest_metadata_presets: archive_cfg.ingest_metadata_presets,
        folder_rules: archive_cfg.folder_rules,
        sandbox_active: global.sandbox_active,
        auto_warm_previews: global.auto_warm_previews,
        auto_warm_edited_previews: global.auto_warm_edited_previews,
        preview_cache_max_mb: global.preview_cache_max_mb.clamp(128, 65_536),
    })
}

fn parse_archive_config_str(raw: &str, fallback_root: &Path) -> Option<ArchiveConfigFile> {
    let parsed = serde_json::from_str::<serde_json::Value>(raw).ok()?;
    let fallback = default_archive_config_file(
        derive_fallback_archive_id(fallback_root),
        folder_display_name(fallback_root),
    );
    let mut base = serde_json::to_value(fallback).ok()?;
    if let (Some(base_obj), Some(parsed_obj)) = (base.as_object_mut(), parsed.as_object()) {
        for (k, v) in parsed_obj {
            base_obj.insert(k.clone(), v.clone());
        }
    }
    let mut cfg = serde_json::from_value::<ArchiveConfigFile>(base).ok()?;
    cfg.archive_id = sanitize_archive_id(&cfg.archive_id);
    if cfg.name.trim().is_empty() {
        cfg.name = folder_display_name(fallback_root);
    }
    normalize_folder_rules(&mut cfg.folder_rules);
    if validate_roots(&cfg.roots).is_err() {
        return None;
    }
    if validate_folder_rules(&cfg.folder_rules).is_err() {
        return None;
    }
    if cfg.cloud.ssh_port == 0 {
        cfg.cloud.ssh_port = 22;
    }
    if cfg.publish_profiles.is_empty() {
        cfg.publish_profiles = default_portable_publish_profiles();
    }
    Some(cfg)
}

pub fn load_archive_config_file(archive_root: &Path) -> Option<ArchiveConfigFile> {
    let path = get_archive_config_path(archive_root);
    let raw = std::fs::read_to_string(path).ok()?;
    parse_archive_config_str(&raw, archive_root)
}

pub fn save_archive_config_file(archive_root: &Path, cfg: &ArchiveConfigFile) -> Result<()> {
    let path = get_archive_config_path(archive_root);
    let json = serde_json::to_string_pretty(cfg)? + "\n";
    write_json_atomic(&path, &json, false)
}

pub fn load_archive_overrides(archive_id: &str) -> ArchiveLocalOverrides {
    let path = get_archive_overrides_path(archive_id);
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<ArchiveLocalOverrides>(&raw).ok())
        .unwrap_or_default()
}

pub fn save_archive_overrides(archive_id: &str, overrides: &ArchiveLocalOverrides) -> Result<()> {
    let path = get_archive_overrides_path(archive_id);
    let json = serde_json::to_string_pretty(overrides)? + "\n";
    write_json_atomic(&path, &json, true)
}

fn save_archive_fallback(archive_id: &str, cfg: &ArchiveConfigFile) -> Result<()> {
    let path = get_archive_fallback_path(archive_id);
    let json = serde_json::to_string_pretty(cfg)? + "\n";
    write_json_atomic(&path, &json, false)
}

fn load_archive_fallback(archive_id: &str, root_hint: &Path) -> Option<ArchiveConfigFile> {
    let path = get_archive_fallback_path(archive_id);
    let raw = std::fs::read_to_string(path).ok()?;
    parse_archive_config_str(&raw, root_hint)
}

pub fn save_global_config(global: &GlobalMachineConfig) -> Result<()> {
    let mut normalized = global.clone();
    normalized.schema_version = 2;
    let json = serde_json::to_string_pretty(&normalized)? + "\n";
    write_json_atomic(&get_config_path(), &json, false)
}

fn upsert_recent_archive(
    list: &mut Vec<RecentArchiveEntry>,
    archive_id: &str,
    path: &str,
    name: &str,
) {
    let norm_path = normalize_path_string(path);
    let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut existing_pinned = false;
    list.retain(|entry| {
        let same_id = !entry.archive_id.is_empty() && entry.archive_id == archive_id;
        let same_path = normalize_path_string(&entry.path) == norm_path;
        if same_id || same_path {
            existing_pinned = existing_pinned || entry.pinned;
            false
        } else {
            true
        }
    });
    list.push(RecentArchiveEntry {
        archive_id: sanitize_archive_id(archive_id),
        path: norm_path,
        name: name.to_string(),
        last_opened_at: now,
        pinned: existing_pinned,
    });
    sort_recent_entries(list);
    list.truncate(MAX_RECENT_ARCHIVES);
}

fn sort_recent_entries(list: &mut [RecentArchiveEntry]) {
    list.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.last_opened_at.cmp(&a.last_opened_at))
    });
}

fn migrate_v1_config(legacy: AppConfig) -> GlobalMachineConfig {
    let local_root_raw = expand_tilde(&legacy.local_root);
    let local_root_path = PathBuf::from(&local_root_raw);
    let is_sandbox = legacy.sandbox_active || is_sandbox_archive_path(&local_root_path);

    let existing_archive = load_archive_config_file(&local_root_path);
    let archive_id = if is_sandbox {
        SANDBOX_ARCHIVE_ID.to_string()
    } else if let Some(ref existing) = existing_archive {
        sanitize_archive_id(&existing.archive_id)
    } else {
        Uuid::new_v4().to_string()
    };

    let mut legacy_with_id = legacy.clone();
    legacy_with_id.archive_id = archive_id.clone();
    legacy_with_id.archive_name = existing_archive
        .as_ref()
        .map(|a| a.name.clone())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| {
            if is_sandbox {
                "Safe Local Sandbox".to_string()
            } else {
                folder_display_name(&local_root_path)
            }
        });
    legacy_with_id.local_root = local_root_raw.clone();

    let (archive_cfg, overrides) = split_app_config(&legacy_with_id);
    let _ = save_archive_overrides(&archive_id, &overrides);

    if local_root_path.is_dir() && is_dir_writable(&local_root_path) {
        if existing_archive.is_none() {
            let _ = save_archive_config_file(&local_root_path, &archive_cfg);
        }
    } else {
        let _ = save_archive_fallback(&archive_id, &archive_cfg);
    }

    // Migrate legacy flat state files into per-archive directory if present.
    let home = get_eridani_home();
    let state_dir = get_archive_state_dir(&archive_id);
    let _ = std::fs::create_dir_all(&state_dir);

    let legacy_publish = home.join("publish-state.json");
    let target_publish = state_dir.join("publish-state.json");
    if legacy_publish.is_file() && !target_publish.exists() {
        let _ = std::fs::copy(&legacy_publish, &target_publish);
    }

    let legacy_sync = home.join("sync-state.redb");
    let target_sync = state_dir.join("sync-state.redb");
    if legacy_sync.is_file() && !target_sync.exists() {
        let _ = std::fs::copy(&legacy_sync, &target_sync);
    }

    let mut recent = Vec::new();
    if !is_sandbox && !local_root_raw.trim().is_empty() {
        upsert_recent_archive(&mut recent, &archive_id, &local_root_raw, &archive_cfg.name);
    }

    let global = GlobalMachineConfig {
        schema_version: 2,
        auto_open_last_archive: false,
        active_archive_path: if local_root_raw.trim().is_empty() {
            None
        } else {
            Some(local_root_raw)
        },
        recent_archives: recent,
        editor: legacy.editor,
        extra_device_paths: legacy.extra_device_paths,
        sandbox_active: is_sandbox,
        auto_warm_previews: legacy.auto_warm_previews,
        auto_warm_edited_previews: legacy.auto_warm_edited_previews,
        preview_cache_max_mb: legacy.preview_cache_max_mb.clamp(128, 65_536),
    };
    let _ = save_global_config(&global);
    global
}

pub fn load_global_config() -> GlobalMachineConfig {
    let path = get_config_path();
    let Ok(raw) = std::fs::read_to_string(path) else {
        return default_global_config();
    };
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return default_global_config();
    };
    let schema_ver = parsed
        .get("schemaVersion")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    if schema_ver >= 2 {
        let mut base = match serde_json::to_value(default_global_config()) {
            Ok(v) => v,
            Err(_) => return default_global_config(),
        };
        if let (Some(base_obj), Some(parsed_obj)) = (base.as_object_mut(), parsed.as_object()) {
            for (k, v) in parsed_obj {
                base_obj.insert(k.clone(), v.clone());
            }
        }
        return serde_json::from_value::<GlobalMachineConfig>(base)
            .unwrap_or_else(|_| default_global_config());
    }

    let legacy = parse_config_str(&raw);
    migrate_v1_config(legacy)
}

pub fn load_config() -> AppConfig {
    let global = load_global_config();
    let local_root = global
        .active_archive_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(expand_tilde)
        .unwrap_or_else(|| default_archive_root_path().to_string_lossy().into_owned());
    let root_path = PathBuf::from(&local_root);

    let archive_cfg = if let Some(file_cfg) = load_archive_config_file(&root_path) {
        file_cfg
    } else {
        let fallback_id = if global.sandbox_active || is_sandbox_archive_path(&root_path) {
            SANDBOX_ARCHIVE_ID.to_string()
        } else {
            let norm = normalize_path_string(&local_root);
            global
                .recent_archives
                .iter()
                .find(|e| normalize_path_string(&e.path) == norm)
                .map(|e| sanitize_archive_id(&e.archive_id))
                .unwrap_or_else(|| derive_fallback_archive_id(&root_path))
        };
        load_archive_fallback(&fallback_id, &root_path).unwrap_or_else(|| {
            let name = if fallback_id == SANDBOX_ARCHIVE_ID {
                "Safe Local Sandbox".to_string()
            } else {
                folder_display_name(&root_path)
            };
            default_archive_config_file(fallback_id, name)
        })
    };

    let overrides = load_archive_overrides(&archive_cfg.archive_id);
    merge_to_app_config(&global, local_root, archive_cfg, overrides, true)
}

pub fn load_config_with_writability() -> AppConfig {
    let mut cfg = load_config();
    let root_path = PathBuf::from(&cfg.local_root);
    cfg.archive_config_writable = if root_path.exists() {
        is_dir_writable(&root_path)
    } else {
        true
    };
    cfg
}

pub fn save_config(patch: AppConfigPatch) -> Result<AppConfig> {
    let mut global = load_global_config();
    let mut current = load_config();
    let prev_local_root = normalize_path_string(&current.local_root);

    let touched_portable = patch.archive_name.is_some()
        || patch.cloud_mode.is_some()
        || patch.cloud_label.is_some()
        || patch.cloud_ssh_host.is_some()
        || patch.cloud_ssh_port.is_some()
        || patch.cloud_ssh_user.is_some()
        || patch.cloud_remote_path.is_some()
        || patch.cloud_rclone_remote.is_some()
        || patch.roots.is_some()
        || patch.ingest_folder_template.is_some()
        || patch.ingest_raw_subfolder.is_some()
        || patch.ingest_filename_template.is_some()
        || patch.ingest_metadata_presets.is_some()
        || patch.folder_rules.is_some()
        || patch.publish_profiles.is_some();

    let prev_archive_cfg = split_app_config(&current).0;

    if let Some(v) = patch.local_root {
        let expanded = expand_tilde(&v);
        let next_norm = normalize_path_string(&expanded);
        current.local_root = expanded.clone();
        if next_norm != prev_local_root {
            let next_path = PathBuf::from(&expanded);
            if let Some(existing) = load_archive_config_file(&next_path) {
                current.archive_id = existing.archive_id;
                current.archive_name = existing.name;
            } else if is_sandbox_archive_path(&next_path) {
                current.archive_id = SANDBOX_ARCHIVE_ID.to_string();
                current.archive_name = "Safe Local Sandbox".to_string();
            } else {
                current.archive_id = Uuid::new_v4().to_string();
                current.archive_name = folder_display_name(&next_path);
            }
        }
    }
    if let Some(v) = patch.archive_name {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            current.archive_name = trimmed.to_string();
        }
    }
    if let Some(v) = patch.auto_open_last_archive {
        current.auto_open_last_archive = v;
    }
    if let Some(v) = patch.cloud_mode {
        current.cloud_mode = v;
    }
    if let Some(v) = patch.cloud_label {
        let trimmed = v.trim();
        current.cloud_label = if trimmed.is_empty() {
            "Cloud Storage".to_string()
        } else {
            trimmed.to_string()
        };
    }
    if let Some(v) = patch.cloud_local_path {
        current.cloud_local_path = v;
    }
    if let Some(v) = patch.cloud_ssh_host {
        current.cloud_ssh_host = v;
    }
    if let Some(v) = patch.cloud_ssh_port {
        current.cloud_ssh_port = v;
    }
    if let Some(v) = patch.cloud_ssh_user {
        current.cloud_ssh_user = v;
    }
    if let Some(v) = patch.cloud_ssh_key_path {
        current.cloud_ssh_key_path = v;
    }
    if let Some(v) = patch.cloud_remote_path {
        current.cloud_remote_path = v;
    }
    if let Some(v) = patch.cloud_rclone_remote {
        current.cloud_rclone_remote = v.trim().to_string();
    }
    if let Some(v) = patch.cloud_rclone_bin {
        let trimmed = v.trim();
        current.cloud_rclone_bin = if trimmed.is_empty() {
            "rclone".to_string()
        } else {
            trimmed.to_string()
        };
    }
    if let Some(v) = patch.publish_profiles {
        current.publish_profiles = v;
    }
    if let Some(v) = patch.extra_device_paths {
        current.extra_device_paths = v;
    }
    if let Some(v) = patch.editor {
        current.editor = v;
    }
    if let Some(v) = patch.roots {
        current.roots = v;
    }
    if let Some(v) = patch.ingest_folder_template {
        let trimmed = v.trim();
        current.ingest_folder_template = if trimmed.is_empty() {
            "{year}/{dateCompact} {title}".to_string()
        } else {
            trimmed.to_string()
        };
    }
    if let Some(v) = patch.ingest_raw_subfolder {
        current.ingest_raw_subfolder = v.trim().to_string();
    }
    if let Some(v) = patch.ingest_filename_template {
        current.ingest_filename_template = v.trim().to_string();
    }
    if let Some(v) = patch.ingest_metadata_presets {
        current.ingest_metadata_presets = v;
    }
    if let Some(mut v) = patch.folder_rules {
        normalize_folder_rules(&mut v);
        current.folder_rules = v;
    }
    if let Some(v) = patch.sandbox_active {
        current.sandbox_active = v;
    }
    if let Some(v) = patch.auto_warm_previews {
        current.auto_warm_previews = v;
    }
    if let Some(v) = patch.auto_warm_edited_previews {
        current.auto_warm_edited_previews = v;
    }
    if let Some(v) = patch.preview_cache_max_mb {
        current.preview_cache_max_mb = v.clamp(128, 65_536);
    }

    validate_config(&current)?;

    let (archive_cfg, overrides) = split_app_config(&current);
    let portable_actually_changed = touched_portable
        && serde_json::to_value(&prev_archive_cfg).ok()
            != serde_json::to_value(&archive_cfg).ok();

    let local_root_path = PathBuf::from(&current.local_root);
    if local_root_path.is_dir() {
        if portable_actually_changed || !get_archive_config_path(&local_root_path).exists() {
            match save_archive_config_file(&local_root_path, &archive_cfg) {
                Ok(()) => {}
                Err(err) if portable_actually_changed => {
                    bail!(
                        "Archive folder is read-only; portable archive settings could not be saved: {}",
                        err
                    );
                }
                Err(_) => {}
            }
        }
    } else {
        save_archive_fallback(&archive_cfg.archive_id, &archive_cfg)?;
    }

    save_archive_overrides(&archive_cfg.archive_id, &overrides)?;

    global.editor = current.editor.clone();
    global.extra_device_paths = current.extra_device_paths.clone();
    global.auto_open_last_archive = current.auto_open_last_archive;
    global.active_archive_path = Some(current.local_root.clone());
    global.sandbox_active = current.sandbox_active;
    global.auto_warm_previews = current.auto_warm_previews;
    global.auto_warm_edited_previews = current.auto_warm_edited_previews;
    global.preview_cache_max_mb = current.preview_cache_max_mb.clamp(128, 65_536);

    if !current.sandbox_active && !is_sandbox_archive_path(&local_root_path) {
        if let Some(entry) = global
            .recent_archives
            .iter_mut()
            .find(|e| e.archive_id == archive_cfg.archive_id)
        {
            entry.name = archive_cfg.name.clone();
            entry.path = normalize_path_string(&current.local_root);
        }
    }

    save_global_config(&global)?;
    Ok(load_config_with_writability())
}

fn slugify_root_id(raw: &str) -> String {
    let s: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let trimmed = s
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if trimmed.is_empty() {
        "root".to_string()
    } else {
        trimmed
    }
}

fn infer_root_icon_and_publish(name: &str) -> (&'static str, bool) {
    let lower = name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "personal" | "family" | "travel" => ("user", true),
        "private" | "clients" | "client" | "projects" | "work" | "commercial" => {
            ("briefcase", false)
        }
        "film" | "analog" | "medium-format" | "35mm" => ("film", true),
        "library" | "photos" | "archive" | "camera" => ("camera", true),
        _ => ("folder", true),
    }
}

fn is_media_extension_simple(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg"
            | "jpeg"
            | "dng"
            | "arw"
            | "cr2"
            | "cr3"
            | "nef"
            | "raf"
            | "orf"
            | "rw2"
            | "pef"
            | "srw"
            | "png"
            | "tif"
            | "tiff"
            | "heic"
            | "webp"
            | "mov"
            | "mp4"
    )
}

pub fn inspect_archive_folder(raw_path: &str) -> Result<ArchiveInspectResult> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        bail!("Archive folder path cannot be empty");
    }
    let norm = normalize_path_string(trimmed);
    let path = PathBuf::from(&norm);
    let exists = path.exists();
    let is_dir = path.is_dir();
    let writable = if is_dir { is_dir_writable(&path) } else { false };
    let suggested_name = folder_display_name(&path);

    let existing = if is_dir {
        load_archive_config_file(&path)
    } else {
        None
    };

    if let Some(cfg) = existing {
        let is_single = is_single_root_mode(&cfg.roots);
        return Ok(ArchiveInspectResult {
            path: norm,
            exists,
            is_dir,
            writable,
            has_archive_config: true,
            existing_archive_id: Some(cfg.archive_id),
            existing_name: Some(cfg.name.clone()),
            existing_roots: Some(cfg.roots.clone()),
            suggested_name: cfg.name,
            suggested_single_root: is_single,
            suggested_roots: cfg.roots,
            detected_subfolders: Vec::new(),
        });
    }

    let mut detected_subfolders = Vec::new();
    let mut has_direct_media = false;
    let mut has_year_folder = false;

    if is_dir {
        if let Ok(entries) = std::fs::read_dir(&path) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || name == "@eaDir" || name == "Thumbs.db" {
                    continue;
                }
                if let Ok(ft) = entry.file_type() {
                    if ft.is_dir() {
                        if is_four_digit_year(&name) {
                            has_year_folder = true;
                        }
                        detected_subfolders.push(name);
                    } else if ft.is_file() {
                        if let Some(ext) = Path::new(&name).extension().and_then(|e| e.to_str()) {
                            if is_media_extension_simple(ext) {
                                has_direct_media = true;
                            }
                        }
                    }
                }
            }
        }
    }
    detected_subfolders.sort_by_key(|a| a.to_lowercase());

    let (suggested_single_root, suggested_roots) = if has_year_folder || has_direct_media {
        (
            true,
            vec![LibraryRoot {
                id: "default".to_string(),
                path: String::new(),
                label: suggested_name.clone(),
                icon: "camera".to_string(),
                publish_by_default: true,
            }],
        )
    } else if !detected_subfolders.is_empty() && detected_subfolders.len() <= 8 {
        let mut used_ids = HashSet::new();
        let roots = detected_subfolders
            .iter()
            .map(|folder| {
                let base_id = slugify_root_id(folder);
                let mut id = base_id.clone();
                let mut n = 2usize;
                while !used_ids.insert(id.clone()) {
                    id = format!("{}-{}", base_id, n);
                    n += 1;
                }
                let (icon, publish_by_default) = infer_root_icon_and_publish(folder);
                LibraryRoot {
                    id,
                    path: folder.clone(),
                    label: folder.clone(),
                    icon: icon.to_string(),
                    publish_by_default,
                }
            })
            .collect();
        (false, roots)
    } else {
        (false, default_roots())
    };

    Ok(ArchiveInspectResult {
        path: norm,
        exists,
        is_dir,
        writable,
        has_archive_config: false,
        existing_archive_id: None,
        existing_name: None,
        existing_roots: None,
        suggested_name,
        suggested_single_root,
        suggested_roots,
        detected_subfolders,
    })
}

pub fn open_archive(req: OpenArchiveRequest) -> Result<(AppConfig, ArchivesOverview)> {
    let trimmed = req.path.trim();
    if trimmed.is_empty() {
        bail!("Archive folder path cannot be empty");
    }
    let expanded = expand_tilde(trimmed);
    let raw_path = PathBuf::from(&expanded);
    if !raw_path.exists() {
        if req.create_if_missing == Some(true) {
            std::fs::create_dir_all(&raw_path)?;
        } else {
            bail!("Archive folder does not exist: {}", expanded);
        }
    }
    if !raw_path.is_dir() {
        bail!("Archive path is not a directory: {}", expanded);
    }

    let norm_path = normalize_path_string(&expanded);
    let path = PathBuf::from(&norm_path);
    let is_sandbox = is_sandbox_archive_path(&path);

    let archive_cfg = if let Some(existing) = load_archive_config_file(&path) {
        existing
    } else {
        let archive_id = if is_sandbox {
            SANDBOX_ARCHIVE_ID.to_string()
        } else {
            Uuid::new_v4().to_string()
        };
        let name = req
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| folder_display_name(&path));
        let roots = if let Some(custom_roots) = req.roots {
            validate_roots(&custom_roots)?;
            custom_roots
        } else {
            default_roots()
        };
        let mut cfg = default_archive_config_file(archive_id, name);
        cfg.roots = roots;
        if is_dir_writable(&path) {
            let _ = save_archive_config_file(&path, &cfg);
        }
        cfg
    };

    let mut global = load_global_config();
    global.active_archive_path = Some(norm_path.clone());
    global.sandbox_active = is_sandbox;
    if !is_sandbox {
        upsert_recent_archive(
            &mut global.recent_archives,
            &archive_cfg.archive_id,
            &norm_path,
            &archive_cfg.name,
        );
    }
    save_global_config(&global)?;
    mark_session_archive_confirmed(true);

    Ok((load_config_with_writability(), list_archives_overview()))
}

fn build_archive_summary(
    archive_id: &str,
    path_str: &str,
    fallback_name: &str,
    last_opened_at: &str,
    pinned: bool,
    active_norm: &str,
) -> RecentArchiveSummary {
    let norm = normalize_path_string(path_str);
    let path = PathBuf::from(&norm);
    let exists = path.is_dir();
    let cfg_opt = if exists {
        load_archive_config_file(&path)
    } else {
        None
    };
    let has_archive_config = cfg_opt.is_some();
    let name = cfg_opt
        .as_ref()
        .map(|c| c.name.clone())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| {
            if fallback_name.trim().is_empty() {
                folder_display_name(&path)
            } else {
                fallback_name.to_string()
            }
        });
    let resolved_id = cfg_opt
        .map(|c| sanitize_archive_id(&c.archive_id))
        .unwrap_or_else(|| sanitize_archive_id(archive_id));
    let is_sandbox = resolved_id == SANDBOX_ARCHIVE_ID || is_sandbox_archive_path(&path);
    let is_active = !active_norm.is_empty() && norm == active_norm;
    RecentArchiveSummary {
        archive_id: resolved_id,
        path: norm,
        name,
        last_opened_at: last_opened_at.to_string(),
        pinned,
        exists,
        has_archive_config,
        is_active,
        is_sandbox,
    }
}

pub fn list_archives_overview() -> ArchivesOverview {
    let global = load_global_config();
    let active_norm = global
        .active_archive_path
        .as_deref()
        .map(normalize_path_string)
        .unwrap_or_default();

    let mut entries = global.recent_archives.clone();
    sort_recent_entries(&mut entries);

    let recent_archives: Vec<RecentArchiveSummary> = entries
        .iter()
        .map(|e| {
            build_archive_summary(
                &e.archive_id,
                &e.path,
                &e.name,
                &e.last_opened_at,
                e.pinned,
                &active_norm,
            )
        })
        .collect();

    let active_archive = if let Some(ref raw_active) = global.active_archive_path {
        let norm = normalize_path_string(raw_active);
        if let Some(found) = recent_archives.iter().find(|r| r.path == norm) {
            Some(found.clone())
        } else {
            let p = PathBuf::from(&norm);
            let id = if global.sandbox_active || is_sandbox_archive_path(&p) {
                SANDBOX_ARCHIVE_ID.to_string()
            } else {
                derive_fallback_archive_id(&p)
            };
            let fallback_name = if id == SANDBOX_ARCHIVE_ID {
                "Safe Local Sandbox".to_string()
            } else {
                folder_display_name(&p)
            };
            Some(build_archive_summary(&id, &norm, &fallback_name, "", false, &active_norm))
        }
    } else {
        None
    };

    let sandbox_root = get_sandbox_root();
    let sandbox = SandboxStatus {
        active: global.sandbox_active,
        exists: sandbox_root.exists(),
        sandbox_root: sandbox_root.to_string_lossy().into_owned(),
    };

    ArchivesOverview {
        active_archive,
        recent_archives,
        auto_open_last_archive: global.auto_open_last_archive,
        should_prompt_on_startup: should_prompt_on_startup(&global),
        sandbox,
    }
}

pub fn update_archive_preferences(auto_open_last_archive: bool) -> Result<ArchivesOverview> {
    let mut global = load_global_config();
    global.auto_open_last_archive = auto_open_last_archive;
    save_global_config(&global)?;
    Ok(list_archives_overview())
}

pub fn update_recent_archive(
    archive_id: &str,
    pinned: Option<bool>,
    remove: bool,
) -> Result<ArchivesOverview> {
    let mut global = load_global_config();
    let target = sanitize_archive_id(archive_id);
    if remove {
        global
            .recent_archives
            .retain(|e| sanitize_archive_id(&e.archive_id) != target);
    } else if let Some(pin) = pinned {
        if let Some(entry) = global
            .recent_archives
            .iter_mut()
            .find(|e| sanitize_archive_id(&e.archive_id) == target)
        {
            entry.pinned = pin;
        } else {
            bail!("Archive \"{}\" not found in recent list", archive_id);
        }
        sort_recent_entries(&mut global.recent_archives);
    }
    save_global_config(&global)?;
    Ok(list_archives_overview())
}

fn build_fs_shortcuts() -> Vec<FsShortcut> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |label: &str, path: PathBuf, kind: &str| {
        if path.is_dir() {
            let s = path.to_string_lossy().into_owned();
            if seen.insert(s.clone()) {
                out.push(FsShortcut {
                    label: label.to_string(),
                    path: s,
                    kind: kind.to_string(),
                });
            }
        }
    };

    if let Some(home) = dirs::home_dir() {
        push("Home", home.clone(), "home");
        push("Pictures", home.join("Pictures"), "pictures");
    }
    if let Some(pic) = dirs::picture_dir() {
        push("Pictures", pic, "pictures");
    }
    #[cfg(target_os = "macos")]
    {
        push("Volumes", PathBuf::from("/Volumes"), "volume");
    }
    #[cfg(target_os = "linux")]
    {
        push("Media", PathBuf::from("/media"), "volume");
        push("Mounts", PathBuf::from("/mnt"), "volume");
        push("Root /", PathBuf::from("/"), "root");
    }
    #[cfg(target_os = "windows")]
    {
        for letter in b'C'..=b'Z' {
            let p = PathBuf::from(format!("{}:\\", letter as char));
            if p.is_dir() {
                push(&format!("{}:", letter as char), p, "volume");
            }
        }
    }
    out
}

pub fn browse_directories(raw_path: Option<&str>) -> Result<FsBrowseResponse> {
    let start = match raw_path.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => PathBuf::from(expand_tilde(p)),
        None => dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")),
    };
    if !start.is_dir() {
        bail!("Directory does not exist: {}", start.display());
    }
    let norm = normalize_path_string(&start.to_string_lossy());
    let current = PathBuf::from(&norm);
    let parent_path = current
        .parent()
        .filter(|p| *p != current.as_path())
        .map(|p| p.to_string_lossy().into_owned());

    let mut entries = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&current) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name == "@eaDir" {
                continue;
            }
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let has_archive_config = get_archive_config_path(&p).is_file();
            let writable = is_dir_writable(&p);
            entries.push(FsBrowseEntry {
                name,
                path: p.to_string_lossy().into_owned(),
                has_archive_config,
                writable,
            });
        }
    }
    entries.sort_by_key(|a| a.name.to_lowercase());

    Ok(FsBrowseResponse {
        current_path: norm,
        parent_path,
        entries,
        shortcuts: build_fs_shortcuts(),
    })
}

pub fn create_directory(parent_path: &str, name: &str) -> Result<PathBuf> {
    let seg = name.trim();
    if !is_valid_segment(seg) {
        bail!("Invalid folder name \"{}\"", name);
    }
    let parent_norm = normalize_path_string(parent_path);
    let parent = PathBuf::from(&parent_norm);
    if !parent.is_dir() {
        bail!("Parent directory does not exist: {}", parent_path);
    }
    let target = parent.join(seg);
    std::fs::create_dir_all(&target)?;
    Ok(target)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedAlbumId {
    pub segments: Vec<String>,
    pub folder_name: String,
    pub year: Option<String>,
    pub normalized_id: String,
}

pub fn infer_year_from_segments(segments: &[String]) -> Option<String> {
    if segments.is_empty() {
        return None;
    }
    // Prefer the parent directory immediately above the album folder if it's a 4-digit year.
    if segments.len() >= 2 && is_four_digit_year(&segments[segments.len() - 2]) {
        return Some(segments[segments.len() - 2].clone());
    }
    // Next check any ancestor segment (from deepest upward) that is a 4-digit year.
    for seg in segments[..segments.len() - 1].iter().rev() {
        if is_four_digit_year(seg) {
            return Some(seg.clone());
        }
    }
    // Finally check if the folder name itself begins with YYYY-MM-DD or YYYYMMDD.
    static DATE_PREFIX_RE: OnceLock<Regex> = OnceLock::new();
    let re = DATE_PREFIX_RE.get_or_init(|| Regex::new(r"^(\d{4})-?\d{2}-?\d{2}(?:[\s_-]|$)").unwrap());
    let folder = &segments[segments.len() - 1];
    if let Some(cap) = re.captures(folder) {
        if is_four_digit_year(&cap[1]) {
            return Some(cap[1].to_string());
        }
    }
    if is_four_digit_year(folder) {
        return Some(folder.clone());
    }
    None
}

pub fn validate_album_id(album_id: &str) -> Result<NormalizedAlbumId> {
    let cleaned = album_id.replace('\\', "/");
    let trimmed = cleaned.trim_matches('/');
    if trimmed.is_empty() {
        bail!("Album ID cannot be empty");
    }
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() > MAX_ALBUM_DEPTH {
        bail!(
            "Invalid album ID \"{}\": maximum folder depth is {}",
            album_id,
            MAX_ALBUM_DEPTH
        );
    }
    for part in &parts {
        if !is_valid_segment(part) {
            bail!("Invalid album path segment \"{}\" in \"{}\"", part, album_id);
        }
    }
    let segments: Vec<String> = parts.into_iter().map(|s| s.to_string()).collect();
    let folder_name = segments.last().cloned().unwrap_or_default();
    let year = infer_year_from_segments(&segments);
    let normalized_id = segments.join("/");
    Ok(NormalizedAlbumId {
        segments,
        folder_name,
        year,
        normalized_id,
    })
}

pub fn is_single_root_mode(roots: &[LibraryRoot]) -> bool {
    roots.len() == 1 && roots[0].path.trim().is_empty()
}

pub fn extract_parent_segments(roots: &[LibraryRoot], normalized_album_id: &str) -> Vec<String> {
    let cleaned = normalized_album_id.replace('\\', "/");
    let parts: Vec<&str> = cleaned
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return Vec::new();
    }
    let start = if is_single_root_mode(roots) { 0 } else { 1 };
    let end = parts.len().saturating_sub(1);
    if start >= end {
        return Vec::new();
    }
    parts[start..end].iter().map(|s| (*s).to_string()).collect()
}

pub fn match_album_root<'a>(roots: &'a [LibraryRoot], album_id: &str) -> Option<&'a LibraryRoot> {
    if is_single_root_mode(roots) {
        return Some(&roots[0]);
    }
    let cleaned = album_id.replace('\\', "/");
    let first = cleaned
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or("");
    roots.iter().find(|r| r.path == first)
}

pub fn build_album_id_in_root(
    root: &LibraryRoot,
    relative_path: &str,
) -> Result<NormalizedAlbumId> {
    let rel_clean = relative_path.replace('\\', "/");
    let rel_trimmed = rel_clean.trim_matches('/');
    if rel_trimmed.is_empty() {
        bail!("Relative album path cannot be empty");
    }
    let combined = if root.path.trim().is_empty() {
        rel_trimmed.to_string()
    } else {
        format!("{}/{}", root.path.trim_matches('/'), rel_trimmed)
    };
    validate_album_id(&combined)
}

pub fn resolve_album_path(root_dir: &Path, album_id: &str) -> Result<PathBuf> {
    let parsed = validate_album_id(album_id)?;
    let abs_root = std::path::absolute(root_dir).unwrap_or_else(|_| root_dir.to_path_buf());
    let mut target = abs_root.clone();
    for seg in &parsed.segments {
        target.push(seg);
    }
    if !target.starts_with(&abs_root) || target == abs_root {
        bail!("Path traversal rejected");
    }
    Ok(target)
}

/// Safely resolves an album-relative file path (e.g. "IMG_0001.JPG" or "Raw/IMG_0001.DNG")
/// inside the given album directory, rejecting traversal or absolute paths.
pub fn resolve_safe_album_file(album_dir: &Path, relative_path: &str) -> Result<PathBuf> {
    let normalized = relative_path.replace('\\', "/");
    let trimmed = normalized.trim_start_matches('/');
    if trimmed.is_empty() || trimmed.contains('\0') {
        bail!("Invalid file path \"{}\"", relative_path);
    }
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.iter().any(|p| p.is_empty() || *p == "." || *p == "..") {
        bail!("Invalid file path \"{}\"", relative_path);
    }
    let abs_album_dir =
        std::path::absolute(album_dir).unwrap_or_else(|_| album_dir.to_path_buf());
    let mut target = abs_album_dir.clone();
    for p in parts {
        target.push(p);
    }
    if !target.starts_with(&abs_album_dir) || target == abs_album_dir {
        bail!("Path traversal rejected");
    }
    Ok(target)
}

const ALBUM_COVERS_FILE: &str = "album-covers.json";

fn album_covers_path(local_root: &str) -> PathBuf {
    Path::new(local_root)
        .join(ARCHIVE_META_DIR)
        .join(ALBUM_COVERS_FILE)
}

pub fn load_album_covers(local_root: &str) -> std::collections::HashMap<String, String> {
    if local_root.trim().is_empty() {
        return std::collections::HashMap::new();
    }
    let path = album_covers_path(local_root);
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save_album_covers(
    local_root: &str,
    map: &std::collections::HashMap<String, String>,
) -> Result<()> {
    let path = album_covers_path(local_root);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(map)? + "\n";
    let tmp = path.with_extension(format!("json.tmp.{}", Uuid::new_v4()));
    std::fs::write(&tmp, json.as_bytes())?;
    if let Err(err) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
}

pub fn set_album_cover(local_root: &str, album_id: &str, photo_id: Option<&str>) -> Result<()> {
    let mut map = load_album_covers(local_root);
    let cleaned = photo_id.map(str::trim).filter(|s| !s.is_empty());
    if let Some(pid) = cleaned {
        map.insert(album_id.to_string(), pid.to_string());
    } else {
        map.remove(album_id);
    }
    save_album_covers(local_root, &map)
}

pub fn rename_album_cover_key(local_root: &str, old_album_id: &str, new_album_id: &str) {
    let mut map = load_album_covers(local_root);
    if let Some(pid) = map.remove(old_album_id) {
        map.insert(new_album_id.to_string(), pid);
        let _ = save_album_covers(local_root, &map);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn validates_flexible_album_ids_and_rejects_traversal() {
        let one = validate_album_id("Flat Album").unwrap();
        assert_eq!(one.normalized_id, "Flat Album");
        assert_eq!(one.folder_name, "Flat Album");
        assert_eq!(one.year, None);

        let two = validate_album_id("Film/Portra 400 City Walk").unwrap();
        assert_eq!(two.normalized_id, "Film/Portra 400 City Walk");
        assert_eq!(two.year, None);

        let three = validate_album_id("Personal/2026/20260821 Mountain Ridge").unwrap();
        assert_eq!(three.year.as_deref(), Some("2026"));
        assert_eq!(three.folder_name, "20260821 Mountain Ridge");

        let four = validate_album_id("Projects/ClientA/20260904 Studio Session").unwrap();
        assert_eq!(four.year.as_deref(), Some("2026"));
        assert_eq!(four.folder_name, "20260904 Studio Session");

        assert!(validate_album_id("").is_err());
        assert!(validate_album_id("Personal/2026/..").is_err());
        assert!(validate_album_id("Personal/.hidden/Album").is_err());
        assert!(validate_album_id("a/b/c/d/e/f/g").is_err());
        assert!(validate_album_id("Personal/@eaDir/Album").is_err());
    }

    #[test]
    fn matches_single_and_multi_roots() {
        let multi = vec![
            LibraryRoot {
                id: "personal".into(),
                path: "Personal".into(),
                label: "Personal".into(),
                icon: "user".into(),
                publish_by_default: true,
            },
            LibraryRoot {
                id: "projects".into(),
                path: "Projects".into(),
                label: "Projects".into(),
                icon: "briefcase".into(),
                publish_by_default: false,
            },
        ];
        assert_eq!(
            match_album_root(&multi, "Projects/ClientA/Shoot").unwrap().id,
            "projects"
        );
        assert!(match_album_root(&multi, "Unknown/Shoot").is_none());

        let single = vec![LibraryRoot {
            id: "default".into(),
            path: "".into(),
            label: "Archive".into(),
            icon: "camera".into(),
            publish_by_default: true,
        }];
        assert!(is_single_root_mode(&single));
        assert_eq!(
            match_album_root(&single, "2026/Any Shoot").unwrap().id,
            "default"
        );
        assert_eq!(
            build_album_id_in_root(&single[0], "2026/My Trip")
                .unwrap()
                .normalized_id,
            "2026/My Trip"
        );
    }

    #[test]
    fn validates_roots_constraints() {
        assert!(validate_roots(&[]).is_err());
        assert!(validate_roots(&[
            LibraryRoot {
                id: "a".into(),
                path: "".into(),
                label: "A".into(),
                icon: "camera".into(),
                publish_by_default: true,
            },
            LibraryRoot {
                id: "b".into(),
                path: "B".into(),
                label: "B".into(),
                icon: "folder".into(),
                publish_by_default: true,
            },
        ])
        .is_err());
        assert!(validate_roots(&[LibraryRoot {
            id: "bad".into(),
            path: "a/b".into(),
            label: "Bad".into(),
            icon: "folder".into(),
            publish_by_default: true,
        }])
        .is_err());
    }

    #[test]
    fn resolves_safe_album_files_including_raw_subfolder() {
        let base = Path::new("/tmp/eridani-album");
        assert_eq!(
            resolve_safe_album_file(base, "Raw/R0001324.DNG").unwrap(),
            Path::new("/tmp/eridani-album/Raw/R0001324.DNG")
        );
        assert_eq!(
            resolve_safe_album_file(base, "R0001323.JPG").unwrap(),
            Path::new("/tmp/eridani-album/R0001323.JPG")
        );
        assert!(resolve_safe_album_file(base, "../secret").is_err());
        assert!(resolve_safe_album_file(base, "Raw/../secret").is_err());
        assert!(resolve_safe_album_file(base, "").is_err());
    }

    #[test]
    fn validates_and_normalizes_folder_rules() {
        let mut defaults = FolderRulesConfig::default();
        assert!(validate_folder_rules(&defaults).is_ok());
        defaults.source_subfolders.push("  raw ".into());
        defaults.ignored_subfolders.push(".dtrash".into());
        defaults.ignored_subfolders.push("  ".into());
        let src_before = defaults.source_subfolders.len();
        normalize_folder_rules(&mut defaults);
        assert_eq!(defaults.source_subfolders.len(), src_before - 1);
        assert!(validate_folder_rules(&defaults).is_ok());

        let mut bad_overlap = FolderRulesConfig::default();
        bad_overlap.export_subfolders.push("RAW".into());
        assert!(validate_folder_rules(&bad_overlap).is_err());

        let mut bad_traversal = FolderRulesConfig::default();
        bad_traversal.source_subfolders.push("../escape".into());
        assert!(validate_folder_rules(&bad_traversal).is_err());

        let mut bad_sep = FolderRulesConfig::default();
        bad_sep.ignored_subfolders.push("a/b".into());
        assert!(validate_folder_rules(&bad_sep).is_err());
    }

    #[test]
    fn extracts_parent_segments_for_single_and_multi_root() {
        let single = vec![LibraryRoot {
            id: "default".into(),
            path: "".into(),
            label: "Archive".into(),
            icon: "camera".into(),
            publish_by_default: true,
        }];
        assert_eq!(
            extract_parent_segments(&single, "2026/08/21"),
            vec!["2026".to_string(), "08".to_string()]
        );
        assert!(extract_parent_segments(&single, "Flat").is_empty());

        let multi = vec![LibraryRoot {
            id: "clients".into(),
            path: "Clients".into(),
            label: "Clients".into(),
            icon: "briefcase".into(),
            publish_by_default: false,
        }];
        assert_eq!(
            extract_parent_segments(&multi, "Clients/Acme/2026/Shoot"),
            vec!["Acme".to_string(), "2026".to_string()]
        );
        assert!(extract_parent_segments(&multi, "Clients/Shoot").is_empty());
    }

    pub(crate) fn env_lock() -> &'static std::sync::Mutex<()> {
        static LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| std::sync::Mutex::new(()))
    }

    struct EnvGuard {
        prev: Option<String>,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl EnvGuard {
        fn set_eridani_home(path: &Path) -> Self {
            let lock = env_lock().lock().unwrap_or_else(|e| e.into_inner());
            let prev = std::env::var("ERIDANI_HOME").ok();
            std::env::set_var("ERIDANI_HOME", path);
            mark_session_archive_confirmed(false);
            Self { prev, _lock: lock }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            mark_session_archive_confirmed(false);
            if let Some(ref p) = self.prev {
                std::env::set_var("ERIDANI_HOME", p);
            } else {
                std::env::remove_var("ERIDANI_HOME");
            }
        }
    }

    #[test]
    fn splits_portable_archive_config_from_machine_local_secrets() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let archive = tmp.path().join("MainArchive");
        std::fs::create_dir_all(&archive).unwrap();
        let _guard = EnvGuard::set_eridani_home(&home);

        let (opened, overview) = open_archive(OpenArchiveRequest {
            path: archive.to_string_lossy().into_owned(),
            name: Some("Studio Master".into()),
            roots: Some(vec![
                LibraryRoot {
                    id: "editorial".into(),
                    path: "Editorial".into(),
                    label: "Editorial".into(),
                    icon: "camera".into(),
                    publish_by_default: true,
                },
                LibraryRoot {
                    id: "clients".into(),
                    path: "Clients".into(),
                    label: "Clients".into(),
                    icon: "briefcase".into(),
                    publish_by_default: false,
                },
            ]),
            create_if_missing: Some(false),
        })
        .unwrap();
        assert!(!overview.should_prompt_on_startup);
        assert_eq!(opened.archive_name, "Studio Master");

        let saved = save_config(AppConfigPatch {
            cloud_mode: Some(CloudMode::Ssh),
            cloud_ssh_host: Some("nas.example.com".into()),
            cloud_ssh_user: Some("photog".into()),
            cloud_remote_path: Some("/volume1/Photos".into()),
            cloud_local_path: Some("/mnt/secret-local-cloud".into()),
            cloud_ssh_key_path: Some("/home/me/.ssh/studio_ed25519".into()),
            publish_profiles: Some(vec![PublishProfile {
                id: "immich-main".into(),
                name: "Client Immich".into(),
                kind: PublishTargetKind::Immich,
                local_path: "/tmp/local-publish-dir".into(),
                ssh_host: String::new(),
                ssh_port: 22,
                ssh_user: String::new(),
                ssh_key_path: "/home/me/.ssh/pub_key".into(),
                remote_path: String::new(),
                immich_url: "https://gallery.example.com".into(),
                immich_api_key: "super-secret-api-key-123".into(),
                immich_album_name_template: "{title}".into(),
                max_edge_px: 2048,
                jpeg_quality: 88,
                default_selection_mode: PublishSelectionMode::PicksOnly,
                default_min_rating: 4,
                included_root_ids: vec!["editorial".into()],
                source_mode: PublishSourceMode::Auto,
                preferred_export_subfolder: String::new(),
                metadata_policy: MetadataPolicy::KeepAll,
            }]),
            ..Default::default()
        })
        .unwrap();

        let archive_json_raw = std::fs::read_to_string(get_archive_config_path(&archive)).unwrap();
        assert!(archive_json_raw.contains("Studio Master"));
        assert!(archive_json_raw.contains("nas.example.com"));
        assert!(archive_json_raw.contains("gallery.example.com"));
        assert!(!archive_json_raw.contains("super-secret-api-key-123"));
        assert!(!archive_json_raw.contains("/mnt/secret-local-cloud"));
        assert!(!archive_json_raw.contains("/home/me/.ssh/studio_ed25519"));
        assert!(!archive_json_raw.contains("/tmp/local-publish-dir"));

        let overrides_path = get_archive_overrides_path(&saved.archive_id);
        let overrides_raw = std::fs::read_to_string(&overrides_path).unwrap();
        assert!(overrides_raw.contains("super-secret-api-key-123"));
        assert!(overrides_raw.contains("/mnt/secret-local-cloud"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&overrides_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Reloading merges both layers cleanly
        let reloaded = load_config();
        assert_eq!(reloaded.cloud_ssh_host, "nas.example.com");
        assert_eq!(reloaded.cloud_local_path, "/mnt/secret-local-cloud");
        assert_eq!(reloaded.publish_profiles[0].immich_api_key, "super-secret-api-key-123");
    }

    #[test]
    fn retains_portable_settings_across_devices_with_isolated_local_state() {
        let tmp = tempfile::tempdir().unwrap();
        let device1 = tmp.path().join("device1");
        let device2 = tmp.path().join("device2");
        let archive = tmp.path().join("SharedDrive");
        std::fs::create_dir_all(&archive).unwrap();

        let _guard = EnvGuard::set_eridani_home(&device1);
        let (dev1_cfg, _) = open_archive(OpenArchiveRequest {
            path: archive.to_string_lossy().into_owned(),
            name: Some("Shared Commercial Archive".into()),
            roots: Some(vec![LibraryRoot {
                id: "default".into(),
                path: "".into(),
                label: "Shoots".into(),
                icon: "camera".into(),
                publish_by_default: true,
            }]),
            create_if_missing: Some(false),
        })
        .unwrap();
        save_config(AppConfigPatch {
            cloud_ssh_host: Some("sync.example.org".into()),
            cloud_local_path: Some("/dev1/local/mount".into()),
            ..Default::default()
        })
        .unwrap();

        // Switch to a brand-new device ERIDANI_HOME
        std::env::set_var("ERIDANI_HOME", &device2);
        mark_session_archive_confirmed(false);
        let (dev2_cfg, _) = open_archive(OpenArchiveRequest {
            path: archive.to_string_lossy().into_owned(),
            name: None,
            roots: None,
            create_if_missing: Some(false),
        })
        .unwrap();

        assert_eq!(dev2_cfg.archive_id, dev1_cfg.archive_id);
        assert_eq!(dev2_cfg.archive_name, "Shared Commercial Archive");
        assert_eq!(dev2_cfg.cloud_ssh_host, "sync.example.org");
        assert!(is_single_root_mode(&dev2_cfg.roots));
        assert_eq!(dev2_cfg.cloud_local_path, "");
    }

    #[test]
    fn deduplicates_moved_archive_by_archive_id_and_preserves_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let path1 = tmp.path().join("DriveA");
        let path2 = tmp.path().join("DriveB_Moved");
        std::fs::create_dir_all(&path1).unwrap();
        let _guard = EnvGuard::set_eridani_home(&home);

        let (cfg1, _) = open_archive(OpenArchiveRequest {
            path: path1.to_string_lossy().into_owned(),
            name: Some("Travel Archive".into()),
            roots: None,
            create_if_missing: Some(false),
        })
        .unwrap();
        save_config(AppConfigPatch {
            cloud_local_path: Some("/kept/local/override".into()),
            ..Default::default()
        })
        .unwrap();

        std::fs::rename(&path1, &path2).unwrap();
        let (cfg2, overview2) = open_archive(OpenArchiveRequest {
            path: path2.to_string_lossy().into_owned(),
            name: None,
            roots: None,
            create_if_missing: Some(false),
        })
        .unwrap();

        assert_eq!(cfg2.archive_id, cfg1.archive_id);
        assert_eq!(cfg2.cloud_local_path, "/kept/local/override");
        assert_eq!(overview2.recent_archives.len(), 1);
        assert_eq!(
            overview2.recent_archives[0].path,
            normalize_path_string(&path2.to_string_lossy())
        );
    }

    #[test]
    fn migrates_legacy_v1_config_and_state_losslessly() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let archive = tmp.path().join("LegacyPhotos");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&archive).unwrap();

        let legacy_json = serde_json::json!({
            "localRoot": archive.to_string_lossy(),
            "cloudMode": "local",
            "cloudLabel": "Legacy Cloud",
            "cloudLocalPath": "/legacy/cloud/mount",
            "cloudSshHost": "legacy.local",
            "cloudSshPort": 2222,
            "cloudSshUser": "alice",
            "cloudSshKeyPath": "/legacy/key",
            "cloudRemotePath": "/srv/photos",
            "roots": [
                { "id": "library", "path": "Library", "label": "Library", "icon": "camera", "publishByDefault": true }
            ],
            "ingestFolderTemplate": "{year}/{date} {title}",
            "sandboxActive": false
        });
        std::fs::write(home.join("config.json"), legacy_json.to_string()).unwrap();
        std::fs::write(home.join("publish-state.json"), r#"{"default":{}}"#).unwrap();
        std::fs::write(home.join("sync-state.redb"), b"dummy-sync-db").unwrap();

        let _guard = EnvGuard::set_eridani_home(&home);
        let cfg = load_config();
        assert_eq!(cfg.cloud_label, "Legacy Cloud");
        assert_eq!(cfg.cloud_ssh_port, 2222);
        assert_eq!(cfg.cloud_local_path, "/legacy/cloud/mount");
        assert!(get_archive_config_path(&archive).is_file());
        assert!(get_archive_state_dir(&cfg.archive_id).join("publish-state.json").is_file());
        assert!(get_archive_state_dir(&cfg.archive_id).join("sync-state.redb").is_file());

        let global_raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(home.join("config.json")).unwrap()).unwrap();
        assert_eq!(global_raw["schemaVersion"], 2);

        let arch_raw = std::fs::read_to_string(get_archive_config_path(&archive)).unwrap();
        assert!(!arch_raw.contains("/legacy/cloud/mount"));
        assert!(!arch_raw.contains("/legacy/key"));
    }

    #[test]
    fn inspects_archive_folders_and_suggests_root_modes() {
        let tmp = tempfile::tempdir().unwrap();
        let year_folder = tmp.path().join("YearPhotos");
        std::fs::create_dir_all(year_folder.join("2025")).unwrap();
        std::fs::create_dir_all(year_folder.join("2026")).unwrap();

        let year_info = inspect_archive_folder(&year_folder.to_string_lossy()).unwrap();
        assert!(!year_info.has_archive_config);
        assert!(year_info.suggested_single_root);

        let cat_folder = tmp.path().join("CategoryPhotos");
        std::fs::create_dir_all(cat_folder.join("Personal")).unwrap();
        std::fs::create_dir_all(cat_folder.join("Clients")).unwrap();

        let cat_info = inspect_archive_folder(&cat_folder.to_string_lossy()).unwrap();
        assert!(!cat_info.has_archive_config);
        assert!(!cat_info.suggested_single_root);
        assert_eq!(cat_info.suggested_roots.len(), 2);
        let clients = cat_info
            .suggested_roots
            .iter()
            .find(|r| r.path == "Clients")
            .unwrap();
        assert!(!clients.publish_by_default);

        // Once initialized, inspect reports has_archive_config = true
        let home = tmp.path().join("home");
        let _guard = EnvGuard::set_eridani_home(&home);
        open_archive(OpenArchiveRequest {
            path: cat_folder.to_string_lossy().into_owned(),
            name: Some("My Cats & Clients".into()),
            roots: Some(cat_info.suggested_roots),
            create_if_missing: Some(false),
        })
        .unwrap();
        let existing_info = inspect_archive_folder(&cat_folder.to_string_lossy()).unwrap();
        assert!(existing_info.has_archive_config);
        assert_eq!(existing_info.existing_name.as_deref(), Some("My Cats & Clients"));
    }

    #[cfg(unix)]
    #[test]
    fn opens_read_only_archive_and_allows_device_only_saves() {
        use std::os::unix::fs::PermissionsExt;
        // Skip chmod read-only check when running as root (uid 0 ignores 0555 write checks).
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let ro_archive = tmp.path().join("ReadOnlyArchive");
        std::fs::create_dir_all(&ro_archive).unwrap();
        std::fs::set_permissions(&ro_archive, std::fs::Permissions::from_mode(0o555)).unwrap();

        let _guard = EnvGuard::set_eridani_home(&home);
        let (cfg, _) = open_archive(OpenArchiveRequest {
            path: ro_archive.to_string_lossy().into_owned(),
            name: Some("RO".into()),
            roots: None,
            create_if_missing: Some(false),
        })
        .unwrap();
        assert!(!cfg.archive_config_writable);

        // Device-only preference save succeeds
        let ok_res = save_config(AppConfigPatch {
            auto_open_last_archive: Some(true),
            cloud_local_path: Some("/my/local/cloud".into()),
            ..Default::default()
        });
        assert!(ok_res.is_ok());

        // Portable edit fails cleanly on read-only folder
        let err_res = save_config(AppConfigPatch {
            archive_name: Some("Changed Name".into()),
            ..Default::default()
        });
        assert!(err_res.is_err());

        // Restore permissions so TempDir cleans up cleanly
        std::fs::set_permissions(&ro_archive, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}
