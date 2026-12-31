use crate::cache_db;
use crate::config::{
    extract_parent_segments, is_four_digit_year, is_single_root_mode, is_valid_segment,
    load_album_covers, match_album_root, resolve_album_path, validate_album_id, MAX_ALBUM_DEPTH,
};
use crate::editors::{
    check_editor_cli, detect_sidecar_editor_by_ext, resolve_edit_source,
    resolve_edit_source_from_parts, xmp_has_darktable_edits, BUILTIN_EDIT_SIDECAR_EXTS,
};
use crate::exif::read_exif_summary;
use crate::models::{
    AlbumDetail, AlbumSummary, AlbumSyncBaseline, AlbumSyncStatus, AppConfig, CloudMode,
    EditorKind, ExportFileEntry, FileEntryMeta, FileKind, FolderRulesConfig, LibraryRoot,
    MergedAlbumsResponse, PhotoLocation, PhotoUnit,
};
use crate::sync_compare::summarize_album_sync;
use crate::sync_state::{get_album_baseline, get_all_baselines_for_cloud};
use crate::thumbnails::{is_edited_thumbnail_cached, ThumbnailVariant};
use crate::xmp::{merge_sidecar_metadata, read_rrdata_metadata, read_xmp_file};
use anyhow::{anyhow, Result};
use chrono::NaiveDateTime;
use rayon::prelude::*;
use regex::Regex;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tokio::process::Command;

pub const MAX_EXPORT_SUBFOLDER_DEPTH: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubfolderRole {
    Source,
    Export,
    Ignored,
    Unknown,
}

pub fn classify_subfolder(name: &str, rules: &FolderRulesConfig) -> SubfolderRole {
    if is_ignored_filename(name)
        || rules
            .ignored_subfolders
            .iter()
            .any(|s| s.eq_ignore_ascii_case(name))
    {
        return SubfolderRole::Ignored;
    }
    if rules
        .source_subfolders
        .iter()
        .any(|s| s.eq_ignore_ascii_case(name))
    {
        return SubfolderRole::Source;
    }
    if rules
        .export_subfolders
        .iter()
        .any(|s| s.eq_ignore_ascii_case(name))
    {
        return SubfolderRole::Export;
    }
    SubfolderRole::Unknown
}

pub fn is_raw_subfolder(name: &str) -> bool {
    name.eq_ignore_ascii_case("raw")
}

pub fn is_file_in_export_subfolder(rel_file: &str, rules: &FolderRulesConfig) -> bool {
    let normalized = rel_file.replace('\\', "/");
    let Some((first, _)) = normalized.split_once('/') else {
        return false;
    };
    classify_subfolder(first, rules) == SubfolderRole::Export
}

pub fn split_remote_file_path(
    parts: &[&str],
    roots: &[LibraryRoot],
    rules: &FolderRulesConfig,
) -> Option<(String, String)> {
    if parts.len() < 2 {
        return None;
    }
    if parts
        .iter()
        .any(|p| is_ignored_filename(p) || !is_valid_segment(p))
    {
        return None;
    }
    for dir_seg in &parts[..parts.len() - 1] {
        if classify_subfolder(dir_seg, rules) == SubfolderRole::Ignored {
            return None;
        }
    }

    let min_album_segments = if is_single_root_mode(roots) { 1 } else { 2 };
    if parts.len() > min_album_segments + 1 {
        for i in min_album_segments..(parts.len() - 1) {
            if classify_subfolder(parts[i], rules) == SubfolderRole::Export {
                return Some((parts[..i].join("/"), parts[i..].join("/")));
            }
        }
    }

    if parts.len() >= min_album_segments + 2
        && classify_subfolder(parts[parts.len() - 2], rules) == SubfolderRole::Source
    {
        return Some((
            parts[..parts.len() - 2].join("/"),
            format!("{}/{}", parts[parts.len() - 2], parts[parts.len() - 1]),
        ));
    }

    Some((
        parts[..parts.len() - 1].join("/"),
        parts[parts.len() - 1].to_string(),
    ))
}

pub fn classify_file_kind_with_custom(filename: &str, custom_exts: &[String]) -> FileKind {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".xmp") {
        return FileKind::Xmp;
    }
    if detect_sidecar_editor_by_ext(&lower, custom_exts).is_some() {
        return FileKind::EditSidecar;
    }
    let ext = Path::new(&lower)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    match ext {
        "dng" | "arw" | "cr2" | "cr3" | "nef" | "nrw" | "raf" | "orf" | "rw2" | "pef" | "srw"
        | "3fr" | "x3f" => FileKind::Raw,
        "jpg" | "jpeg" => FileKind::Jpeg,
        "png" | "tif" | "tiff" | "heic" | "heif" | "hif" | "avif" | "webp" => FileKind::Image,
        "mov" | "mp4" | "m4v" | "avi" | "mkv" | "webm" => FileKind::Video,
        _ => FileKind::Other,
    }
}

pub fn classify_file_kind(filename: &str) -> FileKind {
    classify_file_kind_with_custom(filename, &[])
}

fn is_media_ext(ext_lower: &str) -> bool {
    matches!(
        ext_lower,
        "dng"
            | "arw"
            | "cr2"
            | "cr3"
            | "nef"
            | "nrw"
            | "raf"
            | "orf"
            | "rw2"
            | "pef"
            | "srw"
            | "3fr"
            | "x3f"
            | "jpg"
            | "jpeg"
            | "png"
            | "tif"
            | "tiff"
            | "heic"
            | "heif"
            | "hif"
            | "avif"
            | "webp"
            | "mov"
            | "mp4"
            | "m4v"
            | "avi"
            | "mkv"
            | "webm"
    )
}

fn strip_sidecar_extension<'a>(basename: &'a str, custom_exts: &[String]) -> &'a str {
    let lower = basename.to_ascii_lowercase();
    if lower.ends_with(".xmp") {
        return &basename[..basename.len() - ".xmp".len()];
    }
    for ext in BUILTIN_EDIT_SIDECAR_EXTS {
        let suffix = format!(".{}", ext);
        if lower.ends_with(&suffix) {
            return &basename[..basename.len() - suffix.len()];
        }
    }
    for ext in custom_exts {
        let norm = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        if !norm.is_empty() {
            let suffix = format!(".{}", norm);
            if lower.ends_with(&suffix) {
                return &basename[..basename.len() - suffix.len()];
            }
        }
    }
    basename
}

/// Extracts logical photo stem so IMG_0001.DNG, Raw/IMG_0001.DNG, IMG_0001.JPG,
/// IMG_0001.DNG.rrdata, IMG_0001.ARW.pp3, IMG_0001.RAF.arp, and IMG_0001.DNG.xmp
/// all group together as "IMG_0001".
pub fn extract_logical_stem_with_custom(filename: &str, custom_exts: &[String]) -> String {
    let normalized = filename.replace('\\', "/");
    let basename = normalized.rsplit('/').next().unwrap_or(&normalized);
    let base = strip_sidecar_extension(basename, custom_exts);

    if let Some(ext) = Path::new(base).extension().and_then(|s| s.to_str()) {
        if is_media_ext(&ext.to_ascii_lowercase()) {
            let trim_len = base.len() - ext.len() - 1;
            return base[..trim_len].to_string();
        }
    }
    base.to_string()
}

pub fn extract_logical_stem(filename: &str) -> String {
    extract_logical_stem_with_custom(filename, &[])
}

pub fn parse_album_folder_name_with_context(
    folder_name: &str,
    parent_segments: &[String],
) -> (Option<String>, String) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^(\d{4})-?(\d{2})-?(\d{2})[\s_-]+(.+)$").unwrap());
    if let Some(cap) = re.captures(folder_name) {
        let date_prefix = format!("{}-{}-{}", &cap[1], &cap[2], &cap[3]);
        let title = cap[4].trim().to_string();
        return (Some(date_prefix), title);
    }

    static DATE_ONLY_RE: OnceLock<Regex> = OnceLock::new();
    let date_only_re =
        DATE_ONLY_RE.get_or_init(|| Regex::new(r"^(\d{4})-?(\d{2})-?(\d{2})$").unwrap());
    if let Some(cap) = date_only_re.captures(folder_name) {
        let date_prefix = format!("{}-{}-{}", &cap[1], &cap[2], &cap[3]);
        return (Some(date_prefix.clone()), date_prefix);
    }

    // Handle YYYY/MM/DD nested layouts cleanly.
    if parent_segments.len() >= 2
        && folder_name.len() == 2
        && folder_name.chars().all(|c| c.is_ascii_digit())
    {
        let year = &parent_segments[parent_segments.len() - 2];
        let month = &parent_segments[parent_segments.len() - 1];
        if is_four_digit_year(year)
            && month.len() == 2
            && month.chars().all(|c| c.is_ascii_digit())
        {
            if let (Ok(m), Ok(d)) = (month.parse::<u8>(), folder_name.parse::<u8>()) {
                if (1..=12).contains(&m) && (1..=31).contains(&d) {
                    let date_prefix = format!("{}-{}-{}", year, month, folder_name);
                    return (Some(date_prefix.clone()), date_prefix);
                }
            }
        }
    }

    (None, folder_name.to_string())
}

pub fn parse_album_folder_name(folder_name: &str) -> (Option<String>, String) {
    parse_album_folder_name_with_context(folder_name, &[])
}

pub fn is_ignored_filename(name: &str) -> bool {
    name.starts_with('.') || name == "@eaDir" || name == "Thumbs.db" || name == "desktop.ini"
}

#[derive(Debug, Clone)]
pub struct ScannedAlbumFiles {
    pub album_id: String,
    pub root_id: String,
    pub root_label: String,
    pub root_publish_by_default: bool,
    pub year: Option<String>,
    pub folder_name: String,
    pub dir_path: String,
    pub files: Vec<FileEntryMeta>,
    pub total_bytes: u64,
    pub latest_mtime_ms: f64,
}

fn is_album_media_kind(kind: FileKind) -> bool {
    matches!(
        kind,
        FileKind::Raw | FileKind::Jpeg | FileKind::Image | FileKind::Video
    )
}

