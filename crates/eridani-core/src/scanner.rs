use crate::cache_db;
use crate::config::{parse_and_validate_album_id, resolve_album_path};
use crate::exif::read_exif_summary;
use crate::models::{
    AlbumDetail, AlbumSummary, AlbumSyncStatus, AppConfig, FileEntryMeta, FileKind,
    MergedAlbumsResponse, NasMode, PhotoCategory, PhotoLocation, PhotoUnit,
};
use crate::thumbnails::{is_edited_thumbnail_cached, ThumbnailVariant};
use crate::xmp::{merge_sidecar_metadata, read_rrdata_metadata, read_xmp_file};
use anyhow::{anyhow, Result};
use chrono::NaiveDateTime;
use rayon::prelude::*;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tokio::process::Command;

pub fn resolve_rapidraw_edit_source_from_parts<'a>(
    raw_file: Option<&'a FileEntryMeta>,
    jpeg_file: Option<&'a FileEntryMeta>,
    other_image_file: Option<&'a FileEntryMeta>,
    rrdata_file: Option<&'a FileEntryMeta>,
) -> Option<&'a FileEntryMeta> {
    if let (Some(rr), Some(jpg)) = (rrdata_file, jpeg_file) {
        let rr_lower = rr.name.replace('\\', "/").to_ascii_lowercase();
        let jpg_lower = jpg.name.replace('\\', "/").to_ascii_lowercase();
        let rr_base = rr_lower.rsplit('/').next().unwrap_or(&rr_lower);
        let jpg_base = jpg_lower.rsplit('/').next().unwrap_or(&jpg_lower);
        if rr_lower == format!("{}.rrdata", jpg_lower)
            || rr_base == format!("{}.rrdata", jpg_base)
        {
            return Some(jpg);
        }
    }
    raw_file.or(jpeg_file).or(other_image_file)
}

pub fn resolve_rapidraw_edit_source(photo: &PhotoUnit) -> Option<&FileEntryMeta> {
    resolve_rapidraw_edit_source_from_parts(
        photo.raw_file.as_ref(),
        photo.jpeg_file.as_ref(),
        photo.other_image_file.as_ref(),
        photo.rrdata_file.as_ref(),
    )
}

pub fn is_raw_subfolder(name: &str) -> bool {
    name.eq_ignore_ascii_case("raw")
}

pub fn classify_file_kind(filename: &str) -> FileKind {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".rrdata") {
        return FileKind::Rrdata;
    }
    if lower.ends_with(".xmp") {
        return FileKind::Xmp;
    }
    let ext = Path::new(&lower)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    match ext {
        "dng" | "arw" | "cr2" | "cr3" | "nef" | "raf" | "orf" | "rw2" | "pef" | "srw" => {
            FileKind::Raw
        }
        "jpg" | "jpeg" => FileKind::Jpeg,
        "png" | "tif" | "tiff" | "heic" | "webp" => FileKind::Image,
        "mov" | "mp4" | "m4v" | "avi" => FileKind::Video,
        _ => FileKind::Other,
    }
}

fn is_media_ext(ext_lower: &str) -> bool {
    matches!(
        ext_lower,
        "dng"
            | "arw"
            | "cr2"
            | "cr3"
            | "nef"
            | "raf"
            | "orf"
            | "rw2"
            | "pef"
            | "srw"
            | "jpg"
            | "jpeg"
            | "png"
            | "tif"
            | "tiff"
            | "heic"
            | "webp"
            | "mov"
            | "mp4"
            | "m4v"
            | "avi"
    )
}

/// Extracts logical photo stem so IMG_0001.DNG, Raw/IMG_0001.DNG, IMG_0001.JPG,
/// IMG_0001.DNG.rrdata, IMG_0001.rrdata, and IMG_0001.DNG.xmp
/// all group together as "IMG_0001".
pub fn extract_logical_stem(filename: &str) -> String {
    let normalized = filename.replace('\\', "/");
    let basename = normalized.rsplit('/').next().unwrap_or(&normalized);
    let lower = basename.to_ascii_lowercase();
    let base = if lower.ends_with(".rrdata") {
        &basename[..basename.len() - ".rrdata".len()]
    } else if lower.ends_with(".xmp") {
        &basename[..basename.len() - ".xmp".len()]
    } else {
        basename
    };

    if let Some(ext) = Path::new(base).extension().and_then(|s| s.to_str()) {
        if is_media_ext(&ext.to_ascii_lowercase()) {
            let trim_len = base.len() - ext.len() - 1;
            return base[..trim_len].to_string();
        }
    }
    base.to_string()
}

