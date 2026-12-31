use crate::config::{build_album_id_in_root, is_valid_segment, resolve_album_path};
use crate::events::{global_event_hub, JobLogEntry, ServerEvent};
use crate::exif::read_exif_summary;
use crate::models::{
    AppConfig, FileKind, IngestCandidateFile, IngestCandidatePhoto, IngestDateGroup, IngestDevice,
    IngestRequest, IngestResult, IngestScanResult,
};
use crate::scanner::{
    classify_file_kind, extract_logical_stem, get_cached_cloud_scan, invalidate_cloud_scan_cache,
    is_file_in_export_subfolder,
};
use anyhow::Result;
use chrono::{DateTime, Local, Utc};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};
use uuid::Uuid;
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
    let roots = config.roots.clone();
    let custom_exts = config.editor.sidecar_extensions.clone();
    let rules = config.folder_rules.clone();
    let (local_res, cloud_scan) = tokio::join!(
        tokio::task::spawn_blocking(move || {
            crate::scanner::scan_local_root_with_rules(&local_root, &roots, &custom_exts, &rules)
        }),
        get_cached_cloud_scan(config, false)
    );
    let local_albums = local_res.unwrap_or_default();

    let mut insert_file = |rel_name: &str, size: u64, album_id: &str| {
        if is_file_in_export_subfolder(rel_name, &config.folder_rules) {
            return;
        }
        let base = rel_name
            .replace('\\', "/")
            .rsplit('/')
            .next()
            .unwrap_or(rel_name)
            .to_ascii_lowercase();
        index.insert(format!("{}|{}", base, size), album_id.to_string());
    };

    for (album_id, album) in cloud_scan.albums {
        for f in album.files {
            insert_file(&f.name, f.size, &album_id);
        }
    }
    for (album_id, album) in local_albums {
        for f in album.files {
            insert_file(&f.name, f.size, &album_id);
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
    let scan_roots = if device.has_dcim {
        let mut dirs = vec![mount.join("DCIM")];
        for extra in [
            "PRIVATE/M4ROOT/CLIP",
            "PRIVATE/AVCHD/BDMV/STREAM",
            "MP_ROOT",
            "PRIVATE/SONY",
            "CANONMSC",
            "MISC",
        ] {
            let cand = mount.join(extra);
            if cand.is_dir() {
                dirs.push(cand);
            }
        }
        dirs
    } else {
        vec![mount.to_path_buf()]
    };

    let (discovered, imported_index) = tokio::join!(
        tokio::task::spawn_blocking(move || {
            let mut seen = HashSet::new();
            let mut all = Vec::new();
            for dir in scan_roots {
                for f in walk_media_files(&dir) {
                    if seen.insert(f.absolute_path.clone()) {
                        all.push(f);
                    }
                }
            }
            all
        }),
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
            if matches!(f.kind, FileKind::EditSidecar | FileKind::Xmp) {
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

fn format_ingest_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return "0 B".to_string();
    }
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if val >= 10.0 || idx == 0 {
        format!("{:.0} {}", val, UNITS[idx])
    } else {
        format!("{:.1} {}", val, UNITS[idx])
    }
}

enum ChunkCopyOutcome {
    Copied,
    Cancelled,
}

fn copy_file_with_progress(
    src: &Path,
    dst: &Path,
    file_name: &str,
    file_total: u64,
    mtime_ms: f64,
    verify_checksum: bool,
    cancel_flag: &AtomicBool,
    job_id: &str,
    album_id: &str,
    completed_files: usize,
    total_files: usize,
    bytes_before: u64,
    total_bytes: u64,
    job_started: Instant,
    last_emit: &mut Instant,
) -> std::io::Result<ChunkCopyOutcome> {
    let mut reader = std::fs::File::open(src)?;
    let mut writer = std::fs::File::create(dst)?;
    let mut buf = vec![0u8; 1024 * 1024]; // 1 MiB chunks
    let mut file_done = 0u64;
    let mut src_hasher = verify_checksum.then(Sha256::new);

    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            drop(writer);
            let _ = std::fs::remove_file(dst);
            return Ok(ChunkCopyOutcome::Cancelled);
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if let Some(ref mut h) = src_hasher {
            h.update(&buf[..n]);
        }
        writer.write_all(&buf[..n])?;
        file_done += n as u64;

        if last_emit.elapsed() >= Duration::from_millis(150) {
            *last_emit = Instant::now();
            let agg_bytes = bytes_before + file_done;
            let eff_total = total_bytes.max(agg_bytes);
            let elapsed_f = job_started.elapsed().as_secs_f64().max(0.001);
            let speed_f = agg_bytes as f64 / elapsed_f;
            let eta = if eff_total > agg_bytes && speed_f > 1024.0 {
                Some(((eff_total - agg_bytes) as f64 / speed_f).ceil() as u64)
            } else {
                None
            };
            let pct = if eff_total > 0 {
                ((agg_bytes as f64 / eff_total as f64) * 100.0)
                    .round()
                    .clamp(0.0, 99.0) as u8
            } else {
                0
            };
            let cur_pct = if file_total > 0 {
                ((file_done as f64 / file_total as f64) * 100.0)
                    .round()
                    .clamp(0.0, 100.0) as u8
            } else {
                0
            };
            global_event_hub().publish(ServerEvent::JobProgress {
                job_id: job_id.to_string(),
                kind: "ingest".to_string(),
                album_id: Some(album_id.to_string()),
                status: "running".to_string(),
                phase: Some("transferring".to_string()),
                indeterminate: false,
                percent: pct,
                current_file: Some(file_name.to_string()),
                completed: completed_files,
                total: total_files,
                bytes_transferred: Some(agg_bytes),
                bytes_total: (eff_total > 0).then_some(eff_total),
                speed_bps: (speed_f > 1.0).then_some(speed_f.round() as u64),
                eta_seconds: eta,
                elapsed_seconds: Some(elapsed_f.floor() as u64),
                current_file_bytes: Some(file_done),
                current_file_total: (file_total > 0).then_some(file_total),
                current_file_percent: Some(cur_pct),
                message: format!("Copying {}/{} file(s)", completed_files, total_files),
                log_entry: None,
            });
        }
    }

    writer.flush()?;
    drop(writer);

    if let Some(h) = src_hasher {
        let src_digest = h.finalize();
        let mut dst_reader = std::fs::File::open(dst)?;
        let mut dst_hasher = Sha256::new();
        loop {
            let n = dst_reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            dst_hasher.update(&buf[..n]);
        }
        let dst_digest = dst_hasher.finalize();
        if src_digest != dst_digest {
            let _ = std::fs::remove_file(dst);
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "SHA-256 checksum mismatch after copy",
            ));
        }
    }

    let secs = (mtime_ms / 1000.0).floor().max(0.0) as u64;
    let nsecs = (((mtime_ms % 1000.0).max(0.0)) * 1_000_000.0) as u32;
    let sys_time = std::time::UNIX_EPOCH + std::time::Duration::new(secs, nsecs);
    if let Ok(fh) = std::fs::OpenOptions::new().write(true).open(dst) {
        let _ = fh.set_modified(sys_time);
    }
    Ok(ChunkCopyOutcome::Copied)
}