fn scan_export_subfolder_recursive(
    dir_path: &Path,
    rel_prefix: &str,
    depth: usize,
    custom_exts: &[String],
    rules: &FolderRulesConfig,
    files: &mut Vec<FileEntryMeta>,
    total_bytes: &mut u64,
    latest_mtime_ms: &mut f64,
) {
    if depth > MAX_EXPORT_SUBFOLDER_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir_path) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_ignored_filename(&name) {
            continue;
        }
        if ft.is_dir() {
            if classify_subfolder(&name, rules) == SubfolderRole::Ignored {
                continue;
            }
            let next_prefix = format!("{}/{}", rel_prefix, name);
            scan_export_subfolder_recursive(
                &entry.path(),
                &next_prefix,
                depth + 1,
                custom_exts,
                rules,
                files,
                total_bytes,
                latest_mtime_ms,
            );
        } else if ft.is_file() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let size = meta.len();
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs_f64() * 1000.0)
                .unwrap_or(0.0);
            let rel = format!("{}/{}", rel_prefix, name);
            let kind = classify_file_kind_with_custom(&rel, custom_exts);
            files.push(FileEntryMeta {
                name: rel,
                size,
                mtime_ms,
                kind,
            });
            *total_bytes += size;
            if mtime_ms > *latest_mtime_ms {
                *latest_mtime_ms = mtime_ms;
            }
        }
    }
}

pub fn scan_directory_files_with_rules(
    dir_path: &Path,
    album_id: &str,
    root: &LibraryRoot,
    year: Option<String>,
    folder_name: &str,
    custom_exts: &[String],
    rules: &FolderRulesConfig,
) -> ScannedAlbumFiles {
    let mut files = Vec::new();
    let mut total_bytes = 0u64;
    let mut latest_mtime_ms = 0f64;

    if let Ok(entries) = std::fs::read_dir(dir_path) {
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_ignored_filename(&name) {
                continue;
            }
            if ft.is_file() {
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let size = meta.len();
                let mtime_ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs_f64() * 1000.0)
                    .unwrap_or(0.0);
                let kind = classify_file_kind_with_custom(&name, custom_exts);
                files.push(FileEntryMeta {
                    name,
                    size,
                    mtime_ms,
                    kind,
                });
                total_bytes += size;
                if mtime_ms > latest_mtime_ms {
                    latest_mtime_ms = mtime_ms;
                }
            } else if ft.is_dir() {
                match classify_subfolder(&name, rules) {
                    SubfolderRole::Source => {
                        if let Ok(raw_entries) = std::fs::read_dir(entry.path()) {
                            for raw_entry in raw_entries.flatten() {
                                if !raw_entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                                    continue;
                                }
                                let raw_name =
                                    raw_entry.file_name().to_string_lossy().into_owned();
                                if is_ignored_filename(&raw_name) {
                                    continue;
                                }
                                let Ok(meta) = raw_entry.metadata() else {
                                    continue;
                                };
                                let size = meta.len();
                                let mtime_ms = meta
                                    .modified()
                                    .ok()
                                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                    .map(|d| d.as_secs_f64() * 1000.0)
                                    .unwrap_or(0.0);
                                let rel = format!("{}/{}", name, raw_name);
                                let kind = classify_file_kind_with_custom(&rel, custom_exts);
                                files.push(FileEntryMeta {
                                    name: rel,
                                    size,
                                    mtime_ms,
                                    kind,
                                });
                                total_bytes += size;
                                if mtime_ms > latest_mtime_ms {
                                    latest_mtime_ms = mtime_ms;
                                }
                            }
                        }
                    }
                    SubfolderRole::Export => {
                        scan_export_subfolder_recursive(
                            &entry.path(),
                            &name,
                            1,
                            custom_exts,
                            rules,
                            &mut files,
                            &mut total_bytes,
                            &mut latest_mtime_ms,
                        );
                    }
                    SubfolderRole::Ignored | SubfolderRole::Unknown => {}
                }
            }
        }
    }

    files.sort_by(|a, b| a.name.cmp(&b.name));
    ScannedAlbumFiles {
        album_id: album_id.to_string(),
        root_id: root.id.clone(),
        root_label: root.label.clone(),
        root_publish_by_default: root.publish_by_default,
        year,
        folder_name: folder_name.to_string(),
        dir_path: dir_path.to_string_lossy().into_owned(),
        files,
        total_bytes,
        latest_mtime_ms,
    }
}

pub fn scan_directory_files_with_custom(
    dir_path: &Path,
    album_id: &str,
    root: &LibraryRoot,
    year: Option<String>,
    folder_name: &str,
    custom_exts: &[String],
) -> ScannedAlbumFiles {
    scan_directory_files_with_rules(
        dir_path,
        album_id,
        root,
        year,
        folder_name,
        custom_exts,
        &FolderRulesConfig::default(),
    )
}

pub fn scan_directory_files(
    dir_path: &Path,
    album_id: &str,
    root: &LibraryRoot,
    year: Option<String>,
    folder_name: &str,
) -> ScannedAlbumFiles {
    scan_directory_files_with_custom(dir_path, album_id, root, year, folder_name, &[])
}

fn dir_contains_media_directly(dir: &Path, custom_exts: &[String]) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_ignored_filename(&name) {
            continue;
        }
        if entry.file_type().map(|t| t.is_file()).unwrap_or(false)
            && is_album_media_kind(classify_file_kind_with_custom(&name, custom_exts))
        {
            return true;
        }
    }
    false
}

fn dir_contains_media_recursive(
    dir: &Path,
    depth: usize,
    custom_exts: &[String],
    rules: &FolderRulesConfig,
) -> bool {
    if depth > MAX_EXPORT_SUBFOLDER_DEPTH {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_ignored_filename(&name) {
            continue;
        }
        let is_media_file =
            ft.is_file() && is_album_media_kind(classify_file_kind_with_custom(&name, custom_exts));
        let is_media_dir = ft.is_dir()
            && classify_subfolder(&name, rules) != SubfolderRole::Ignored
            && dir_contains_media_recursive(&entry.path(), depth + 1, custom_exts, rules);
        if is_media_file || is_media_dir {
            return true;
        }
    }
    false
}

fn collect_albums_recursive(
    dir: &Path,
    archive_root: &Path,
    root: &LibraryRoot,
    is_root_container: bool,
    depth_from_archive: usize,
    custom_exts: &[String],
    rules: &FolderRulesConfig,
    out: &mut Vec<(PathBuf, String, LibraryRoot, Option<String>, String)>,
) {
    if depth_from_archive > MAX_ALBUM_DEPTH {
        return;
    }

    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    let mut has_direct_media = false;
    let mut has_owned_subfolder_media = false;
    let mut has_ignored_or_owned_subdirs = false;
    let mut child_dirs: Vec<(PathBuf, String)> = Vec::new();

    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_ignored_filename(&name) || !is_valid_segment(&name) {
            continue;
        }
        if ft.is_file() {
            if is_album_media_kind(classify_file_kind_with_custom(&name, custom_exts)) {
                has_direct_media = true;
            }
        } else if ft.is_dir() {
            match classify_subfolder(&name, rules) {
                SubfolderRole::Source => {
                    has_ignored_or_owned_subdirs = true;
                    if dir_contains_media_directly(&entry.path(), custom_exts) {
                        has_owned_subfolder_media = true;
                    }
                }
                SubfolderRole::Export => {
                    has_ignored_or_owned_subdirs = true;
                    if dir_contains_media_recursive(&entry.path(), 1, custom_exts, rules) {
                        has_owned_subfolder_media = true;
                    }
                }
                SubfolderRole::Ignored => {
                    has_ignored_or_owned_subdirs = true;
                }
                SubfolderRole::Unknown => {
                    child_dirs.push((entry.path(), name));
                }
            }
        }
    }

    let folder_name_opt = dir
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    let is_empty_leaf = !is_root_container
        && child_dirs.is_empty()
        && !has_direct_media
        && !has_owned_subfolder_media
        && !has_ignored_or_owned_subdirs
        && !is_four_digit_year(&folder_name_opt);

    let is_album_dir = if is_root_container {
        // Only treat a named root itself as an album if someone put media files directly in it.
        !root.path.trim().is_empty() && (has_direct_media || has_owned_subfolder_media)
    } else {
        has_direct_media || has_owned_subfolder_media || is_empty_leaf
    };

    if is_album_dir && depth_from_archive >= 1 {
        if let Ok(rel) = dir.strip_prefix(archive_root) {
            let rel_str = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            if let Ok(parsed) = validate_album_id(&rel_str) {
                out.push((
                    dir.to_path_buf(),
                    parsed.normalized_id,
                    root.clone(),
                    parsed.year,
                    parsed.folder_name,
                ));
            }
        }
    }

    // Continue walking unknown child directories so nested shoots inside any parent remain discoverable.
    if depth_from_archive < MAX_ALBUM_DEPTH {
        child_dirs.sort_by(|a, b| a.1.cmp(&b.1));
        for (child_path, _) in child_dirs {
            collect_albums_recursive(
                &child_path,
                archive_root,
                root,
                false,
                depth_from_archive + 1,
                custom_exts,
                rules,
                out,
            );
        }
    }
}

pub fn scan_local_root_with_rules(
    root_dir: &str,
    roots: &[LibraryRoot],
    custom_exts: &[String],
    rules: &FolderRulesConfig,
) -> HashMap<String, ScannedAlbumFiles> {
    if root_dir.trim().is_empty() {
        return HashMap::new();
    }
    let archive_root = Path::new(root_dir);
    let mut album_tasks: Vec<(PathBuf, String, LibraryRoot, Option<String>, String)> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();

    for root in roots {
        let start_dir = if root.path.trim().is_empty() {
            archive_root.to_path_buf()
        } else {
            archive_root.join(root.path.trim())
        };
        if !start_dir.is_dir() {
            continue;
        }
        let start_depth = if root.path.trim().is_empty() { 0 } else { 1 };
        let mut found = Vec::new();
        collect_albums_recursive(
            &start_dir,
            archive_root,
            root,
            true,
            start_depth,
            custom_exts,
            rules,
            &mut found,
        );
        for task in found {
            if seen_ids.insert(task.1.clone()) {
                album_tasks.push(task);
            }
        }
    }

    album_tasks
        .into_par_iter()
        .map(|(dir, album_id, root, year, folder_name)| {
            let scanned = scan_directory_files_with_rules(
                &dir,
                &album_id,
                &root,
                year,
                &folder_name,
                custom_exts,
                rules,
            );
            (album_id, scanned)
        })
        .collect()
}

pub fn scan_local_root_with_custom(
    root_dir: &str,
    roots: &[LibraryRoot],
    custom_exts: &[String],
) -> HashMap<String, ScannedAlbumFiles> {
    scan_local_root_with_rules(root_dir, roots, custom_exts, &FolderRulesConfig::default())
}

pub fn scan_local_root(
    root_dir: &str,
    roots: &[LibraryRoot],
) -> HashMap<String, ScannedAlbumFiles> {
    scan_local_root_with_custom(root_dir, roots, &[])
}

pub fn build_ssh_rsh_arg(config: &AppConfig) -> String {
    let mut parts = vec![
        "ssh".to_string(),
        "-p".to_string(),
        config.cloud_ssh_port.to_string(),
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "ConnectTimeout=6".to_string(),
    ];
    if !config.cloud_ssh_key_path.trim().is_empty() {
        parts.push("-i".to_string());
        parts.push(config.cloud_ssh_key_path.clone());
    }
    parts.join(" ")
}

