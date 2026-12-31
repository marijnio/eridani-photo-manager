use crate::cache_db;
use crate::config::{build_album_id_in_root, is_valid_segment, resolve_album_path, ARCHIVE_META_DIR};
use crate::events::{global_event_hub, JobLogEntry, ServerEvent};
use crate::exif::read_exif_summary;
use crate::models::{
    AppConfig, CloudMode, FileKind, IngestCandidateFile, IngestCandidatePhoto, IngestDateGroup,
    IngestDevice, IngestManifest, IngestManifestEntry, IngestRequest, IngestResult,
    IngestScanResult, PickFlag, XmpMetadata,
};
use crate::scanner::{
    classify_file_kind, extract_logical_stem, get_cached_cloud_scan, invalidate_cloud_scan_cache,
    is_file_in_export_subfolder,
};
use crate::xmp::{read_xmp_file, write_xmp_merged_metadata};
use anyhow::Result;
use chrono::{DateTime, Datelike, Local, Utc};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};
use uuid::Uuid;
use walkdir::WalkDir;

const MANIFESTS_SUBDIR: &str = "manifests";

fn manifests_dir(local_root: &str) -> PathBuf {
    Path::new(local_root)
        .join(ARCHIVE_META_DIR)
        .join(MANIFESTS_SUBDIR)
}

fn manifest_file_path(local_root: &str, album_id: &str) -> PathBuf {
    let mut safe = String::with_capacity(album_id.len());
    for ch in album_id.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            safe.push(ch);
        } else {
            safe.push('_');
        }
    }
    let trimmed = safe.trim_matches('_');
    let name = if trimmed.is_empty() { "album" } else { trimmed };
    manifests_dir(local_root).join(format!("{}.json", name))
}

fn load_all_manifests(local_root: &str) -> Vec<IngestManifest> {
    let dir = manifests_dir(local_root);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(manifest) = serde_json::from_str::<IngestManifest>(&raw) {
                out.push(manifest);
            }
        }
    }
    out
}

fn save_or_merge_manifest(
    local_root: &str,
    album_id: &str,
    new_entries: Vec<IngestManifestEntry>,
) -> Result<PathBuf> {
    let dir = manifests_dir(local_root);
    std::fs::create_dir_all(&dir)?;
    let path = manifest_file_path(local_root, album_id);
    let mut by_name: HashMap<String, IngestManifestEntry> = HashMap::new();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(existing) = serde_json::from_str::<IngestManifest>(&raw) {
            for e in existing.files {
                by_name.insert(e.name.to_ascii_lowercase(), e);
            }
        }
    }
    for e in new_entries {
        by_name.insert(e.name.to_ascii_lowercase(), e);
    }
    let mut files: Vec<IngestManifestEntry> = by_name.into_values().collect();
    files.sort_by(|a, b| a.name.cmp(&b.name));
    let manifest = IngestManifest {
        album_id: album_id.to_string(),
        updated_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        files,
    };
    let json = serde_json::to_string_pretty(&manifest)? + "\n";
    let tmp = path.with_extension(format!("json.tmp.{}", Uuid::new_v4()));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(json.as_bytes())?;
        f.sync_all()?;
    }
    if let Err(err) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(path)
}