pub fn parse_album_folder_name(folder_name: &str) -> (Option<String>, String) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^(\d{4})-?(\d{2})-?(\d{2})[\s_-]+(.+)$").unwrap());
    if let Some(cap) = re.captures(folder_name) {
        let date_prefix = format!("{}-{}-{}", &cap[1], &cap[2], &cap[3]);
        let title = cap[4].trim().to_string();
        return (Some(date_prefix), title);
    }
    (None, folder_name.to_string())
}

pub fn is_ignored_filename(name: &str) -> bool {
    name.starts_with('.') || name == "@eaDir" || name == "Thumbs.db" || name == "desktop.ini"
}

#[derive(Debug, Clone)]
pub struct ScannedAlbumFiles {
    pub album_id: String,
    pub category: PhotoCategory,
    pub year: String,
    pub folder_name: String,
    pub dir_path: String,
    pub files: Vec<FileEntryMeta>,
    pub total_bytes: u64,
    pub latest_mtime_ms: f64,
}

pub fn scan_directory_files(
    dir_path: &Path,
    album_id: &str,
    category: PhotoCategory,
    year: &str,
    folder_name: &str,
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
                let kind = classify_file_kind(&name);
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
            } else if ft.is_dir() && is_raw_subfolder(&name) {
                if let Ok(raw_entries) = std::fs::read_dir(entry.path()) {
                    for raw_entry in raw_entries.flatten() {
                        if !raw_entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                            continue;
                        }
                        let raw_name = raw_entry.file_name().to_string_lossy().into_owned();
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
                        let kind = classify_file_kind(&rel);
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
        }
    }

    files.sort_by(|a, b| a.name.cmp(&b.name));
    ScannedAlbumFiles {
        album_id: album_id.to_string(),
        category,
        year: year.to_string(),
        folder_name: folder_name.to_string(),
        dir_path: dir_path.to_string_lossy().into_owned(),
        files,
        total_bytes,
        latest_mtime_ms,
    }
}

pub fn scan_local_root(
    root_dir: &str,
    categories: &[PhotoCategory],
) -> HashMap<String, ScannedAlbumFiles> {
    if root_dir.trim().is_empty() {
        return HashMap::new();
    }
    let root = Path::new(root_dir);
    let mut album_tasks: Vec<(std::path::PathBuf, String, PhotoCategory, String, String)> =
        Vec::new();

    for &category in categories {
        let cat_dir = root.join(category.as_str());
        let Ok(year_entries) = std::fs::read_dir(&cat_dir) else {
            continue;
        };
        for year_entry in year_entries.flatten() {
            let Ok(ft) = year_entry.file_type() else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            let year = year_entry.file_name().to_string_lossy().into_owned();
            if year.len() != 4 || !year.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let year_dir = year_entry.path();
            let Ok(album_entries) = std::fs::read_dir(&year_dir) else {
                continue;
            };
            for album_entry in album_entries.flatten() {
                let Ok(aft) = album_entry.file_type() else {
                    continue;
                };
                if !aft.is_dir() {
                    continue;
                }
                let folder_name = album_entry.file_name().to_string_lossy().into_owned();
                if is_ignored_filename(&folder_name) {
                    continue;
                }
                let album_id = format!("{}/{}/{}", category.as_str(), year, folder_name);
                album_tasks.push((album_entry.path(), album_id, category, year.clone(), folder_name));
            }
        }
    }

    album_tasks
        .into_par_iter()
        .map(|(dir, album_id, category, year, folder_name)| {
            let scanned = scan_directory_files(&dir, &album_id, category, &year, &folder_name);
            (album_id, scanned)
        })
        .collect()
}

pub fn build_ssh_rsh_arg(config: &AppConfig) -> String {
    let mut parts = vec![
        "ssh".to_string(),
        "-p".to_string(),
        config.nas_ssh_port.to_string(),
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "ConnectTimeout=6".to_string(),
    ];
    if !config.nas_ssh_key_path.trim().is_empty() {
        parts.push("-i".to_string());
        parts.push(config.nas_ssh_key_path.clone());
    }
    parts.join(" ")
}

pub fn quote_remote_shell_path(remote_path: &str) -> String {
    format!("'{}'", remote_path.replace('\'', "'\\''"))
}

pub fn build_nas_remote_spec(config: &AppConfig, sub_path: &str, trailing_slash: bool) -> String {
    let clean_remote = config.nas_remote_path.trim_end_matches('/');
    let mut full = if sub_path.is_empty() {
        clean_remote.to_string()
    } else {
        format!("{}/{}", clean_remote, sub_path.trim_start_matches('/'))
    };
    if trailing_slash {
        full.push('/');
    }
    let quoted = quote_remote_shell_path(&full);
    if config.nas_ssh_user.trim().is_empty() {
        format!("{}:{}", config.nas_ssh_host, quoted)
    } else {
        format!("{}@{}:{}", config.nas_ssh_user, config.nas_ssh_host, quoted)
    }
}

