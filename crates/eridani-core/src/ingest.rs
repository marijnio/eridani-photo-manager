use crate::config::{parse_and_validate_album_id, resolve_album_path};
use crate::exif::read_exif_summary;
use crate::models::{
    AppConfig, FileKind, IngestCandidateFile, IngestCandidatePhoto, IngestDateGroup, IngestDevice,
    IngestRequest, IngestResult, IngestScanResult,
};
use crate::scanner::{classify_file_kind, extract_logical_stem, scan_local_root, scan_nas_root};
use anyhow::Result;
use chrono::{DateTime, Local, Utc};
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::path::Path;
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

struct DiscoveredFile {
    name: String,
    absolute_path: String,
    dir_path: String,
    size: u64,
    mtime_ms: f64,
    kind: FileKind,
}

fn walk_media_files(root_dir: &Path) -> Vec<DiscoveredFile> {
    let mut out = Vec::new();
    for entry in WalkDir::new(root_dir)
        .max_depth(5)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !name.starts_with('.') && name != "System Volume Information"
        })
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = classify_file_kind(&name);
        if kind == FileKind::Other {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64() * 1000.0)
            .unwrap_or(0.0);
        let dir_path = entry
            .path()
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        out.push(DiscoveredFile {
            name,
            absolute_path: entry.path().to_string_lossy().into_owned(),
            dir_path,
            size: meta.len(),
            mtime_ms,
            kind,
        });
    }
    out
}

async fn build_imported_signature_index(config: &AppConfig) -> HashMap<String, String> {
    let mut index = HashMap::new();
    let local_root = config.local_root.clone();
    let cats = config.categories.clone();
    let (local_res, nas_scan) = tokio::join!(
        tokio::task::spawn_blocking(move || scan_local_root(&local_root, &cats)),
        scan_nas_root(config)
    );
    let local_albums = local_res.unwrap_or_default();

    for (album_id, album) in nas_scan.albums {
        for f in album.files {
            index.insert(format!("{}|{}", f.name.to_ascii_lowercase(), f.size), album_id.clone());
        }
    }
    for (album_id, album) in local_albums {
        for f in album.files {
            index.insert(format!("{}|{}", f.name.to_ascii_lowercase(), f.size), album_id.clone());
        }
    }
    index
}

fn to_date_parts(iso: Option<&str>, mtime_ms: f64) -> (String, String) {
    let dt_utc = iso
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc)))
        .or_else(|| DateTime::from_timestamp_millis(mtime_ms as i64))
        .unwrap_or_else(Utc::now);
    let local = dt_utc.with_timezone(&Local);
    (
        local.format("%Y-%m-%d").to_string(),
        local.format("%Y%m%d").to_string(),
    )
}

