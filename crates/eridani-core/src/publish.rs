use crate::config::{
    expand_tilde, get_eridani_home, get_publish_staging_dir, get_publish_state_path,
    is_valid_segment, resolve_album_path, resolve_publish_profile, validate_album_id,
};
use crate::dng_preview::{extract_embedded_jpeg_from_raw, DEFAULT_MAX_BYTES_TO_SCAN};
use crate::editors::{check_editor_cli, render_with_editor_cli, resolve_edit_source};
use crate::events::{global_event_hub, JobLogEntry, ServerEvent};
use crate::exif::read_exif_orientation_from_bytes;
use crate::immich::{
    add_assets_to_immich_album, delete_immich_album, delete_immich_assets, ensure_immich_album,
    format_immich_album_name, normalize_immich_base_url, test_immich_connection,
    upload_immich_asset,
};
use crate::models::{
    AlbumDetail, AlbumPublishRule, AlbumPublishStatus, AlbumPublishSummary, AppConfig, CloudMode,
    EditorKind, FileEntryMeta, FileKind, MetadataPolicy, PhotoUnit, PickFlag,
    PublishedPhotoRecord, PublishJobResult, PublishJobStatus, PublishOverview, PublishProfile,
    PublishProfileSummary, PublishRenderer, PublishRulePatch, PublishSelectionMode,
    PublishSourceMode, PublishTargetKind, PublishTargetTestResult, QuickExportRequest,
    QuickExportResult, SyncDirection,
};
use crate::scanner::{
    build_album_detail_from_scans, build_ssh_rsh_arg, get_album_detail, get_cached_cloud_scan,
    invalidate_cloud_scan_cache, list_merged_albums_from_scans, quote_remote_shell_path,
    scan_local_root_with_rules,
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
use img_parts::jpeg::{markers, Jpeg, JpegSegment};
use img_parts::Bytes;
use rayon::prelude::*;
use regex::Regex;
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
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

pub type PublishStateMap = HashMap<String, HashMap<String, AlbumPublishRule>>;

pub fn load_publish_state() -> PublishStateMap {
    std::fs::read_to_string(get_publish_state_path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save_publish_state(state: &PublishStateMap) -> Result<()> {
    let path = get_publish_state_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    } else {
        std::fs::create_dir_all(get_eridani_home())?;
    }
    let json = serde_json::to_string_pretty(state)? + "\n";
    std::fs::write(path, json)?;
    Ok(())
}

pub fn rename_album_publish_rules(old_album_id: &str, new_album_id: &str) {
    if old_album_id == new_album_id {
        return;
    }
    let mut state = load_publish_state();
    let mut changed = false;
    for profile_rules in state.values_mut() {
        if let Some(mut rule) = profile_rules.remove(old_album_id) {
            rule.album_id = new_album_id.to_string();
            profile_rules.insert(new_album_id.to_string(), rule);
            changed = true;
        }
    }
    if changed {
        let _ = save_publish_state(&state);
    }
}

fn default_rule(album_id: &str, profile: &PublishProfile) -> AlbumPublishRule {
    AlbumPublishRule {
        album_id: album_id.to_string(),
        enabled: false,
        selection_mode: profile.default_selection_mode,
        min_rating: profile.default_min_rating,
        last_published_at: None,
        last_renderer: None,
        remote_album_id: None,
        published_photos: HashMap::new(),
    }
}

fn file_sig(meta: Option<&FileEntryMeta>) -> String {
    match meta {
        None => "-".to_string(),
        Some(m) => format!("{}:{}:{}", m.name, m.size, m.mtime_ms.floor() as i64),
    }
}

fn export_subfolder_matches(subfolder: &str, preferred: &str) -> bool {
    let pref = preferred.trim().replace('\\', "/");
    let pref = pref.trim_matches('/');
    if pref.is_empty() {
        return true;
    }
    let norm_sub = subfolder.trim().replace('\\', "/");
    let norm_sub = norm_sub.trim_matches('/');
    if norm_sub.eq_ignore_ascii_case(pref) {
        return true;
    }
    if let Some(last) = norm_sub.rsplit('/').next() {
        if last.eq_ignore_ascii_case(pref) {
            return true;
        }
    }
    false
}

pub fn resolve_publish_export<'a>(
    photo: &'a PhotoUnit,
    profile: &PublishProfile,
) -> Option<&'a FileEntryMeta> {
    if profile.source_mode == PublishSourceMode::Auto {
        return None;
    }
    let pref = profile.preferred_export_subfolder.trim();
    let best = photo
        .exports
        .iter()
        .filter(|e| matches!(e.file.kind, FileKind::Jpeg | FileKind::Image))
        .filter(|e| export_subfolder_matches(&e.subfolder, pref))
        .max_by(|a, b| {
            let a_is_jpg = a.file.kind == FileKind::Jpeg;
            let b_is_jpg = b.file.kind == FileKind::Jpeg;
            a_is_jpg
                .cmp(&b_is_jpg)
                .then_with(|| a.file.mtime_ms.total_cmp(&b.file.mtime_ms))
        })
        .map(|e| &e.file);

    if best.is_some() {
        return best;
    }

    if photo.is_standalone_export {
        let sub = photo.export_subfolder.as_deref().unwrap_or("");
        if export_subfolder_matches(sub, pref) {
            return photo.jpeg_file.as_ref().or(photo.other_image_file.as_ref());
        }
    }
    None
}