pub fn quote_remote_shell_path(remote_path: &str) -> String {
    format!("'{}'", remote_path.replace('\'', "'\\''"))
}

pub fn build_cloud_remote_spec(config: &AppConfig, sub_path: &str, trailing_slash: bool) -> String {
    let clean_remote = config.cloud_remote_path.trim_end_matches('/');
    let mut full = if sub_path.is_empty() {
        clean_remote.to_string()
    } else {
        format!("{}/{}", clean_remote, sub_path.trim_start_matches('/'))
    };
    if trailing_slash {
        full.push('/');
    }
    let quoted = quote_remote_shell_path(&full);
    if config.cloud_ssh_user.trim().is_empty() {
        format!("{}:{}", config.cloud_ssh_host, quoted)
    } else {
        format!(
            "{}@{}:{}",
            config.cloud_ssh_user, config.cloud_ssh_host, quoted
        )
    }
}

#[derive(Debug, Clone)]
pub struct CloudScanResult {
    pub reachable: bool,
    pub albums: HashMap<String, ScannedAlbumFiles>,
    pub error: Option<String>,
}

const CLOUD_CACHE_TTL: Duration = Duration::from_secs(30);

struct CachedCloudEntry {
    key: String,
    fetched_at: Instant,
    result: CloudScanResult,
}

struct CloudScanCache {
    // Holding this async mutex across refresh coalesces concurrent callers into 1 SSH scan.
    entry: tokio::sync::Mutex<Option<CachedCloudEntry>>,
    generation: std::sync::atomic::AtomicU64,
}

fn cloud_cache() -> &'static Arc<CloudScanCache> {
    static CACHE: OnceLock<Arc<CloudScanCache>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Arc::new(CloudScanCache {
            entry: tokio::sync::Mutex::new(None),
            generation: std::sync::atomic::AtomicU64::new(0),
        })
    })
}

fn cloud_cache_key(config: &AppConfig) -> String {
    let roots_key: Vec<String> = config
        .roots
        .iter()
        .map(|r| format!("{}:{}:{}:{}", r.id, r.path, r.label, r.publish_by_default))
        .collect();
    let exts = config.editor.sidecar_extensions.join(",");
    let fr = &config.folder_rules;
    let rules_key = format!(
        "s={};e={};i={};x={}",
        fr.source_subfolders.join(","),
        fr.export_subfolders.join(","),
        fr.ignored_subfolders.join(","),
        fr.exclude_exports_from_cloud_sync
    );
    format!(
        "{:?}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        config.cloud_mode,
        config.cloud_local_path,
        config.cloud_ssh_host,
        config.cloud_ssh_port,
        config.cloud_ssh_user,
        config.cloud_remote_path,
        config.cloud_rclone_bin,
        config.cloud_rclone_remote,
        roots_key.join(";"),
        exts,
        rules_key
    )
}

pub fn invalidate_cloud_scan_cache() {
    let cache = cloud_cache();
    cache
        .generation
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if let Ok(mut guard) = cache.entry.try_lock() {
        *guard = None;
    }
}

pub async fn get_cached_cloud_scan(config: &AppConfig, force_refresh: bool) -> CloudScanResult {
    let cache = cloud_cache();
    let key = cloud_cache_key(config);
    let mut guard = cache.entry.lock().await;
    let gen_before = cache.generation.load(std::sync::atomic::Ordering::SeqCst);

    if !force_refresh {
        if let Some(ref entry) = *guard {
            if entry.key == key && entry.fetched_at.elapsed() < CLOUD_CACHE_TTL {
                return entry.result.clone();
            }
        }
    }

    let result = scan_cloud_root(config).await;
    let gen_after = cache.generation.load(std::sync::atomic::Ordering::SeqCst);
    if gen_before == gen_after {
        *guard = Some(CachedCloudEntry {
            key,
            fetched_at: Instant::now(),
            result: result.clone(),
        });
    } else {
        *guard = None;
    }
    result
}

pub async fn scan_cloud_root(config: &AppConfig) -> CloudScanResult {
    if config.cloud_mode == CloudMode::Local {
        if config.cloud_local_path.trim().is_empty() {
            return CloudScanResult {
                reachable: false,
                albums: HashMap::new(),
                error: Some("Cloud local / synced folder path is not configured.".to_string()),
            };
        }
        if !Path::new(&config.cloud_local_path).exists() {
            return CloudScanResult {
                reachable: false,
                albums: HashMap::new(),
                error: Some(format!(
                    "Cloud folder is not accessible: {}",
                    config.cloud_local_path
                )),
            };
        }
        let root = config.cloud_local_path.clone();
        let roots = config.roots.clone();
        let custom_exts = config.editor.sidecar_extensions.clone();
        let rules = config.folder_rules.clone();
        let albums = tokio::task::spawn_blocking(move || {
            scan_local_root_with_rules(&root, &roots, &custom_exts, &rules)
        })
        .await
        .unwrap_or_default();
        return CloudScanResult {
            reachable: true,
            albums,
            error: None,
        };
    }

    if config.cloud_mode == CloudMode::Rclone {
        return crate::rclone::scan_rclone_root(config).await;
    }

    if config.cloud_ssh_host.trim().is_empty() || config.cloud_remote_path.trim().is_empty() {
        return CloudScanResult {
            reachable: false,
            albums: HashMap::new(),
            error: Some("Cloud SSH host or remote path is not configured.".to_string()),
        };
    }

    let remote_spec = build_cloud_remote_spec(config, "", true);
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        Command::new("rsync")
            .env("TZ", "UTC")
            .args([
                "-r",
                "--list-only",
                "-e",
                &build_ssh_rsh_arg(config),
                &remote_spec,
            ])
            .output(),
    )
    .await;

    match output {
        Ok(Ok(out)) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let albums = parse_rsync_list_output_with_rules(
                &stdout,
                &config.cloud_remote_path,
                &config.roots,
                &config.editor.sidecar_extensions,
                &config.folder_rules,
            );
            CloudScanResult {
                reachable: true,
                albums,
                error: None,
            }
        }
        Ok(Ok(out)) => {
            let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
            CloudScanResult {
                reachable: false,
                albums: HashMap::new(),
                error: Some(if msg.is_empty() {
                    format!("rsync exited with {}", out.status)
                } else {
                    msg
                }),
            }
        }
        Ok(Err(err)) => CloudScanResult {
            reachable: false,
            albums: HashMap::new(),
            error: Some(err.to_string()),
        },
        Err(_) => CloudScanResult {
            reachable: false,
            albums: HashMap::new(),
            error: Some("Timed out connecting to remote cloud server over SSH.".to_string()),
        },
    }
}

pub fn parse_rsync_list_output_with_rules(
    stdout: &str,
    remote_root: &str,
    roots: &[LibraryRoot],
    custom_exts: &[String],
    rules: &FolderRulesConfig,
) -> HashMap<String, ScannedAlbumFiles> {
    static LINE_RE: OnceLock<Regex> = OnceLock::new();
    let line_re = LINE_RE.get_or_init(|| {
        Regex::new(r"^([drwxstSTl-]{10})\s+([\d,]+)\s+(\d{4}/\d{2}/\d{2}\s+\d{2}:\d{2}:\d{2})\s+(.+)$")
            .unwrap()
    });
    let clean_root = remote_root.trim_end_matches('/');
    let mut result: HashMap<String, ScannedAlbumFiles> = HashMap::new();

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        let Some(cap) = line_re.captures(line) else {
            continue;
        };
        let perms = &cap[1];
        if !perms.starts_with('-') {
            continue;
        }
        let size = cap[2].replace(',', "").parse::<u64>().unwrap_or(0);
        let date_str = cap[3].replace('/', "-");
        let rel_path = &cap[4];

        let parts: Vec<&str> = rel_path.split('/').collect();
        let Some((album_id_raw, file_name)) = split_remote_file_path(&parts, roots, rules) else {
            continue;
        };

        let Ok(parsed) = validate_album_id(&album_id_raw) else {
            continue;
        };
        let Some(root) = match_album_root(roots, &parsed.normalized_id) else {
            continue;
        };

        let entry = result
            .entry(parsed.normalized_id.clone())
            .or_insert_with(|| ScannedAlbumFiles {
                album_id: parsed.normalized_id.clone(),
                root_id: root.id.clone(),
                root_label: root.label.clone(),
                root_publish_by_default: root.publish_by_default,
                year: parsed.year.clone(),
                folder_name: parsed.folder_name.clone(),
                dir_path: format!("{}/{}", clean_root, parsed.normalized_id),
                files: Vec::new(),
                total_bytes: 0,
                latest_mtime_ms: 0.0,
            });

        let mtime_ms = NaiveDateTime::parse_from_str(&date_str, "%Y-%m-%d %H:%M:%S")
            .map(|dt| dt.and_utc().timestamp_millis() as f64)
            .unwrap_or(0.0);
        let kind = classify_file_kind_with_custom(&file_name, custom_exts);
        entry.files.push(FileEntryMeta {
            name: file_name,
            size,
            mtime_ms,
            kind,
        });
        entry.total_bytes += size;
        if mtime_ms > entry.latest_mtime_ms {
            entry.latest_mtime_ms = mtime_ms;
        }
    }

    result
}

pub fn parse_rsync_list_output_with_custom(
    stdout: &str,
    remote_root: &str,
    roots: &[LibraryRoot],
    custom_exts: &[String],
) -> HashMap<String, ScannedAlbumFiles> {
    parse_rsync_list_output_with_rules(
        stdout,
        remote_root,
        roots,
        custom_exts,
        &FolderRulesConfig::default(),
    )
}

pub fn parse_rsync_list_output(
    stdout: &str,
    remote_root: &str,
    roots: &[LibraryRoot],
) -> HashMap<String, ScannedAlbumFiles> {
    parse_rsync_list_output_with_custom(stdout, remote_root, roots, &[])
}

pub fn build_edited_preview_url(
    album_id: &str,
    photo_id: &str,
    source: &FileEntryMeta,
    sidecar: &FileEntryMeta,
) -> String {
    let rev = format!(
        "{}-{}-{}-{}",
        source.size,
        source.mtime_ms.floor().max(0.0) as u64,
        sidecar.size,
        sidecar.mtime_ms.floor().max(0.0) as u64
    );
    format!(
        "/api/albums/{}/photos/{}/edited-preview?v={}",
        urlencoding::encode(album_id),
        urlencoding::encode(photo_id),
        rev
    )
}

fn export_subfolder_of(rel_file: &str) -> String {
    let normalized = rel_file.replace('\\', "/");
    match normalized.rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    }
}