fn exif_dedup_key(captured_at: Option<&str>, camera_model: Option<&str>, size: u64) -> Option<String> {
    let dt = captured_at?.trim();
    if dt.is_empty() || size == 0 {
        return None;
    }
    let cam = camera_model.unwrap_or("").trim().to_ascii_lowercase();
    Some(format!("exif|{}|{}|{}", dt, cam, size))
}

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
    let local_root_for_manifests = config.local_root.clone();
    let roots = config.roots.clone();
    let custom_exts = config.editor.sidecar_extensions.clone();
    let rules = config.folder_rules.clone();
    let (local_res, cloud_scan, manifests, redb_hashes) = tokio::join!(
        tokio::task::spawn_blocking(move || {
            crate::scanner::scan_local_root_with_rules(&local_root, &roots, &custom_exts, &rules)
        }),
        get_cached_cloud_scan(config, false),
        tokio::task::spawn_blocking(move || load_all_manifests(&local_root_for_manifests)),
        tokio::task::spawn_blocking(cache_db::load_all_content_hashes)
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
    for (sig, album_id) in redb_hashes.unwrap_or_default() {
        index.entry(sig).or_insert(album_id);
    }
    for manifest in manifests.unwrap_or_default() {
        for f in manifest.files {
            let orig_base = f.original_name.to_ascii_lowercase();
            if !orig_base.is_empty() {
                index
                    .entry(format!("orig|{}|{}", orig_base, f.size))
                    .or_insert_with(|| manifest.album_id.clone());
                index
                    .entry(format!("{}|{}", orig_base, f.size))
                    .or_insert_with(|| manifest.album_id.clone());
            }
            if let Some(exif_sig) =
                exif_dedup_key(f.captured_at.as_deref(), f.camera_model.as_deref(), f.size)
            {
                index
                    .entry(exif_sig)
                    .or_insert_with(|| manifest.album_id.clone());
            }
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
            let by_name = imported_index.get(&format!("{}|{}", f.name.to_ascii_lowercase(), f.size));
            let by_orig = imported_index
                .get(&format!("orig|{}|{}", f.name.to_ascii_lowercase(), f.size));
            let by_exif = exif_dedup_key(
                exif.captured_at.as_deref(),
                exif.camera_model.as_deref(),
                f.size,
            )
            .and_then(|k| imported_index.get(&k));
            if let Some(found) = by_name.or(by_orig).or(by_exif) {
                existing_album_id = Some(found.clone());
            } else {
                all_imported = false;
            }
        }

        let has_raw = grp.files.iter().any(|f| f.kind == FileKind::Raw);
        let has_jpeg = grp
            .files
            .iter()
            .any(|f| matches!(f.kind, FileKind::Jpeg | FileKind::Image));
        let has_video = grp.files.iter().any(|f| f.kind == FileKind::Video);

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
            camera_model: exif.camera_model,
            lens_model: exif.lens_model,
            has_raw,
            has_jpeg,
            has_video,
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

fn sanitize_filename_token(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_sep = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
            prev_sep = false;
        } else if ch.is_whitespace() || ch == '.' || ch == '/' || ch == '\\' || ch == ':' {
            if !prev_sep && !out.is_empty() {
                out.push('-');
                prev_sep = true;
            }
        }
    }
    out.trim_matches(|c| c == '-' || c == '_').to_string()
}

pub fn render_ingest_filename_stem(
    template: &str,
    candidate: &IngestCandidatePhoto,
    seq: usize,
    job_code: &str,
) -> String {
    let tpl = template.trim();
    if tpl.is_empty() {
        return candidate.stem.clone();
    }
    let dt_utc = candidate
        .captured_at
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc)));
    let (year, month, day, time_hms) = if let Some(dt) = dt_utc {
        let local = dt.with_timezone(&Local);
        (
            format!("{:04}", local.year()),
            format!("{:02}", local.month()),
            format!("{:02}", local.day()),
            local.format("%H%M%S").to_string(),
        )
    } else {
        let compact = &candidate.captured_date_compact;
        if compact.len() == 8 && compact.chars().all(|c| c.is_ascii_digit()) {
            (
                compact[0..4].to_string(),
                compact[4..6].to_string(),
                compact[6..8].to_string(),
                "000000".to_string(),
            )
        } else {
            let now = Local::now();
            (
                format!("{:04}", now.year()),
                format!("{:02}", now.month()),
                format!("{:02}", now.day()),
                "000000".to_string(),
            )
        }
    };
    let date_hyphen = format!("{}-{}-{}", year, month, day);
    let date_compact = format!("{}{}{}", year, month, day);
    let camera = candidate
        .camera_model
        .as_deref()
        .map(sanitize_filename_token)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Camera".to_string());
    let lens = candidate
        .lens_model
        .as_deref()
        .map(sanitize_filename_token)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Lens".to_string());
    let orig = sanitize_filename_token(&candidate.stem);
    let job = sanitize_filename_token(job_code);

    let mut rendered = tpl
        .replace("{year}", &year)
        .replace("{month}", &month)
        .replace("{day}", &day)
        .replace("{date}", &date_hyphen)
        .replace("{dateCompact}", &date_compact)
        .replace("{time}", &time_hms)
        .replace("{camera}", &camera)
        .replace("{lens}", &lens)
        .replace("{orig}", &orig)
        .replace("{jobCode}", &job)
        .replace("{seq}", &format!("{:04}", seq));

    // Support {seq:N} padding syntax
    while let Some(start) = rendered.find("{seq:") {
        let rest = &rendered[start + 5..];
        let Some(end) = rest.find('}') else {
            break;
        };
        let width_str = &rest[..end];
        let width = width_str.parse::<usize>().unwrap_or(4).clamp(1, 10);
        let replacement = format!("{:0width$}", seq, width = width);
        rendered.replace_range(start..start + 5 + end + 1, &replacement);
    }

    let cleaned: String = rendered
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control())
        .collect::<String>()
        .replace("..", "_");
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    let collapsed = trimmed
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("_");
    let final_stem = collapsed.trim_matches(|c| c == '_' || c == '-').to_string();
    if final_stem.is_empty() {
        candidate.stem.clone()
    } else {
        final_stem
    }
}