pub async fn run_ingest(
    config: &AppConfig,
    device: &IngestDevice,
    request: &IngestRequest,
) -> Result<IngestResult> {
    let root = config
        .roots
        .iter()
        .find(|r| r.id == request.root_id)
        .ok_or_else(|| anyhow::anyhow!("Unknown library root \"{}\"", request.root_id))?;
    let parsed = build_album_id_in_root(root, request.relative_album_path.trim())?;
    let dest_path = resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?;
    let raw_subfolder = request
        .raw_subfolder
        .as_deref()
        .unwrap_or(config.ingest_raw_subfolder.as_str())
        .trim()
        .to_string();
    if !raw_subfolder.is_empty() && !is_valid_segment(&raw_subfolder) {
        anyhow::bail!(
            "Invalid RAW subfolder \"{}\": must be a single safe folder name",
            raw_subfolder
        );
    }

    let scan = scan_ingest_device(config, device).await;
    let mut by_id: HashMap<String, IngestCandidatePhoto> = HashMap::new();
    for g in scan.groups {
        for p in g.photos {
            by_id.insert(p.id.clone(), p);
        }
    }

    std::fs::create_dir_all(&dest_path)?;

    // Pre-compute total files & bytes across selected non-skipped photos
    let mut selected_candidates: Vec<IngestCandidatePhoto> = Vec::new();
    let mut skipped_photos = 0usize;
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;
    for photo_id in &request.photo_ids {
        let Some(candidate) = by_id.get(photo_id) else {
            continue;
        };
        if request.skip_already_imported && candidate.already_imported {
            skipped_photos += 1;
            continue;
        }
        for f in &candidate.files {
            total_files += 1;
            total_bytes += f.size;
        }
        selected_candidates.push(candidate.clone());
    }

    let job_id = Uuid::new_v4().to_string()[..8].to_string();
    let job_started = Instant::now();
    let hub = global_event_hub();
    let cancel_flag = hub.register_job(&job_id);
    let norm_id = parsed.normalized_id.clone();

    hub.publish(ServerEvent::JobProgress {
        job_id: job_id.clone(),
        kind: "ingest".to_string(),
        album_id: Some(norm_id.clone()),
        status: "running".to_string(),
        phase: Some("transferring".to_string()),
        indeterminate: total_files == 0,
        percent: 0,
        current_file: None,
        completed: 0,
        total: total_files,
        bytes_transferred: Some(0),
        bytes_total: (total_bytes > 0).then_some(total_bytes),
        speed_bps: None,
        eta_seconds: None,
        elapsed_seconds: Some(0),
        current_file_bytes: None,
        current_file_total: None,
        current_file_percent: None,
        message: format!("Importing {} file(s)...", total_files),
        log_entry: Some(JobLogEntry::now(
            "info",
            None,
            format!(
                "Import plan: {} shot(s), {} file(s) ({})",
                selected_candidates.len(),
                total_files,
                format_ingest_bytes(total_bytes)
            ),
            (total_bytes > 0).then_some(total_bytes),
            None,
            "info",
        )),
    });

    let cancel_clone = Arc::clone(&cancel_flag);
    let dest_owned = dest_path.clone();
    let raw_subfolder_owned = raw_subfolder;
    let job_id_owned = job_id.clone();
    let norm_owned = norm_id.clone();
    let verify_checksums = request.verify_checksums;

    let (
        copied_files,
        copied_photos,
        skipped_extra,
        bytes_copied,
        verified_files,
        errors,
        cancelled,
    ) =
        tokio::task::spawn_blocking(move || {
            let mut copied_files = 0usize;
            let mut copied_photos = 0usize;
            let mut skipped_extra = 0usize;
            let mut bytes_copied = 0u64;
            let mut verified_files = 0usize;
            let mut completed_files = 0usize;
            let mut errors = Vec::new();
            let mut cancelled = false;
            let mut raw_dir_created = false;
            let mut last_emit = Instant::now() - Duration::from_secs(1);

            for candidate in &selected_candidates {
                if cancel_clone.load(Ordering::SeqCst) {
                    cancelled = true;
                    errors.push("Ingest cancelled by user.".to_string());
                    break;
                }

                let mut photo_copied_any = false;
                for f in &candidate.files {
                    if cancel_clone.load(Ordering::SeqCst) {
                        cancelled = true;
                        errors.push("Ingest cancelled by user.".to_string());
                        break;
                    }
                    let target_file = if f.kind == FileKind::Raw && !raw_subfolder_owned.is_empty()
                    {
                        let raw_dir = dest_owned.join(&raw_subfolder_owned);
                        if !raw_dir_created {
                            if let Err(err) = std::fs::create_dir_all(&raw_dir) {
                                errors.push(format!(
                                    "Failed to create RAW subfolder {}: {}",
                                    raw_subfolder_owned, err
                                ));
                                continue;
                            }
                            raw_dir_created = true;
                        }
                        raw_dir.join(&f.name)
                    } else {
                        dest_owned.join(&f.name)
                    };
                    if let Ok(existing) = std::fs::metadata(&target_file) {
                        if existing.len() == f.size {
                            completed_files += 1;
                            bytes_copied += f.size;
                            continue;
                        }
                    }

                    match copy_file_with_progress(
                        Path::new(&f.absolute_path),
                        &target_file,
                        &f.name,
                        f.size,
                        f.mtime_ms,
                        verify_checksums,
                        &cancel_clone,
                        &job_id_owned,
                        &norm_owned,
                        completed_files,
                        total_files,
                        bytes_copied,
                        total_bytes,
                        job_started,
                        &mut last_emit,
                    ) {
                        Ok(ChunkCopyOutcome::Copied) => {
                            copied_files += 1;
                            completed_files += 1;
                            bytes_copied += f.size;
                            if verify_checksums {
                                verified_files += 1;
                            }
                            photo_copied_any = true;
                            let elapsed_f = job_started.elapsed().as_secs_f64().max(0.001);
                            let speed_f = bytes_copied as f64 / elapsed_f;
                            let eff_total = total_bytes.max(bytes_copied);
                            let eta = if eff_total > bytes_copied && speed_f > 1024.0 {
                                Some(((eff_total - bytes_copied) as f64 / speed_f).ceil() as u64)
                            } else {
                                None
                            };
                            let pct = if eff_total > 0 {
                                ((bytes_copied as f64 / eff_total as f64) * 100.0)
                                    .round()
                                    .clamp(0.0, 99.0) as u8
                            } else if total_files > 0 {
                                ((completed_files as f64 / total_files as f64) * 100.0)
                                    .round()
                                    .clamp(0.0, 99.0) as u8
                            } else {
                                99
                            };
                            last_emit = Instant::now();
                            global_event_hub().publish(ServerEvent::JobProgress {
                                job_id: job_id_owned.clone(),
                                kind: "ingest".to_string(),
                                album_id: Some(norm_owned.clone()),
                                status: "running".to_string(),
                                phase: Some("transferring".to_string()),
                                indeterminate: false,
                                percent: pct,
                                current_file: Some(f.name.clone()),
                                completed: completed_files,
                                total: total_files,
                                bytes_transferred: Some(bytes_copied),
                                bytes_total: (eff_total > 0).then_some(eff_total),
                                speed_bps: (speed_f > 1.0).then_some(speed_f.round() as u64),
                                eta_seconds: eta,
                                elapsed_seconds: Some(elapsed_f.floor() as u64),
                                current_file_bytes: Some(f.size),
                                current_file_total: Some(f.size),
                                current_file_percent: Some(100),
                                message: format!("Imported {}/{} file(s)", completed_files, total_files),
                                log_entry: Some(JobLogEntry::now(
                                    "copy",
                                    Some(f.name.clone()),
                                    format!("Copied {} ({})", f.name, format_ingest_bytes(f.size)),
                                    Some(f.size),
                                    (speed_f > 1.0).then_some(speed_f.round() as u64),
                                    "done",
                                )),
                            });
                        }
                        Ok(ChunkCopyOutcome::Cancelled) => {
                            cancelled = true;
                            errors.push("Ingest cancelled by user.".to_string());
                            break;
                        }
                        Err(err) => {
                            errors.push(format!("Failed to copy {}: {}", f.name, err));
                            global_event_hub().publish(ServerEvent::JobProgress {
                                job_id: job_id_owned.clone(),
                                kind: "ingest".to_string(),
                                album_id: Some(norm_owned.clone()),
                                status: "running".to_string(),
                                phase: Some("transferring".to_string()),
                                indeterminate: false,
                                percent: 0,
                                current_file: Some(f.name.clone()),
                                completed: completed_files,
                                total: total_files,
                                bytes_transferred: Some(bytes_copied),
                                bytes_total: (total_bytes > 0).then_some(total_bytes),
                                speed_bps: None,
                                eta_seconds: None,
                                elapsed_seconds: Some(job_started.elapsed().as_secs()),
                                current_file_bytes: None,
                                current_file_total: Some(f.size),
                                current_file_percent: None,
                                message: format!("Error copying {}", f.name),
                                log_entry: Some(JobLogEntry::now(
                                    "error",
                                    Some(f.name.clone()),
                                    format!("Failed to copy {}: {}", f.name, err),
                                    Some(f.size),
                                    None,
                                    "error",
                                )),
                            });
                        }
                    }
                }

                if cancelled {
                    break;
                }
                if photo_copied_any {
                    copied_photos += 1;
                } else {
                    skipped_extra += 1;
                }
            }

            (
                copied_files,
                copied_photos,
                skipped_extra,
                bytes_copied,
                verified_files,
                errors,
                cancelled,
            )
        })
        .await?;

    skipped_photos += skipped_extra;
    hub.unregister_job(&job_id);
    invalidate_cloud_scan_cache();
    let duration_ms = job_started.elapsed().as_millis() as u64;
    let avg_speed = if duration_ms > 0 && bytes_copied > 0 {
        Some(((bytes_copied as f64) / (duration_ms as f64 / 1000.0)).round() as u64)
    } else {
        None
    };
    let finish_msg = if cancelled {
        format!("Ingest cancelled after {} photo(s).", copied_photos)
    } else if verify_checksums {
        format!(
            "Imported {} photo(s) ({} files, {}, {} SHA-256 verified).",
            copied_photos,
            copied_files,
            format_ingest_bytes(bytes_copied),
            verified_files
        )
    } else {
        format!(
            "Imported {} photo(s) ({} files, {}).",
            copied_photos,
            copied_files,
            format_ingest_bytes(bytes_copied)
        )
    };
    hub.publish(ServerEvent::JobFinished {
        job_id,
        kind: "ingest".to_string(),
        album_id: Some(norm_id.clone()),
        status: if cancelled { "failed" } else { "completed" }.to_string(),
        message: finish_msg,
        transferred_count: Some(copied_files),
        bytes_transferred: Some(bytes_copied),
        duration_ms: Some(duration_ms),
        average_speed_bps: avg_speed,
    });

    if !cancelled && copied_photos > 0 && config.auto_warm_previews {
        let cfg_warm = config.clone();
        let alb_warm = norm_id;
        let dest_warm = dest_path.clone();
        let root_warm = root.clone();
        let year_warm = parsed.year.clone();
        let folder_warm = parsed.folder_name.clone();
        tokio::spawn(async move {
            let custom_exts = cfg_warm.editor.sidecar_extensions.clone();
            let rules = cfg_warm.folder_rules.clone();
            let dest_for_scan = dest_warm.clone();
            let alb_for_scan = alb_warm.clone();
            let units_opt = tokio::task::spawn_blocking(move || {
                if !dest_for_scan.is_dir() {
                    return None;
                }
                let scanned = crate::scanner::scan_directory_files_with_rules(
                    &dest_for_scan,
                    &alb_for_scan,
                    &root_warm,
                    year_warm,
                    &folder_warm,
                    &custom_exts,
                    &rules,
                );
                Some(crate::scanner::group_files_into_photo_units_with_rules(
                    &alb_for_scan,
                    &scanned.files,
                    &[],
                    false,
                    &custom_exts,
                    &rules,
                ))
            })
            .await
            .ok()
            .flatten();
            if let Some(units) = units_opt {
                crate::thumbnails::schedule_album_preview_warm(
                    &cfg_warm,
                    &alb_warm,
                    dest_warm,
                    &units,
                );
            }
        });
    }

    Ok(IngestResult {
        album_id: parsed.normalized_id,
        destination_path: dest_path.to_string_lossy().into_owned(),
        copied_files,
        copied_photos,
        skipped_photos,
        bytes_copied,
        verified_files,
        errors,
    })
}