fn build_export_variant_label(subfolder: &str, matched_suffix: Option<&str>) -> String {
    let base = match subfolder.split_once('/') {
        Some((_, rest)) if !rest.is_empty() => rest.replace('/', " / "),
        _ => subfolder.to_string(),
    };
    if let Some(suf) = matched_suffix {
        let cleaned = suf.trim_start_matches(|c: char| c == '-' || c == '_' || c.is_whitespace());
        if !cleaned.is_empty() {
            return format!("{} · {}", base, cleaned);
        }
    }
    base
}

fn disambiguate_export_labels(exports: &mut [ExportFileEntry]) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for e in exports.iter() {
        *counts.entry(e.variant_label.to_ascii_lowercase()).or_insert(0) += 1;
    }
    for e in exports.iter_mut() {
        if counts
            .get(&e.variant_label.to_ascii_lowercase())
            .copied()
            .unwrap_or(0)
            > 1
        {
            if let Some(ext) = Path::new(&e.file.name).extension().and_then(|s| s.to_str()) {
                e.variant_label = format!("{} ({})", e.variant_label, ext.to_ascii_uppercase());
            }
        }
    }
}

fn make_thumb_url(album_id: &str, rel_name: &str) -> String {
    format!(
        "/api/albums/{}/thumb/{}",
        urlencoding::encode(album_id),
        urlencoding::encode(rel_name)
    )
}

pub fn group_files_into_photo_units_with_rules(
    album_id: &str,
    local_files: &[FileEntryMeta],
    cloud_files: &[FileEntryMeta],
    cloud_readable_locally: bool,
    custom_exts: &[String],
    rules: &FolderRulesConfig,
) -> Vec<PhotoUnit> {
    let local_map: HashMap<&str, &FileEntryMeta> =
        local_files.iter().map(|f| (f.name.as_str(), f)).collect();
    let cloud_map: HashMap<&str, &FileEntryMeta> =
        cloud_files.iter().map(|f| (f.name.as_str(), f)).collect();

    let mut all_names_set: HashSet<&str> = HashSet::new();
    all_names_set.extend(local_map.keys().copied());
    all_names_set.extend(cloud_map.keys().copied());
    let mut all_names: Vec<&str> = all_names_set.into_iter().collect();
    all_names.sort();

    struct GroupEntry<'a> {
        stem: String,
        files: Vec<(&'a FileEntryMeta, bool, bool)>,
    }

    let mut master_groups: HashMap<String, GroupEntry<'_>> = HashMap::new();
    let mut export_candidates: Vec<(&FileEntryMeta, bool, bool)> = Vec::new();

    for name in all_names {
        let local_meta = local_map.get(name).copied();
        let cloud_meta = cloud_map.get(name).copied();
        let Some(meta) = local_meta.or(cloud_meta) else {
            continue;
        };
        if meta.kind == FileKind::Other {
            continue;
        }
        let in_local = local_meta.is_some();
        let in_cloud = cloud_meta.is_some();
        if is_file_in_export_subfolder(name, rules) {
            if matches!(meta.kind, FileKind::Jpeg | FileKind::Image | FileKind::Video) {
                export_candidates.push((meta, in_local, in_cloud));
            }
            continue;
        }
        let stem = extract_logical_stem_with_custom(name, custom_exts);
        let key = stem.to_ascii_lowercase();
        master_groups
            .entry(key)
            .or_insert_with(|| GroupEntry {
                stem,
                files: Vec::new(),
            })
            .files
            .push((meta, in_local, in_cloud));
    }

    let mut units_by_key: HashMap<String, PhotoUnit> = HashMap::new();
    for (key, grp) in master_groups {
        let mut raw_file = None;
        let mut jpeg_file = None;
        let mut other_image_file = None;
        let mut video_file = None;
        let mut edit_sidecar_file = None;
        let mut xmp_file = None;
        let mut total_bytes = 0u64;
        let mut mtime_ms = 0f64;
        let mut any_local = false;
        let mut any_cloud = false;

        for (f, in_local, in_cloud) in grp.files {
            if in_local {
                any_local = true;
            }
            if in_cloud {
                any_cloud = true;
            }
            total_bytes += f.size;
            if f.mtime_ms > mtime_ms {
                mtime_ms = f.mtime_ms;
            }
            match f.kind {
                FileKind::Raw if raw_file.is_none() => raw_file = Some(f.clone()),
                FileKind::Jpeg if jpeg_file.is_none() => jpeg_file = Some(f.clone()),
                FileKind::Image if other_image_file.is_none() => other_image_file = Some(f.clone()),
                FileKind::Video if video_file.is_none() => video_file = Some(f.clone()),
                FileKind::EditSidecar if edit_sidecar_file.is_none() => {
                    edit_sidecar_file = Some(f.clone())
                }
                FileKind::Xmp if xmp_file.is_none() => xmp_file = Some(f.clone()),
                _ => {}
            }
        }

        if raw_file.is_none()
            && jpeg_file.is_none()
            && other_image_file.is_none()
            && video_file.is_none()
        {
            continue;
        }

        let preview_source = jpeg_file
            .as_ref()
            .or(other_image_file.as_ref())
            .or(raw_file.as_ref())
            .or(video_file.as_ref());
        let can_serve_thumb =
            preview_source.is_some() && (any_local || (cloud_readable_locally && any_cloud));
        let location = if any_local && any_cloud {
            PhotoLocation::Both
        } else if any_local {
            PhotoLocation::Local
        } else {
            PhotoLocation::Cloud
        };

        let thumbnail_url = if can_serve_thumb {
            preview_source.map(|src| make_thumb_url(album_id, &src.name))
        } else {
            None
        };

        let edit_sidecar_editor = edit_sidecar_file
            .as_ref()
            .and_then(|sc| detect_sidecar_editor_by_ext(&sc.name, custom_exts));

        let edit_source = resolve_edit_source_from_parts(
            raw_file.as_ref(),
            jpeg_file.as_ref(),
            other_image_file.as_ref(),
            edit_sidecar_file.as_ref(),
        );
        let edited_thumbnail_url = if can_serve_thumb {
            match (edit_sidecar_file.as_ref(), edit_source) {
                (Some(sc), Some(src)) => {
                    Some(build_edited_preview_url(album_id, &grp.stem, src, sc))
                }
                _ => None,
            }
        } else {
            None
        };

        let has_edits = edit_sidecar_file.is_some();
        units_by_key.insert(
            key,
            PhotoUnit {
                id: grp.stem.clone(),
                album_id: album_id.to_string(),
                display_name: grp.stem,
                raw_file,
                jpeg_file,
                other_image_file,
                video_file,
                edit_sidecar_file,
                edit_sidecar_editor,
                xmp_file,
                exports: Vec::new(),
                is_standalone_export: false,
                export_subfolder: None,
                has_edits,
                total_bytes,
                captured_at: None,
                mtime_ms,
                xmp: None,
                exif: None,
                location,
                thumbnail_url,
                edited_thumbnail_url,
                edited_preview_cached: false,
                proxy_cached: false,
                date_overridden: false,
            },
        );
    }

    // Sort master keys deterministically by descending length then lexicographically for prefix matching.
    let mut master_keys_desc: Vec<String> = units_by_key.keys().cloned().collect();
    master_keys_desc.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));

    let mut unmatched_groups: HashMap<String, GroupEntry<'_>> = HashMap::new();

    for (meta, in_local, in_cloud) in export_candidates {
        let export_stem = extract_logical_stem_with_custom(&meta.name, custom_exts);
        let export_stem_lower = export_stem.to_ascii_lowercase();
        let subfolder = export_subfolder_of(&meta.name);
        let location = if in_local && in_cloud {
            PhotoLocation::Both
        } else if in_local {
            PhotoLocation::Local
        } else {
            PhotoLocation::Cloud
        };
        let thumb_url = if in_local || (cloud_readable_locally && in_cloud) {
            Some(make_thumb_url(album_id, &meta.name))
        } else {
            None
        };

        let matched: Option<(String, Option<&str>)> = if units_by_key.contains_key(&export_stem_lower)
        {
            Some((export_stem_lower.clone(), None))
        } else {
            master_keys_desc.iter().find_map(|k| {
                if k.len() >= 2 && export_stem_lower.starts_with(k.as_str()) {
                    let rest = &export_stem[k.len()..];
                    if matches!(rest.chars().next(), Some('-' | '_' | ' ' | '(')) {
                        return Some((k.clone(), Some(rest)));
                    }
                }
                None
            })
        };

        if let Some((target_key, suffix)) = matched {
            if let Some(unit) = units_by_key.get_mut(&target_key) {
                let variant_label = build_export_variant_label(&subfolder, suffix);
                unit.exports.push(ExportFileEntry {
                    file: meta.clone(),
                    subfolder,
                    variant_label,
                    location,
                    thumbnail_url: thumb_url,
                });
                unit.total_bytes += meta.size;
                if meta.mtime_ms > unit.mtime_ms {
                    unit.mtime_ms = meta.mtime_ms;
                }
            }
        } else {
            unmatched_groups
                .entry(export_stem_lower)
                .or_insert_with(|| GroupEntry {
                    stem: export_stem,
                    files: Vec::new(),
                })
                .files
                .push((meta, in_local, in_cloud));
        }
    }

    let mut units: Vec<PhotoUnit> = units_by_key.into_values().collect();

    // Build standalone PhotoUnits for unmatched export files (e.g. stitched panoramas or export-only albums).
    for grp in unmatched_groups.into_values() {
        let mut jpeg_file = None;
        let mut other_image_file = None;
        let mut video_file = None;
        let mut total_bytes = 0u64;
        let mut mtime_ms = 0f64;
        let mut any_local = false;
        let mut any_cloud = false;
        let mut exports = Vec::new();
        let mut primary_subfolder: Option<String> = None;

        for (f, in_local, in_cloud) in grp.files {
            if in_local {
                any_local = true;
            }
            if in_cloud {
                any_cloud = true;
            }
            total_bytes += f.size;
            if f.mtime_ms > mtime_ms {
                mtime_ms = f.mtime_ms;
            }
            let subfolder = export_subfolder_of(&f.name);
            if primary_subfolder.is_none() && !subfolder.is_empty() {
                primary_subfolder = Some(subfolder.clone());
            }
            let loc = if in_local && in_cloud {
                PhotoLocation::Both
            } else if in_local {
                PhotoLocation::Local
            } else {
                PhotoLocation::Cloud
            };
            let thumb = if in_local || (cloud_readable_locally && in_cloud) {
                Some(make_thumb_url(album_id, &f.name))
            } else {
                None
            };
            let variant_label = build_export_variant_label(&subfolder, None);
            exports.push(ExportFileEntry {
                file: f.clone(),
                subfolder,
                variant_label,
                location: loc,
                thumbnail_url: thumb,
            });
            match f.kind {
                FileKind::Jpeg if jpeg_file.is_none() => jpeg_file = Some(f.clone()),
                FileKind::Image if other_image_file.is_none() => other_image_file = Some(f.clone()),
                FileKind::Video if video_file.is_none() => video_file = Some(f.clone()),
                _ => {}
            }
        }

        let preview_source = jpeg_file
            .as_ref()
            .or(other_image_file.as_ref())
            .or(video_file.as_ref());
        let can_serve_thumb =
            preview_source.is_some() && (any_local || (cloud_readable_locally && any_cloud));
        let location = if any_local && any_cloud {
            PhotoLocation::Both
        } else if any_local {
            PhotoLocation::Local
        } else {
            PhotoLocation::Cloud
        };
        let thumbnail_url = if can_serve_thumb {
            preview_source.map(|src| make_thumb_url(album_id, &src.name))
        } else {
            None
        };

        exports.sort_by(|a, b| a.subfolder.cmp(&b.subfolder).then_with(|| a.file.name.cmp(&b.file.name)));
        disambiguate_export_labels(&mut exports);

        units.push(PhotoUnit {
            id: grp.stem.clone(),
            album_id: album_id.to_string(),
            display_name: grp.stem,
            raw_file: None,
            jpeg_file,
            other_image_file,
            video_file,
            edit_sidecar_file: None,
            edit_sidecar_editor: None,
            xmp_file: None,
            exports,
            is_standalone_export: true,
            export_subfolder: primary_subfolder,
            has_edits: false,
            total_bytes,
            captured_at: None,
            mtime_ms,
            xmp: None,
            exif: None,
            location,
            thumbnail_url,
            edited_thumbnail_url: None,
            edited_preview_cached: false,
            proxy_cached: false,
            date_overridden: false,
        });
    }

    for unit in &mut units {
        if !unit.is_standalone_export && !unit.exports.is_empty() {
            unit.exports
                .sort_by(|a, b| a.subfolder.cmp(&b.subfolder).then_with(|| a.file.name.cmp(&b.file.name)));
            disambiguate_export_labels(&mut unit.exports);
        }
    }

    units.sort_by(|a, b| a.display_name.cmp(&b.display_name));
    units
}