fn replace_file_stem_preserving_suffix(orig_name: &str, orig_stem: &str, new_stem: &str) -> String {
    if new_stem == orig_stem {
        return orig_name.to_string();
    }
    let orig_len = orig_stem.len();
    if orig_name.len() >= orig_len
        && orig_name[..orig_len].eq_ignore_ascii_case(orig_stem)
    {
        let tail = &orig_name[orig_len..];
        if tail.is_empty() || tail.starts_with('.') {
            return format!("{}{}", new_stem, tail);
        }
    }
    // Fallback: preserve extension(s)
    match orig_name.find('.') {
        Some(idx) => format!("{}{}", new_stem, &orig_name[idx..]),
        None => new_stem.to_string(),
    }
}

fn resolve_collision_free_stem(
    desired_stem: &str,
    candidate: &IngestCandidatePhoto,
    dest_dir: &Path,
    raw_subfolder: &str,
) -> String {
    let mut attempt = 0usize;
    loop {
        let test_stem = if attempt == 0 {
            desired_stem.to_string()
        } else {
            format!("{}_{}", desired_stem, attempt + 1)
        };
        let mut collides = false;
        for f in &candidate.files {
            let renamed = replace_file_stem_preserving_suffix(&f.name, &candidate.stem, &test_stem);
            let target = if f.kind == FileKind::Raw && !raw_subfolder.is_empty() {
                dest_dir.join(raw_subfolder).join(&renamed)
            } else {
                dest_dir.join(&renamed)
            };
            if let Ok(meta) = std::fs::metadata(&target) {
                if meta.len() != f.size {
                    collides = true;
                    break;
                }
            }
        }
        if !collides || attempt >= 999 {
            return test_stem;
        }
        attempt += 1;
    }
}

struct ChunkCopyResult {
    digest_hex: Option<String>,
    backup_copied: bool,
    backup_verified: bool,
    backup_warning: Option<String>,
}

enum ChunkCopyOutcome {
    Copied(ChunkCopyResult),
    Cancelled,
}