#[derive(Debug, Clone)]
pub struct NasScanResult {
    pub reachable: bool,
    pub albums: HashMap<String, ScannedAlbumFiles>,
    pub error: Option<String>,
}

const NAS_CACHE_TTL: Duration = Duration::from_secs(30);

struct CachedNasEntry {
    key: String,
    fetched_at: Instant,
    result: NasScanResult,
}

struct NasScanCache {
    // Holding this async mutex across refresh coalesces concurrent callers into 1 SSH scan.
    entry: tokio::sync::Mutex<Option<CachedNasEntry>>,
    generation: std::sync::atomic::AtomicU64,
}

fn nas_cache() -> &'static Arc<NasScanCache> {
    static CACHE: OnceLock<Arc<NasScanCache>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Arc::new(NasScanCache {
            entry: tokio::sync::Mutex::new(None),
            generation: std::sync::atomic::AtomicU64::new(0),
        })
    })
}

fn nas_cache_key(config: &AppConfig) -> String {
    let cats: Vec<&str> = config.categories.iter().map(|c| c.as_str()).collect();
    format!(
        "{:?}|{}|{}|{}|{}|{}|{}",
        config.nas_mode,
        config.nas_local_path,
        config.nas_ssh_host,
        config.nas_ssh_port,
        config.nas_ssh_user,
        config.nas_remote_path,
        cats.join(",")
    )
}

pub fn invalidate_nas_scan_cache() {
    let cache = nas_cache();
    cache
        .generation
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if let Ok(mut guard) = cache.entry.try_lock() {
        *guard = None;
    }
}

pub async fn get_cached_nas_scan(config: &AppConfig, force_refresh: bool) -> NasScanResult {
    let cache = nas_cache();
    let key = nas_cache_key(config);
    let mut guard = cache.entry.lock().await;
    let gen_before = cache.generation.load(std::sync::atomic::Ordering::SeqCst);

    if !force_refresh {
        if let Some(ref entry) = *guard {
            if entry.key == key && entry.fetched_at.elapsed() < NAS_CACHE_TTL {
                return entry.result.clone();
            }
        }
    }

    let result = scan_nas_root(config).await;
    let gen_after = cache.generation.load(std::sync::atomic::Ordering::SeqCst);
    // Avoid overwriting with stale results if invalidated while scanning.
    if gen_before == gen_after {
        *guard = Some(CachedNasEntry {
            key,
            fetched_at: Instant::now(),
            result: result.clone(),
        });
    } else {
        *guard = None;
    }
    result
}

pub async fn scan_nas_root(config: &AppConfig) -> NasScanResult {
    if config.nas_mode == NasMode::Local {
        if config.nas_local_path.trim().is_empty() {
            return NasScanResult {
                reachable: false,
                albums: HashMap::new(),
                error: Some("NAS local path is not configured.".to_string()),
            };
        }
        if !Path::new(&config.nas_local_path).exists() {
            return NasScanResult {
                reachable: false,
                albums: HashMap::new(),
                error: Some(format!("NAS path not accessible: {}", config.nas_local_path)),
            };
        }
        let root = config.nas_local_path.clone();
        let cats = config.categories.clone();
        let albums = tokio::task::spawn_blocking(move || scan_local_root(&root, &cats))
            .await
            .unwrap_or_default();
        return NasScanResult {
            reachable: true,
            albums,
            error: None,
        };
    }

    if config.nas_ssh_host.trim().is_empty() || config.nas_remote_path.trim().is_empty() {
        return NasScanResult {
            reachable: false,
            albums: HashMap::new(),
            error: Some("NAS SSH host or path not configured.".to_string()),
        };
    }

    let remote_spec = build_nas_remote_spec(config, "", true);
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        Command::new("rsync")
            .env("TZ", "UTC")
            .args(["-r", "--list-only", "-e", &build_ssh_rsh_arg(config), &remote_spec])
            .output(),
    )
    .await;

    match output {
        Ok(Ok(out)) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let albums =
                parse_rsync_list_output(&stdout, &config.nas_remote_path, &config.categories);
            NasScanResult {
                reachable: true,
                albums,
                error: None,
            }
        }
        Ok(Ok(out)) => {
            let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
            NasScanResult {
                reachable: false,
                albums: HashMap::new(),
                error: Some(if msg.is_empty() {
                    format!("rsync exited with {}", out.status)
                } else {
                    msg
                }),
            }
        }
        Ok(Err(err)) => NasScanResult {
            reachable: false,
            albums: HashMap::new(),
            error: Some(err.to_string()),
        },
        Err(_) => NasScanResult {
            reachable: false,
            albums: HashMap::new(),
            error: Some("Timed out connecting to Synology NAS over SSH.".to_string()),
        },
    }
}

