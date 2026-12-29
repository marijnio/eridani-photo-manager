use crate::editors::default_editor_config;
use crate::models::{
    AppConfig, AppConfigPatch, CloudMode, FolderRulesConfig, LibraryRoot, PublishProfile,
    PublishSelectionMode, PublishSourceMode, PublishTargetKind,
};
use anyhow::{bail, Result};
use regex::Regex;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const MAX_ALBUM_DEPTH: usize = 6;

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

pub fn get_cache_dir() -> PathBuf {
    get_eridani_home().join("cache")
}

pub fn get_thumbs_dir() -> PathBuf {
    get_cache_dir().join("thumbs")
}

pub fn get_sandbox_root() -> PathBuf {
    get_eridani_home().join("sandbox")
}

pub fn get_publish_state_path() -> PathBuf {
    get_eridani_home().join("publish-state.json")
}

pub fn get_publish_staging_dir() -> PathBuf {
    get_cache_dir().join("publish-staging")
}

pub fn get_sync_state_db_path() -> PathBuf {
    get_eridani_home().join("sync-state.redb")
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

pub fn default_config() -> AppConfig {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    AppConfig {
        local_root: home
            .join("Pictures")
            .join("EridaniArchive")
            .to_string_lossy()
            .into_owned(),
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
        folder_rules: FolderRulesConfig::default(),
        sandbox_active: false,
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

pub fn load_config() -> AppConfig {
    let path = get_config_path();
    let Ok(raw) = std::fs::read_to_string(path) else {
        return default_config();
    };
    parse_config_str(&raw)
}

pub fn save_config(patch: AppConfigPatch) -> Result<AppConfig> {
    let mut current = load_config();
    if let Some(v) = patch.local_root {
        current.local_root = v;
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
    if let Some(mut v) = patch.folder_rules {
        normalize_folder_rules(&mut v);
        current.folder_rules = v;
    }
    if let Some(v) = patch.sandbox_active {
        current.sandbox_active = v;
    }

    validate_config(&current)?;
    let home = get_eridani_home();
    std::fs::create_dir_all(&home)?;
    let json = serde_json::to_string_pretty(&current)? + "\n";
    std::fs::write(get_config_path(), json)?;
    Ok(expand_config_paths(current))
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

#[cfg(test)]
mod tests {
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
}