#[allow(clippy::too_many_arguments)]
fn copy_file_with_progress(
    src: &Path,
    dst: &Path,
    backup_dst: Option<&Path>,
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
    let mut backup_warning: Option<String> = None;
    let mut backup_writer: Option<std::fs::File> = None;
    if let Some(bdst) = backup_dst {
        if let Some(parent) = bdst.parent() {
            if let Err(err) = std::fs::create_dir_all(parent) {
                backup_warning = Some(format!(
                    "Backup folder creation failed for {}: {}",
                    file_name, err
                ));
            }
        }
        if backup_warning.is_none() {
            match std::fs::File::create(bdst) {
                Ok(fh) => backup_writer = Some(fh),
                Err(err) => {
                    backup_warning = Some(format!("Backup write failed for {}: {}", file_name, err));
                }
            }
        }
    }

    let mut buf = vec![0u8; 1024 * 1024]; // 1 MiB chunks
    let mut file_done = 0u64;
    let mut src_hasher = verify_checksum.then(Sha256::new);

    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            drop(writer);
            drop(backup_writer);
            let _ = std::fs::remove_file(dst);
            if let Some(bdst) = backup_dst {
                let _ = std::fs::remove_file(bdst);
            }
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
        if let Some(ref mut bw) = backup_writer {
            if let Err(err) = bw.write_all(&buf[..n]) {
                backup_warning = Some(format!("Backup write error for {}: {}", file_name, err));
                backup_writer = None;
                if let Some(bdst) = backup_dst {
                    let _ = std::fs::remove_file(bdst);
                }
            }
        }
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

    let mut backup_copied = false;
    if let Some(mut bw) = backup_writer {
        if let Err(err) = bw.flush() {
            backup_warning = Some(format!("Backup flush failed for {}: {}", file_name, err));
            drop(bw);
            if let Some(bdst) = backup_dst {
                let _ = std::fs::remove_file(bdst);
            }
        } else {
            backup_copied = true;
        }
    }

    let mut digest_hex = None;
    let mut backup_verified = false;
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
        digest_hex = Some(hex::encode(src_digest));

        if backup_copied {
            if let Some(bdst) = backup_dst {
                match std::fs::File::open(bdst) {
                    Ok(mut b_reader) => {
                        let mut b_hasher = Sha256::new();
                        let mut read_ok = true;
                        loop {
                            match b_reader.read(&mut buf) {
                                Ok(0) => break,
                                Ok(n) => b_hasher.update(&buf[..n]),
                                Err(err) => {
                                    backup_warning = Some(format!(
                                        "Backup read failed during verify for {}: {}",
                                        file_name, err
                                    ));
                                    read_ok = false;
                                    break;
                                }
                            }
                        }
                        if read_ok {
                            if b_hasher.finalize() == src_digest {
                                backup_verified = true;
                            } else {
                                let _ = std::fs::remove_file(bdst);
                                backup_copied = false;
                                backup_warning = Some(format!(
                                    "Backup SHA-256 mismatch for {}; partial backup removed",
                                    file_name
                                ));
                            }
                        } else {
                            let _ = std::fs::remove_file(bdst);
                            backup_copied = false;
                        }
                    }
                    Err(err) => {
                        backup_copied = false;
                        backup_warning = Some(format!(
                            "Backup reopen failed during verify for {}: {}",
                            file_name, err
                        ));
                    }
                }
            }
        }
    }

    let secs = (mtime_ms / 1000.0).floor().max(0.0) as u64;
    let nsecs = (((mtime_ms % 1000.0).max(0.0)) * 1_000_000.0) as u32;
    let sys_time = std::time::UNIX_EPOCH + std::time::Duration::new(secs, nsecs);
    if let Ok(fh) = std::fs::OpenOptions::new().write(true).open(dst) {
        let _ = fh.set_modified(sys_time);
    }
    if backup_copied {
        if let Some(bdst) = backup_dst {
            if let Ok(fh) = std::fs::OpenOptions::new().write(true).open(bdst) {
                let _ = fh.set_modified(sys_time);
            }
        }
    }
    Ok(ChunkCopyOutcome::Copied(ChunkCopyResult {
        digest_hex,
        backup_copied,
        backup_verified,
        backup_warning,
    }))
}

#[derive(Clone, Default)]
struct ResolvedIngestMetaStamp {
    title: Option<String>,
    caption: Option<String>,
    creator: Option<String>,
    copyright: Option<String>,
    usage_terms: Option<String>,
    keywords: Vec<String>,
}

impl ResolvedIngestMetaStamp {
    fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.caption.is_none()
            && self.creator.is_none()
            && self.copyright.is_none()
            && self.usage_terms.is_none()
            && self.keywords.is_empty()
    }
}