pub fn parse_rsync_list_output(
    stdout: &str,
    remote_root: &str,
    categories: &[PhotoCategory],
) -> HashMap<String, ScannedAlbumFiles> {
    static LINE_RE: OnceLock<Regex> = OnceLock::new();
    let line_re = LINE_RE.get_or_init(|| {
        Regex::new(r"^([drwxstSTl-]{10})\s+([\d,]+)\s+(\d{4}/\d{2}/\d{2}\s+\d{2}:\d{2}:\d{2})\s+(.+)$")
            .unwrap()
    });
    let allowed: HashSet<&str> = categories.iter().map(|c| c.as_str()).collect();
    let clean_root = remote_root.trim_end_matches('/');
    let mut result: HashMap<String, ScannedAlbumFiles> = HashMap::new();

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        let Some(cap) = line_re.captures(line) else {
            continue;
        };
        let perms = &cap[1];
        let size = cap[2].replace(',', "").parse::<u64>().unwrap_or(0);
        let date_str = cap[3].replace('/', "-");
        let rel_path = &cap[4];

        let parts: Vec<&str> = rel_path.split('/').collect();
        if parts.len() < 3 {
            continue;
        }
        let category_str = parts[0];
        let year = parts[1];
        let folder_name = parts[2];
        if !allowed.contains(category_str)
            || year.len() != 4
            || !year.chars().all(|c| c.is_ascii_digit())
            || is_ignored_filename(folder_name)
        {
            continue;
        }
        let Some(category) = PhotoCategory::from_str_exact(category_str) else {
            continue;
        };

        let album_id = format!("{}/{}/{}", category_str, year, folder_name);
        let entry = result.entry(album_id.clone()).or_insert_with(|| ScannedAlbumFiles {
            album_id: album_id.clone(),
            category,
            year: year.to_string(),
            folder_name: folder_name.to_string(),
            dir_path: format!("{}/{}", clean_root, album_id),
            files: Vec::new(),
            total_bytes: 0,
            latest_mtime_ms: 0.0,
        });

        if perms.starts_with('-') {
            let file_name = if parts.len() == 4 && !is_ignored_filename(parts[3]) {
                Some(parts[3].to_string())
            } else if parts.len() == 5
                && is_raw_subfolder(parts[3])
                && !is_ignored_filename(parts[4])
            {
                Some(format!("{}/{}", parts[3], parts[4]))
            } else {
                None
            };
            let Some(file_name) = file_name else {
                continue;
            };
            let mtime_ms = NaiveDateTime::parse_from_str(&date_str, "%Y-%m-%d %H:%M:%S")
                .map(|dt| dt.and_utc().timestamp_millis() as f64)
                .unwrap_or(0.0);
            let kind = classify_file_kind(&file_name);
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
    }

    result
}