pub fn group_files_into_photo_units_with_custom(
    album_id: &str,
    local_files: &[FileEntryMeta],
    cloud_files: &[FileEntryMeta],
    cloud_readable_locally: bool,
    custom_exts: &[String],
) -> Vec<PhotoUnit> {
    group_files_into_photo_units_with_rules(
        album_id,
        local_files,
        cloud_files,
        cloud_readable_locally,
        custom_exts,
        &FolderRulesConfig::default(),
    )
}

pub fn group_files_into_photo_units(
    album_id: &str,
    local_files: &[FileEntryMeta],
    cloud_files: &[FileEntryMeta],
    cloud_readable_locally: bool,
) -> Vec<PhotoUnit> {
    group_files_into_photo_units_with_custom(
        album_id,
        local_files,
        cloud_files,
        cloud_readable_locally,
        &[],
    )
}

fn filter_files_for_sync(
    files: &[FileEntryMeta],
    rules: &FolderRulesConfig,
) -> Vec<FileEntryMeta> {
    if !rules.exclude_exports_from_cloud_sync {
        return files.to_vec();
    }
    files
        .iter()
        .filter(|f| !is_file_in_export_subfolder(&f.name, rules))
        .cloned()
        .collect()
}

fn build_album_summary_for_pair(
    album_id: &str,
    local: Option<&ScannedAlbumFiles>,
    cloud: Option<&ScannedAlbumFiles>,
    cloud_reachable: bool,
    units: &[PhotoUnit],
    baseline: Option<&AlbumSyncBaseline>,
    config: &AppConfig,
    cover_photo_id: Option<&str>,
) -> Option<AlbumSummary> {
    let meta = local.or(cloud)?;
    let has_local = local.is_some();
    let has_cloud = cloud.is_some();
    let rules = &config.folder_rules;
    let editor_kind = config.editor.kind;

    let local_sync_files = filter_files_for_sync(
        local.map(|l| l.files.as_slice()).unwrap_or(&[]),
        rules,
    );
    let cloud_sync_files = filter_files_for_sync(
        cloud.map(|n| n.files.as_slice()).unwrap_or(&[]),
        rules,
    );

    let (sync_status, has_pending_changes, sync_breakdown) = if !cloud_reachable {
        (
            if has_local {
                AlbumSyncStatus::CloudUnreachable
            } else {
                AlbumSyncStatus::CloudOnly
            },
            false,
            None,
        )
    } else if has_local && !has_cloud {
        let (_, breakdown) = summarize_album_sync(&local_sync_files, &[], baseline);
        (AlbumSyncStatus::LocalOnly, true, Some(breakdown))
    } else if !has_local && has_cloud {
        let (_, breakdown) = summarize_album_sync(&[], &cloud_sync_files, baseline);
        (AlbumSyncStatus::CloudOnly, false, Some(breakdown))
    } else {
        let (st, breakdown) = summarize_album_sync(&local_sync_files, &cloud_sync_files, baseline);
        let pending = matches!(
            st,
            AlbumSyncStatus::LocalOnly
                | AlbumSyncStatus::LocalAhead
                | AlbumSyncStatus::CloudAhead
                | AlbumSyncStatus::Conflict
        );
        (st, pending, Some(breakdown))
    };

    let readable_cover_dir = local
        .map(|l| Path::new(&l.dir_path))
        .or_else(|| cloud.map(|n| Path::new(&n.dir_path)));

    let resolve_unit_cover = |u: &PhotoUnit| -> Option<String> {
        if let (Some(dir), Some(edited_url), Some(sc), Some(src)) = (
            readable_cover_dir,
            u.edited_thumbnail_url.as_ref(),
            u.edit_sidecar_file.as_ref(),
            resolve_edit_source(u),
        ) {
            let src_path = dir.join(&src.name);
            let sc_path = dir.join(&sc.name);
            if src_path.is_file()
                && sc_path.is_file()
                && is_edited_thumbnail_cached(
                    editor_kind,
                    &src_path,
                    &sc_path,
                    ThumbnailVariant::Grid,
                )
            {
                return Some(format!("{}&variant=grid", edited_url));
            }
        }
        u.thumbnail_url.clone()
    };

    let mut cover_thumbnails: Vec<String> = Vec::new();
    let mut seen_cover_ids: HashSet<&str> = HashSet::new();
    if let Some(cid) = cover_photo_id {
        if let Some(unit) = units.iter().find(|u| u.id == cid && u.thumbnail_url.is_some()) {
            if let Some(url) = resolve_unit_cover(unit) {
                cover_thumbnails.push(url);
                seen_cover_ids.insert(unit.id.as_str());
            }
        }
    }
    for u in units.iter().filter(|u| u.thumbnail_url.is_some()) {
        if cover_thumbnails.len() >= 4 {
            break;
        }
        if seen_cover_ids.contains(u.id.as_str()) {
            continue;
        }
        if let Some(url) = resolve_unit_cover(u) {
            cover_thumbnails.push(url);
            seen_cover_ids.insert(u.id.as_str());
        }
    }

    if cover_thumbnails.is_empty() {
        let cached_indices = cache_db::list_album_cover_indices(album_id);
        let encoded_id = urlencoding::encode(album_id);
        for idx in cached_indices {
            cover_thumbnails.push(format!("/api/albums/{}/cover/{}", encoded_id, idx));
        }
    }

    let parent_segments = extract_parent_segments(&config.roots, album_id);
    let (date_prefix, title) =
        parse_album_folder_name_with_context(&meta.folder_name, &parent_segments);

    let mut export_subfolders_set: BTreeSet<String> = BTreeSet::new();
    let mut seen_export_files: HashSet<&str> = HashSet::new();
    for f in local
        .map(|l| l.files.as_slice())
        .unwrap_or(&[])
        .iter()
        .chain(cloud.map(|c| c.files.as_slice()).unwrap_or(&[]).iter())
    {
        if is_file_in_export_subfolder(&f.name, rules)
            && is_album_media_kind(f.kind)
            && seen_export_files.insert(f.name.as_str())
        {
            let sub = export_subfolder_of(&f.name);
            if !sub.is_empty() {
                export_subfolders_set.insert(sub);
            }
        }
    }
    let export_count = seen_export_files.len();
    let export_subfolders: Vec<String> = export_subfolders_set.into_iter().collect();

    Some(AlbumSummary {
        id: album_id.to_string(),
        root_id: meta.root_id.clone(),
        root_label: meta.root_label.clone(),
        root_publish_by_default: meta.root_publish_by_default,
        parent_segments,
        year: meta.year.clone(),
        folder_name: meta.folder_name.clone(),
        date_prefix,
        title,
        sync_status,
        has_local,
        has_cloud,
        local_photo_count: units.len(),
        local_file_count: local.map(|l| l.files.len()).unwrap_or(0),
        local_bytes: local.map(|l| l.total_bytes).unwrap_or(0),
        cloud_file_count: cloud.map(|n| n.files.len()).unwrap_or(0),
        cloud_bytes: cloud.map(|n| n.total_bytes).unwrap_or(0),
        raw_count: units.iter().filter(|u| u.raw_file.is_some()).count(),
        jpeg_count: units
            .iter()
            .filter(|u| u.jpeg_file.is_some() || u.other_image_file.is_some())
            .count(),
        video_count: units.iter().filter(|u| u.video_file.is_some()).count(),
        edited_count: units.iter().filter(|u| u.has_edits).count(),
        export_count,
        export_subfolders,
        latest_mtime_ms: local
            .map(|l| l.latest_mtime_ms)
            .unwrap_or(0.0)
            .max(cloud.map(|n| n.latest_mtime_ms).unwrap_or(0.0)),
        cover_thumbnails,
        cover_photo_id: cover_photo_id.map(|s| s.to_string()),
        has_pending_changes,
        sync_breakdown,
        local_path: local.map(|l| l.dir_path.clone()),
        cloud_path: cloud.map(|n| n.dir_path.clone()),
    })
}