fn resolve_meta_stamp(config: &AppConfig, request: &IngestRequest) -> ResolvedIngestMetaStamp {
    let preset = request
        .metadata_preset_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|pid| config.ingest_metadata_presets.iter().find(|p| p.id == pid));

    let clean_opt = |v: Option<&str>| {
        v.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };

    let mut seen = HashSet::new();
    let mut keywords = Vec::new();
    if let Some(p) = preset {
        for kw in &p.keywords {
            let t = kw.trim();
            if !t.is_empty() && seen.insert(t.to_ascii_lowercase()) {
                keywords.push(t.to_string());
            }
        }
    }
    for kw in &request.keywords {
        let t = kw.trim();
        if !t.is_empty() && seen.insert(t.to_ascii_lowercase()) {
            keywords.push(t.to_string());
        }
    }

    ResolvedIngestMetaStamp {
        title: clean_opt(request.title.as_deref()),
        caption: clean_opt(request.caption.as_deref()),
        creator: clean_opt(request.creator.as_deref())
            .or_else(|| preset.and_then(|p| clean_opt(p.creator.as_deref()))),
        copyright: clean_opt(request.copyright.as_deref())
            .or_else(|| preset.and_then(|p| clean_opt(p.copyright.as_deref()))),
        usage_terms: clean_opt(request.usage_terms.as_deref())
            .or_else(|| preset.and_then(|p| clean_opt(p.usage_terms.as_deref()))),
        keywords,
    }
}

fn stamp_xmp_metadata_on_unit(
    xmp_path: &Path,
    stamp: &ResolvedIngestMetaStamp,
    captured_date_compact: &str,
) -> Result<()> {
    let mut existing = if xmp_path.is_file() {
        read_xmp_file(xmp_path).unwrap_or_default()
    } else {
        XmpMetadata::default()
    };
    let capture_year = if captured_date_compact.len() >= 4
        && captured_date_compact[..4].chars().all(|c| c.is_ascii_digit())
    {
        captured_date_compact[..4].to_string()
    } else {
        Local::now().year().to_string()
    };

    if existing.pick_flag.is_none() {
        existing.pick_flag = Some(PickFlag::None);
    }
    if existing.title.is_none() {
        existing.title = stamp.title.clone();
    }
    if existing.caption.is_none() {
        existing.caption = stamp.caption.clone();
    }
    if existing.creator.is_none() {
        existing.creator = stamp.creator.clone();
    }
    if existing.copyright.is_none() {
        existing.copyright = stamp
            .copyright
            .as_deref()
            .map(|c| c.replace("{year}", &capture_year));
    }
    if existing.usage_terms.is_none() {
        existing.usage_terms = stamp.usage_terms.clone();
    }
    if !stamp.keywords.is_empty() {
        let mut seen: HashSet<String> = existing
            .keywords
            .iter()
            .map(|k| k.trim().to_ascii_lowercase())
            .collect();
        for kw in &stamp.keywords {
            if seen.insert(kw.to_ascii_lowercase()) {
                existing.keywords.push(kw.clone());
            }
        }
    }

    write_xmp_merged_metadata(xmp_path, &existing)?;
    Ok(())
}