pub fn group_files_into_photo_units(
    album_id: &str,
    local_files: &[FileEntryMeta],
    nas_files: &[FileEntryMeta],
    nas_readable_locally: bool,
) -> Vec<PhotoUnit> {
    let local_map: HashMap<&str, &FileEntryMeta> =
        local_files.iter().map(|f| (f.name.as_str(), f)).collect();
    let nas_map: HashMap<&str, &FileEntryMeta> =
        nas_files.iter().map(|f| (f.name.as_str(), f)).collect();

    let mut all_names: HashSet<&str> = HashSet::new();
    all_names.extend(local_map.keys().copied());
    all_names.extend(nas_map.keys().copied());

    struct GroupEntry<'a> {
        stem: String,
        files: Vec<(&'a FileEntryMeta, bool, bool)>,
    }

    let mut groups: HashMap<String, GroupEntry<'_>> = HashMap::new();
    for name in all_names {
        let local_meta = local_map.get(name).copied();
        let nas_meta = nas_map.get(name).copied();
        let Some(meta) = local_meta.or(nas_meta) else {
            continue;
        };
        if meta.kind == FileKind::Other {
            continue;
        }
        let stem = extract_logical_stem(name);
        groups
            .entry(stem.clone())
            .or_insert_with(|| GroupEntry {
                stem,
                files: Vec::new(),
            })
            .files
            .push((meta, local_meta.is_some(), nas_meta.is_some()));
    }

    let mut units = Vec::new();
    for grp in groups.into_values() {
        let mut raw_file = None;
        let mut jpeg_file = None;
        let mut other_image_file = None;
        let mut rrdata_file = None;
        let mut xmp_file = None;
        let mut total_bytes = 0u64;
        let mut mtime_ms = 0f64;
        let mut any_local = false;
        let mut any_nas = false;

        for (f, in_local, in_nas) in grp.files {
            if in_local {
                any_local = true;
            }
            if in_nas {
                any_nas = true;
            }
            total_bytes += f.size;
            if f.mtime_ms > mtime_ms {
                mtime_ms = f.mtime_ms;
            }
            match f.kind {
                FileKind::Raw if raw_file.is_none() => raw_file = Some(f.clone()),
                FileKind::Jpeg if jpeg_file.is_none() => jpeg_file = Some(f.clone()),
                FileKind::Image if other_image_file.is_none() => other_image_file = Some(f.clone()),
                FileKind::Rrdata if rrdata_file.is_none() => rrdata_file = Some(f.clone()),
                FileKind::Xmp if xmp_file.is_none() => xmp_file = Some(f.clone()),
                _ => {}
            }
        }

        if raw_file.is_none() && jpeg_file.is_none() && other_image_file.is_none() {
            continue;
        }

        let preview_source = jpeg_file
            .as_ref()
            .or(other_image_file.as_ref())
            .or(raw_file.as_ref());
        let can_serve_thumb =
            preview_source.is_some() && (any_local || (nas_readable_locally && any_nas));
        let location = if any_local && any_nas {
            PhotoLocation::Both
        } else if any_local {
            PhotoLocation::Local
        } else {
            PhotoLocation::Nas
        };

        let thumbnail_url = if can_serve_thumb {
            preview_source.map(|src| {
                format!(
                    "/api/albums/{}/thumb/{}",
                    urlencoding::encode(album_id),
                    urlencoding::encode(&src.name)
                )
            })
        } else {
            None
        };

        let edit_source = resolve_rapidraw_edit_source_from_parts(
            raw_file.as_ref(),
            jpeg_file.as_ref(),
            other_image_file.as_ref(),
            rrdata_file.as_ref(),
        );
        let edited_thumbnail_url = if can_serve_thumb {
            match (rrdata_file.as_ref(), edit_source) {
                (Some(rr), Some(src)) => {
                    let rev = format!(
                        "{}-{}-{}-{}",
                        src.size,
                        src.mtime_ms.floor().max(0.0) as u64,
                        rr.size,
                        rr.mtime_ms.floor().max(0.0) as u64
                    );
                    Some(format!(
                        "/api/albums/{}/photos/{}/edited-preview?v={}",
                        urlencoding::encode(album_id),
                        urlencoding::encode(&grp.stem),
                        rev
                    ))
                }
                _ => None,
            }
        } else {
            None
        };

        let has_rapid_raw_edits = rrdata_file.is_some();
        units.push(PhotoUnit {
            id: grp.stem.clone(),
            album_id: album_id.to_string(),
            display_name: grp.stem,
            raw_file,
            jpeg_file,
            other_image_file,
            rrdata_file,
            xmp_file,
            has_rapid_raw_edits,
            total_bytes,
            captured_at: None,
            mtime_ms,
            xmp: None,
            exif: None,
            location,
            thumbnail_url,
            edited_thumbnail_url,
            edited_preview_cached: false,
        });
    }

    units.sort_by(|a, b| a.display_name.cmp(&b.display_name));
    units
}

fn files_differ(local_files: &[FileEntryMeta], nas_files: &[FileEntryMeta]) -> bool {
    if local_files.len() != nas_files.len() {
        return true;
    }
    let nas_by_name: HashMap<&str, &FileEntryMeta> =
        nas_files.iter().map(|f| (f.name.as_str(), f)).collect();
    for lf in local_files {
        let Some(nf) = nas_by_name.get(lf.name.as_str()) else {
            return true;
        };
        if lf.size != nf.size {
            return true;
        }
        if (lf.mtime_ms - nf.mtime_ms).abs() > 2500.0 {
            return true;
        }
    }
    false
}