pub fn list_merged_albums_from_scans(
    config: &AppConfig,
    local_albums: &HashMap<String, ScannedAlbumFiles>,
    cloud_scan: &CloudScanResult,
) -> MergedAlbumsResponse {
    let mut all_ids: HashSet<String> = HashSet::new();
    all_ids.extend(local_albums.keys().cloned());
    all_ids.extend(cloud_scan.albums.keys().cloned());

    let cloud_readable_locally = config.cloud_mode == CloudMode::Local && cloud_scan.reachable;
    let baselines = get_all_baselines_for_cloud(config);
    let album_covers = load_album_covers(&config.local_root);
    let custom_exts = &config.editor.sidecar_extensions;
    let mut summaries = Vec::new();

    for album_id in all_ids {
        let local = local_albums.get(&album_id);
        let cloud = cloud_scan.albums.get(&album_id);
        let units = group_files_into_photo_units_with_rules(
            &album_id,
            local.map(|l| l.files.as_slice()).unwrap_or(&[]),
            cloud.map(|n| n.files.as_slice()).unwrap_or(&[]),
            cloud_readable_locally,
            custom_exts,
            &config.folder_rules,
        );
        if let Some(summary) = build_album_summary_for_pair(
            &album_id,
            local,
            cloud,
            cloud_scan.reachable,
            &units,
            baselines.get(&album_id),
            config,
            album_covers.get(&album_id).map(|s| s.as_str()),
        ) {
            summaries.push(summary);
        }
    }

    summaries.sort_by(|a, b| {
        let ka = format!("{}/{}", a.year.as_deref().unwrap_or("0000"), a.folder_name);
        let kb = format!("{}/{}", b.year.as_deref().unwrap_or("0000"), b.folder_name);
        kb.cmp(&ka)
    });

    MergedAlbumsResponse {
        albums: summaries,
        cloud_reachable: cloud_scan.reachable,
        cloud_error: cloud_scan.error.clone(),
    }
}

pub async fn list_merged_albums_with_refresh(
    config: &AppConfig,
    force_refresh: bool,
) -> MergedAlbumsResponse {
    let local_root = config.local_root.clone();
    let roots = config.roots.clone();
    let custom_exts = config.editor.sidecar_extensions.clone();
    let rules = config.folder_rules.clone();
    let local_future = tokio::task::spawn_blocking(move || {
        scan_local_root_with_rules(&local_root, &roots, &custom_exts, &rules)
    });
    let (local_res, cloud_scan) =
        tokio::join!(local_future, get_cached_cloud_scan(config, force_refresh));
    let local_albums = local_res.unwrap_or_default();
    list_merged_albums_from_scans(config, &local_albums, &cloud_scan)
}

pub async fn list_merged_albums(config: &AppConfig) -> MergedAlbumsResponse {
    list_merged_albums_with_refresh(config, false).await
}

pub fn hydrate_photo_units(dir: &Path, units: Vec<PhotoUnit>, editor_kind: EditorKind) -> Vec<PhotoUnit> {
    units
        .into_par_iter()
        .map(|mut unit| {
            let xmp_raw = unit
                .xmp_file
                .as_ref()
                .and_then(|f| std::fs::read_to_string(dir.join(&f.name)).ok());
            let xmp_meta = xmp_raw
                .as_deref()
                .map(crate::xmp::parse_xmp_content)
                .or_else(|| {
                    unit.xmp_file
                        .as_ref()
                        .and_then(|f| read_xmp_file(&dir.join(&f.name)))
                });

            // Detect Darktable edits embedded inside .xmp when no separate edit sidecar exists.
            if unit.edit_sidecar_file.is_none() {
                if let (Some(ref raw), Some(ref xmp_file)) = (&xmp_raw, &unit.xmp_file) {
                    if xmp_has_darktable_edits(raw) {
                        unit.edit_sidecar_file = Some(xmp_file.clone());
                        unit.edit_sidecar_editor = Some(EditorKind::Darktable);
                        unit.has_edits = true;
                        if unit.thumbnail_url.is_some() {
                            if let Some(src) = resolve_edit_source(&unit) {
                                unit.edited_thumbnail_url = Some(build_edited_preview_url(
                                    &unit.album_id,
                                    &unit.id,
                                    src,
                                    xmp_file,
                                ));
                            }
                        }
                    }
                }
            }

            let rrdata_meta = if unit.edit_sidecar_editor == Some(EditorKind::RapidRaw) {
                unit.edit_sidecar_file
                    .as_ref()
                    .and_then(|f| read_rrdata_metadata(&dir.join(&f.name)))
            } else {
                None
            };
            let prefer_rrdata = match (&unit.edit_sidecar_file, &unit.xmp_file) {
                (Some(sc), Some(x)) if unit.edit_sidecar_editor == Some(EditorKind::RapidRaw) => {
                    sc.mtime_ms > x.mtime_ms
                }
                _ => false,
            };
            let mut merged_meta = merge_sidecar_metadata(xmp_meta, rrdata_meta, prefer_rrdata);
            if merged_meta.is_none() {
                if let Some(src) = unit
                    .jpeg_file
                    .as_ref()
                    .or(unit.raw_file.as_ref())
                    .or(unit.other_image_file.as_ref())
                {
                    merged_meta = crate::xmp::read_embedded_xmp_metadata(&dir.join(&src.name));
                }
            }
            unit.xmp = merged_meta;

            unit.edited_preview_cached = match (
                unit.edit_sidecar_file.as_ref(),
                resolve_edit_source(&unit),
            ) {
                (Some(sc), Some(src)) => {
                    let src_path = dir.join(&src.name);
                    let sc_path = dir.join(&sc.name);
                    src_path.is_file()
                        && sc_path.is_file()
                        && is_edited_thumbnail_cached(
                            editor_kind,
                            &src_path,
                            &sc_path,
                            ThumbnailVariant::Preview,
                        )
                        && is_edited_thumbnail_cached(
                            editor_kind,
                            &src_path,
                            &sc_path,
                            ThumbnailVariant::Grid,
                        )
                }
                _ => false,
            };

            let exif_source = unit
                .jpeg_file
                .as_ref()
                .or(unit.raw_file.as_ref())
                .or(unit.other_image_file.as_ref());
            if let Some(src) = exif_source {
                let exif = read_exif_summary(&dir.join(&src.name), src.size, src.mtime_ms);
                if let Some(ref cap) = exif.captured_at {
                    unit.captured_at = Some(cap.clone());
                }
                unit.exif = Some(exif);
            }
            if let Some(dc) = unit
                .xmp
                .as_ref()
                .and_then(|m| m.date_created.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                unit.captured_at = Some(dc.to_string());
                unit.date_overridden = true;
            }
            unit
        })
        .collect()
}

pub fn build_album_detail_from_scans(
    config: &AppConfig,
    album_id: &str,
    local_albums: &HashMap<String, ScannedAlbumFiles>,
    cloud_scan: &CloudScanResult,
) -> Result<Option<AlbumDetail>> {
    let parsed = validate_album_id(album_id)?;
    let local = local_albums.get(&parsed.normalized_id);
    let cloud = cloud_scan.albums.get(&parsed.normalized_id);
    if local.is_none() && cloud.is_none() {
        return Ok(None);
    }

    let cloud_readable_locally = config.cloud_mode == CloudMode::Local
        && cloud_scan.reachable
        && !config.cloud_local_path.trim().is_empty();
    let local_files = local.map(|s| s.files.as_slice()).unwrap_or(&[]);
    let cloud_files = cloud.map(|s| s.files.as_slice()).unwrap_or(&[]);

    let mut units = group_files_into_photo_units_with_rules(
        &parsed.normalized_id,
        local_files,
        cloud_files,
        cloud_readable_locally,
        &config.editor.sidecar_extensions,
        &config.folder_rules,
    );

    let readable_dir = if let Some(l) = local {
        Some(Path::new(&l.dir_path).to_path_buf())
    } else if cloud_readable_locally {
        cloud.map(|n| Path::new(&n.dir_path).to_path_buf())
    } else {
        None
    };

    if let Some(dir) = readable_dir {
        units = hydrate_photo_units(&dir, units, config.editor.kind);
    } else {
        // Hydrate offloaded cloud-only units from redb offline proxies and metadata cache.
        let encoded_album = urlencoding::encode(&parsed.normalized_id);
        for unit in &mut units {
            if unit.thumbnail_url.is_none()
                && cache_db::has_photo_proxy(&parsed.normalized_id, &unit.id, "grid")
            {
                unit.thumbnail_url = Some(format!(
                    "/api/albums/{}/proxies/{}",
                    encoded_album,
                    urlencoding::encode(&unit.id)
                ));
                unit.proxy_cached = true;
            }
            if let Some(meta_bytes) =
                cache_db::get_offline_photo_meta(&parsed.normalized_id, &unit.id)
            {
                if let Ok(meta) =
                    serde_json::from_slice::<crate::models::OfflinePhotoMeta>(&meta_bytes)
                {
                    if unit.xmp.is_none() {
                        unit.xmp = meta.xmp;
                    }
                    if unit.exif.is_none() {
                        unit.exif = meta.exif;
                    }
                    if unit.captured_at.is_none() {
                        unit.captured_at = meta.captured_at;
                    }
                }
            }
        }
    }

    let baseline = get_album_baseline(config, &parsed.normalized_id);
    let album_covers = load_album_covers(&config.local_root);
    let Some(summary) = build_album_summary_for_pair(
        &parsed.normalized_id,
        local,
        cloud,
        cloud_scan.reachable,
        &units,
        baseline.as_ref(),
        config,
        album_covers.get(&parsed.normalized_id).map(|s| s.as_str()),
    ) else {
        return Ok(None);
    };

    Ok(Some(AlbumDetail {
        summary,
        photos: units,
        editor_cli: check_editor_cli(&config.editor),
    }))
}

pub async fn get_album_detail(config: &AppConfig, album_id: &str) -> Result<Option<AlbumDetail>> {
    let parsed = validate_album_id(album_id)?;
    let root = match_album_root(&config.roots, &parsed.normalized_id)
        .cloned()
        .unwrap_or_else(|| LibraryRoot {
            id: "unknown".to_string(),
            path: String::new(),
            label: "Archive".to_string(),
            icon: "folder".to_string(),
            publish_by_default: true,
        });
    let local_dir = resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?;
    let norm_id_for_local = parsed.normalized_id.clone();
    let year = parsed.year.clone();
    let folder_name = parsed.folder_name.clone();
    let custom_exts = config.editor.sidecar_extensions.clone();
    let rules = config.folder_rules.clone();

    let local_future = tokio::task::spawn_blocking(move || {
        if local_dir.is_dir() {
            Some(scan_directory_files_with_rules(
                &local_dir,
                &norm_id_for_local,
                &root,
                year,
                &folder_name,
                &custom_exts,
                &rules,
            ))
        } else {
            None
        }
    });
    let (local_res, cloud_scan) = tokio::join!(local_future, get_cached_cloud_scan(config, false));
    let local_scanned = local_res.unwrap_or(None);

    let mut local_map = HashMap::new();
    if let Some(s) = local_scanned {
        local_map.insert(parsed.normalized_id.clone(), s);
    }

    let cfg_owned = config.clone();
    let norm_id = parsed.normalized_id;
    tokio::task::spawn_blocking(move || {
        build_album_detail_from_scans(&cfg_owned, &norm_id, &local_map, &cloud_scan)
    })
    .await
    .map_err(|e| anyhow!("{}", e))?
}

