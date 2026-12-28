use crate::config::{
    effective_publish_mode, get_eridani_home, get_publish_staging_dir, get_publish_state_path,
    resolve_album_path, validate_album_id,
};
use crate::dng_preview::{extract_embedded_jpeg_from_raw, DEFAULT_MAX_BYTES_TO_SCAN};
use crate::editors::{check_editor_cli, render_with_editor_cli, resolve_edit_source};
use crate::events::{global_event_hub, JobLogEntry, ServerEvent};
use crate::exif::read_exif_orientation_from_bytes;
use crate::models::{
    AlbumDetail, AlbumPublishRule, AlbumPublishStatus, AlbumPublishSummary, AppConfig, CloudMode,
    EditorKind, FileEntryMeta, PhotoUnit, PickFlag, PublishedPhotoRecord, PublishJobResult,
    PublishJobStatus, PublishOverview, PublishRenderer, PublishRulePatch, PublishSelectionMode,
    SyncDirection,
};
use crate::scanner::{
    build_album_detail_from_scans, build_ssh_rsh_arg, get_album_detail, get_cached_cloud_scan,
    invalidate_cloud_scan_cache, list_merged_albums_from_scans, quote_remote_shell_path,
    scan_local_root_with_custom,
};
use crate::sync::{
    ensure_ssh_dir, run_rsync_dry_run_preflight, run_rsync_transfer, shell_single_quote,
    RsyncTransferOptions, RSYNC_OUT_FORMAT_ARG,
};
use crate::thumbnails::{apply_exif_orientation, resize_image_inside};
use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, GenericImageView};
use img_parts::jpeg::{markers, Jpeg};
use img_parts::Bytes;
use rayon::prelude::*;
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::process::Command;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use uuid::Uuid;

fn recent_jobs_store() -> &'static Mutex<Vec<PublishJobResult>> {
    static STORE: OnceLock<Mutex<Vec<PublishJobResult>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn clear_recent_publish_jobs() {
    if let Ok(mut list) = recent_jobs_store().lock() {
        list.clear();
    }
}

fn push_recent_job(job: &PublishJobResult) {
    if let Ok(mut list) = recent_jobs_store().lock() {
        list.insert(0, job.clone());
        list.truncate(25);
    }
}