fn build_album_summary_for_pair(
    album_id: &str,
    local: Option<&ScannedAlbumFiles>,
    nas: Option<&ScannedAlbumFiles>,
    nas_reachable: bool,
    units: &[PhotoUnit],
) -> Option<AlbumSummary> {
    let meta = local.or(nas)?;
    let has_local = local.is_some();
    let has_nas = nas.is_some();

    let (sync_status, has_pending_changes) = if !nas_reachable {
        (
            if has_local {
                AlbumSyncStatus::NasUnreachable
            } else {
                AlbumSyncStatus::NasOnly
            },
            false,
        )
    } else if has_local && !has_nas {
        (AlbumSyncStatus::LocalOnly, true)
    } else if !has_local && has_nas {
        (AlbumSyncStatus::NasOnly, false)
    } else {
        let differ = files_differ(&local.unwrap().files, &nas.unwrap().files);
        (
            if differ {
                AlbumSyncStatus::OutOfSync
            } else {
                AlbumSyncStatus::Synced
            },
            differ,
        )
    };

    let readable_cover_dir = local
        .map(|l| Path::new(&l.dir_path))
        .or_else(|| nas.map(|n| Path::new(&n.dir_path)));

    let mut cover_thumbnails: Vec<String> = units
        .iter()
        .filter(|u| u.thumbnail_url.is_some())
        .take(4)
        .filter_map(|u| {
            if let (Some(dir), Some(edited_url), Some(rr), Some(src)) = (
                readable_cover_dir,
                u.edited_thumbnail_url.as_ref(),
                u.rrdata_file.as_ref(),
                resolve_rapidraw_edit_source(u),
            ) {
                let src_path = dir.join(&src.name);
                let rr_path = dir.join(&rr.name);
                if src_path.is_file()
                    && rr_path.is_file()
                    && is_edited_thumbnail_cached(&src_path, &rr_path, ThumbnailVariant::Grid)
                {
                    return Some(format!("{}&variant=grid", edited_url));
                }
            }
            u.thumbnail_url.clone()
        })
        .collect();

    if cover_thumbnails.is_empty() {
        let cached_indices = cache_db::list_album_cover_indices(album_id);
        let encoded_id = urlencoding::encode(album_id);
        for idx in cached_indices {
            cover_thumbnails.push(format!("/api/albums/{}/cover/{}", encoded_id, idx));
        }
    }

    let (date_prefix, title) = parse_album_folder_name(&meta.folder_name);

    Some(AlbumSummary {
        id: album_id.to_string(),
        category: meta.category,
        year: meta.year.clone(),
        folder_name: meta.folder_name.clone(),
        date_prefix,
        title,
        sync_status,
        has_local,
        has_nas,
        local_photo_count: units.len(),
        local_file_count: local.map(|l| l.files.len()).unwrap_or(0),
        local_bytes: local.map(|l| l.total_bytes).unwrap_or(0),
        nas_file_count: nas.map(|n| n.files.len()).unwrap_or(0),
        nas_bytes: nas.map(|n| n.total_bytes).unwrap_or(0),
        raw_count: units.iter().filter(|u| u.raw_file.is_some()).count(),
        jpeg_count: units
            .iter()
            .filter(|u| u.jpeg_file.is_some() || u.other_image_file.is_some())
            .count(),
        edited_count: units.iter().filter(|u| u.has_rapid_raw_edits).count(),
        latest_mtime_ms: local
            .map(|l| l.latest_mtime_ms)
            .unwrap_or(0.0)
            .max(nas.map(|n| n.latest_mtime_ms).unwrap_or(0.0)),
        cover_thumbnails,
        has_pending_changes,
        local_path: local.map(|l| l.dir_path.clone()),
        nas_path: nas.map(|n| n.dir_path.clone()),
    })
}

pub fn list_merged_albums_from_scans(
    config: &AppConfig,
    local_albums: &HashMap<String, ScannedAlbumFiles>,
    nas_scan: &NasScanResult,
) -> MergedAlbumsResponse {
    let mut all_ids: HashSet<String> = HashSet::new();
    all_ids.extend(local_albums.keys().cloned());
    all_ids.extend(nas_scan.albums.keys().cloned());

    let nas_readable_locally = config.nas_mode == NasMode::Local && nas_scan.reachable;
    let mut summaries = Vec::new();

    for album_id in all_ids {
        let local = local_albums.get(&album_id);
        let nas = nas_scan.albums.get(&album_id);
        let units = group_files_into_photo_units(
            &album_id,
            local.map(|l| l.files.as_slice()).unwrap_or(&[]),
            nas.map(|n| n.files.as_slice()).unwrap_or(&[]),
            nas_readable_locally,
        );
        if let Some(summary) = build_album_summary_for_pair(
            &album_id,
            local,
            nas,
            nas_scan.reachable,
            &units,
        ) {
            summaries.push(summary);
        }
    }

    summaries.sort_by(|a, b| {
        let ka = format!("{}/{}", a.year, a.folder_name);
        let kb = format!("{}/{}", b.year, b.folder_name);
        kb.cmp(&ka)
    });

    MergedAlbumsResponse {
        albums: summaries,
        nas_reachable: nas_scan.reachable,
        nas_error: nas_scan.error.clone(),
    }
}

pub async fn list_merged_albums_with_refresh(
    config: &AppConfig,
    force_refresh: bool,
) -> MergedAlbumsResponse {
    let local_root = config.local_root.clone();
    let cats = config.categories.clone();
    let local_future = tokio::task::spawn_blocking(move || scan_local_root(&local_root, &cats));
    let (local_res, nas_scan) =
        tokio::join!(local_future, get_cached_nas_scan(config, force_refresh));
    let local_albums = local_res.unwrap_or_default();
    list_merged_albums_from_scans(config, &local_albums, &nas_scan)
}