pub fn compute_photo_publish_fingerprint_for_profile(
    photo: &PhotoUnit,
    editor_kind: EditorKind,
    profile: &PublishProfile,
) -> String {
    if profile.source_mode == PublishSourceMode::Auto
        && profile.metadata_policy == MetadataPolicy::KeepAll
    {
        return compute_photo_publish_fingerprint(
            photo,
            editor_kind,
            profile.max_edge_px,
            profile.jpeg_quality,
        );
    }
    let selected_export = resolve_publish_export(photo, profile);
    let payload = [
        photo.id.clone(),
        format!("editor={:?}", editor_kind),
        format!("src_mode={:?}", profile.source_mode),
        format!(
            "pref_exp={}",
            profile.preferred_export_subfolder.trim().to_ascii_lowercase()
        ),
        format!("exp={}", file_sig(selected_export)),
        file_sig(photo.raw_file.as_ref()),
        file_sig(photo.jpeg_file.as_ref()),
        file_sig(photo.other_image_file.as_ref()),
        file_sig(photo.edit_sidecar_file.as_ref()),
        file_sig(photo.xmp_file.as_ref()),
        format!("max={}", profile.max_edge_px),
        format!("q={}", profile.jpeg_quality),
        format!("meta={:?}", profile.metadata_policy),
    ]
    .join("|");
    let mut hasher = Sha1::new();
    hasher.update(payload.as_bytes());
    hex::encode(hasher.finalize())[..16].to_string()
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

pub fn select_eligible_photos_for_profile(
    photos: &[PhotoUnit],
    selection_mode: PublishSelectionMode,
    min_rating: i32,
    profile: Option<&PublishProfile>,
) -> Vec<PhotoUnit> {
    photos
        .iter()
        .filter(|photo| {
            // Standalone video-only units are skipped for JPEG publishing
            if photo.jpeg_file.is_none()
                && photo.other_image_file.is_none()
                && photo.raw_file.is_none()
                && photo.exports.is_empty()
            {
                return false;
            }
            if let Some(prof) = profile {
                if prof.source_mode == PublishSourceMode::ExportOnly
                    && resolve_publish_export(photo, prof).is_none()
                {
                    return false;
                }
            }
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

pub fn select_eligible_photos(
    photos: &[PhotoUnit],
    selection_mode: PublishSelectionMode,
    min_rating: i32,
) -> Vec<PhotoUnit> {
    select_eligible_photos_for_profile(photos, selection_mode, min_rating, None)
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
    profile: &PublishProfile,
) -> PublishPlan {
    let can_render_locally = album.summary.has_local
        || (config.cloud_mode == CloudMode::Local
            && album.summary.has_cloud
            && !config.cloud_local_path.trim().is_empty());

    let eligible = select_eligible_photos_for_profile(
        &album.photos,
        rule.selection_mode,
        rule.min_rating,
        Some(profile),
    );
    let eligible_ids: HashSet<String> = eligible.iter().map(|p| p.id.clone()).collect();

    let mut to_render = Vec::new();
    let mut unchanged = Vec::new();
    for photo in &eligible {
        let fp = compute_photo_publish_fingerprint_for_profile(photo, config.editor.kind, profile);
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

fn effective_ssh_config(config: &AppConfig, profile: &PublishProfile) -> AppConfig {
    let mut eff = config.clone();
    if !profile.ssh_host.trim().is_empty() {
        eff.cloud_ssh_host = profile.ssh_host.trim().to_string();
        eff.cloud_ssh_port = profile.ssh_port;
        eff.cloud_ssh_user = profile.ssh_user.trim().to_string();
        eff.cloud_ssh_key_path = profile.ssh_key_path.trim().to_string();
    }
    eff
}

fn resolve_profile_target_info(config: &AppConfig, profile: &PublishProfile) -> (String, bool) {
    match profile.kind {
        PublishTargetKind::FolderLocal => {
            let p = profile.local_path.trim().to_string();
            let ok = !p.is_empty();
            (p, ok)
        }
        PublishTargetKind::FolderSsh => {
            let eff = effective_ssh_config(config, profile);
            let remote = profile.remote_path.trim();
            let host = eff.cloud_ssh_host.trim();
            let target = if !host.is_empty() && !remote.is_empty() {
                if eff.cloud_ssh_user.trim().is_empty() {
                    format!("{}:{}", host, remote)
                } else {
                    format!("{}@{}:{}", eff.cloud_ssh_user, host, remote)
                }
            } else {
                remote.to_string()
            };
            (target, !host.is_empty() && !remote.is_empty())
        }
        PublishTargetKind::Immich => {
            let url = normalize_immich_base_url(&profile.immich_url);
            let ok = !url.is_empty() && !profile.immich_api_key.trim().is_empty();
            (url, ok)
        }
    }
}

fn build_profile_summary(config: &AppConfig, profile: &PublishProfile) -> PublishProfileSummary {
    let (target_display, configured) = resolve_profile_target_info(config, profile);
    PublishProfileSummary {
        id: profile.id.clone(),
        name: profile.name.clone(),
        kind: profile.kind,
        target_display,
        configured,
        max_edge_px: profile.max_edge_px,
        jpeg_quality: profile.jpeg_quality,
        metadata_policy: profile.metadata_policy,
    }
}

pub async fn test_publish_profile(
    config: &AppConfig,
    profile_id: &str,
) -> Result<PublishTargetTestResult> {
    let Some(profile) = config.publish_profiles.iter().find(|p| p.id == profile_id) else {
        bail!("Publish profile \"{}\" not found", profile_id);
    };
    let started = Instant::now();
    let checked_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

    match profile.kind {
        PublishTargetKind::Immich => Ok(test_immich_connection(profile).await),
        PublishTargetKind::FolderLocal => {
            let p = profile.local_path.trim();
            if p.is_empty() {
                return Ok(PublishTargetTestResult {
                    profile_id: profile.id.clone(),
                    kind: profile.kind,
                    reachable: false,
                    message: "Local publish folder path is empty.".to_string(),
                    latency_ms: None,
                    checked_at,
                });
            }
            let path = Path::new(p);
            if path.is_dir() {
                Ok(PublishTargetTestResult {
                    profile_id: profile.id.clone(),
                    kind: profile.kind,
                    reachable: true,
                    message: format!("Target folder is accessible ({})", p),
                    latency_ms: Some(started.elapsed().as_millis() as u64),
                    checked_at,
                })
            } else {
                Ok(PublishTargetTestResult {
                    profile_id: profile.id.clone(),
                    kind: profile.kind,
                    reachable: false,
                    message: format!("Target folder does not exist: {}", p),
                    latency_ms: Some(started.elapsed().as_millis() as u64),
                    checked_at,
                })
            }
        }
        PublishTargetKind::FolderSsh => {
            let eff = effective_ssh_config(config, profile);
            let remote = profile.remote_path.trim();
            if eff.cloud_ssh_host.trim().is_empty() || remote.is_empty() {
                return Ok(PublishTargetTestResult {
                    profile_id: profile.id.clone(),
                    kind: profile.kind,
                    reachable: false,
                    message: "Configure SSH host and remote publish path.".to_string(),
                    latency_ms: None,
                    checked_at,
                });
            }
            let mut args = vec![
                "-p".to_string(),
                eff.cloud_ssh_port.to_string(),
                "-o".to_string(),
                "BatchMode=yes".to_string(),
                "-o".to_string(),
                "ConnectTimeout=6".to_string(),
            ];
            if !eff.cloud_ssh_key_path.trim().is_empty() {
                args.push("-i".to_string());
                args.push(eff.cloud_ssh_key_path.clone());
            }
            let target = if eff.cloud_ssh_user.trim().is_empty() {
                eff.cloud_ssh_host.clone()
            } else {
                format!("{}@{}", eff.cloud_ssh_user, eff.cloud_ssh_host)
            };
            let quoted = shell_single_quote(remote);
            args.push(target.clone());
            args.push(format!("(test -d {} || mkdir -p {}) && which rsync", quoted, quoted));
            match tokio::time::timeout(
                Duration::from_secs(8),
                Command::new("ssh").args(&args).output(),
            )
            .await
            {
                Ok(Ok(out)) if out.status.success() => Ok(PublishTargetTestResult {
                    profile_id: profile.id.clone(),
                    kind: profile.kind,
                    reachable: true,
                    message: format!("Connected to {}:{} over SSH + rsync", target, remote),
                    latency_ms: Some(started.elapsed().as_millis() as u64),
                    checked_at,
                }),
                Ok(Ok(out)) => Ok(PublishTargetTestResult {
                    profile_id: profile.id.clone(),
                    kind: profile.kind,
                    reachable: false,
                    message: format!(
                        "SSH target check failed: {}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    ),
                    latency_ms: Some(started.elapsed().as_millis() as u64),
                    checked_at,
                }),
                Ok(Err(err)) => Ok(PublishTargetTestResult {
                    profile_id: profile.id.clone(),
                    kind: profile.kind,
                    reachable: false,
                    message: format!("SSH target check failed: {}", err),
                    latency_ms: Some(started.elapsed().as_millis() as u64),
                    checked_at,
                }),
                Err(_) => Ok(PublishTargetTestResult {
                    profile_id: profile.id.clone(),
                    kind: profile.kind,
                    reachable: false,
                    message: "SSH target check timed out.".to_string(),
                    latency_ms: Some(started.elapsed().as_millis() as u64),
                    checked_at,
                }),
            }
        }
    }
}

fn build_album_publish_summary(
    album: &AlbumDetail,
    rule: &AlbumPublishRule,
    config: &AppConfig,
    profile: &PublishProfile,
) -> AlbumPublishSummary {
    let plan = plan_album_publish(album, rule, config, profile);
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

fn read_u16_slice(buf: &[u8], off: usize, le: bool) -> Option<u16> {
    let b = buf.get(off..off.checked_add(2)?)?;
    Some(if le {
        u16::from_le_bytes([b[0], b[1]])
    } else {
        u16::from_be_bytes([b[0], b[1]])
    })
}

fn read_u32_slice(buf: &[u8], off: usize, le: bool) -> Option<u32> {
    let b = buf.get(off..off.checked_add(4)?)?;
    Some(if le {
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    } else {
        u32::from_be_bytes([b[0], b[1], b[2], b[3]])
    })
}

fn write_u16_slice(buf: &mut [u8], off: usize, val: u16, le: bool) {
    if let Some(slot) = off.checked_add(2).and_then(|end| buf.get_mut(off..end)) {
        let bytes = if le { val.to_le_bytes() } else { val.to_be_bytes() };
        slot.copy_from_slice(&bytes);
    }
}

fn tiff_type_size(field_type: u16) -> usize {
    match field_type {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 => 4,
        5 | 10 | 12 => 8,
        _ => 0,
    }
}

/// Removes the GPSInfo IFD pointer (tag 0x8825) from IFD0 and zeroes out the GPS
/// IFD table and any out-of-line GPS value buffers so camera EXIF stays intact.
fn strip_gps_from_exif_payload(data: &[u8]) -> Vec<u8> {
    if !data.starts_with(b"Exif\0\0") || data.len() < 14 {
        return data.to_vec();
    }
    let mut out = data.to_vec();
    let tiff = &mut out[6..];
    let le = match tiff.get(0..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return data.to_vec(),
    };
    if read_u16_slice(tiff, 2, le) != Some(42) {
        return data.to_vec();
    }
    let Some(ifd0_off) = read_u32_slice(tiff, 4, le).map(|v| v as usize) else {
        return data.to_vec();
    };
    if ifd0_off < 8 {
        return data.to_vec();
    }
    let Some(mut entry_count) = read_u16_slice(tiff, ifd0_off, le).map(|v| v as usize) else {
        return data.to_vec();
    };
    let entries_start = match ifd0_off.checked_add(2) {
        Some(v) => v,
        None => return data.to_vec(),
    };
    let Some(entries_end) = entry_count
        .checked_mul(12)
        .and_then(|n| entries_start.checked_add(n))
    else {
        return data.to_vec();
    };
    if entries_end > tiff.len() {
        return data.to_vec();
    }

    let mut idx = 0usize;
    let mut modified = false;
    while idx < entry_count {
        let e_off = entries_start + idx * 12;
        let Some(tag) = read_u16_slice(tiff, e_off, le) else {
            break;
        };
        if tag == 0x8825 {
            if let Some(gps_off) = read_u32_slice(tiff, e_off + 8, le).map(|v| v as usize) {
                if gps_off >= 8 {
                    if let Some(gps_count) =
                        read_u16_slice(tiff, gps_off, le).map(|v| v as usize)
                    {
                        if gps_count < 256 {
                            let gps_entries_start = gps_off.saturating_add(2);
                            for g in 0..gps_count {
                                let ge_off = match g
                                    .checked_mul(12)
                                    .and_then(|n| gps_entries_start.checked_add(n))
                                {
                                    Some(v) if v.checked_add(12).is_some_and(|end| end <= tiff.len()) => v,
                                    _ => break,
                                };
                                let ftype = read_u16_slice(tiff, ge_off + 2, le).unwrap_or(0);
                                let fcount = read_u32_slice(tiff, ge_off + 4, le).unwrap_or(0) as usize;
                                let byte_len = fcount.saturating_mul(tiff_type_size(ftype));
                                if byte_len > 4 {
                                    if let Some(val_off) =
                                        read_u32_slice(tiff, ge_off + 8, le).map(|v| v as usize)
                                    {
                                        if let Some(val_end) = val_off.checked_add(byte_len) {
                                            if val_end <= tiff.len() {
                                                tiff[val_off..val_end].fill(0);
                                            }
                                        }
                                    }
                                }
                            }
                            let gps_end = gps_entries_start
                                .saturating_add(gps_count.saturating_mul(12))
                                .saturating_add(4)
                                .min(tiff.len());
                            if gps_off < gps_end {
                                tiff[gps_off..gps_end].fill(0);
                            }
                        }
                    }
                }
            }

            let tail_end = entries_start
                .saturating_add(entry_count.saturating_mul(12))
                .saturating_add(4)
                .min(tiff.len());
            if e_off + 12 <= tail_end {
                tiff.copy_within(e_off + 12..tail_end, e_off);
                let zero_start = tail_end.saturating_sub(12);
                tiff[zero_start..tail_end].fill(0);
            }
            entry_count -= 1;
            write_u16_slice(tiff, ifd0_off, entry_count as u16, le);
            modified = true;
            continue;
        }
        idx += 1;
    }

    if modified {
        out
    } else {
        data.to_vec()
    }
}

fn strip_gps_from_xmp_payload(data: &[u8]) -> Vec<u8> {
    const XMP_HDR: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
    if !data.starts_with(XMP_HDR) {
        return data.to_vec();
    }
    let Ok(xml) = std::str::from_utf8(&data[XMP_HDR.len()..]) else {
        return data.to_vec();
    };
    static ELEM_RE: OnceLock<Regex> = OnceLock::new();
    static SELF_RE: OnceLock<Regex> = OnceLock::new();
    static ATTR_RE: OnceLock<Regex> = OnceLock::new();
    let elem_re = ELEM_RE.get_or_init(|| {
        Regex::new(r"(?is)<exif:GPS[A-Za-z0-9_]*\b[^>]*>[\s\S]*?</exif:GPS[A-Za-z0-9_]*>")
            .expect("valid xmp gps element regex")
    });
    let self_re = SELF_RE.get_or_init(|| {
        Regex::new(r"(?i)<exif:GPS[A-Za-z0-9_]*\b[^>]*/>").expect("valid xmp gps self-close regex")
    });
    let attr_re = ATTR_RE.get_or_init(|| {
        Regex::new(r#"(?i)\s+exif:GPS[A-Za-z0-9_]*\s*=\s*(?:"[^"]*"|'[^']*')"#)
            .expect("valid xmp gps attr regex")
    });

    let step1 = elem_re.replace_all(xml, "");
    let step2 = self_re.replace_all(&step1, "");
    let cleaned = attr_re.replace_all(&step2, "");
    if cleaned.len() == xml.len() {
        return data.to_vec();
    }
    let mut out = Vec::with_capacity(XMP_HDR.len() + cleaned.len());
    out.extend_from_slice(XMP_HDR);
    out.extend_from_slice(cleaned.as_bytes());
    out
}

/// Copies APP1 (EXIF/XMP) and APP2 (ICC) segments from a source JPEG into a
/// freshly encoded JPEG according to `policy` so color profiles and optional privacy rules apply.
pub fn copy_jpeg_metadata_with_policy(
    source_jpeg_bytes: &[u8],
    resized_jpeg_bytes: &[u8],
    policy: MetadataPolicy,
) -> Vec<u8> {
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

    let mut meta_segments: Vec<JpegSegment> = Vec::new();
    for seg in src.segments() {
        match (seg.marker(), policy) {
            (markers::APP2, _) => {
                meta_segments.push(seg.clone());
            }
            (markers::APP1, MetadataPolicy::KeepAll) => {
                meta_segments.push(seg.clone());
            }
            (markers::APP1, MetadataPolicy::StripGps) => {
                let contents = seg.contents().as_ref();
                let transformed = if contents.starts_with(b"Exif\0\0") {
                    strip_gps_from_exif_payload(contents)
                } else if contents.starts_with(b"http://ns.adobe.com/xap/1.0/\0") {
                    strip_gps_from_xmp_payload(contents)
                } else {
                    contents.to_vec()
                };
                meta_segments.push(JpegSegment::new_with_contents(
                    markers::APP1,
                    Bytes::from(transformed),
                ));
            }
            (markers::APP1, MetadataPolicy::StripAll) => {}
            _ => {}
        }
    }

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

/// Copies APP1 (EXIF/XMP) and APP2 (ICC) segments from a source JPEG into a
/// freshly encoded JPEG using `img-parts` so gallery apps keep metadata and color profiles.
pub fn copy_jpeg_metadata(source_jpeg_bytes: &[u8], resized_jpeg_bytes: &[u8]) -> Vec<u8> {
    copy_jpeg_metadata_with_policy(source_jpeg_bytes, resized_jpeg_bytes, MetadataPolicy::KeepAll)
}

pub fn encode_resized_jpeg_with_metadata_policy(
    source_bytes: &[u8],
    max_edge_px: u32,
    quality: u8,
    policy: MetadataPolicy,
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

    Ok(copy_jpeg_metadata_with_policy(source_bytes, &encoded, policy))
}

pub async fn get_publish_overview(config: &AppConfig, profile_id: Option<&str>) -> PublishOverview {
    let profile = resolve_publish_profile(config, profile_id)
        .cloned()
        .unwrap_or_else(|| crate::config::default_publish_profiles()[0].clone());
    let profiles: Vec<PublishProfileSummary> = config
        .publish_profiles
        .iter()
        .map(|p| build_profile_summary(config, p))
        .collect();

    let local_root = config.local_root.clone();
    let roots = config.roots.clone();
    let custom_exts = config.editor.sidecar_extensions.clone();
    let rules = config.folder_rules.clone();
    let local_future = tokio::task::spawn_blocking(move || {
        scan_local_root_with_rules(&local_root, &roots, &custom_exts, &rules)
    });
    let (local_res, cloud_scan) = tokio::join!(local_future, get_cached_cloud_scan(config, false));
    let local_albums = local_res.unwrap_or_default();

    let state_all = load_publish_state();
    let profile_state = state_all.get(&profile.id).cloned().unwrap_or_default();
    let editor_cli = check_editor_cli(&config.editor);
    let cfg_owned = config.clone();
    let profile_owned = profile.clone();

    let summaries = tokio::task::spawn_blocking(move || {
        let merged = list_merged_albums_from_scans(&cfg_owned, &local_albums, &cloud_scan);
        merged
            .albums
            .par_iter()
            .filter(|alb| {
                profile_owned.included_root_ids.is_empty()
                    || profile_owned.included_root_ids.contains(&alb.root_id)
            })
            .filter_map(|alb| {
                let detail =
                    build_album_detail_from_scans(&cfg_owned, &alb.id, &local_albums, &cloud_scan)
                        .ok()??;
                let rule = profile_state
                    .get(&detail.summary.id)
                    .cloned()
                    .unwrap_or_else(|| default_rule(&detail.summary.id, &profile_owned));
                Some(build_album_publish_summary(
                    &detail,
                    &rule,
                    &cfg_owned,
                    &profile_owned,
                ))
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();

    let (target_path, target_configured) = resolve_profile_target_info(config, &profile);
    let recent_jobs = recent_jobs_store()
        .lock()
        .map(|l| {
            l.iter()
                .filter(|j| j.profile_id == profile.id)
                .take(15)
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    PublishOverview {
        active_profile_id: profile.id,
        active_profile_name: profile.name,
        active_profile_kind: profile.kind,
        profiles,
        target_path,
        target_configured,
        editor_cli,
        albums: summaries,
        recent_jobs,
    }
}

pub async fn update_album_publish_rule(
    config: &AppConfig,
    profile_id: Option<&str>,
    album_id: &str,
    patch: PublishRulePatch,
) -> Result<AlbumPublishSummary> {
    let profile = resolve_publish_profile(config, profile_id)
        .ok_or_else(|| anyhow::anyhow!("No publish profile configured"))?;
    let parsed = validate_album_id(album_id)?;
    let Some(detail) = get_album_detail(config, &parsed.normalized_id).await? else {
        bail!("Album not found: {}", parsed.normalized_id);
    };

    let mut state_all = load_publish_state();
    let profile_state = state_all.entry(profile.id.clone()).or_default();
    let mut rule = profile_state
        .get(&parsed.normalized_id)
        .cloned()
        .unwrap_or_else(|| default_rule(&parsed.normalized_id, profile));
    if let Some(enabled) = patch.enabled {
        rule.enabled = enabled;
    }
    if let Some(mode) = patch.selection_mode {
        rule.selection_mode = mode;
    }
    if let Some(min_rating) = patch.min_rating {
        rule.min_rating = min_rating.clamp(1, 5);
    }
    profile_state.insert(parsed.normalized_id.clone(), rule.clone());
    save_publish_state(&state_all)?;

    Ok(build_album_publish_summary(&detail, &rule, config, profile))
}

pub async fn publish_album(
    config: &AppConfig,
    profile_id: Option<&str>,
    album_id: &str,
) -> PublishJobResult {
    let started_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let job_started = Instant::now();
    let job_id = Uuid::new_v4().to_string()[..8].to_string();
    let normalized = validate_album_id(album_id)
        .map(|p| p.normalized_id)
        .unwrap_or_else(|_| album_id.to_string());
    let profile = resolve_publish_profile(config, profile_id)
        .cloned()
        .unwrap_or_else(|| crate::config::default_publish_profiles()[0].clone());
    let (target_path, target_configured) = resolve_profile_target_info(config, &profile);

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
            profile_id: profile.id.clone(),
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
            format!("Publish profile \"{}\" target is not configured. Set it in Settings.", profile.name),
            Vec::new(),
        );
    }

    let album = match get_album_detail(config, &normalized).await {
        Ok(Some(d)) => d,
        _ => return fail(format!("Album not found: {}", normalized), Vec::new()),
    };

    let mut state_all = load_publish_state();
    let prev_rule = state_all
        .get(&profile.id)
        .and_then(|m| m.get(&normalized))
        .cloned()
        .unwrap_or_else(|| default_rule(&normalized, &profile));
    let mut rule = prev_rule.clone();
    rule.enabled = true;
    let plan = plan_album_publish(&album, &rule, config, &profile);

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

    let profile_staging_root = get_publish_staging_dir().join(&profile.id);
    let Ok(staging_dir) = resolve_album_path(&profile_staging_root, &normalized) else {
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
        let fingerprint =
            compute_photo_publish_fingerprint_for_profile(photo, config.editor.kind, &profile);

        if unchanged_ids.contains(&photo.id) {
            if let Ok(meta) = std::fs::metadata(&staged_path) {
                skipped_count += 1;
                progress_done.fetch_add(1, Ordering::SeqCst);
                let prev_asset_id = prev_rule
                    .published_photos
                    .get(&photo.id)
                    .and_then(|r| r.remote_asset_id.clone());
                next_published.insert(
                    photo.id.clone(),
                    PublishedPhotoRecord {
                        output_file_name,
                        fingerprint,
                        size_bytes: meta.len(),
                        remote_asset_id: prev_asset_id,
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

    // 1. Parallel pure-Rust rendering via rayon
    if !rust_tasks.is_empty() {
        let Some(src_dir_owned) = source_dir.clone() else {
            return fail(
                "Source directory unavailable for publishing.".to_string(),
                warnings,
            );
        };
        let staging_dir_owned = staging_dir.clone();
        let max_edge = profile.max_edge_px;
        let jpeg_quality = profile.jpeg_quality;
        let profile_for_rust = profile.clone();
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
                    let selected_export = resolve_publish_export(photo, &profile_for_rust);
                    let src_bytes = if let Some(exp_meta) = selected_export {
                        match std::fs::read(src_dir_owned.join(&exp_meta.name)) {
                            Ok(b) => b,
                            Err(err) => {
                                return RustRenderOutcome::Error(format!(
                                    "Failed to read export {}: {}",
                                    exp_meta.name, err
                                ));
                            }
                        }
                    } else if let Some(preview_meta) =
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

                    let rendered_bytes = match encode_resized_jpeg_with_metadata_policy(
                        &src_bytes,
                        max_edge,
                        jpeg_quality,
                        profile_for_rust.metadata_policy,
                    ) {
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
                    write_preserved_mtime_for_photo(&staged_path, photo);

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
                            remote_asset_id: None,
                        },
                        photo.has_edits && selected_export.is_none(),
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
            let max_edge = profile.max_edge_px;
            let jpeg_quality = profile.jpeg_quality;
            let metadata_policy = profile.metadata_policy;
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
                    let rendered = encode_resized_jpeg_with_metadata_policy(
                        &tmp_bytes,
                        max_edge,
                        jpeg_quality,
                        metadata_policy,
                    )
                            .map_err(|e| {
                                format!(
                                    "Failed to resize {} output for {}: {}",
                                    editor_name_for_err, display_name, e
                                )
                            })?;
                    std::fs::write(&staged_path, &rendered).map_err(|e| {
                        format!("Failed to write staged file {}: {}", out_name_for_task, e)
                    })?;
                    write_preserved_mtime_for_photo(&staged_path, &photo);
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
                        remote_asset_id: None,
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

    // One-way transport from staging -> active PublishProfile target
    let album_target_path = match profile.kind {
        PublishTargetKind::FolderLocal => {
            let local_target_dir = match resolve_album_path(
                Path::new(&profile.local_path),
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
                    "Syncing {} published JPEG(s) to {}...",
                    preflight_files, profile.name
                ),
                log_entry: Some(JobLogEntry::now(
                    "info",
                    None,
                    format!("Syncing {} file(s) to {}", preflight_files, profile.name),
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
        }
        PublishTargetKind::FolderSsh => {
            let eff = effective_ssh_config(config, &profile);
            let remote_dir = format!(
                "{}/{}",
                profile.remote_path.trim_end_matches('/'),
                normalized
            );
            if let Err(err) = ensure_ssh_dir(&eff, &remote_dir).await {
                return fail(format!("Failed to create remote publish dir: {}", err), warnings);
            }
            let user_prefix = if eff.cloud_ssh_user.trim().is_empty() {
                String::new()
            } else {
                format!("{}@", eff.cloud_ssh_user)
            };
            let remote_path_with_slash = format!("{}/", remote_dir);
            let remote_display = format!("{}{}:{}", user_prefix, eff.cloud_ssh_host, remote_path_with_slash);
            let remote_spec = format!(
                "{}{}:{}",
                user_prefix,
                eff.cloud_ssh_host,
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
                build_ssh_rsh_arg(&eff),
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
                    "Uploading {} published JPEG(s) to {}...",
                    preflight_files, profile.name
                ),
                log_entry: Some(JobLogEntry::now(
                    "info",
                    None,
                    format!(
                        "Uploading {} file(s) to {} over SSH",
                        preflight_files, profile.name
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
        }
        PublishTargetKind::Immich => {
            let immich_album_name =
                format_immich_album_name(&profile.immich_album_name_template, &album.summary);
            let immich_album_id = match ensure_immich_album(
                &profile,
                &immich_album_name,
                rule.remote_album_id.as_deref(),
            )
            .await
            {
                Ok(id) => id,
                Err(err) => return fail(err.to_string(), warnings),
            };
            rule.remote_album_id = Some(immich_album_id.clone());

            let photo_map: HashMap<&str, &PhotoUnit> =
                album.photos.iter().map(|p| (p.id.as_str(), p)).collect();
            let mut assets_to_add = Vec::new();
            let mut assets_to_delete = Vec::new();

            // Queue removed photos for deletion in Immich
            for rem_id in &plan.to_remove {
                if let Some(old_aid) = prev_rule
                    .published_photos
                    .get(rem_id)
                    .and_then(|r| r.remote_asset_id.clone())
                {
                    assets_to_delete.push(old_aid);
                }
            }

            let upload_candidates: Vec<String> = next_published
                .iter()
                .filter(|(_, rec)| rec.remote_asset_id.is_none())
                .map(|(id, _)| id.clone())
                .collect();
            let upload_total = upload_candidates.len();

            for (idx, photo_id) in upload_candidates.into_iter().enumerate() {
                if cancel_flag.load(Ordering::SeqCst) {
                    return fail("Publish cancelled by user.".to_string(), warnings);
                }
                let Some(rec) = next_published.get_mut(&photo_id) else {
                    continue;
                };
                let staged_path = staging_dir.join(&rec.output_file_name);
                let device_asset_id = format!(
                    "eridani:{}:{}:{}",
                    profile.id, normalized, rec.fingerprint
                );
                let created_iso = photo_map
                    .get(photo_id.as_str())
                    .and_then(|p| p.captured_at.clone())
                    .unwrap_or_else(|| Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
                let modified_iso = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

                let pct = if upload_total > 0 {
                    (75.0 + ((idx as f64 / upload_total as f64) * 20.0)).round() as u8
                } else {
                    90
                };
                hub.publish(ServerEvent::JobProgress {
                    job_id: job_id.clone(),
                    kind: "publish".to_string(),
                    album_id: Some(normalized.clone()),
                    status: "running".to_string(),
                    phase: Some("transferring".to_string()),
                    indeterminate: false,
                    percent: pct,
                    current_file: Some(rec.output_file_name.clone()),
                    completed: idx,
                    total: upload_total,
                    bytes_transferred: None,
                    bytes_total: None,
                    speed_bps: None,
                    eta_seconds: None,
                    elapsed_seconds: Some(job_started.elapsed().as_secs()),
                    current_file_bytes: Some(rec.size_bytes),
                    current_file_total: Some(rec.size_bytes),
                    current_file_percent: Some(50),
                    message: format!("Uploading {}/{} to Immich...", idx + 1, upload_total),
                    log_entry: None,
                });

                match upload_immich_asset(
                    &profile,
                    &staged_path,
                    &device_asset_id,
                    &created_iso,
                    &modified_iso,
                )
                .await
                {
                    Ok(new_asset_id) => {
                        if let Some(old_aid) = prev_rule
                            .published_photos
                            .get(&photo_id)
                            .and_then(|r| r.remote_asset_id.clone())
                        {
                            if old_aid != new_asset_id {
                                assets_to_delete.push(old_aid);
                            }
                        }
                        rec.remote_asset_id = Some(new_asset_id.clone());
                        assets_to_add.push(new_asset_id);
                    }
                    Err(err) => return fail(err.to_string(), warnings),
                }
            }

            if !assets_to_add.is_empty() {
                if let Err(err) =
                    add_assets_to_immich_album(&profile, &immich_album_id, &assets_to_add).await
                {
                    return fail(err.to_string(), warnings);
                }
            }
            if !assets_to_delete.is_empty() {
                if let Err(err) = delete_immich_assets(&profile, &assets_to_delete).await {
                    warnings.push(format!("Warning deleting replaced Immich assets: {}", err));
                }
            }

            format!(
                "{}/albums/{}",
                normalize_immich_base_url(&profile.immich_url),
                immich_album_id
            )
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
    state_all
        .entry(profile.id.clone())
        .or_default()
        .insert(normalized.clone(), rule);
    if let Err(err) = save_publish_state(&state_all) {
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
        profile_id: profile.id,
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
    profile_id: Option<&str>,
    album_id: &str,
    delete_remote: bool,
) -> Result<(bool, String, String)> {
    let profile = resolve_publish_profile(config, profile_id)
        .ok_or_else(|| anyhow::anyhow!("No publish profile configured"))?;
    let parsed = validate_album_id(album_id)?;
    let profile_staging_root = get_publish_staging_dir().join(&profile.id);
    let staging_dir = resolve_album_path(&profile_staging_root, &parsed.normalized_id)?;
    let _ = std::fs::remove_dir_all(&staging_dir);

    let mut state_all = load_publish_state();
    let profile_state = state_all.entry(profile.id.clone()).or_default();
    let mut rule = profile_state
        .get(&parsed.normalized_id)
        .cloned()
        .unwrap_or_else(|| default_rule(&parsed.normalized_id, profile));

    if delete_remote {
        match profile.kind {
            PublishTargetKind::FolderLocal => {
                if !profile.local_path.trim().is_empty() {
                    let local_target_dir = resolve_album_path(
                        Path::new(&profile.local_path),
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
                }
            }
            PublishTargetKind::FolderSsh => {
                let eff = effective_ssh_config(config, profile);
                if !eff.cloud_ssh_host.trim().is_empty() && !profile.remote_path.trim().is_empty() {
                    let remote_dir = format!(
                        "{}/{}",
                        profile.remote_path.trim_end_matches('/'),
                        parsed.normalized_id
                    );
                    let mut args = vec![
                        "-p".to_string(),
                        eff.cloud_ssh_port.to_string(),
                        "-o".to_string(),
                        "BatchMode=yes".to_string(),
                        "-o".to_string(),
                        "ConnectTimeout=6".to_string(),
                    ];
                    if !eff.cloud_ssh_key_path.trim().is_empty() {
                        args.push("-i".to_string());
                        args.push(eff.cloud_ssh_key_path.clone());
                    }
                    let target = if eff.cloud_ssh_user.trim().is_empty() {
                        eff.cloud_ssh_host.clone()
                    } else {
                        format!("{}@{}", eff.cloud_ssh_user, eff.cloud_ssh_host)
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
            PublishTargetKind::Immich => {
                let asset_ids: Vec<String> = rule
                    .published_photos
                    .values()
                    .filter_map(|r| r.remote_asset_id.clone())
                    .collect();
                if !asset_ids.is_empty() {
                    let _ = delete_immich_assets(profile, &asset_ids).await;
                }
                if let Some(ref album_remote_id) = rule.remote_album_id {
                    let _ = delete_immich_album(profile, album_remote_id).await;
                }
            }
        }
    }

    rule.enabled = false;
    rule.published_photos.clear();
    rule.remote_album_id = None;
    rule.last_published_at = None;
    profile_state.insert(parsed.normalized_id.clone(), rule);
    save_publish_state(&state_all)?;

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

pub async fn publish_all_pending(
    config: &AppConfig,
    profile_id: Option<&str>,
) -> Vec<PublishJobResult> {
    let overview = get_publish_overview(config, profile_id).await;
    let mut jobs = Vec::new();
    for alb in overview.albums {
        if alb.enabled
            && matches!(
                alb.status,
                AlbumPublishStatus::Unpublished | AlbumPublishStatus::Stale
            )
        {
            jobs.push(publish_album(config, Some(&overview.active_profile_id), &alb.album_id).await);
        }
    }
    jobs
}

fn write_preserved_mtime_for_photo(target_path: &Path, photo: &PhotoUnit) {
    let ts_ms = photo
        .captured_at
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok().map(|d| d.timestamp_millis() as f64))
        .unwrap_or(photo.mtime_ms);
    if ts_ms > 0.0 {
        let secs = (ts_ms / 1000.0).floor().max(0.0) as u64;
        let sys_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
        if let Ok(fh) = std::fs::OpenOptions::new().write(true).open(target_path) {
            let _ = fh.set_modified(sys_time);
        }
    }
}

fn sanitize_export_prefix(raw: &str) -> String {
    raw.trim()
        .replace(['/', '\\', '\0'], "")
        .replace("..", "")
}

fn newest_export_meta(photo: &PhotoUnit) -> Option<&FileEntryMeta> {
    photo
        .exports
        .iter()
        .filter(|e| matches!(e.file.kind, FileKind::Jpeg | FileKind::Image))
        .max_by(|a, b| {
            let a_is_jpg = a.file.kind == FileKind::Jpeg;
            let b_is_jpg = b.file.kind == FileKind::Jpeg;
            a_is_jpg
                .cmp(&b_is_jpg)
                .then_with(|| a.file.mtime_ms.total_cmp(&b.file.mtime_ms))
        })
        .map(|e| &e.file)
}

pub async fn run_quick_export(
    config: &AppConfig,
    req: QuickExportRequest,
) -> Result<QuickExportResult> {
    if req.items.is_empty() {
        bail!("Select at least one photo to export.");
    }
    let quality = req.jpeg_quality.clamp(60, 100);
    let max_edge = req.max_edge_px;
    let metadata_policy = req.metadata_policy;
    let prefix = sanitize_export_prefix(&req.filename_prefix);

    let mut normalized_items: Vec<(String, String)> = Vec::new();
    let mut seen_pairs: HashSet<(String, String)> = HashSet::new();
    for item in &req.items {
        let parsed = validate_album_id(item.album_id.trim())?;
        let pid = item.photo_id.trim();
        if pid.is_empty() {
            continue;
        }
        let key = (parsed.normalized_id, pid.to_string());
        if seen_pairs.insert(key.clone()) {
            normalized_items.push(key);
        }
    }
    if normalized_items.is_empty() {
        bail!("No valid photo items provided for export.");
    }

    let dest_dir: PathBuf = if let Some(sub_raw) = req
        .album_export_subfolder
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let segments: Vec<&str> = sub_raw
            .split(['/', '\\'])
            .filter(|s| !s.is_empty())
            .collect();
        if segments.is_empty() || segments.iter().any(|seg| !is_valid_segment(seg)) {
            bail!("Invalid album export subfolder: \"{}\"", sub_raw);
        }
        let first_album = &normalized_items[0].0;
        if normalized_items.iter().any(|(alb, _)| alb != first_album) {
            bail!("Album export subfolder can only be used when exporting from a single album.");
        }
        let mut dir = resolve_album_path(Path::new(&config.local_root), first_album)?;
        for seg in segments {
            dir.push(seg);
        }
        dir
    } else {
        let expanded = expand_tilde(req.destination_dir.trim());
        if expanded.trim().is_empty() {
            bail!("Destination folder is required.");
        }
        let p = PathBuf::from(expanded);
        if !p.is_absolute() {
            bail!("Destination folder must be an absolute path.");
        }
        p
    };

    std::fs::create_dir_all(&dest_dir)?;

    let mut warnings = Vec::new();
    let mut errors = Vec::new();
    let mut skipped_count = 0usize;
    let local_root_owned = config.local_root.clone();
    let roots_owned = config.roots.clone();
    let custom_exts = config.editor.sidecar_extensions.clone();
    let rules_owned = config.folder_rules.clone();
    let local_future = tokio::task::spawn_blocking(move || {
        scan_local_root_with_rules(&local_root_owned, &roots_owned, &custom_exts, &rules_owned)
    });
    let (local_res, cloud_scan) = tokio::join!(local_future, get_cached_cloud_scan(config, false));
    let local_albums = local_res.unwrap_or_default();

    let mut album_cache: HashMap<String, Option<AlbumDetail>> = HashMap::new();
    for (alb_id, _) in &normalized_items {
        if !album_cache.contains_key(alb_id) {
            let loaded =
                build_album_detail_from_scans(config, alb_id, &local_albums, &cloud_scan)
                    .ok()
                    .flatten();
            album_cache.insert(alb_id.clone(), loaded);
        }
    }

    let editor_cli = check_editor_cli(&config.editor);
    let mut used_names: HashSet<String> = HashSet::new();
    let mut rust_tasks: Vec<(PhotoUnit, PathBuf, String)> = Vec::new();
    let mut editor_tasks: Vec<(PhotoUnit, PathBuf, String)> = Vec::new();

    for (alb_id, photo_id) in normalized_items {
        let Some(Some(album)) = album_cache.get(&alb_id) else {
            skipped_count += 1;
            warnings.push(format!("Skipped {}/{}: album not found.", alb_id, photo_id));
            continue;
        };
        let Some(photo) = album.photos.iter().find(|p| p.id == photo_id) else {
            skipped_count += 1;
            warnings.push(format!("Skipped {}/{}: photo not found.", alb_id, photo_id));
            continue;
        };
        let source_dir = if album.summary.has_local && photo.location != crate::models::PhotoLocation::Cloud {
            resolve_album_path(Path::new(&config.local_root), &alb_id).ok()
        } else if config.cloud_mode == CloudMode::Local
            && album.summary.has_cloud
            && !config.cloud_local_path.trim().is_empty()
        {
            resolve_album_path(Path::new(&config.cloud_local_path), &alb_id).ok()
        } else {
            None
        };
        let Some(src_dir) = source_dir else {
            skipped_count += 1;
            warnings.push(format!(
                "Skipped {}: photo is cloud-only (pull album first).",
                photo.display_name
            ));
            continue;
        };
        if photo.jpeg_file.is_none()
            && photo.other_image_file.is_none()
            && photo.raw_file.is_none()
            && photo.exports.is_empty()
        {
            skipped_count += 1;
            warnings.push(format!(
                "Skipped {}: video-only item cannot be exported as JPEG.",
                photo.display_name
            ));
            continue;
        }

        let base_stem = format!("{}{}", prefix, photo.id);
        let mut out_name = format!("{}.jpg", base_stem);
        let mut suffix = 2usize;
        while !used_names.insert(out_name.to_ascii_lowercase()) {
            out_name = format!("{}_{}.jpg", base_stem, suffix);
            suffix += 1;
        }

        let has_preferred_export = req.prefer_existing_export && newest_export_meta(photo).is_some();
        let prefer_cli = req.use_editor_cli
            && editor_cli.available
            && !has_preferred_export
            && (photo.has_edits
                || (photo.jpeg_file.is_none()
                    && photo.other_image_file.is_none()
                    && photo.raw_file.is_some()));

        if prefer_cli {
            editor_tasks.push((photo.clone(), src_dir, out_name));
        } else {
            rust_tasks.push((photo.clone(), src_dir, out_name));
        }
    }

    let total_tasks = rust_tasks.len() + editor_tasks.len();
    let job_id = Uuid::new_v4().to_string()[..8].to_string();
    let job_started = Instant::now();
    let hub = global_event_hub();
    let cancel_flag = hub.register_job(&job_id);
    let progress_done = Arc::new(AtomicUsize::new(0));
    let mut output_files = Vec::with_capacity(total_tasks);
    let mut total_bytes = 0u64;

    hub.publish(ServerEvent::JobProgress {
        job_id: job_id.clone(),
        kind: "export".to_string(),
        album_id: None,
        status: "running".to_string(),
        phase: Some("rendering".to_string()),
        indeterminate: total_tasks == 0,
        percent: 0,
        current_file: None,
        completed: 0,
        total: total_tasks,
        bytes_transferred: None,
        bytes_total: None,
        speed_bps: None,
        eta_seconds: None,
        elapsed_seconds: Some(0),
        current_file_bytes: None,
        current_file_total: None,
        current_file_percent: None,
        message: format!("Exporting {} photo(s)...", total_tasks),
        log_entry: Some(JobLogEntry::now(
            "info",
            None,
            format!("Starting quick export of {} photo(s) to {}", total_tasks, dest_dir.display()),
            None,
            None,
            "info",
        )),
    });

    if !rust_tasks.is_empty() {
        let dest_clone = dest_dir.clone();
        let prefer_existing = req.prefer_existing_export;
        let cancel_clone = Arc::clone(&cancel_flag);
        let progress_clone = Arc::clone(&progress_done);
        let job_id_clone = job_id.clone();

        enum ExportOutcome {
            Done(String, u64),
            Skipped(String),
            Error(String),
            Cancelled,
        }

        let outcomes = tokio::task::spawn_blocking(move || {
            rust_tasks
                .par_iter()
                .map(|(photo, src_dir, out_name)| {
                    if cancel_clone.load(Ordering::SeqCst) {
                        return ExportOutcome::Cancelled;
                    }
                    let selected_export = if prefer_existing {
                        newest_export_meta(photo)
                    } else {
                        None
                    };
                    let src_bytes = if let Some(exp_meta) = selected_export {
                        match std::fs::read(src_dir.join(&exp_meta.name)) {
                            Ok(b) => b,
                            Err(err) => {
                                return ExportOutcome::Error(format!(
                                    "Failed to read {}: {}",
                                    exp_meta.name, err
                                ));
                            }
                        }
                    } else if let Some(img_meta) =
                        photo.jpeg_file.as_ref().or(photo.other_image_file.as_ref())
                    {
                        match std::fs::read(src_dir.join(&img_meta.name)) {
                            Ok(b) => b,
                            Err(err) => {
                                return ExportOutcome::Error(format!(
                                    "Failed to read {}: {}",
                                    img_meta.name, err
                                ));
                            }
                        }
                    } else if let Some(ref raw_meta) = photo.raw_file {
                        match extract_embedded_jpeg_from_raw(
                            &src_dir.join(&raw_meta.name),
                            DEFAULT_MAX_BYTES_TO_SCAN,
                        ) {
                            Some(b) => b,
                            None => {
                                return ExportOutcome::Skipped(format!(
                                    "Skipped {}: no embedded JPEG preview in RAW.",
                                    photo.display_name
                                ));
                            }
                        }
                    } else {
                        return ExportOutcome::Skipped(format!(
                            "Skipped {}: no image source found.",
                            photo.display_name
                        ));
                    };

                    let rendered = match encode_resized_jpeg_with_metadata_policy(
                        &src_bytes,
                        max_edge,
                        quality,
                        metadata_policy,
                    ) {
                        Ok(b) => b,
                        Err(err) => {
                            return ExportOutcome::Error(format!(
                                "Failed to encode {}: {}",
                                photo.display_name, err
                            ));
                        }
                    };
                    let out_path = dest_clone.join(out_name);
                    if let Err(err) = std::fs::write(&out_path, &rendered) {
                        return ExportOutcome::Error(format!(
                            "Failed to write {}: {}",
                            out_name, err
                        ));
                    }
                    write_preserved_mtime_for_photo(&out_path, photo);
                    let len = rendered.len() as u64;
                    let done = progress_clone.fetch_add(1, Ordering::SeqCst) + 1;
                    let pct = if total_tasks > 0 {
                        ((done as f64 / total_tasks as f64) * 100.0).round() as u8
                    } else {
                        100
                    };
                    global_event_hub().publish(ServerEvent::JobProgress {
                        job_id: job_id_clone.clone(),
                        kind: "export".to_string(),
                        album_id: None,
                        status: "running".to_string(),
                        phase: Some("rendering".to_string()),
                        indeterminate: false,
                        percent: pct,
                        current_file: Some(out_name.clone()),
                        completed: done,
                        total: total_tasks,
                        bytes_transferred: None,
                        bytes_total: None,
                        speed_bps: None,
                        eta_seconds: None,
                        elapsed_seconds: Some(job_started.elapsed().as_secs()),
                        current_file_bytes: Some(len),
                        current_file_total: Some(len),
                        current_file_percent: Some(100),
                        message: format!("Exported {}/{} photo(s)", done, total_tasks),
                        log_entry: Some(JobLogEntry::now(
                            "render",
                            Some(out_name.clone()),
                            format!("Exported {}", out_name),
                            Some(len),
                            None,
                            "done",
                        )),
                    });
                    ExportOutcome::Done(out_name.clone(), len)
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();

        for o in outcomes {
            match o {
                ExportOutcome::Done(name, bytes) => {
                    output_files.push(name);
                    total_bytes += bytes;
                }
                ExportOutcome::Skipped(msg) => {
                    skipped_count += 1;
                    warnings.push(msg);
                }
                ExportOutcome::Error(err) => errors.push(err),
                ExportOutcome::Cancelled => {
                    warnings.push("Export cancelled by user.".to_string());
                }
            }
        }
    }

    if !editor_tasks.is_empty() {
        let sem = Arc::new(Semaphore::new(2));
        let mut join_set = JoinSet::new();
        for (photo, src_dir, out_name) in editor_tasks {
            let sem_c = Arc::clone(&sem);
            let cancel_c = Arc::clone(&cancel_flag);
            let progress_c = Arc::clone(&progress_done);
            let editor_c = config.editor.clone();
            let dest_c = dest_dir.clone();
            let job_id_c = job_id.clone();

            join_set.spawn(async move {
                let _permit = sem_c.acquire().await.map_err(|e| e.to_string())?;
                if cancel_c.load(Ordering::SeqCst) {
                    return Err("__CANCELLED__".to_string());
                }
                let Some(src_meta) = resolve_edit_source(&photo) else {
                    return Ok(None);
                };
                let src_path = src_dir.join(&src_meta.name);
                let sidecar_path = photo
                    .edit_sidecar_file
                    .as_ref()
                    .map(|sc| src_dir.join(&sc.name));
                let ed_tmp = dest_c.join(format!(".{}.edtmp.jpg", photo.id));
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
                    return Err(format!("{} CLI failed for {}: {}", editor_c.name, src_meta.name, err));
                }
                let tmp_bytes = std::fs::read(&ed_tmp).unwrap_or_default();
                let _ = std::fs::remove_file(&ed_tmp);
                let out_path = dest_c.join(&out_name);
                let out_name_c = out_name.clone();
                let photo_c = photo.clone();
                let len = tokio::task::spawn_blocking(move || -> Result<u64, String> {
                    let rendered = encode_resized_jpeg_with_metadata_policy(
                        &tmp_bytes,
                        max_edge,
                        quality,
                        metadata_policy,
                    )
                    .map_err(|e| format!("Failed to encode {}: {}", out_name_c, e))?;
                    std::fs::write(&out_path, &rendered)
                        .map_err(|e| format!("Failed to write {}: {}", out_name_c, e))?;
                    write_preserved_mtime_for_photo(&out_path, &photo_c);
                    Ok(rendered.len() as u64)
                })
                .await
                .map_err(|e| e.to_string())??;

                let done = progress_c.fetch_add(1, Ordering::SeqCst) + 1;
                let pct = if total_tasks > 0 {
                    ((done as f64 / total_tasks as f64) * 100.0).round() as u8
                } else {
                    100
                };
                global_event_hub().publish(ServerEvent::JobProgress {
                    job_id: job_id_c,
                    kind: "export".to_string(),
                    album_id: None,
                    status: "running".to_string(),
                    phase: Some("rendering".to_string()),
                    indeterminate: false,
                    percent: pct,
                    current_file: Some(out_name.clone()),
                    completed: done,
                    total: total_tasks,
                    bytes_transferred: None,
                    bytes_total: None,
                    speed_bps: None,
                    eta_seconds: None,
                    elapsed_seconds: Some(job_started.elapsed().as_secs()),
                    current_file_bytes: Some(len),
                    current_file_total: Some(len),
                    current_file_percent: Some(100),
                    message: format!("Exported {}/{} photo(s)", done, total_tasks),
                    log_entry: Some(JobLogEntry::now(
                        "render",
                        Some(out_name.clone()),
                        format!("Exported via {} {}", editor_c.name, out_name),
                        Some(len),
                        None,
                        "done",
                    )),
                });

                Ok(Some((out_name, len)))
            });
        }

        while let Some(res) = join_set.join_next().await {
            match res {
                Ok(Ok(Some((name, bytes)))) => {
                    output_files.push(name);
                    total_bytes += bytes;
                }
                Ok(Ok(None)) => skipped_count += 1,
                Ok(Err(e)) if e == "__CANCELLED__" => {
                    warnings.push("Export cancelled by user.".to_string());
                }
                Ok(Err(e)) => errors.push(e),
                Err(e) => errors.push(e.to_string()),
            }
        }
    }

    hub.unregister_job(&job_id);
    let exported_count = output_files.len();
    let status = if errors.is_empty() || exported_count > 0 {
        "completed"
    } else {
        "failed"
    };
    hub.publish(ServerEvent::JobFinished {
        job_id,
        kind: "export".to_string(),
        album_id: None,
        status: status.to_string(),
        message: format!("Exported {} photo(s) to {}", exported_count, dest_dir.display()),
        transferred_count: Some(exported_count),
        bytes_transferred: Some(total_bytes),
        duration_ms: Some(job_started.elapsed().as_millis() as u64),
        average_speed_bps: None,
    });

    Ok(QuickExportResult {
        destination_dir: dest_dir.to_string_lossy().into_owned(),
        exported_count,
        skipped_count,
        total_bytes,
        output_files,
        warnings,
        errors,
    })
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
            video_file: None,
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
            exports: Vec::new(),
            is_standalone_export: false,
            export_subfolder: None,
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
            proxy_cached: false,
            date_overridden: false,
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

    #[test]
    fn resolves_publish_exports_and_fingerprints_for_source_modes() {
        let mut p_with_exp = base_photo("EXP1", Some(5), PickFlag::Pick);
        p_with_exp.exports.push(crate::models::ExportFileEntry {
            file: FileEntryMeta {
                name: "Exports/Web/EXP1.jpg".into(),
                size: 400,
                mtime_ms: 5000.0,
                kind: FileKind::Jpeg,
            },
            subfolder: "Exports/Web".into(),
            variant_label: "Web".into(),
            location: PhotoLocation::Local,
            thumbnail_url: None,
        });
        let p_no_exp = base_photo("NOEXP", Some(5), PickFlag::Pick);
        let photos = vec![p_with_exp.clone(), p_no_exp];

        let mut profile = crate::config::default_publish_profiles()[0].clone();
        assert!(resolve_publish_export(&p_with_exp, &profile).is_none());

        profile.source_mode = PublishSourceMode::PreferExport;
        profile.preferred_export_subfolder = "Web".into();
        assert_eq!(
            resolve_publish_export(&p_with_exp, &profile).map(|f| f.name.as_str()),
            Some("Exports/Web/EXP1.jpg")
        );
        let prefer_ids: Vec<_> = select_eligible_photos_for_profile(
            &photos,
            PublishSelectionMode::AllNonRejected,
            3,
            Some(&profile),
        )
        .into_iter()
        .map(|p| p.id)
        .collect();
        assert_eq!(prefer_ids, vec!["EXP1", "NOEXP"]);

        profile.source_mode = PublishSourceMode::ExportOnly;
        let export_only_ids: Vec<_> = select_eligible_photos_for_profile(
            &photos,
            PublishSelectionMode::AllNonRejected,
            3,
            Some(&profile),
        )
        .into_iter()
        .map(|p| p.id)
        .collect();
        assert_eq!(export_only_ids, vec!["EXP1"]);

        let fp1 =
            compute_photo_publish_fingerprint_for_profile(&p_with_exp, EditorKind::RapidRaw, &profile);
        let mut modified = p_with_exp.clone();
        modified.exports[0].file.mtime_ms = 9000.0;
        let fp2 =
            compute_photo_publish_fingerprint_for_profile(&modified, EditorKind::RapidRaw, &profile);
        assert_ne!(fp1, fp2);

        profile.preferred_export_subfolder = "Print".into();
        let fp3 =
            compute_photo_publish_fingerprint_for_profile(&p_with_exp, EditorKind::RapidRaw, &profile);
        assert_ne!(fp1, fp3);
    }

    fn build_exif_payload_with_model_and_gps() -> Vec<u8> {
        let mut tiff = Vec::new();
        // Little-endian TIFF header + IFD0 offset = 8
        tiff.extend_from_slice(b"II");
        tiff.extend_from_slice(&42u16.to_le_bytes());
        tiff.extend_from_slice(&8u32.to_le_bytes());

        // IFD0 at offset 8: 2 entries (Model 0x0110, GPSInfo 0x8825) + 4-byte next IFD = 30 bytes (8..38)
        let model_bytes = b"Leica Q3\0"; // 9 bytes (>4 -> out of line)
        let model_off = 38u32;
        let gps_ifd_off = 48u32; // aligned even offset after model_bytes (38..47)
        let gps_lat_off = 78u32; // gps_ifd is 2 + 2*12 + 4 = 30 bytes (48..78)

        tiff.extend_from_slice(&2u16.to_le_bytes());
        // Entry 1: Model (0x0110), ASCII (2), count 9, offset model_off
        tiff.extend_from_slice(&0x0110u16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&(model_bytes.len() as u32).to_le_bytes());
        tiff.extend_from_slice(&model_off.to_le_bytes());
        // Entry 2: GPSInfoIFDPointer (0x8825), LONG (4), count 1, value gps_ifd_off
        tiff.extend_from_slice(&0x8825u16.to_le_bytes());
        tiff.extend_from_slice(&4u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&gps_ifd_off.to_le_bytes());
        // Next IFD = 0
        tiff.extend_from_slice(&0u32.to_le_bytes());

        assert_eq!(tiff.len(), model_off as usize);
        tiff.extend_from_slice(model_bytes);
        tiff.push(0); // padding to 48

        assert_eq!(tiff.len(), gps_ifd_off as usize);
        // GPS IFD: 2 entries (GPSLatitudeRef 0x0001, GPSLatitude 0x0002) + next IFD = 0
        tiff.extend_from_slice(&2u16.to_le_bytes());
        // Entry 1: GPSLatitudeRef (0x0001), ASCII (2), count 2, inline "N\0\0\0"
        tiff.extend_from_slice(&0x0001u16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&2u32.to_le_bytes());
        tiff.extend_from_slice(b"N\0\0\0");
        // Entry 2: GPSLatitude (0x0002), RATIONAL (5), count 3, offset gps_lat_off
        tiff.extend_from_slice(&0x0002u16.to_le_bytes());
        tiff.extend_from_slice(&5u16.to_le_bytes());
        tiff.extend_from_slice(&3u32.to_le_bytes());
        tiff.extend_from_slice(&gps_lat_off.to_le_bytes());
        // Next IFD = 0
        tiff.extend_from_slice(&0u32.to_le_bytes());

        assert_eq!(tiff.len(), gps_lat_off as usize);
        // 52 deg, 22 min, 30 sec (3 RATIONALs = 24 bytes)
        for (num, den) in [(52u32, 1u32), (22, 1), (30, 1)] {
            tiff.extend_from_slice(&num.to_le_bytes());
            tiff.extend_from_slice(&den.to_le_bytes());
        }

        let mut payload = b"Exif\0\0".to_vec();
        payload.extend_from_slice(&tiff);
        payload
    }

    #[test]
    fn respects_metadata_policy_keep_all_strip_gps_and_strip_all() {
        let src_img = image::RgbImage::from_pixel(32, 24, image::Rgb([80, 110, 140]));
        let mut raw_jpg = Vec::new();
        JpegEncoder::new_with_quality(&mut raw_jpg, 85)
            .encode(src_img.as_raw(), 32, 24, image::ExtendedColorType::Rgb8)
            .unwrap();

        let exif_payload = build_exif_payload_with_model_and_gps();
        let xmp_payload = b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description xmlns:exif=\"http://ns.adobe.com/exif/1.0/\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" exif:GPSLatitude=\"52,22.5N\" xmp:Rating=\"5\"><exif:GPSLongitude>4,54.0E</exif:GPSLongitude></rdf:Description></rdf:RDF></x:xmpmeta>".to_vec();
        let icc_payload = b"ICC_PROFILE\0\x01\x01test-icc".to_vec();

        let mut src_jpeg = Jpeg::from_bytes(Bytes::from(raw_jpg.clone())).unwrap();
        src_jpeg.segments_mut().insert(
            1,
            JpegSegment::new_with_contents(markers::APP1, Bytes::from(exif_payload)),
        );
        src_jpeg.segments_mut().insert(
            2,
            JpegSegment::new_with_contents(markers::APP1, Bytes::from(xmp_payload)),
        );
        src_jpeg.segments_mut().insert(
            3,
            JpegSegment::new_with_contents(markers::APP2, Bytes::from(icc_payload.clone())),
        );
        let mut src_with_meta = Vec::new();
        src_jpeg.encoder().write_to(&mut src_with_meta).unwrap();

        // KeepAll: EXIF Model, GPS, XMP GPS, and ICC all preserved
        let keep_out =
            copy_jpeg_metadata_with_policy(&src_with_meta, &raw_jpg, MetadataPolicy::KeepAll);
        let keep_exif = exif::Reader::new()
            .read_from_container(&mut std::io::Cursor::new(&keep_out))
            .unwrap();
        assert!(keep_exif.get_field(exif::Tag::Model, exif::In::PRIMARY).is_some());
        assert!(keep_exif.get_field(exif::Tag::GPSLatitude, exif::In::PRIMARY).is_some());
        let keep_parsed = Jpeg::from_bytes(Bytes::from(keep_out)).unwrap();
        assert!(keep_parsed.segments().iter().any(|s| s.marker() == markers::APP2));
        assert!(keep_parsed.segments().iter().any(|s| {
            s.marker() == markers::APP1
                && String::from_utf8_lossy(s.contents().as_ref()).contains("GPSLatitude")
        }));

        // StripGps: Model kept, GPS EXIF & XMP removed, Rating kept, ICC kept
        let nogps_out =
            copy_jpeg_metadata_with_policy(&src_with_meta, &raw_jpg, MetadataPolicy::StripGps);
        let nogps_exif = exif::Reader::new()
            .read_from_container(&mut std::io::Cursor::new(&nogps_out))
            .unwrap();
        let model_val = nogps_exif
            .get_field(exif::Tag::Model, exif::In::PRIMARY)
            .unwrap()
            .display_value()
            .to_string();
        assert!(model_val.contains("Leica Q3"));
        assert!(nogps_exif.get_field(exif::Tag::GPSLatitude, exif::In::PRIMARY).is_none());
        assert!(nogps_exif.get_field(exif::Tag::GPSLatitudeRef, exif::In::PRIMARY).is_none());
        let nogps_parsed = Jpeg::from_bytes(Bytes::from(nogps_out)).unwrap();
        assert!(nogps_parsed
            .segments()
            .iter()
            .any(|s| s.marker() == markers::APP2 && s.contents().as_ref() == icc_payload.as_slice()));
        let xmp_seg = nogps_parsed
            .segments()
            .iter()
            .find(|s| s.marker() == markers::APP1 && s.contents().starts_with(b"http://ns.adobe.com/xap/1.0/\0"))
            .unwrap();
        let xmp_text = String::from_utf8_lossy(xmp_seg.contents().as_ref());
        assert!(xmp_text.contains("xmp:Rating=\"5\""));
        assert!(!xmp_text.contains("GPSLatitude"));
        assert!(!xmp_text.contains("GPSLongitude"));

        // StripAll: all APP1 dropped, ICC kept
        let strip_out =
            copy_jpeg_metadata_with_policy(&src_with_meta, &raw_jpg, MetadataPolicy::StripAll);
        let strip_parsed = Jpeg::from_bytes(Bytes::from(strip_out)).unwrap();
        assert!(!strip_parsed.segments().iter().any(|s| s.marker() == markers::APP1));
        assert!(strip_parsed
            .segments()
            .iter()
            .any(|s| s.marker() == markers::APP2 && s.contents().as_ref() == icc_payload.as_slice()));

        // Fingerprint changes when metadata_policy changes
        let photo = base_photo("FP1", Some(5), PickFlag::Pick);
        let mut profile = crate::config::default_publish_profiles()[0].clone();
        let fp_keep = compute_photo_publish_fingerprint_for_profile(&photo, EditorKind::RapidRaw, &profile);
        profile.metadata_policy = MetadataPolicy::StripGps;
        let fp_nogps = compute_photo_publish_fingerprint_for_profile(&photo, EditorKind::RapidRaw, &profile);
        profile.metadata_policy = MetadataPolicy::StripAll;
        let fp_all = compute_photo_publish_fingerprint_for_profile(&photo, EditorKind::RapidRaw, &profile);
        assert_ne!(fp_keep, fp_nogps);
        assert_ne!(fp_nogps, fp_all);
        assert_ne!(fp_keep, fp_all);
    }
}