pub async fn scan_ingest_device(
    config: &AppConfig,
    device: &IngestDevice,
) -> IngestScanResult {
    let mount = Path::new(&device.mount_path);
    let scan_root = if device.has_dcim {
        mount.join("DCIM")
    } else {
        mount.to_path_buf()
    };

    let (discovered, imported_index) = tokio::join!(
        tokio::task::spawn_blocking(move || walk_media_files(&scan_root)),
        build_imported_signature_index(config)
    );
    let discovered = discovered.unwrap_or_default();

    struct UnitGrp {
        stem: String,
        dir_path: String,
        files: Vec<DiscoveredFile>,
    }

    let mut unit_map: HashMap<String, UnitGrp> = HashMap::new();
    for f in discovered {
        let stem = extract_logical_stem(&f.name);
        let key = format!("{}::{}", f.dir_path, stem.to_ascii_lowercase());
        unit_map
            .entry(key)
            .or_insert_with(|| UnitGrp {
                stem,
                dir_path: f.dir_path.clone(),
                files: Vec::new(),
            })
            .files
            .push(f);
    }

    let mut candidates = Vec::new();
    for grp in unit_map.into_values() {
        let primary = grp
            .files
            .iter()
            .find(|f| f.kind == FileKind::Jpeg)
            .or_else(|| grp.files.iter().find(|f| f.kind == FileKind::Raw))
            .or_else(|| grp.files.iter().find(|f| f.kind == FileKind::Image))
            .or_else(|| grp.files.first());
        let Some(primary) = primary else {
            continue;
        };

        let exif = read_exif_summary(
            Path::new(&primary.absolute_path),
            primary.size,
            primary.mtime_ms,
        );
        let (captured_date, captured_date_compact) =
            to_date_parts(exif.captured_at.as_deref(), primary.mtime_ms);

        let mut existing_album_id: Option<String> = None;
        let mut all_imported = true;
        for f in &grp.files {
            if matches!(f.kind, FileKind::Rrdata | FileKind::Xmp) {
                continue;
            }
            if let Some(found) =
                imported_index.get(&format!("{}|{}", f.name.to_ascii_lowercase(), f.size))
            {
                existing_album_id = Some(found.clone());
            } else {
                all_imported = false;
            }
        }

        let total_bytes: u64 = grp.files.iter().map(|f| f.size).sum();
        let mut hasher = Sha1::new();
        hasher.update(format!("{}/{}", grp.dir_path, grp.stem).as_bytes());
        let id = hex::encode(hasher.finalize())[..14].to_string();

        let source_dir = Path::new(&grp.dir_path)
            .strip_prefix(mount)
            .ok()
            .map(|p| {
                let s = p.to_string_lossy().into_owned();
                if s.is_empty() { ".".to_string() } else { s }
            })
            .unwrap_or_else(|| ".".to_string());

        let preview_path = Some(primary.absolute_path.clone());
        let files = grp
            .files
            .into_iter()
            .map(|f| IngestCandidateFile {
                name: f.name,
                absolute_path: f.absolute_path,
                size: f.size,
                mtime_ms: f.mtime_ms,
                kind: f.kind,
            })
            .collect();

        candidates.push(IngestCandidatePhoto {
            id,
            stem: grp.stem,
            source_dir,
            files,
            captured_date,
            captured_date_compact,
            captured_at: exif.captured_at,
            total_bytes,
            already_imported: all_imported && existing_album_id.is_some(),
            existing_album_id,
            preview_path,
        });
    }

    candidates.sort_by(|a, b| a.stem.cmp(&b.stem));

    let total_photos = candidates.len();
    let new_photos = candidates.iter().filter(|p| !p.already_imported).count();
    let already_imported_photos = candidates.iter().filter(|p| p.already_imported).count();
    let total_bytes: u64 = candidates.iter().map(|p| p.total_bytes).sum();

    let mut groups_map: HashMap<String, IngestDateGroup> = HashMap::new();
    for photo in candidates {
        let g = groups_map
            .entry(photo.captured_date.clone())
            .or_insert_with(|| IngestDateGroup {
                date: photo.captured_date.clone(),
                date_compact: photo.captured_date_compact.clone(),
                photo_count: 0,
                new_count: 0,
                already_imported_count: 0,
                total_bytes: 0,
                photos: Vec::new(),
            });
        g.photo_count += 1;
        g.total_bytes += photo.total_bytes;
        if photo.already_imported {
            g.already_imported_count += 1;
        } else {
            g.new_count += 1;
        }
        g.photos.push(photo);
    }

    let mut groups: Vec<IngestDateGroup> = groups_map.into_values().collect();
    groups.sort_by(|a, b| b.date.cmp(&a.date));

    IngestScanResult {
        device: device.clone(),
        total_photos,
        new_photos,
        already_imported_photos,
        total_bytes,
        groups,
    }
}

pub async fn run_ingest(
    config: &AppConfig,
    device: &IngestDevice,
    request: &IngestRequest,
) -> Result<IngestResult> {
    let album_id = format!(
        "{}/{}/{}",
        request.category.as_str(),
        request.year,
        request.album_folder_name.trim()
    );
    let parsed = parse_and_validate_album_id(&album_id)?;
    let dest_path = resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?;

    let scan = scan_ingest_device(config, device).await;
    let mut by_id: HashMap<String, IngestCandidatePhoto> = HashMap::new();
    for g in scan.groups {
        for p in g.photos {
            by_id.insert(p.id.clone(), p);
        }
    }

    std::fs::create_dir_all(&dest_path)?;

    let mut copied_files = 0usize;
    let mut copied_photos = 0usize;
    let mut skipped_photos = 0usize;
    let mut bytes_copied = 0u64;
    let mut errors = Vec::new();

    for photo_id in &request.photo_ids {
        let Some(candidate) = by_id.get(photo_id) else {
            continue;
        };
        if request.skip_already_imported && candidate.already_imported {
            skipped_photos += 1;
            continue;
        }

        let mut photo_copied_any = false;
        for f in &candidate.files {
            let target_file = dest_path.join(&f.name);
            if let Ok(existing) = std::fs::metadata(&target_file) {
                if existing.len() == f.size {
                    continue;
                }
            }
            match std::fs::copy(&f.absolute_path, &target_file) {
                Ok(_) => {
                    let secs = (f.mtime_ms / 1000.0).floor().max(0.0) as u64;
                    let nsecs = (((f.mtime_ms % 1000.0).max(0.0)) * 1_000_000.0) as u32;
                    let sys_time = std::time::UNIX_EPOCH + std::time::Duration::new(secs, nsecs);
                    if let Ok(fh) = std::fs::OpenOptions::new().write(true).open(&target_file) {
                        let _ = fh.set_modified(sys_time);
                    }
                    copied_files += 1;
                    bytes_copied += f.size;
                    photo_copied_any = true;
                }
                Err(err) => {
                    errors.push(format!("Failed to copy {}: {}", f.name, err));
                }
            }
        }

        if photo_copied_any {
            copied_photos += 1;
        } else {
            skipped_photos += 1;
        }
    }

    Ok(IngestResult {
        album_id: parsed.normalized_id,
        destination_path: dest_path.to_string_lossy().into_owned(),
        copied_files,
        copied_photos,
        skipped_photos,
        bytes_copied,
        errors,
    })
}