pub fn load_publish_state() -> HashMap<String, AlbumPublishRule> {
    std::fs::read_to_string(get_publish_state_path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save_publish_state(state: &HashMap<String, AlbumPublishRule>) -> Result<()> {
    std::fs::create_dir_all(get_eridani_home())?;
    let json = serde_json::to_string_pretty(state)? + "\n";
    std::fs::write(get_publish_state_path(), json)?;
    Ok(())
}

fn default_rule(album_id: &str) -> AlbumPublishRule {
    AlbumPublishRule {
        album_id: album_id.to_string(),
        enabled: false,
        selection_mode: PublishSelectionMode::AllNonRejected,
        min_rating: 3,
        last_published_at: None,
        last_renderer: None,
        published_photos: HashMap::new(),
    }
}

fn file_sig(meta: Option<&FileEntryMeta>) -> String {
    match meta {
        None => "-".to_string(),
        Some(m) => format!("{}:{}:{}", m.name, m.size, m.mtime_ms.floor() as i64),
    }
}

pub fn compute_photo_publish_fingerprint(
    photo: &PhotoUnit,
    editor_kind: EditorKind,
    max_edge_px: u32,
    quality: u8,
) -> String {
    let payload = [
        photo.id.clone(),
        format!("editor={:?}", editor_kind),
        file_sig(photo.raw_file.as_ref()),
        file_sig(photo.jpeg_file.as_ref()),
        file_sig(photo.other_image_file.as_ref()),
        file_sig(photo.edit_sidecar_file.as_ref()),
        file_sig(photo.xmp_file.as_ref()),
        format!("max={}", max_edge_px),
        format!("q={}", quality),
    ]
    .join("|");
    let mut hasher = Sha1::new();
    hasher.update(payload.as_bytes());
    hex::encode(hasher.finalize())[..16].to_string()
}

pub fn select_eligible_photos(
    photos: &[PhotoUnit],
    selection_mode: PublishSelectionMode,
    min_rating: i32,
) -> Vec<PhotoUnit> {
    photos
        .iter()
        .filter(|photo| {
            let pick = photo
                .xmp
                .as_ref()
                .and_then(|x| x.pick_flag)
                .unwrap_or(PickFlag::None);
            if pick == PickFlag::Reject {
                return false;
            }
            match selection_mode {
                PublishSelectionMode::PicksOnly => pick == PickFlag::Pick,
                PublishSelectionMode::MinRating => {
                    let rating = photo.xmp.as_ref().and_then(|x| x.rating).unwrap_or(0);
                    rating >= min_rating
                }
                PublishSelectionMode::AllNonRejected => true,
            }
        })
        .cloned()
        .collect()
}

pub struct PublishPlan {
    pub eligible: Vec<PhotoUnit>,
    pub to_render: Vec<PhotoUnit>,
    pub unchanged: Vec<PhotoUnit>,
    pub to_remove: Vec<String>,
    pub status: AlbumPublishStatus,
    pub can_render_locally: bool,
}

pub fn plan_album_publish(
    album: &AlbumDetail,
    rule: &AlbumPublishRule,
    config: &AppConfig,
) -> PublishPlan {
    let can_render_locally = album.summary.has_local
        || (config.cloud_mode == CloudMode::Local
            && album.summary.has_cloud
            && !config.cloud_local_path.trim().is_empty());

    let eligible = select_eligible_photos(&album.photos, rule.selection_mode, rule.min_rating);
    let eligible_ids: HashSet<String> = eligible.iter().map(|p| p.id.clone()).collect();

    let mut to_render = Vec::new();
    let mut unchanged = Vec::new();
    for photo in &eligible {
        let fp = compute_photo_publish_fingerprint(
            photo,
            config.editor.kind,
            config.publish_max_edge_px,
            config.publish_jpeg_quality,
        );
        if let Some(prev) = rule.published_photos.get(&photo.id) {
            if prev.fingerprint == fp {
                unchanged.push(photo.clone());
                continue;
            }
        }
        to_render.push(photo.clone());
    }

    let to_remove: Vec<String> = rule
        .published_photos
        .keys()
        .filter(|id| !eligible_ids.contains(*id))
        .cloned()
        .collect();
    let published_count = rule.published_photos.len();

    let status = if !rule.enabled {
        AlbumPublishStatus::Disabled
    } else if to_render.is_empty() && to_remove.is_empty() && published_count > 0 {
        AlbumPublishStatus::Published
    } else if to_render.is_empty()
        && to_remove.is_empty()
        && eligible.is_empty()
        && published_count == 0
    {
        AlbumPublishStatus::Unpublished
    } else if !can_render_locally && !to_render.is_empty() {
        AlbumPublishStatus::NeedsLocalPull
    } else if published_count == 0 {
        AlbumPublishStatus::Unpublished
    } else {
        AlbumPublishStatus::Stale
    };

    PublishPlan {
        eligible,
        to_render,
        unchanged,
        to_remove,
        status,
        can_render_locally,
    }
}

fn resolve_publish_target_info(config: &AppConfig) -> (String, bool) {
    if effective_publish_mode(config) == CloudMode::Local {
        let p = config.publish_local_path.trim().to_string();
        let ok = !p.is_empty();
        return (p, ok);
    }
    let remote = config.publish_remote_path.trim();
    let host = config.cloud_ssh_host.trim();
    let target = if !host.is_empty() && !remote.is_empty() {
        if config.cloud_ssh_user.trim().is_empty() {
            format!("{}:{}", host, remote)
        } else {
            format!("{}@{}:{}", config.cloud_ssh_user, host, remote)
        }
    } else {
        remote.to_string()
    };
    (target, !host.is_empty() && !remote.is_empty())
}

fn build_album_publish_summary(
    album: &AlbumDetail,
    rule: &AlbumPublishRule,
    config: &AppConfig,
) -> AlbumPublishSummary {
    let plan = plan_album_publish(album, rule, config);
    let published_bytes: u64 = rule.published_photos.values().map(|r| r.size_bytes).sum();
    AlbumPublishSummary {
        album_id: album.summary.id.clone(),
        root_id: album.summary.root_id.clone(),
        root_label: album.summary.root_label.clone(),
        root_publish_by_default: album.summary.root_publish_by_default,
        year: album.summary.year.clone(),
        title: album.summary.title.clone(),
        folder_name: album.summary.folder_name.clone(),
        date_prefix: album.summary.date_prefix.clone(),
        cover_thumbnail: album.summary.cover_thumbnails.first().cloned(),
        status: plan.status,
        enabled: rule.enabled,
        selection_mode: rule.selection_mode,
        min_rating: rule.min_rating,
        total_photos: album.photos.len(),
        eligible_count: plan.eligible.len(),
        edited_count: album.summary.edited_count,
        published_count: rule.published_photos.len(),
        to_render_count: plan.to_render.len(),
        to_remove_count: plan.to_remove.len(),
        published_bytes,
        last_published_at: rule.last_published_at.clone(),
        last_renderer: rule.last_renderer,
        can_render_locally: plan.can_render_locally,
    }
}

/// Copies APP1 (EXIF/XMP) and APP2 (ICC) segments from a source JPEG into a
/// freshly encoded JPEG using `img-parts` so gallery apps keep metadata and color profiles.
pub fn copy_jpeg_metadata(source_jpeg_bytes: &[u8], resized_jpeg_bytes: &[u8]) -> Vec<u8> {
    let Ok(src) = Jpeg::from_bytes(Bytes::copy_from_slice(source_jpeg_bytes)) else {
        return resized_jpeg_bytes.to_vec();
    };
    let Ok(mut dst) = Jpeg::from_bytes(Bytes::copy_from_slice(resized_jpeg_bytes)) else {
        return resized_jpeg_bytes.to_vec();
    };

    let mut insert_at = 0usize;
    for (idx, seg) in dst.segments().iter().enumerate() {
        if seg.marker() == markers::APP0 {
            insert_at = idx + 1;
            break;
        }
    }

    let meta_segments: Vec<_> = src
        .segments()
        .iter()
        .filter(|s| s.marker() == markers::APP1 || s.marker() == markers::APP2)
        .cloned()
        .collect();

    if meta_segments.is_empty() {
        return resized_jpeg_bytes.to_vec();
    }

    let dst_segments = dst.segments_mut();
    for (offset, seg) in meta_segments.into_iter().enumerate() {
        let pos = (insert_at + offset).min(dst_segments.len());
        dst_segments.insert(pos, seg);
    }

    let mut out = Vec::new();
    if dst.encoder().write_to(&mut out).is_ok() {
        out
    } else {
        resized_jpeg_bytes.to_vec()
    }
}

fn encode_resized_jpeg_with_metadata(
    source_bytes: &[u8],
    max_edge_px: u32,
    quality: u8,
) -> Result<Vec<u8>> {
    let orientation = read_exif_orientation_from_bytes(source_bytes);
    let img = image::load_from_memory(source_bytes)?;
    let oriented = apply_exif_orientation(img, orientation);
    let rgb_src = DynamicImage::ImageRgb8(oriented.to_rgb8());
    let final_img = if max_edge_px > 0 {
        resize_image_inside(rgb_src, max_edge_px, max_edge_px)?
    } else {
        rgb_src
    };

    let (w, h) = final_img.dimensions();
    let rgb = final_img.to_rgb8();
    let mut encoded = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut encoded, quality);
    encoder.encode(rgb.as_raw(), w, h, image::ExtendedColorType::Rgb8)?;

    Ok(copy_jpeg_metadata(source_bytes, &encoded))
}

pub async fn get_publish_overview(config: &AppConfig) -> PublishOverview {
    let local_root = config.local_root.clone();
    let roots = config.roots.clone();
    let custom_exts = config.editor.sidecar_extensions.clone();
    let local_future = tokio::task::spawn_blocking(move || {
        scan_local_root_with_custom(&local_root, &roots, &custom_exts)
    });
    let (local_res, cloud_scan) = tokio::join!(local_future, get_cached_cloud_scan(config, false));
    let local_albums = local_res.unwrap_or_default();

    let state = load_publish_state();
    let editor_cli = check_editor_cli(&config.editor);
    let cfg_owned = config.clone();

    let summaries = tokio::task::spawn_blocking(move || {
        let merged = list_merged_albums_from_scans(&cfg_owned, &local_albums, &cloud_scan);
        merged
            .albums
            .par_iter()
            .filter_map(|alb| {
                let detail =
                    build_album_detail_from_scans(&cfg_owned, &alb.id, &local_albums, &cloud_scan)
                        .ok()??;
                let rule = state
                    .get(&detail.summary.id)
                    .cloned()
                    .unwrap_or_else(|| default_rule(&detail.summary.id));
                Some(build_album_publish_summary(&detail, &rule, &cfg_owned))
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();

    let (target_path, target_configured) = resolve_publish_target_info(config);
    let recent_jobs = recent_jobs_store()
        .lock()
        .map(|l| l.iter().take(15).cloned().collect())
        .unwrap_or_default();

    PublishOverview {
        target_path,
        target_configured,
        editor_cli,
        albums: summaries,
        recent_jobs,
    }
}

pub async fn update_album_publish_rule(
    config: &AppConfig,
    album_id: &str,
    patch: PublishRulePatch,
) -> Result<AlbumPublishSummary> {
    let parsed = validate_album_id(album_id)?;
    let Some(detail) = get_album_detail(config, &parsed.normalized_id).await? else {
        bail!("Album not found: {}", parsed.normalized_id);
    };

    let mut state = load_publish_state();
    let mut rule = state
        .get(&parsed.normalized_id)
        .cloned()
        .unwrap_or_else(|| default_rule(&parsed.normalized_id));
    if let Some(enabled) = patch.enabled {
        rule.enabled = enabled;
    }
    if let Some(mode) = patch.selection_mode {
        rule.selection_mode = mode;
    }
    if let Some(min_rating) = patch.min_rating {
        rule.min_rating = min_rating.clamp(1, 5);
    }
    state.insert(parsed.normalized_id.clone(), rule.clone());
    save_publish_state(&state)?;

    Ok(build_album_publish_summary(&detail, &rule, config))
}

pub async fn publish_album(config: &AppConfig, album_id: &str) -> PublishJobResult {
    let started_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let job_started = Instant::now();
    let job_id = Uuid::new_v4().to_string()[..8].to_string();
    let normalized = validate_album_id(album_id)
        .map(|p| p.normalized_id)
        .unwrap_or_else(|_| album_id.to_string());
    let (target_path, target_configured) = resolve_publish_target_info(config);

    let hub = global_event_hub();
    let fail = |msg: String, warnings: Vec<String>| -> PublishJobResult {
        hub.unregister_job(&job_id);
        hub.publish(ServerEvent::JobFinished {
            job_id: job_id.clone(),
            kind: "publish".to_string(),
            album_id: Some(normalized.clone()),
            status: "failed".to_string(),
            message: msg.clone(),
            transferred_count: None,
            bytes_transferred: None,
            duration_ms: Some(job_started.elapsed().as_millis() as u64),
            average_speed_bps: None,
        });
        let job = PublishJobResult {
            job_id: job_id.clone(),
            album_id: normalized.clone(),
            status: PublishJobStatus::Failed,
            started_at: started_at.clone(),
            finished_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            rendered_count: 0,
            skipped_count: 0,
            removed_count: 0,
            bytes_published: 0,
            renderer: PublishRenderer::None,
            target_path: target_path.clone(),
            message: msg,
            warnings,
        };
        push_recent_job(&job);
        job
    };

    if !target_configured {
        return fail(
            "Published gallery target is not configured. Set it in Settings.".to_string(),
            Vec::new(),
        );
    }

    let album = match get_album_detail(config, &normalized).await {
        Ok(Some(d)) => d,
        _ => return fail(format!("Album not found: {}", normalized), Vec::new()),
    };

    let mut state = load_publish_state();
    let mut rule = state
        .get(&normalized)
        .cloned()
        .unwrap_or_else(|| default_rule(&normalized));
    rule.enabled = true;
    let plan = plan_album_publish(&album, &rule, config);

    let source_dir = if album.summary.has_local {
        resolve_album_path(Path::new(&config.local_root), &normalized).ok()
    } else if config.cloud_mode == CloudMode::Local
        && album.summary.has_cloud
        && !config.cloud_local_path.trim().is_empty()
    {
        resolve_album_path(Path::new(&config.cloud_local_path), &normalized).ok()
    } else {
        None
    };

    if source_dir.is_none() && !plan.to_render.is_empty() {
        return fail(
            "Album is only in cloud storage. Pull it to your local workspace before publishing."
                .to_string(),
            Vec::new(),
        );
    }

    let Ok(staging_dir) = resolve_album_path(&get_publish_staging_dir(), &normalized) else {
        return fail("Invalid album path for staging.".to_string(), Vec::new());
    };
    if let Err(err) = std::fs::create_dir_all(&staging_dir) {
        return fail(format!("Failed to create staging dir: {}", err), Vec::new());
    }

    let editor_cli = check_editor_cli(&config.editor);
    let mut warnings = Vec::new();
    let mut warned_no_cli = false;
    let mut used_editor_cli = false;
    let mut used_fallback = false;
    let mut rendered_count = 0usize;
    let mut skipped_count = 0usize;

    let eligible_outputs: HashSet<String> = plan
        .eligible
        .iter()
        .map(|p| format!("{}.jpg", p.id))
        .collect();

    if let Ok(entries) = std::fs::read_dir(&staging_dir) {
        for e in entries.flatten() {
            if e.file_type().map(|t| t.is_file()).unwrap_or(false) {
                let name = e.file_name().to_string_lossy().into_owned();
                if !eligible_outputs.contains(&name) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }

    let unchanged_ids: HashSet<String> = plan.unchanged.iter().map(|p| p.id.clone()).collect();
    let mut next_published: HashMap<String, PublishedPhotoRecord> = HashMap::new();

    let total_eligible = plan.eligible.len();
    let cancel_flag = hub.register_job(&job_id);

    hub.publish(ServerEvent::JobProgress {
        job_id: job_id.clone(),
        kind: "publish".to_string(),
        album_id: Some(normalized.clone()),
        status: "running".to_string(),
        phase: Some("rendering".to_string()),
        indeterminate: total_eligible == 0,
        percent: 0,
        current_file: None,
        completed: 0,
        total: total_eligible,
        bytes_transferred: None,
        bytes_total: None,
        speed_bps: None,
        eta_seconds: None,
        elapsed_seconds: Some(0),
        current_file_bytes: None,
        current_file_total: None,
        current_file_percent: None,
        message: format!("Preparing {} photo(s) to publish...", total_eligible),
        log_entry: Some(JobLogEntry::now(
            "info",
            None,
            format!("Preparing {} photo(s) to publish for {}", total_eligible, normalized),
            None,
            None,
            "info",
        )),
    });

    let mut rust_tasks: Vec<(PhotoUnit, String, String)> = Vec::new();
    let mut editor_tasks: Vec<(PhotoUnit, String, String)> = Vec::new();
    let progress_done = Arc::new(AtomicUsize::new(0));

    for photo in &plan.eligible {
        let output_file_name = format!("{}.jpg", photo.id);
        let staged_path = staging_dir.join(&output_file_name);
        let fingerprint = compute_photo_publish_fingerprint(
            photo,
            config.editor.kind,
            config.publish_max_edge_px,
            config.publish_jpeg_quality,
        );

        if unchanged_ids.contains(&photo.id) {
            if let Ok(meta) = std::fs::metadata(&staged_path) {
                skipped_count += 1;
                progress_done.fetch_add(1, Ordering::SeqCst);
                next_published.insert(
                    photo.id.clone(),
                    PublishedPhotoRecord {
                        output_file_name,
                        fingerprint,
                        size_bytes: meta.len(),
                    },
                );
                continue;
            }
        }

        let prefer_editor_cli = editor_cli.available
            && (photo.has_edits
                || (photo.jpeg_file.is_none()
                    && photo.other_image_file.is_none()
                    && photo.raw_file.is_some()));

        if prefer_editor_cli {
            editor_tasks.push((photo.clone(), output_file_name, fingerprint));
        } else {
            rust_tasks.push((photo.clone(), output_file_name, fingerprint));
        }
    }

    fn write_preserved_mtime(staged_path: &Path, photo: &PhotoUnit) {
        let ts_ms = photo
            .captured_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok().map(|d| d.timestamp_millis() as f64))
            .unwrap_or(photo.mtime_ms);
        if ts_ms > 0.0 {
            let secs = (ts_ms / 1000.0).floor().max(0.0) as u64;
            let sys_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
            if let Ok(fh) = std::fs::OpenOptions::new().write(true).open(staged_path) {
                let _ = fh.set_modified(sys_time);
            }
        }
    }

    // 1. Parallel pure-Rust rendering via rayon
    if !rust_tasks.is_empty() {
        let Some(src_dir_owned) = source_dir.clone() else {
            return fail(
                "Source directory unavailable for publishing.".to_string(),
                warnings,
            );
        };
        let staging_dir_owned = staging_dir.clone();
        let max_edge = config.publish_max_edge_px;
        let jpeg_quality = config.publish_jpeg_quality;
        let cancel_clone = Arc::clone(&cancel_flag);
        let progress_clone = Arc::clone(&progress_done);
        let job_id_clone = job_id.clone();
        let norm_clone = normalized.clone();

        enum RustRenderOutcome {
            Rendered(String, PublishedPhotoRecord, bool),
            SkippedWarning(String),
            Cancelled,
            Error(String),
        }

        let outcomes = tokio::task::spawn_blocking(move || {
            rust_tasks
                .par_iter()
                .map(|(photo, output_file_name, fingerprint)| {
                    if cancel_clone.load(Ordering::SeqCst) {
                        return RustRenderOutcome::Cancelled;
                    }
                    let src_bytes = if let Some(preview_meta) =
                        photo.jpeg_file.as_ref().or(photo.other_image_file.as_ref())
                    {
                        match std::fs::read(src_dir_owned.join(&preview_meta.name)) {
                            Ok(b) => b,
                            Err(err) => {
                                return RustRenderOutcome::Error(format!(
                                    "Failed to read {}: {}",
                                    preview_meta.name, err
                                ));
                            }
                        }
                    } else if let Some(ref raw_meta) = photo.raw_file {
                        match extract_embedded_jpeg_from_raw(
                            &src_dir_owned.join(&raw_meta.name),
                            DEFAULT_MAX_BYTES_TO_SCAN,
                        ) {
                            Some(b) => b,
                            None => {
                                return RustRenderOutcome::SkippedWarning(format!(
                                    "Skipped {}: no embedded JPEG preview found in RAW.",
                                    photo.display_name
                                ));
                            }
                        }
                    } else {
                        return RustRenderOutcome::SkippedWarning(format!(
                            "Skipped {}: no source image found.",
                            photo.display_name
                        ));
                    };

                    let rendered_bytes =
                        match encode_resized_jpeg_with_metadata(&src_bytes, max_edge, jpeg_quality)
                        {
                            Ok(b) => b,
                            Err(err) => {
                                return RustRenderOutcome::Error(format!(
                                    "Failed to render {}: {}",
                                    photo.display_name, err
                                ));
                            }
                        };

                    let staged_path = staging_dir_owned.join(output_file_name);
                    if let Err(err) = std::fs::write(&staged_path, &rendered_bytes) {
                        return RustRenderOutcome::Error(format!(
                            "Failed to write staged file {}: {}",
                            output_file_name, err
                        ));
                    }
                    write_preserved_mtime(&staged_path, photo);

                    let done = progress_clone.fetch_add(1, Ordering::SeqCst) + 1;
                    let pct = if total_eligible > 0 {
                        ((done as f64 / total_eligible as f64) * 75.0).round() as u8
                    } else {
                        75
                    };
                    let elapsed = job_started.elapsed().as_secs_f64();
                    let eta_seconds = if done > 0 && total_eligible > done && elapsed > 0.2 {
                        let rate = done as f64 / elapsed;
                        Some(((total_eligible - done) as f64 / rate).ceil() as u64)
                    } else {
                        None
                    };
                    let rendered_len = rendered_bytes.len() as u64;
                    global_event_hub().publish(ServerEvent::JobProgress {
                        job_id: job_id_clone.clone(),
                        kind: "publish".to_string(),
                        album_id: Some(norm_clone.clone()),
                        status: "running".to_string(),
                        phase: Some("rendering".to_string()),
                        indeterminate: false,
                        percent: pct,
                        current_file: Some(photo.display_name.clone()),
                        completed: done,
                        total: total_eligible,
                        bytes_transferred: None,
                        bytes_total: None,
                        speed_bps: None,
                        eta_seconds,
                        elapsed_seconds: Some(elapsed.floor() as u64),
                        current_file_bytes: Some(rendered_len),
                        current_file_total: Some(rendered_len),
                        current_file_percent: Some(100),
                        message: format!("Rendered {}/{} photo(s)", done, total_eligible),
                        log_entry: Some(JobLogEntry::now(
                            "render",
                            Some(output_file_name.clone()),
                            format!("Rendered preview JPEG {}", output_file_name),
                            Some(rendered_len),
                            None,
                            "done",
                        )),
                    });

                    RustRenderOutcome::Rendered(
                        photo.id.clone(),
                        PublishedPhotoRecord {
                            output_file_name: output_file_name.clone(),
                            fingerprint: fingerprint.clone(),
                            size_bytes: rendered_bytes.len() as u64,
                        },
                        photo.has_edits,
                    )
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();

        for outcome in outcomes {
            match outcome {
                RustRenderOutcome::Rendered(id, rec, has_edits) => {
                    rendered_count += 1;
                    if has_edits {
                        used_fallback = true;
                        if !warned_no_cli {
                            warned_no_cli = true;
                            warnings.push(format!(
                                "{} CLI is not available — published preview JPEGs without edit rendering.",
                                config.editor.name
                            ));
                        }
                    }
                    next_published.insert(id, rec);
                }
                RustRenderOutcome::SkippedWarning(w) => warnings.push(w),
                RustRenderOutcome::Cancelled => {
                    return fail("Publish cancelled by user.".to_string(), warnings);
                }
                RustRenderOutcome::Error(e) => {
                    return fail(e, warnings);
                }
            }
        }
    }

    // 2. Bounded concurrent Editor CLI rendering (up to 2 workers)
    if !editor_tasks.is_empty() {
        let Some(src_dir_owned) = source_dir.clone() else {
            return fail(
                format!("Source directory unavailable for {} rendering.", config.editor.name),
                warnings,
            );
        };
        let sem = Arc::new(Semaphore::new(2));
        let mut join_set = JoinSet::new();
        for (photo, output_file_name, fingerprint) in editor_tasks {
            let sem_c = Arc::clone(&sem);
            let cancel_c = Arc::clone(&cancel_flag);
            let progress_c = Arc::clone(&progress_done);
            let editor_c = config.editor.clone();
            let src_dir_c = src_dir_owned.clone();
            let staging_c = staging_dir.clone();
            let max_edge = config.publish_max_edge_px;
            let jpeg_quality = config.publish_jpeg_quality;
            let job_id_c = job_id.clone();
            let norm_c = normalized.clone();

            join_set.spawn(async move {
                let _permit = sem_c.acquire().await.map_err(|e| e.to_string())?;
                if cancel_c.load(Ordering::SeqCst) {
                    return Err("__CANCELLED__".to_string());
                }
                let Some(src_meta) = resolve_edit_source(&photo) else {
                    return Ok(None);
                };
                let src_name = src_meta.name.clone();
                let src_path = src_dir_c.join(&src_name);
                let sidecar_path = photo
                    .edit_sidecar_file
                    .as_ref()
                    .map(|sc| src_dir_c.join(&sc.name));
                let ed_tmp = staging_c.join(format!("{}.edtmp.jpg", photo.id));
                if let Err(err) = render_with_editor_cli(
                    &editor_c,
                    &src_path,
                    sidecar_path.as_deref(),
                    &ed_tmp,
                    95,
                )
                .await
                {
                    let _ = std::fs::remove_file(&ed_tmp);
                    return Err(format!("{} CLI failed for {}: {}", editor_c.name, src_name, err));
                }
                let tmp_bytes = std::fs::read(&ed_tmp).unwrap_or_default();
                let _ = std::fs::remove_file(&ed_tmp);
                let display_name = photo.display_name.clone();
                let photo_id = photo.id.clone();
                let out_name_for_task = output_file_name.clone();
                let staged_path = staging_c.join(&output_file_name);
                let editor_name_for_err = editor_c.name.clone();
                let rendered_len = tokio::task::spawn_blocking(move || -> Result<u64, String> {
                    let rendered =
                        encode_resized_jpeg_with_metadata(&tmp_bytes, max_edge, jpeg_quality)
                            .map_err(|e| {
                                format!(
                                    "Failed to resize {} output for {}: {}",
                                    editor_name_for_err, display_name, e
                                )
                            })?;
                    std::fs::write(&staged_path, &rendered).map_err(|e| {
                        format!("Failed to write staged file {}: {}", out_name_for_task, e)
                    })?;
                    write_preserved_mtime(&staged_path, &photo);
                    Ok(rendered.len() as u64)
                })
                .await
                .map_err(|e| e.to_string())??;

                let done = progress_c.fetch_add(1, Ordering::SeqCst) + 1;
                let pct = if total_eligible > 0 {
                    ((done as f64 / total_eligible as f64) * 75.0).round() as u8
                } else {
                    75
                };
                let elapsed = job_started.elapsed().as_secs_f64();
                let eta_seconds = if done > 0 && total_eligible > done && elapsed > 0.2 {
                    let rate = done as f64 / elapsed;
                    Some(((total_eligible - done) as f64 / rate).ceil() as u64)
                } else {
                    None
                };
                global_event_hub().publish(ServerEvent::JobProgress {
                    job_id: job_id_c,
                    kind: "publish".to_string(),
                    album_id: Some(norm_c),
                    status: "running".to_string(),
                    phase: Some("rendering".to_string()),
                    indeterminate: false,
                    percent: pct,
                    current_file: Some(src_name.clone()),
                    completed: done,
                    total: total_eligible,
                    bytes_transferred: None,
                    bytes_total: None,
                    speed_bps: None,
                    eta_seconds,
                    elapsed_seconds: Some(elapsed.floor() as u64),
                    current_file_bytes: Some(rendered_len),
                    current_file_total: Some(rendered_len),
                    current_file_percent: Some(100),
                    message: format!("Rendered {}/{} photo(s) via {}", done, total_eligible, editor_c.name),
                    log_entry: Some(JobLogEntry::now(
                        "render",
                        Some(output_file_name.clone()),
                        format!("Rendered via {} {}", editor_c.name, output_file_name),
                        Some(rendered_len),
                        None,
                        "done",
                    )),
                });

                Ok(Some((
                    photo_id,
                    PublishedPhotoRecord {
                        output_file_name: format!("{}.jpg", src_name.split('.').next().unwrap_or("out")),
                        fingerprint,
                        size_bytes: rendered_len,
                    },
                )))
            });
        }

        while let Some(res) = join_set.join_next().await {
            match res {
                Ok(Ok(Some((id, mut rec)))) => {
                    rec.output_file_name = format!("{}.jpg", id);
                    used_editor_cli = true;
                    rendered_count += 1;
                    next_published.insert(id, rec);
                }
                Ok(Ok(None)) => {}
                Ok(Err(e)) if e == "__CANCELLED__" => {
                    join_set.abort_all();
                    return fail("Publish cancelled by user.".to_string(), warnings);
                }
                Ok(Err(e)) => {
                    join_set.abort_all();
                    return fail(e, warnings);
                }
                Err(e) => {
                    join_set.abort_all();
                    return fail(e.to_string(), warnings);
                }
            }
        }
    }

    // One-way sync staging -> published gallery target via streaming rsync -a --delete
    let album_target_path = if effective_publish_mode(config) == CloudMode::Local {
        let local_target_dir = match resolve_album_path(
            Path::new(&config.publish_local_path),
            &normalized,
        ) {
            Ok(p) => p,
            Err(err) => return fail(err.to_string(), warnings),
        };
        if let Err(err) = std::fs::create_dir_all(&local_target_dir) {
            return fail(format!("Failed to create target dir: {}", err), warnings);
        }
        let src = format!("{}/", staging_dir.to_string_lossy().trim_end_matches('/'));
        let dst = format!("{}/", local_target_dir.to_string_lossy().trim_end_matches('/'));
        let args = vec![
            "-a".to_string(),
            "--delete".to_string(),
            RSYNC_OUT_FORMAT_ARG.to_string(),
            "--progress".to_string(),
            src,
            dst,
        ];
        let (preflight_files, preflight_bytes) =
            run_rsync_dry_run_preflight(&args, SyncDirection::Push).await;
        hub.publish(ServerEvent::JobProgress {
            job_id: job_id.clone(),
            kind: "publish".to_string(),
            album_id: Some(normalized.clone()),
            status: "running".to_string(),
            phase: Some("transferring".to_string()),
            indeterminate: preflight_files == 0 && preflight_bytes == 0,
            percent: 75,
            current_file: None,
            completed: 0,
            total: preflight_files,
            bytes_transferred: Some(0),
            bytes_total: (preflight_bytes > 0).then_some(preflight_bytes),
            speed_bps: None,
            eta_seconds: None,
            elapsed_seconds: Some(job_started.elapsed().as_secs()),
            current_file_bytes: None,
            current_file_total: None,
            current_file_percent: None,
            message: format!(
                "Syncing {} published JPEG(s) to gallery...",
                preflight_files
            ),
            log_entry: Some(JobLogEntry::now(
                "info",
                None,
                format!(
                    "Syncing {} file(s) to gallery",
                    preflight_files
                ),
                (preflight_bytes > 0).then_some(preflight_bytes),
                None,
                "info",
            )),
        });
        match run_rsync_transfer(RsyncTransferOptions {
            args,
            direction: SyncDirection::Push,
            job_id: &job_id,
            kind: "publish",
            album_id: Some(&normalized),
            cancel_flag: Arc::clone(&cancel_flag),
            preflight_files,
            preflight_bytes,
            percent_range: (75, 99),
            job_started,
            timeout: Duration::from_secs(600),
        })
        .await
        {
            Ok(_) => local_target_dir.to_string_lossy().into_owned(),
            Err(err) => {
                return fail(
                    format!("Failed to sync published JPEGs: {}", err),
                    warnings,
                );
            }
        }
    } else {
        let remote_dir = format!(
            "{}/{}",
            config.publish_remote_path.trim_end_matches('/'),
            normalized
        );
        if let Err(err) = ensure_ssh_dir(config, &remote_dir).await {
            return fail(format!("Failed to create remote publish dir: {}", err), warnings);
        }
        let user_prefix = if config.cloud_ssh_user.trim().is_empty() {
            String::new()
        } else {
            format!("{}@", config.cloud_ssh_user)
        };
        let remote_path_with_slash = format!("{}/", remote_dir);
        let remote_display = format!("{}{}:{}", user_prefix, config.cloud_ssh_host, remote_path_with_slash);
        let remote_spec = format!(
            "{}{}:{}",
            user_prefix,
            config.cloud_ssh_host,
            quote_remote_shell_path(&remote_path_with_slash)
        );
        let src = format!("{}/", staging_dir.to_string_lossy().trim_end_matches('/'));
        let args = vec![
            "-a".to_string(),
            "-z".to_string(),
            "--delete".to_string(),
            RSYNC_OUT_FORMAT_ARG.to_string(),
            "--progress".to_string(),
            "-e".to_string(),
            build_ssh_rsh_arg(config),
            src,
            remote_spec,
        ];
        let (preflight_files, preflight_bytes) =
            run_rsync_dry_run_preflight(&args, SyncDirection::Push).await;
        hub.publish(ServerEvent::JobProgress {
            job_id: job_id.clone(),
            kind: "publish".to_string(),
            album_id: Some(normalized.clone()),
            status: "running".to_string(),
            phase: Some("transferring".to_string()),
            indeterminate: preflight_files == 0 && preflight_bytes == 0,
            percent: 75,
            current_file: None,
            completed: 0,
            total: preflight_files,
            bytes_transferred: Some(0),
            bytes_total: (preflight_bytes > 0).then_some(preflight_bytes),
            speed_bps: None,
            eta_seconds: None,
            elapsed_seconds: Some(job_started.elapsed().as_secs()),
            current_file_bytes: None,
            current_file_total: None,
            current_file_percent: None,
            message: format!(
                "Uploading {} published JPEG(s) to gallery...",
                preflight_files
            ),
            log_entry: Some(JobLogEntry::now(
                "info",
                None,
                format!(
                    "Uploading {} file(s) to gallery over SSH",
                    preflight_files
                ),
                (preflight_bytes > 0).then_some(preflight_bytes),
                None,
                "info",
            )),
        });
        match run_rsync_transfer(RsyncTransferOptions {
            args,
            direction: SyncDirection::Push,
            job_id: &job_id,
            kind: "publish",
            album_id: Some(&normalized),
            cancel_flag: Arc::clone(&cancel_flag),
            preflight_files,
            preflight_bytes,
            percent_range: (75, 99),
            job_started,
            timeout: Duration::from_secs(600),
        })
        .await
        {
            Ok(_) => remote_display,
            Err(err) => {
                return fail(
                    format!("Failed to sync published JPEGs over SSH: {}", err),
                    warnings,
                );
            }
        }
    };

    let bytes_published: u64 = next_published.values().map(|r| r.size_bytes).sum();
    let removed_count = plan.to_remove.len();
    let renderer = if used_editor_cli && used_fallback {
        PublishRenderer::Mixed
    } else if used_editor_cli {
        PublishRenderer::EditorCli
    } else if used_fallback {
        PublishRenderer::Fallback
    } else if rendered_count > 0 {
        if editor_cli.available {
            PublishRenderer::EditorCli
        } else {
            PublishRenderer::Fallback
        }
    } else {
        rule.last_renderer.unwrap_or(PublishRenderer::None)
    };

    rule.last_published_at = Some(Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    if renderer != PublishRenderer::None {
        rule.last_renderer = Some(renderer);
    }
    rule.published_photos = next_published;
    state.insert(normalized.clone(), rule);
    if let Err(err) = save_publish_state(&state) {
        warnings.push(format!("Failed to save publish state: {}", err));
    }

    let mut parts = Vec::new();
    if rendered_count > 0 {
        parts.push(format!("{} rendered", rendered_count));
    }
    if skipped_count > 0 {
        parts.push(format!("{} unchanged", skipped_count));
    }
    if removed_count > 0 {
        parts.push(format!("{} removed", removed_count));
    }
    let message = if parts.is_empty() {
        format!("{} is already up to date.", album.summary.title)
    } else {
        format!("Published {} ({}).", album.summary.title, parts.join(", "))
    };

    hub.unregister_job(&job_id);
    invalidate_cloud_scan_cache();
    let duration_ms = job_started.elapsed().as_millis() as u64;
    let avg_speed = if duration_ms > 0 && bytes_published > 0 {
        Some(((bytes_published as f64) / (duration_ms as f64 / 1000.0)).round() as u64)
    } else {
        None
    };
    hub.publish(ServerEvent::JobFinished {
        job_id: job_id.clone(),
        kind: "publish".to_string(),
        album_id: Some(normalized.clone()),
        status: "completed".to_string(),
        message: message.clone(),
        transferred_count: Some(rendered_count + skipped_count),
        bytes_transferred: Some(bytes_published),
        duration_ms: Some(duration_ms),
        average_speed_bps: avg_speed,
    });

    let job = PublishJobResult {
        job_id,
        album_id: normalized,
        status: PublishJobStatus::Completed,
        started_at,
        finished_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        rendered_count,
        skipped_count,
        removed_count,
        bytes_published,
        renderer,
        target_path: album_target_path,
        message,
        warnings,
    };
    push_recent_job(&job);
    job
}

pub async fn unpublish_album(
    config: &AppConfig,
    album_id: &str,
    delete_remote: bool,
) -> Result<(bool, String, String)> {
    let parsed = validate_album_id(album_id)?;
    let staging_dir = resolve_album_path(&get_publish_staging_dir(), &parsed.normalized_id)?;
    let _ = std::fs::remove_dir_all(&staging_dir);

    if delete_remote {
        let pub_mode = effective_publish_mode(config);
        if pub_mode == CloudMode::Local && !config.publish_local_path.trim().is_empty()
        {
            let local_target_dir = resolve_album_path(
                Path::new(&config.publish_local_path),
                &parsed.normalized_id,
            )?;
            let _ = std::fs::remove_dir_all(&local_target_dir);
            if let Some(year_dir) = local_target_dir.parent() {
                if let Ok(mut rd) = std::fs::read_dir(year_dir) {
                    if rd.next().is_none() {
                        let _ = std::fs::remove_dir(year_dir);
                    }
                }
            }
        } else if pub_mode == CloudMode::Ssh
            && !config.cloud_ssh_host.trim().is_empty()
            && !config.publish_remote_path.trim().is_empty()
        {
            let remote_dir = format!(
                "{}/{}",
                config.publish_remote_path.trim_end_matches('/'),
                parsed.normalized_id
            );
            let mut args = vec![
                "-p".to_string(),
                config.cloud_ssh_port.to_string(),
                "-o".to_string(),
                "BatchMode=yes".to_string(),
                "-o".to_string(),
                "ConnectTimeout=6".to_string(),
            ];
            if !config.cloud_ssh_key_path.trim().is_empty() {
                args.push("-i".to_string());
                args.push(config.cloud_ssh_key_path.clone());
            }
            let target = if config.cloud_ssh_user.trim().is_empty() {
                config.cloud_ssh_host.clone()
            } else {
                format!("{}@{}", config.cloud_ssh_user, config.cloud_ssh_host)
            };
            args.push(target);
            args.push(format!("rm -rf {}", shell_single_quote(&remote_dir)));
            let _ = tokio::time::timeout(
                Duration::from_secs(10),
                Command::new("ssh").args(&args).output(),
            )
            .await;
        }
    }

    let mut state = load_publish_state();
    let mut rule = state
        .get(&parsed.normalized_id)
        .cloned()
        .unwrap_or_else(|| default_rule(&parsed.normalized_id));
    rule.enabled = false;
    rule.published_photos.clear();
    rule.last_published_at = None;
    state.insert(parsed.normalized_id.clone(), rule);
    save_publish_state(&state)?;

    let message = format!(
        "Unpublished {}{}",
        parsed.normalized_id,
        if delete_remote {
            " and removed published copy."
        } else {
            "."
        }
    );
    Ok((true, parsed.normalized_id, message))
}

pub async fn publish_all_pending(config: &AppConfig) -> Vec<PublishJobResult> {
    let overview = get_publish_overview(config).await;
    let mut jobs = Vec::new();
    for alb in overview.albums {
        if alb.enabled
            && matches!(
                alb.status,
                AlbumPublishStatus::Unpublished | AlbumPublishStatus::Stale
            )
        {
            jobs.push(publish_album(config, &alb.album_id).await);
        }
    }
    jobs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{PhotoLocation, XmpMetadata};

    fn base_photo(id: &str, rating: Option<i32>, pick_flag: PickFlag) -> PhotoUnit {
        PhotoUnit {
            id: id.to_string(),
            album_id: "Personal/2026/20260821 Tschengla".to_string(),
            display_name: id.to_string(),
            raw_file: Some(FileEntryMeta {
                name: format!("{}.DNG", id),
                size: 1000,
                mtime_ms: 1000.0,
                kind: crate::models::FileKind::Raw,
            }),
            jpeg_file: Some(FileEntryMeta {
                name: format!("{}.JPG", id),
                size: 500,
                mtime_ms: 1000.0,
                kind: crate::models::FileKind::Jpeg,
            }),
            other_image_file: None,
            edit_sidecar_file: Some(FileEntryMeta {
                name: format!("{}.DNG.rrdata", id),
                size: 120,
                mtime_ms: 2000.0,
                kind: crate::models::FileKind::EditSidecar,
            }),
            edit_sidecar_editor: Some(EditorKind::RapidRaw),
            xmp_file: Some(FileEntryMeta {
                name: format!("{}.DNG.xmp", id),
                size: 200,
                mtime_ms: 2000.0,
                kind: crate::models::FileKind::Xmp,
            }),
            has_edits: true,
            total_bytes: 1820,
            captured_at: None,
            mtime_ms: 2000.0,
            xmp: Some(XmpMetadata {
                rating,
                pick_flag: Some(pick_flag),
                ..Default::default()
            }),
            exif: None,
            location: PhotoLocation::Local,
            thumbnail_url: None,
            edited_thumbnail_url: None,
            edited_preview_cached: false,
        }
    }

    #[test]
    fn selects_eligible_photos_and_computes_fingerprints() {
        let photos = vec![
            base_photo("P1", Some(5), PickFlag::Pick),
            base_photo("P2", Some(4), PickFlag::Pick),
            base_photo("P3", Some(2), PickFlag::None),
            base_photo("P4", Some(5), PickFlag::Reject),
        ];

        let all: Vec<_> =
            select_eligible_photos(&photos, PublishSelectionMode::AllNonRejected, 3)
                .into_iter()
                .map(|p| p.id)
                .collect();
        assert_eq!(all, vec!["P1", "P2", "P3"]);

        let picks: Vec<_> = select_eligible_photos(&photos, PublishSelectionMode::PicksOnly, 3)
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(picks, vec!["P1", "P2"]);

        let stars5: Vec<_> = select_eligible_photos(&photos, PublishSelectionMode::MinRating, 5)
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(stars5, vec!["P1"]);

        let fp1 = compute_photo_publish_fingerprint(&photos[0], EditorKind::RapidRaw, 2560, 85);
        let mut edited = photos[0].clone();
        edited.edit_sidecar_file.as_mut().unwrap().mtime_ms = 9999.0;
        let fp_edited = compute_photo_publish_fingerprint(&edited, EditorKind::RapidRaw, 2560, 85);
        let fp_editor = compute_photo_publish_fingerprint(&photos[0], EditorKind::Darktable, 2560, 85);
        let fp_quality = compute_photo_publish_fingerprint(&photos[0], EditorKind::RapidRaw, 2560, 92);
        let fp_size = compute_photo_publish_fingerprint(&photos[0], EditorKind::RapidRaw, 1920, 85);
        assert_ne!(fp_edited, fp1);
        assert_ne!(fp_editor, fp1);
        assert_ne!(fp_quality, fp1);
        assert_ne!(fp_size, fp1);
    }

    #[test]
    fn copies_exif_and_icc_segments_into_resized_jpeg() {
        let src_img = image::RgbImage::from_pixel(64, 48, image::Rgb([120, 90, 60]));
        let mut raw_jpg = Vec::new();
        JpegEncoder::new_with_quality(&mut raw_jpg, 85)
            .encode(src_img.as_raw(), 64, 48, image::ExtendedColorType::Rgb8)
            .unwrap();

        let mut src_jpeg = Jpeg::from_bytes(Bytes::from(raw_jpg.clone())).unwrap();
        let fake_exif = b"Exif\0\0II*\0\x08\0\0\0\0\0".to_vec();
        src_jpeg
            .segments_mut()
            .insert(1, img_parts::jpeg::JpegSegment::new_with_contents(markers::APP1, Bytes::from(fake_exif.clone())));
        let mut src_with_exif = Vec::new();
        src_jpeg.encoder().write_to(&mut src_with_exif).unwrap();

        let out = copy_jpeg_metadata(&src_with_exif, &raw_jpg);
        let parsed = Jpeg::from_bytes(Bytes::from(out)).unwrap();
        let has_app1 = parsed
            .segments()
            .iter()
            .any(|s| s.marker() == markers::APP1 && s.contents().as_ref() == fake_exif.as_slice());
        assert!(has_app1);
    }
}