fn is_cloud_configured(config: &AppConfig) -> bool {
    match config.cloud_mode {
        CloudMode::Local => !config.cloud_local_path.trim().is_empty(),
        CloudMode::Ssh => {
            !config.cloud_ssh_host.trim().is_empty() && !config.cloud_remote_path.trim().is_empty()
        }
        CloudMode::Rclone => !config.cloud_rclone_remote.trim().is_empty(),
    }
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

    let filename_template = request
        .filename_template
        .as_deref()
        .unwrap_or(config.ingest_filename_template.as_str())
        .trim()
        .to_string();
    let job_code = request
        .job_code
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_string();
    let backup_root: Option<PathBuf> = request
        .backup_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| PathBuf::from(crate::config::expand_tilde(s)));
    let meta_stamp = resolve_meta_stamp(config, request);
    let write_manifest = request.write_checksum_manifest || request.verify_checksums;
    let should_verify = request.verify_checksums || write_manifest;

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
    let backup_album_dir = backup_root
        .as_ref()
        .map(|b| b.join(norm_id.replace('/', std::path::MAIN_SEPARATOR_STR)));
    let raw_subfolder_owned = raw_subfolder;
    let job_id_owned = job_id.clone();
    let norm_owned = norm_id.clone();
    let filename_tpl_owned = filename_template;
    let job_code_owned = job_code;
    let stamp_owned = meta_stamp;

    let (
        copied_files,
        copied_photos,
        skipped_extra,
        bytes_copied,
        verified_files,
        backup_copied_files,
        backup_verified_files,
        backup_warnings,
        manifest_entries,
        errors,
        cancelled,
    ) = tokio::task::spawn_blocking(move || {
        let mut copied_files = 0usize;
        let mut copied_photos = 0usize;
        let mut skipped_extra = 0usize;
        let mut bytes_copied = 0u64;
        let mut verified_files = 0usize;
        let mut backup_copied_files = 0usize;
        let mut backup_verified_files = 0usize;
        let mut backup_warnings: Vec<String> = Vec::new();
        let mut manifest_entries: Vec<IngestManifestEntry> = Vec::new();
        let mut completed_files = 0usize;
        let mut errors = Vec::new();
        let mut cancelled = false;
        let mut raw_dir_created = false;
        let mut last_emit = Instant::now() - Duration::from_secs(1);

        for (idx, candidate) in selected_candidates.iter().enumerate() {
            if cancel_clone.load(Ordering::SeqCst) {
                cancelled = true;
                errors.push("Ingest cancelled by user.".to_string());
                break;
            }

            let desired_stem =
                render_ingest_filename_stem(&filename_tpl_owned, candidate, idx + 1, &job_code_owned);
            let final_stem = resolve_collision_free_stem(
                &desired_stem,
                candidate,
                &dest_owned,
                &raw_subfolder_owned,
            );

            let mut photo_copied_any = false;
            let mut unit_xmp_target: Option<PathBuf> = None;
            let mut unit_primary_target: Option<PathBuf> = None;

            for f in &candidate.files {
                if cancel_clone.load(Ordering::SeqCst) {
                    cancelled = true;
                    errors.push("Ingest cancelled by user.".to_string());
                    break;
                }
                let out_name = replace_file_stem_preserving_suffix(&f.name, &candidate.stem, &final_stem);
                let target_file = if f.kind == FileKind::Raw && !raw_subfolder_owned.is_empty() {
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
                    raw_dir.join(&out_name)
                } else {
                    dest_owned.join(&out_name)
                };

                let backup_target = backup_album_dir.as_ref().map(|bdir| {
                    if f.kind == FileKind::Raw && !raw_subfolder_owned.is_empty() {
                        bdir.join(&raw_subfolder_owned).join(&out_name)
                    } else {
                        bdir.join(&out_name)
                    }
                });

                if f.kind == FileKind::Xmp {
                    unit_xmp_target = Some(target_file.clone());
                } else if unit_primary_target.is_none()
                    && matches!(
                        f.kind,
                        FileKind::Raw | FileKind::Jpeg | FileKind::Image | FileKind::Video
                    )
                {
                    unit_primary_target = Some(target_file.clone());
                }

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
                    backup_target.as_deref(),
                    &out_name,
                    f.size,
                    f.mtime_ms,
                    should_verify,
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
                    Ok(ChunkCopyOutcome::Copied(res)) => {
                        copied_files += 1;
                        completed_files += 1;
                        bytes_copied += f.size;
                        if should_verify {
                            verified_files += 1;
                        }
                        if res.backup_copied {
                            backup_copied_files += 1;
                        }
                        if res.backup_verified {
                            backup_verified_files += 1;
                        }
                        if let Some(w) = res.backup_warning {
                            backup_warnings.push(w);
                        }
                        if let Some(sha) = res.digest_hex {
                            if !matches!(f.kind, FileKind::EditSidecar | FileKind::Xmp) {
                                manifest_entries.push(IngestManifestEntry {
                                    name: out_name.clone(),
                                    original_name: f.name.clone(),
                                    size: f.size,
                                    sha256: sha,
                                    captured_at: candidate.captured_at.clone(),
                                    camera_model: candidate.camera_model.clone(),
                                });
                            }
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
                            current_file: Some(out_name.clone()),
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
                                Some(out_name.clone()),
                                format!("Copied {} ({})", out_name, format_ingest_bytes(f.size)),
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
                if !stamp_owned.is_empty() {
                    let xmp_target = unit_xmp_target.unwrap_or_else(|| {
                        if let Some(ref primary) = unit_primary_target {
                            let parent = primary.parent().unwrap_or(&dest_owned);
                            parent.join(format!("{}.xmp", final_stem))
                        } else {
                            dest_owned.join(format!("{}.xmp", final_stem))
                        }
                    });
                    if let Err(err) = stamp_xmp_metadata_on_unit(
                        &xmp_target,
                        &stamp_owned,
                        &candidate.captured_date_compact,
                    ) {
                        errors.push(format!("Failed to stamp metadata for {}: {}", final_stem, err));
                    }
                }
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
            backup_copied_files,
            backup_verified_files,
            backup_warnings,
            manifest_entries,
            errors,
            cancelled,
        )
    })
    .await?;

    let mut manifest_path_out: Option<String> = None;
    if !cancelled && write_manifest && !manifest_entries.is_empty() {
        let local_root_m = config.local_root.clone();
        let alb_m = norm_id.clone();
        let hash_pairs: Vec<(String, String)> = manifest_entries
            .iter()
            .flat_map(|e| {
                let mut v = vec![
                    (format!("sha256|{}", e.sha256), alb_m.clone()),
                    (
                        format!("orig|{}|{}", e.original_name.to_ascii_lowercase(), e.size),
                        alb_m.clone(),
                    ),
                ];
                if let Some(exif_sig) =
                    exif_dedup_key(e.captured_at.as_deref(), e.camera_model.as_deref(), e.size)
                {
                    v.push((exif_sig, alb_m.clone()));
                }
                v
            })
            .collect();
        if let Ok(Ok(p)) = tokio::task::spawn_blocking(move || {
            cache_db::put_content_hashes_batch(&hash_pairs);
            save_or_merge_manifest(&local_root_m, &alb_m, manifest_entries)
        })
        .await
        {
            manifest_path_out = Some(p.to_string_lossy().into_owned());
        }
    }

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
    } else if should_verify {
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
        let alb_warm = norm_id.clone();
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

    let mut auto_push_triggered = false;
    if !cancelled && copied_photos > 0 && request.auto_push_to_cloud && is_cloud_configured(config) {
        let cfg_push = config.clone();
        let alb_push = norm_id.clone();
        auto_push_triggered = true;
        tokio::spawn(async move {
            let _ = crate::sync::run_album_sync(
                &cfg_push,
                &alb_push,
                crate::models::SyncDirection::Push,
            )
            .await;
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
        backup_copied_files,
        backup_verified_files,
        backup_warnings,
        manifest_path: manifest_path_out,
        auto_push_triggered,
        errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_candidate(stem: &str) -> IngestCandidatePhoto {
        IngestCandidatePhoto {
            id: "abc123".to_string(),
            stem: stem.to_string(),
            source_dir: "DCIM/100MSDCF".to_string(),
            files: vec![
                IngestCandidateFile {
                    name: format!("{}.ARW", stem),
                    absolute_path: format!("/tmp/{}.ARW", stem),
                    size: 1024,
                    mtime_ms: 0.0,
                    kind: FileKind::Raw,
                },
                IngestCandidateFile {
                    name: format!("{}.JPG", stem),
                    absolute_path: format!("/tmp/{}.JPG", stem),
                    size: 512,
                    mtime_ms: 0.0,
                    kind: FileKind::Jpeg,
                },
            ],
            captured_date: "2026-07-14".to_string(),
            captured_date_compact: "20260714".to_string(),
            captured_at: Some("2026-07-14T10:20:30Z".to_string()),
            total_bytes: 1536,
            already_imported: false,
            existing_album_id: None,
            preview_path: None,
            camera_model: Some("Sony A7IV".to_string()),
            lens_model: Some("FE 35mm F1.4 GM".to_string()),
            has_raw: true,
            has_jpeg: true,
            has_video: false,
        }
    }

    #[test]
    fn renders_ingest_filename_tokens_and_sanitizes() {
        let cand = sample_candidate("DSC00123");
        let rendered = render_ingest_filename_stem(
            "{dateCompact}_{camera}_{seq:3}_{jobCode}_{orig}",
            &cand,
            7,
            "Client / Summer",
        );
        assert_eq!(rendered, "20260714_Sony-A7IV_007_Client-Summer_DSC00123");

        // Empty template keeps original stem
        assert_eq!(render_ingest_filename_stem("", &cand, 1, ""), "DSC00123");

        // Preserves suffix cleanly
        assert_eq!(
            replace_file_stem_preserving_suffix("DSC00123.ARW.xmp", "DSC00123", "20260714_001"),
            "20260714_001.ARW.xmp"
        );
    }

    #[test]
    fn resolves_stem_collisions_across_unit() {
        let tmp = tempfile::tempdir().unwrap();
        let cand = sample_candidate("DSC001");
        // Write conflicting file with different size
        std::fs::write(tmp.path().join("SHOT.ARW"), vec![0u8; 42]).unwrap();
        let resolved = resolve_collision_free_stem("SHOT", &cand, tmp.path(), "");
        assert_eq!(resolved, "SHOT_2");
    }

    #[test]
    fn dual_copy_isolates_backup_failure_and_verifies_primary() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("card.jpg");
        let dst = tmp.path().join("primary.jpg");
        std::fs::write(&src, b"hello eridani ingest 2.0").unwrap();

        // Point backup path inside a regular file so create_dir_all fails
        let blocker = tmp.path().join("not_a_dir");
        std::fs::write(&blocker, b"x").unwrap();
        let bad_backup = blocker.join("backup.jpg");

        let cancel = AtomicBool::new(false);
        let mut last_emit = Instant::now();
        let res = copy_file_with_progress(
            &src,
            &dst,
            Some(&bad_backup),
            "card.jpg",
            24,
            0.0,
            true,
            &cancel,
            "job1",
            "alb1",
            0,
            1,
            0,
            24,
            Instant::now(),
            &mut last_emit,
        )
        .unwrap();

        match res {
            ChunkCopyOutcome::Copied(r) => {
                assert!(r.digest_hex.is_some());
                assert!(!r.backup_copied);
                assert!(!r.backup_verified);
                assert!(r.backup_warning.is_some());
            }
            ChunkCopyOutcome::Cancelled => panic!("unexpected cancel"),
        }
        assert_eq!(std::fs::read(&dst).unwrap(), b"hello eridani ingest 2.0");
    }

    #[test]
    fn stamps_xmp_metadata_with_year_macro() {
        let tmp = tempfile::tempdir().unwrap();
        let xmp_path = tmp.path().join("STAMP.xmp");
        let stamp = ResolvedIngestMetaStamp {
            title: Some("Harbor".to_string()),
            caption: Some("Morning fog".to_string()),
            creator: Some("Jane Doe".to_string()),
            copyright: Some("(c) {year} Jane Doe".to_string()),
            usage_terms: Some("All Rights Reserved".to_string()),
            keywords: vec!["Travel".to_string(), "Coast".to_string()],
        };
        stamp_xmp_metadata_on_unit(&xmp_path, &stamp, "20240819").unwrap();
        let reread = read_xmp_file(&xmp_path).unwrap();
        assert_eq!(reread.creator.as_deref(), Some("Jane Doe"));
        assert_eq!(reread.copyright.as_deref(), Some("(c) 2024 Jane Doe"));
        assert_eq!(reread.usage_terms.as_deref(), Some("All Rights Reserved"));
        assert_eq!(reread.title.as_deref(), Some("Harbor"));
        assert_eq!(reread.caption.as_deref(), Some("Morning fog"));
        assert_eq!(reread.keywords, vec!["Travel", "Coast"]);
    }

    #[test]
    fn saves_and_reloads_manifest_for_renamed_dedup() {
        let tmp = tempfile::tempdir().unwrap();
        let local_root = tmp.path().to_string_lossy().into_owned();
        let entries = vec![IngestManifestEntry {
            name: "20260714_0001.ARW".to_string(),
            original_name: "DSC00999.ARW".to_string(),
            size: 123456,
            sha256: "deadbeef".to_string(),
            captured_at: Some("2026-07-14T08:00:00Z".to_string()),
            camera_model: Some("Sony A7IV".to_string()),
        }];
        let path = save_or_merge_manifest(&local_root, "personal/2026/20260714 Trip", entries).unwrap();
        assert!(path.is_file());
        let loaded = load_all_manifests(&local_root);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].files[0].original_name, "DSC00999.ARW");
        assert_eq!(
            exif_dedup_key(
                loaded[0].files[0].captured_at.as_deref(),
                loaded[0].files[0].camera_model.as_deref(),
                loaded[0].files[0].size
            ),
            Some("exif|2026-07-14T08:00:00Z|sony a7iv|123456".to_string())
        );
    }
}
