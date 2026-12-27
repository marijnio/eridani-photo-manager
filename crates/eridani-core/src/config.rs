use crate::models::{AppConfig, AppConfigPatch, NasMode, PhotoCategory, PHOTO_CATEGORIES};
use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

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

pub fn default_rapidraw_app_path() -> String {
    if cfg!(target_os = "macos") {
        "/Applications/RapidRAW.app".to_string()
    } else if cfg!(target_os = "windows") {
        r"C:\Program Files\RapidRAW\RapidRAW.exe".to_string()
    } else {
        "RapidRAW".to_string()
    }
}

pub fn default_config() -> AppConfig {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    AppConfig {
        local_root: home
            .join("Pictures")
            .join("EridaniArchive")
            .to_string_lossy()
            .into_owned(),
        nas_mode: NasMode::Ssh,
        nas_local_path: String::new(),
        nas_ssh_host: String::new(),
        nas_ssh_port: 22,
        nas_ssh_user: String::new(),
        nas_ssh_key_path: home
            .join(".ssh")
            .join("id_ed25519")
            .to_string_lossy()
            .into_owned(),
        nas_remote_path: "/volume1/PhotoArchive".to_string(),
        synology_photos_remote_path: "/volume1/photo/Published".to_string(),
        synology_photos_local_path: String::new(),
        publish_max_edge_px: 2560,
        publish_jpeg_quality: 85,
        extra_device_paths: Vec::new(),
        rapid_raw_app_path: default_rapidraw_app_path(),
        categories: PHOTO_CATEGORIES.to_vec(),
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
    cfg.nas_local_path = expand_tilde(&cfg.nas_local_path);
    cfg.synology_photos_local_path = expand_tilde(&cfg.synology_photos_local_path);
    cfg.nas_ssh_key_path = expand_tilde(&cfg.nas_ssh_key_path);
    cfg.extra_device_paths = cfg
        .extra_device_paths
        .into_iter()
        .map(|p| expand_tilde(&p))
        .collect();
    cfg
}

pub fn validate_config(cfg: &AppConfig) -> Result<()> {
    if cfg.local_root.trim().is_empty() {
        bail!("localRoot cannot be empty");
    }
    if cfg.nas_ssh_port == 0 {
        bail!("nasSshPort must be between 1 and 65535");
    }
    if cfg.publish_max_edge_px > 12000 {
        bail!("publishMaxEdgePx must be between 0 and 12000");
    }
    if !(60..=100).contains(&cfg.publish_jpeg_quality) {
        bail!("publishJpegQuality must be between 60 and 100");
    }
    if cfg.categories.is_empty() {
        bail!("categories must contain at least one root category");
    }
    Ok(())
}

pub fn load_config() -> AppConfig {
    let path = get_config_path();
    let Ok(raw) = std::fs::read_to_string(path) else {
        return default_config();
    };
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&raw) else {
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

pub fn save_config(patch: AppConfigPatch) -> Result<AppConfig> {
    let mut current = load_config();
    if let Some(v) = patch.local_root {
        current.local_root = v;
    }
    if let Some(v) = patch.nas_mode {
        current.nas_mode = v;
    }
    if let Some(v) = patch.nas_local_path {
        current.nas_local_path = v;
    }
    if let Some(v) = patch.nas_ssh_host {
        current.nas_ssh_host = v;
    }
    if let Some(v) = patch.nas_ssh_port {
        current.nas_ssh_port = v;
    }
    if let Some(v) = patch.nas_ssh_user {
        current.nas_ssh_user = v;
    }
    if let Some(v) = patch.nas_ssh_key_path {
        current.nas_ssh_key_path = v;
    }
    if let Some(v) = patch.nas_remote_path {
        current.nas_remote_path = v;
    }
    if let Some(v) = patch.synology_photos_remote_path {
        current.synology_photos_remote_path = v;
    }
    if let Some(v) = patch.synology_photos_local_path {
        current.synology_photos_local_path = v;
    }
    if let Some(v) = patch.publish_max_edge_px {
        current.publish_max_edge_px = v;
    }
    if let Some(v) = patch.publish_jpeg_quality {
        current.publish_jpeg_quality = v;
    }
    if let Some(v) = patch.extra_device_paths {
        current.extra_device_paths = v;
    }
    if let Some(v) = patch.rapid_raw_app_path {
        current.rapid_raw_app_path = v;
    }
    if let Some(v) = patch.categories {
        current.categories = v;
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
pub struct ParsedAlbumId {
    pub category: PhotoCategory,
    pub year: String,
    pub folder_name: String,
    pub normalized_id: String,
}

pub fn parse_and_validate_album_id(album_id: &str) -> Result<ParsedAlbumId> {
    let cleaned = album_id.replace('\\', "/");
    let trimmed = cleaned.trim_matches('/');
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() != 3 {
        bail!(
            "Invalid album ID \"{}\": expected Category/Year/AlbumName",
            album_id
        );
    }
    let category_raw = parts[0];
    let year = parts[1];
    let folder_name = parts[2];

    let Some(category) = PhotoCategory::from_str_exact(category_raw) else {
        bail!("Invalid category \"{}\"", category_raw);
    };
    if year.len() != 4 || !year.chars().all(|c| c.is_ascii_digit()) {
        bail!("Invalid year \"{}\"", year);
    }
    if folder_name.is_empty()
        || folder_name == "."
        || folder_name == ".."
        || folder_name.contains('\0')
        || folder_name.contains('/')
        || folder_name.contains('\\')
    {
        bail!("Invalid album folder name \"{}\"", folder_name);
    }

    Ok(ParsedAlbumId {
        category,
        year: year.to_string(),
        folder_name: folder_name.to_string(),
        normalized_id: format!("{}/{}/{}", category.as_str(), year, folder_name),
    })
}

pub fn resolve_album_path(root_dir: &Path, album_id: &str) -> Result<PathBuf> {
    let parsed = parse_and_validate_album_id(album_id)?;
    let abs_root = std::path::absolute(root_dir).unwrap_or_else(|_| root_dir.to_path_buf());
    let target = abs_root
        .join(parsed.category.as_str())
        .join(&parsed.year)
        .join(&parsed.folder_name);
    if !target.starts_with(&abs_root) {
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
    fn validates_album_ids_and_rejects_traversal() {
        let ok = parse_and_validate_album_id("Personal/2026/20260821 Tschengla").unwrap();
        assert_eq!(ok.category, PhotoCategory::Personal);
        assert_eq!(ok.year, "2026");
        assert_eq!(ok.folder_name, "20260821 Tschengla");
        assert_eq!(ok.normalized_id, "Personal/2026/20260821 Tschengla");

        assert!(parse_and_validate_album_id("Personal/2026/..").is_err());
        assert!(parse_and_validate_album_id("InvalidRoot/2026/Test").is_err());
        assert!(parse_and_validate_album_id("Work/26/ShortYear").is_err());
        assert!(parse_and_validate_album_id("Work/2026/a/b").is_err());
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
}