/// Fast single-photo edit pair resolver.
/// Scans only filenames matching `photo_id` inside the album directory (and configured
/// immediate source subfolders) without touching the cloud scan cache or reading EXIF/XMP
/// for unrelated photos in the album.
pub fn resolve_photo_edit_pair_fast(
    config: &AppConfig,
    album_id: &str,
    photo_id: &str,
) -> Result<Option<(PathBuf, PathBuf)>> {
    let parsed = validate_album_id(album_id)?;
    let custom_exts = &config.editor.sidecar_extensions;
    let rules = &config.folder_rules;

    let mut candidate_dirs: Vec<PathBuf> = Vec::new();
    if let Ok(local_dir) = resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)
    {
        if local_dir.is_dir() {
            candidate_dirs.push(local_dir);
        }
    }
    if config.cloud_mode == CloudMode::Local && !config.cloud_local_path.trim().is_empty() {
        if let Ok(cloud_dir) =
            resolve_album_path(Path::new(&config.cloud_local_path), &parsed.normalized_id)
        {
            if cloud_dir.is_dir() && !candidate_dirs.contains(&cloud_dir) {
                candidate_dirs.push(cloud_dir);
            }
        }
    }

    for album_dir in candidate_dirs {
        let mut raw_file: Option<FileEntryMeta> = None;
        let mut jpeg_file: Option<FileEntryMeta> = None;
        let mut other_image_file: Option<FileEntryMeta> = None;
        let mut edit_sidecar_file: Option<FileEntryMeta> = None;
        let mut xmp_file: Option<FileEntryMeta> = None;

        let mut visit_file = |rel_name: String, path: &Path| {
            let stem = extract_logical_stem_with_custom(&rel_name, custom_exts);
            if !stem.eq_ignore_ascii_case(photo_id) {
                return;
            }
            let kind = classify_file_kind_with_custom(&rel_name, custom_exts);
            let size = path.metadata().map(|m| m.len()).unwrap_or(0);
            let mtime_ms = path
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs_f64() * 1000.0)
                .unwrap_or(0.0);
            let meta = FileEntryMeta {
                name: rel_name,
                size,
                mtime_ms,
                kind,
            };
            match kind {
                FileKind::Raw if raw_file.is_none() => raw_file = Some(meta),
                FileKind::Jpeg if jpeg_file.is_none() => jpeg_file = Some(meta),
                FileKind::Image if other_image_file.is_none() => other_image_file = Some(meta),
                FileKind::EditSidecar if edit_sidecar_file.is_none() => {
                    edit_sidecar_file = Some(meta)
                }
                FileKind::Xmp if xmp_file.is_none() => xmp_file = Some(meta),
                _ => {}
            }
        };

        if let Ok(entries) = std::fs::read_dir(&album_dir) {
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                if is_ignored_filename(&name) {
                    continue;
                }
                if ft.is_file() {
                    visit_file(name, &entry.path());
                } else if ft.is_dir() && classify_subfolder(&name, rules) == SubfolderRole::Source {
                    if let Ok(sub_entries) = std::fs::read_dir(entry.path()) {
                        for sub in sub_entries.flatten() {
                            if !sub.file_type().map(|t| t.is_file()).unwrap_or(false) {
                                continue;
                            }
                            let sub_name = sub.file_name().to_string_lossy().into_owned();
                            if is_ignored_filename(&sub_name) {
                                continue;
                            }
                            visit_file(format!("{}/{}", name, sub_name), &sub.path());
                        }
                    }
                }
            }
        }

        if edit_sidecar_file.is_none() {
            if let Some(ref xf) = xmp_file {
                if let Ok(xmp_abs) =
                    crate::config::resolve_safe_album_file(&album_dir, &xf.name)
                {
                    if let Ok(raw) = std::fs::read_to_string(&xmp_abs) {
                        if xmp_has_darktable_edits(&raw) {
                            edit_sidecar_file = Some(xf.clone());
                        }
                    }
                }
            }
        }

        if let (Some(sc_meta), Some(src_meta)) = (
            edit_sidecar_file.as_ref(),
            resolve_edit_source_from_parts(
                raw_file.as_ref(),
                jpeg_file.as_ref(),
                other_image_file.as_ref(),
                edit_sidecar_file.as_ref(),
            ),
        ) {
            if let (Ok(src_path), Ok(sc_path)) = (
                crate::config::resolve_safe_album_file(&album_dir, &src_meta.name),
                crate::config::resolve_safe_album_file(&album_dir, &sc_meta.name),
            ) {
                if src_path.is_file() && sc_path.is_file() {
                    return Ok(Some((src_path, sc_path)));
                }
            }
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_logical_stems_across_editors() {
        assert_eq!(extract_logical_stem("L1004210.DNG"), "L1004210");
        assert_eq!(extract_logical_stem("Raw/R0001323.DNG"), "R0001323");
        assert_eq!(extract_logical_stem("L1004210.JPG"), "L1004210");
        assert_eq!(extract_logical_stem("L1004210.DNG.rrdata"), "L1004210");
        assert_eq!(extract_logical_stem("Raw/R0001323.DNG.rrdata"), "R0001323");
        assert_eq!(extract_logical_stem("L1004210.ARW.pp3"), "L1004210");
        assert_eq!(extract_logical_stem("L1004210.RAF.arp"), "L1004210");
        assert_eq!(extract_logical_stem("L1004210.CR3.dop"), "L1004210");
        assert_eq!(extract_logical_stem("L1004210.rrdata"), "L1004210");
        assert_eq!(extract_logical_stem("L1004210.DNG.xmp"), "L1004210");
        assert_eq!(extract_logical_stem("L1004210.xmp"), "L1004210");
    }

    #[test]
    fn parses_album_folder_names() {
        assert_eq!(
            parse_album_folder_name("20260821 Mountain Ridge"),
            (Some("2026-08-21".to_string()), "Mountain Ridge".to_string())
        );
        assert_eq!(
            parse_album_folder_name("2026-09-04 Studio Session"),
            (Some("2026-09-04".to_string()), "Studio Session".to_string())
        );
        assert_eq!(
            parse_album_folder_name("Portra 400 City Walk"),
            (None, "Portra 400 City Walk".to_string())
        );
    }

    #[test]
    fn parses_rsync_list_only_output_at_arbitrary_depths() {
        let sample = [
            "-rw-r--r--     24,100,000 2026/08/21 17:12:00 Personal/2026/20260821 Ridge/L1004210.JPG",
            "-rw-r--r--     32,000,000 2026/08/21 17:12:00 Personal/2026/20260821 Ridge/Raw/L1004210.DNG",
            "-rw-r--r--     12,000,000 2026/09/04 10:00:00 Projects/ClientA/20260904 Session/DSC01.ARW",
            "-rw-r--r--          4,096 2026/09/04 10:01:00 Projects/ClientA/20260904 Session/DSC01.ARW.pp3",
            "-rw-r--r--      8,000,000 2026/07/12 18:00:00 Film/Portra Walk/ROLL01.JPG",
        ]
        .join("\n");
        let roots = vec![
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
            LibraryRoot {
                id: "film".into(),
                path: "Film".into(),
                label: "Film".into(),
                icon: "film".into(),
                publish_by_default: true,
            },
        ];
        let albums = parse_rsync_list_output(&sample, "/srv/PhotoArchive", &roots);
        assert_eq!(albums.len(), 3);
        let a1 = albums.get("Personal/2026/20260821 Ridge").unwrap();
        assert_eq!(a1.files.len(), 2);
        assert!(a1.files.iter().any(|f| f.name == "Raw/L1004210.DNG"));
        let a2 = albums.get("Projects/ClientA/20260904 Session").unwrap();
        assert_eq!(a2.root_id, "projects");
        assert!(!a2.root_publish_by_default);
        assert_eq!(a2.files.len(), 2);
        let a3 = albums.get("Film/Portra Walk").unwrap();
        assert_eq!(a3.year, None);
        assert_eq!(a3.files.len(), 1);
    }

    #[test]
    fn scans_single_root_and_multi_root_layouts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("2026/My Trip")).unwrap();
        std::fs::write(dir.path().join("2026/My Trip/IMG_01.JPG"), b"jpg").unwrap();
        std::fs::create_dir_all(dir.path().join("Flat Album/Raw")).unwrap();
        std::fs::write(dir.path().join("Flat Album/Raw/IMG_02.DNG"), b"dng").unwrap();
        let single_root = vec![LibraryRoot {
            id: "default".into(),
            path: "".into(),
            label: "Archive".into(),
            icon: "camera".into(),
            publish_by_default: true,
        }];
        let found = scan_local_root(&dir.path().to_string_lossy(), &single_root);
        assert!(found.contains_key("2026/My Trip"));
        assert!(found.contains_key("Flat Album"));
        assert_eq!(found["2026/My Trip"].year.as_deref(), Some("2026"));
        assert_eq!(found["Flat Album"].year, None);
    }

    #[test]
    fn quotes_remote_paths_with_spaces_and_apostrophes() {
        assert_eq!(
            quote_remote_shell_path("/volume1/PhotoArchive/Personal/2026/O'Brien Shoot/"),
            r"'/volume1/PhotoArchive/Personal/2026/O'\''Brien Shoot/'"
        );
        let mut cfg = crate::config::default_config();
        cfg.cloud_ssh_host = "cloud.local".to_string();
        cfg.cloud_ssh_user = "photographer".to_string();
        cfg.cloud_remote_path = "/srv/PhotoArchive".to_string();
        assert_eq!(
            build_cloud_remote_spec(&cfg, "Personal/2026/20260821 Tschengla", true),
            "photographer@cloud.local:'/srv/PhotoArchive/Personal/2026/20260821 Tschengla/'"
        );
    }

    #[test]
    fn resolves_edit_source_for_paired_and_subfolder_layouts() {
        let mk = |name: &str, kind: FileKind| FileEntryMeta {
            name: name.to_string(),
            size: 100,
            mtime_ms: 1000.0,
            kind,
        };

        let dng = mk("IMG_001.DNG", FileKind::Raw);
        let jpg = mk("IMG_001.JPG", FileKind::Jpeg);
        let rr_dng = mk("IMG_001.DNG.rrdata", FileKind::EditSidecar);
        assert_eq!(
            resolve_edit_source_from_parts(Some(&dng), Some(&jpg), None, Some(&rr_dng))
                .map(|f| f.name.as_str()),
            Some("IMG_001.DNG")
        );

        let raw_dng = mk("Raw/R0001323.DNG", FileKind::Raw);
        let root_jpg = mk("R0001323.JPG", FileKind::Jpeg);
        let raw_pp3 = mk("Raw/R0001323.DNG.pp3", FileKind::EditSidecar);
        assert_eq!(
            resolve_edit_source_from_parts(
                Some(&raw_dng),
                Some(&root_jpg),
                None,
                Some(&raw_pp3)
            )
            .map(|f| f.name.as_str()),
            Some("Raw/R0001323.DNG")
        );

        let rr_jpg = mk("IMG_001.JPG.rrdata", FileKind::EditSidecar);
        assert_eq!(
            resolve_edit_source_from_parts(Some(&dng), Some(&jpg), None, Some(&rr_jpg))
                .map(|f| f.name.as_str()),
            Some("IMG_001.JPG")
        );
    }

    #[test]
    fn groups_video_companions_and_standalone_videos() {
        let mk = |name: &str, kind: FileKind| FileEntryMeta {
            name: name.to_string(),
            size: 1024,
            mtime_ms: 1000.0,
            kind,
        };
        let files = vec![
            mk("IMG_0001.JPG", classify_file_kind("IMG_0001.JPG")),
            mk("IMG_0001.MOV", classify_file_kind("IMG_0001.MOV")),
            mk("CLIP_0002.MP4", classify_file_kind("CLIP_0002.MP4")),
            mk("CLIP_0002.xmp", classify_file_kind("CLIP_0002.xmp")),
        ];
        let units = group_files_into_photo_units("Personal/2026/Live", &files, &[], false);
        assert_eq!(units.len(), 2);

        let clip = units.iter().find(|u| u.id == "CLIP_0002").unwrap();
        assert!(clip.video_file.is_some());
        assert!(clip.jpeg_file.is_none());
        assert!(clip.xmp_file.is_some());
        assert!(clip.thumbnail_url.is_some());

        let live = units.iter().find(|u| u.id == "IMG_0001").unwrap();
        assert!(live.jpeg_file.is_some());
        assert!(live.video_file.is_some());
        assert!(live
            .thumbnail_url
            .as_deref()
            .unwrap()
            .ends_with("IMG_0001.JPG"));
    }

    #[test]
    fn scans_roles_and_groups_multi_exports_safely() {
        let dir = tempfile::tempdir().unwrap();
        let album = dir.path().join("Personal/2026/20260821 Hike");
        std::fs::create_dir_all(album.join("Raw")).unwrap();
        std::fs::create_dir_all(album.join("Exports/Web")).unwrap();
        std::fs::create_dir_all(album.join("Exports/Print")).unwrap();
        std::fs::create_dir_all(album.join("CaptureOne/Cache")).unwrap();
        std::fs::create_dir_all(album.join("Drone")).unwrap();

        std::fs::write(album.join("IMG_001.JPG"), b"jpg").unwrap();
        std::fs::write(album.join("Raw/IMG_001.DNG"), b"dng").unwrap();
        std::fs::write(album.join("Exports/Web/IMG_001.jpg"), b"web").unwrap();
        std::fs::write(album.join("Exports/Print/IMG_001-bw.tif"), b"bw").unwrap();
        std::fs::write(album.join("Exports/IMG_001 (1).jpg"), b"copy").unwrap();
        std::fs::write(album.join("Exports/IMG_0010.jpg"), b"other").unwrap();
        std::fs::write(album.join("Exports/Pano.jpg"), b"pano").unwrap();
        std::fs::write(album.join("CaptureOne/Cache/tmp.jpg"), b"tmp").unwrap();
        std::fs::write(album.join("Drone/DJI_001.DNG"), b"drone").unwrap();

        let roots = vec![LibraryRoot {
            id: "personal".into(),
            path: "Personal".into(),
            label: "Personal".into(),
            icon: "user".into(),
            publish_by_default: true,
        }];
        let rules = FolderRulesConfig::default();
        let found = scan_local_root_with_rules(&dir.path().to_string_lossy(), &roots, &[], &rules);

        // Exports/Web, Exports/Print, Raw, and CaptureOne do NOT spawn albums; Drone DOES.
        assert!(found.contains_key("Personal/2026/20260821 Hike"));
        assert!(found.contains_key("Personal/2026/20260821 Hike/Drone"));
        assert_eq!(found.len(), 2);

        let parent = &found["Personal/2026/20260821 Hike"];
        assert!(!parent.files.iter().any(|f| f.name.contains("CaptureOne")));
        assert!(!parent.files.iter().any(|f| f.name.contains("DJI_001")));

        let units = group_files_into_photo_units_with_rules(
            &parent.album_id,
            &parent.files,
            &[],
            false,
            &[],
            &rules,
        );
        let main = units.iter().find(|u| u.id == "IMG_001").unwrap();
        assert_eq!(main.exports.len(), 3);
        let labels: Vec<&str> = main.exports.iter().map(|e| e.variant_label.as_str()).collect();
        assert!(labels.iter().any(|l| l.contains("Web")));
        assert!(labels.iter().any(|l| l.contains("Print") && l.contains("bw")));
        assert!(labels.iter().any(|l| l.contains("(1)")));

        // IMG_0010 must NOT attach to IMG_001
        let other = units.iter().find(|u| u.id == "IMG_0010").unwrap();
        assert!(other.is_standalone_export);

        let pano = units.iter().find(|u| u.id == "Pano").unwrap();
        assert!(pano.is_standalone_export);
        assert_eq!(pano.export_subfolder.as_deref(), Some("Exports"));
    }

    #[test]
    fn parses_date_only_and_nested_ymd_folder_names() {
        assert_eq!(
            parse_album_folder_name_with_context("2026-08-21", &[]),
            (Some("2026-08-21".to_string()), "2026-08-21".to_string())
        );
        assert_eq!(
            parse_album_folder_name_with_context("21", &["2026".into(), "08".into()]),
            (Some("2026-08-21".to_string()), "2026-08-21".to_string())
        );
        assert_eq!(
            parse_album_folder_name_with_context("20260821 Trip", &[]),
            (Some("2026-08-21".to_string()), "Trip".to_string())
        );
    }

    #[test]
    fn parses_rsync_nested_exports_source_ignored_and_child_albums() {
        let sample = [
            "-rw-r--r-- 1,000 2026/08/21 10:00:00 Personal/2026/Trip/IMG_01.JPG",
            "-rw-r--r-- 2,000 2026/08/21 10:00:00 Personal/2026/Trip/RAWs/IMG_01.DNG",
            "-rw-r--r--   500 2026/08/21 10:05:00 Personal/2026/Trip/Exports/Web/IMG_01.jpg",
            "-rw-r--r--   100 2026/08/21 10:06:00 Personal/2026/Trip/CaptureOne/cache.jpg",
            "-rw-r--r-- 3,000 2026/08/21 10:10:00 Personal/2026/Trip/Drone/DJI_01.DNG",
        ]
        .join("\n");
        let roots = vec![LibraryRoot {
            id: "personal".into(),
            path: "Personal".into(),
            label: "Personal".into(),
            icon: "user".into(),
            publish_by_default: true,
        }];
        let albums = parse_rsync_list_output_with_rules(
            &sample,
            "/srv/archive",
            &roots,
            &[],
            &FolderRulesConfig::default(),
        );
        assert_eq!(albums.len(), 2);
        let trip = &albums["Personal/2026/Trip"];
        assert!(trip.files.iter().any(|f| f.name == "RAWs/IMG_01.DNG"));
        assert!(trip.files.iter().any(|f| f.name == "Exports/Web/IMG_01.jpg"));
        assert!(!trip.files.iter().any(|f| f.name.contains("CaptureOne")));
        assert!(albums.contains_key("Personal/2026/Trip/Drone"));
    }

    #[test]
    fn resolves_photo_edit_pair_fast_for_sidecars_and_darktable_xmp() {
        let dir = tempfile::tempdir().unwrap();
        let album = dir.path().join("Personal/2026/Trip");
        std::fs::create_dir_all(album.join("Raw")).unwrap();
        std::fs::write(album.join("IMG_001.DNG"), b"raw1").unwrap();
        std::fs::write(album.join("IMG_001.DNG.rrdata"), br#"{"exposure":1}"#).unwrap();
        std::fs::write(album.join("Raw/IMG_002.DNG"), b"raw2").unwrap();
        std::fs::write(album.join("Raw/IMG_002.DNG.pp3"), b"[Exposure]").unwrap();
        std::fs::write(album.join("IMG_003.DNG"), b"raw3").unwrap();
        std::fs::write(album.join("IMG_003.JPG"), b"jpg3").unwrap();
        std::fs::write(album.join("IMG_003.JPG.rrdata"), br#"{"exposure":0.5}"#).unwrap();
        std::fs::write(album.join("IMG_004.ARW"), b"raw4").unwrap();
        std::fs::write(
            album.join("IMG_004.ARW.xmp"),
            r#"<x:xmpmeta><rdf:RDF><rdf:Description darktable:history_end="2"><darktable:history><rdf:Seq><rdf:li/></rdf:Seq></darktable:history></rdf:Description></rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();
        std::fs::write(album.join("IMG_005.DNG"), b"raw5").unwrap();

        let mut cfg = crate::config::default_config();
        cfg.local_root = dir.path().to_string_lossy().into_owned();
        cfg.cloud_mode = CloudMode::Ssh; // ensure cloud scan is never required

        let p1 = resolve_photo_edit_pair_fast(&cfg, "Personal/2026/Trip", "IMG_001")
            .unwrap()
            .unwrap();
        assert!(p1.0.ends_with("IMG_001.DNG"));
        assert!(p1.1.ends_with("IMG_001.DNG.rrdata"));

        let p2 = resolve_photo_edit_pair_fast(&cfg, "Personal/2026/Trip", "IMG_002")
            .unwrap()
            .unwrap();
        assert!(p2.0.ends_with("Raw/IMG_002.DNG"));
        assert!(p2.1.ends_with("Raw/IMG_002.DNG.pp3"));

        let p3 = resolve_photo_edit_pair_fast(&cfg, "Personal/2026/Trip", "IMG_003")
            .unwrap()
            .unwrap();
        assert!(p3.0.ends_with("IMG_003.JPG"));
        assert!(p3.1.ends_with("IMG_003.JPG.rrdata"));

        let p4 = resolve_photo_edit_pair_fast(&cfg, "Personal/2026/Trip", "IMG_004")
            .unwrap()
            .unwrap();
        assert!(p4.0.ends_with("IMG_004.ARW"));
        assert!(p4.1.ends_with("IMG_004.ARW.xmp"));

        assert!(
            resolve_photo_edit_pair_fast(&cfg, "Personal/2026/Trip", "IMG_005")
                .unwrap()
                .is_none()
        );
    }
}