pub async fn list_merged_albums(config: &AppConfig) -> MergedAlbumsResponse {
    list_merged_albums_with_refresh(config, false).await
}

fn hydrate_photo_units(dir: &Path, units: Vec<PhotoUnit>) -> Vec<PhotoUnit> {
    units
        .into_par_iter()
        .map(|mut unit| {
            let xmp_meta = unit
                .xmp_file
                .as_ref()
                .and_then(|f| read_xmp_file(&dir.join(&f.name)));
            let rrdata_meta = unit
                .rrdata_file
                .as_ref()
                .and_then(|f| read_rrdata_metadata(&dir.join(&f.name)));
            let prefer_rrdata = match (&unit.rrdata_file, &unit.xmp_file) {
                (Some(rr), Some(x)) => rr.mtime_ms > x.mtime_ms,
                _ => false,
            };
            unit.xmp = merge_sidecar_metadata(xmp_meta, rrdata_meta, prefer_rrdata);
            unit.edited_preview_cached = match (
                unit.rrdata_file.as_ref(),
                resolve_rapidraw_edit_source(&unit),
            ) {
                (Some(rr), Some(src)) => {
                    let src_path = dir.join(&src.name);
                    let rr_path = dir.join(&rr.name);
                    src_path.is_file()
                        && rr_path.is_file()
                        && is_edited_thumbnail_cached(&src_path, &rr_path, ThumbnailVariant::Preview)
                        && is_edited_thumbnail_cached(&src_path, &rr_path, ThumbnailVariant::Grid)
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
            unit
        })
        .collect()
}

pub fn build_album_detail_from_scans(
    config: &AppConfig,
    album_id: &str,
    local_albums: &HashMap<String, ScannedAlbumFiles>,
    nas_scan: &NasScanResult,
) -> Result<Option<AlbumDetail>> {
    let parsed = parse_and_validate_album_id(album_id)?;
    let local = local_albums.get(&parsed.normalized_id);
    let nas = nas_scan.albums.get(&parsed.normalized_id);
    if local.is_none() && nas.is_none() {
        return Ok(None);
    }

    let nas_readable_locally = config.nas_mode == NasMode::Local
        && nas_scan.reachable
        && !config.nas_local_path.trim().is_empty();
    let local_files = local.map(|s| s.files.as_slice()).unwrap_or(&[]);
    let nas_files = nas.map(|s| s.files.as_slice()).unwrap_or(&[]);

    let mut units = group_files_into_photo_units(
        &parsed.normalized_id,
        local_files,
        nas_files,
        nas_readable_locally,
    );

    let Some(summary) = build_album_summary_for_pair(
        &parsed.normalized_id,
        local,
        nas,
        nas_scan.reachable,
        &units,
    ) else {
        return Ok(None);
    };

    let readable_dir = if let Some(l) = local {
        Some(Path::new(&l.dir_path).to_path_buf())
    } else if nas_readable_locally {
        nas.map(|n| Path::new(&n.dir_path).to_path_buf())
    } else {
        None
    };

    if let Some(dir) = readable_dir {
        units = hydrate_photo_units(&dir, units);
    }

    Ok(Some(AlbumDetail {
        summary,
        photos: units,
        rapid_raw_cli_available: crate::rapidraw::check_rapidraw_cli(config).available,
    }))
}

pub async fn get_album_detail(config: &AppConfig, album_id: &str) -> Result<Option<AlbumDetail>> {
    let parsed = parse_and_validate_album_id(album_id)?;
    let local_dir = resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?;
    let norm_id_for_local = parsed.normalized_id.clone();
    let category = parsed.category;
    let year = parsed.year.clone();
    let folder_name = parsed.folder_name.clone();

    let local_future = tokio::task::spawn_blocking(move || {
        if local_dir.is_dir() {
            Some(scan_directory_files(
                &local_dir,
                &norm_id_for_local,
                category,
                &year,
                &folder_name,
            ))
        } else {
            None
        }
    });
    let (local_res, nas_scan) = tokio::join!(local_future, get_cached_nas_scan(config, false));
    let local_scanned = local_res.unwrap_or(None);

    let mut local_map = HashMap::new();
    if let Some(s) = local_scanned {
        local_map.insert(parsed.normalized_id.clone(), s);
    }

    let cfg_owned = config.clone();
    let norm_id = parsed.normalized_id;
    tokio::task::spawn_blocking(move || {
        build_album_detail_from_scans(&cfg_owned, &norm_id, &local_map, &nas_scan)
    })
    .await
    .map_err(|e| anyhow!("{}", e))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_logical_stems() {
        assert_eq!(extract_logical_stem("L1004210.DNG"), "L1004210");
        assert_eq!(extract_logical_stem("Raw/R0001323.DNG"), "R0001323");
        assert_eq!(extract_logical_stem("L1004210.JPG"), "L1004210");
        assert_eq!(extract_logical_stem("L1004210.DNG.rrdata"), "L1004210");
        assert_eq!(extract_logical_stem("Raw/R0001323.DNG.rrdata"), "R0001323");
        assert_eq!(extract_logical_stem("L1004210.rrdata"), "L1004210");
        assert_eq!(extract_logical_stem("L1004210.DNG.xmp"), "L1004210");
        assert_eq!(extract_logical_stem("L1004210.xmp"), "L1004210");
    }

    #[test]
    fn parses_album_folder_names() {
        assert_eq!(
            parse_album_folder_name("20260821 Tschengla"),
            (Some("2026-08-21".to_string()), "Tschengla".to_string())
        );
        assert_eq!(
            parse_album_folder_name("2026-09-04 Studio Noord"),
            (Some("2026-09-04".to_string()), "Studio Noord".to_string())
        );
    }

    #[test]
    fn parses_rsync_list_only_output_including_raw_subfolder() {
        let sample = [
            "drwxr-xr-x          4,096 2026/08/21 12:00:00 Personal/2026/20260821 Tschengla",
            "-rw-r--r--     24,100,000 2026/08/21 17:12:00 Personal/2026/20260821 Tschengla/L1004210.JPG",
            "-rw-r--r--     32,000,000 2026/08/21 17:12:00 Personal/2026/20260821 Tschengla/Raw/L1004210.DNG",
        ]
        .join("\n");
        let albums = parse_rsync_list_output(
            &sample,
            "/volume1/PhotoArchive",
            &[PhotoCategory::Work, PhotoCategory::Personal, PhotoCategory::Analog],
        );
        let album = albums.get("Personal/2026/20260821 Tschengla").unwrap();
        assert_eq!(album.files.len(), 2);
        assert_eq!(album.total_bytes, 56_100_000);
        assert!(album.files.iter().any(|f| f.name == "Raw/L1004210.DNG"));
    }

    #[test]
    fn quotes_remote_paths_with_spaces_and_apostrophes() {
        assert_eq!(
            quote_remote_shell_path("/volume1/PhotoArchive/Personal/2026/O'Brien Shoot/"),
            r"'/volume1/PhotoArchive/Personal/2026/O'\''Brien Shoot/'"
        );
        let mut cfg = crate::config::default_config();
        cfg.nas_ssh_host = "nas.local".to_string();
        cfg.nas_ssh_user = "marijn".to_string();
        cfg.nas_remote_path = "/volume1/PhotoArchive".to_string();
        assert_eq!(
            build_nas_remote_spec(&cfg, "Personal/2026/20260821 Tschengla", true),
            "marijn@nas.local:'/volume1/PhotoArchive/Personal/2026/20260821 Tschengla/'"
        );
    }

    #[test]
    fn resolves_rapidraw_edit_source_for_paired_and_subfolder_layouts() {
        let mk = |name: &str, kind: FileKind| FileEntryMeta {
            name: name.to_string(),
            size: 100,
            mtime_ms: 1000.0,
            kind,
        };

        // Flat DNG + JPG + DNG.rrdata -> DNG
        let dng = mk("IMG_001.DNG", FileKind::Raw);
        let jpg = mk("IMG_001.JPG", FileKind::Jpeg);
        let rr_dng = mk("IMG_001.DNG.rrdata", FileKind::Rrdata);
        assert_eq!(
            resolve_rapidraw_edit_source_from_parts(Some(&dng), Some(&jpg), None, Some(&rr_dng))
                .map(|f| f.name.as_str()),
            Some("IMG_001.DNG")
        );

        // Raw/DNG + root JPG + Raw/DNG.rrdata -> Raw/DNG
        let raw_dng = mk("Raw/R0001323.DNG", FileKind::Raw);
        let root_jpg = mk("R0001323.JPG", FileKind::Jpeg);
        let raw_rr = mk("Raw/R0001323.DNG.rrdata", FileKind::Rrdata);
        assert_eq!(
            resolve_rapidraw_edit_source_from_parts(
                Some(&raw_dng),
                Some(&root_jpg),
                None,
                Some(&raw_rr)
            )
            .map(|f| f.name.as_str()),
            Some("Raw/R0001323.DNG")
        );

        // Paired DNG + JPG + JPG.rrdata -> JPG
        let rr_jpg = mk("IMG_001.JPG.rrdata", FileKind::Rrdata);
        assert_eq!(
            resolve_rapidraw_edit_source_from_parts(Some(&dng), Some(&jpg), None, Some(&rr_jpg))
                .map(|f| f.name.as_str()),
            Some("IMG_001.JPG")
        );
    }
}
