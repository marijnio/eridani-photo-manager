use crate::config::{
    get_compare_staging_dir, match_album_root, resolve_album_path, resolve_safe_album_file,
    validate_album_id,
};
use crate::editors::{
    check_editor_cli, detect_sidecar_editor_by_ext, editor_label, resolve_edit_source,
    xmp_has_darktable_edits,
};
use crate::models::{
    AlbumSyncBaseline, AlbumSyncBreakdown, AlbumSyncComparison, AlbumSyncStatus, AppConfig,
    CloudMode, EditorKind, FileEntryMeta, FileKind, FileSyncState, InspectedFileDetail,
    LibraryRoot, NewerSide, PickFlag, SidecarConflictDiff, SidecarFieldDiff, SyncCompareFileItem,
    SyncComparePhotoGroup, SyncConflictInspection, SyncDirection, SyncResolutionAction,
    VisualCompareInfo, XmpConflictDiff, XmpFieldDiff, XmpMetadata,
};
use crate::scanner::{
    build_cloud_remote_spec, build_ssh_rsh_arg, extract_logical_stem,
    extract_logical_stem_with_custom, get_cached_cloud_scan, group_files_into_photo_units,
    group_files_into_photo_units_with_rules, is_file_in_export_subfolder,
    scan_directory_files_with_rules,
};
use std::sync::OnceLock;
use crate::sync::preview_album_sync;
use crate::sync_state::get_album_baseline;
use crate::thumbnails::{
    get_or_create_edited_thumbnail_dedup, get_or_create_thumbnail_dedup, ThumbnailOutput,
    ThumbnailVariant,
};
use crate::xmp::parse_xmp_content;
use anyhow::{bail, Result};
use rayon::prelude::*;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

pub const MTIME_TOLERANCE_MS: f64 = 2500.0;
const MAX_INSPECT_SIDE_BYTES: u64 = 2 * 1024 * 1024;

pub fn unchanged_vs_baseline(meta: &FileEntryMeta, base_size: u64, base_mtime_ms: f64) -> bool {
    meta.size == base_size && (meta.mtime_ms - base_mtime_ms).abs() <= MTIME_TOLERANCE_MS
}

pub fn sides_match(
    local: &FileEntryMeta,
    cloud: &FileEntryMeta,
    checksum_match: Option<bool>,
) -> bool {
    if let Some(matched) = checksum_match {
        return matched;
    }
    local.size == cloud.size && (local.mtime_ms - cloud.mtime_ms).abs() <= MTIME_TOLERANCE_MS
}

pub fn compute_newer_side(local_ms: f64, cloud_ms: f64) -> NewerSide {
    if (local_ms - cloud_ms).abs() <= MTIME_TOLERANCE_MS {
        NewerSide::Same
    } else if local_ms > cloud_ms {
        NewerSide::Local
    } else {
        NewerSide::Cloud
    }
}

pub fn classify_album_files(
    local_files: &[FileEntryMeta],
    cloud_files: &[FileEntryMeta],
    baseline: Option<&AlbumSyncBaseline>,
    checksum_overrides: &HashMap<String, bool>,
) -> (AlbumSyncStatus, AlbumSyncBreakdown, Vec<SyncCompareFileItem>) {
    let local_map: HashMap<&str, &FileEntryMeta> =
        local_files.iter().map(|f| (f.name.as_str(), f)).collect();
    let cloud_map: HashMap<&str, &FileEntryMeta> =
        cloud_files.iter().map(|f| (f.name.as_str(), f)).collect();
    let base_map = baseline.map(|b| &b.files);

    let mut all_names: Vec<&str> = {
        let mut set: HashSet<&str> = HashSet::new();
        set.extend(local_map.keys().copied());
        set.extend(cloud_map.keys().copied());
        if let Some(bm) = base_map {
            set.extend(bm.keys().map(|s| s.as_str()));
        }
        set.into_iter().collect()
    };
    all_names.sort_unstable();

    let mut breakdown = AlbumSyncBreakdown {
        has_baseline: baseline.is_some(),
        ..Default::default()
    };
    let mut items = Vec::with_capacity(all_names.len());

    for name in all_names {
        let local = local_map.get(name).copied();
        let cloud = cloud_map.get(name).copied();
        let base = base_map.and_then(|m| m.get(name));
        let checksum_opt = checksum_overrides.get(name).copied();

        let (state, default_action, requires_decision, no_baseline, newer_side) =
            match (local, cloud, base) {
                (None, None, Some(_)) => {
                    // Deleted on both sides since baseline; skip from diff list.
                    continue;
                }
                (None, None, None) => continue,
                (Some(lf), Some(nf), base_opt) => {
                    let newer = Some(compute_newer_side(lf.mtime_ms, nf.mtime_ms));
                    if sides_match(lf, nf, checksum_opt) {
                        (
                            FileSyncState::Identical,
                            SyncResolutionAction::Noop,
                            false,
                            false,
                            newer,
                        )
                    } else if let Some(b) = base_opt {
                        let local_same = unchanged_vs_baseline(lf, b.size, b.local_mtime_ms);
                        let cloud_same = unchanged_vs_baseline(nf, b.size, b.cloud_mtime_ms);
                        match (local_same, cloud_same) {
                            (false, true) => (
                                FileSyncState::LocalModified,
                                SyncResolutionAction::PushToCloud,
                                false,
                                false,
                                newer,
                            ),
                            (true, false) => (
                                FileSyncState::CloudModified,
                                SyncResolutionAction::PullToLocal,
                                false,
                                false,
                                newer,
                            ),
                            _ => (
                                FileSyncState::ConflictBothModified,
                                SyncResolutionAction::Unresolved,
                                true,
                                false,
                                newer,
                            ),
                        }
                    } else {
                        (
                            FileSyncState::ConflictBothModified,
                            SyncResolutionAction::Unresolved,
                            true,
                            true,
                            newer,
                        )
                    }
                }
                (Some(_), None, None) => (
                    FileSyncState::LocalNew,
                    SyncResolutionAction::PushToCloud,
                    false,
                    false,
                    Some(NewerSide::Local),
                ),
                (None, Some(_), None) => (
                    FileSyncState::CloudNew,
                    SyncResolutionAction::PullToLocal,
                    false,
                    false,
                    Some(NewerSide::Cloud),
                ),
                (Some(lf), None, Some(b)) => {
                    if unchanged_vs_baseline(lf, b.size, b.local_mtime_ms) {
                        (
                            FileSyncState::CloudDeleted,
                            SyncResolutionAction::Unresolved,
                            true,
                            false,
                            Some(NewerSide::Local),
                        )
                    } else {
                        (
                            FileSyncState::ConflictModifyDelete,
                            SyncResolutionAction::Unresolved,
                            true,
                            false,
                            Some(NewerSide::Local),
                        )
                    }
                }
                (None, Some(nf), Some(b)) => {
                    if unchanged_vs_baseline(nf, b.size, b.cloud_mtime_ms) {
                        (
                            FileSyncState::LocalDeleted,
                            SyncResolutionAction::Unresolved,
                            true,
                            false,
                            Some(NewerSide::Cloud),
                        )
                    } else {
                        (
                            FileSyncState::ConflictModifyDelete,
                            SyncResolutionAction::Unresolved,
                            true,
                            false,
                            Some(NewerSide::Cloud),
                        )
                    }
                }
            };

        match state {
            FileSyncState::Identical => breakdown.identical_files += 1,
            FileSyncState::LocalNew => breakdown.local_only_files += 1,
            FileSyncState::CloudNew => breakdown.cloud_only_files += 1,
            FileSyncState::LocalModified => breakdown.local_modified_files += 1,
            FileSyncState::CloudModified => breakdown.cloud_modified_files += 1,
            FileSyncState::LocalDeleted => breakdown.local_deleted_files += 1,
            FileSyncState::CloudDeleted => breakdown.cloud_deleted_files += 1,
            FileSyncState::ConflictBothModified | FileSyncState::ConflictModifyDelete => {
                breakdown.conflict_files += 1
            }
        }

        let file_kind = local
            .or(cloud)
            .map(|f| f.kind)
            .unwrap_or_else(|| crate::scanner::classify_file_kind(name));
        let can_merge_xmp = file_kind == FileKind::Xmp
            && local.is_some()
            && cloud.is_some()
            && state != FileSyncState::Identical;

        items.push(SyncCompareFileItem {
            relative_path: name.to_string(),
            photo_id: extract_logical_stem(name),
            file_kind,
            state,
            default_action,
            requires_decision,
            no_baseline,
            newer_side,
            local: local.cloned(),
            cloud: cloud.cloned(),
            baseline: base.cloned(),
            checksum_verified: checksum_opt.is_some(),
            can_merge_xmp,
        });
    }

    let status = if local_files.is_empty() && !cloud_files.is_empty() && baseline.is_none() {
        AlbumSyncStatus::CloudOnly
    } else if !local_files.is_empty() && cloud_files.is_empty() && baseline.is_none() {
        AlbumSyncStatus::LocalOnly
    } else if breakdown.conflict_files > 0
        || breakdown.local_deleted_files > 0
        || breakdown.cloud_deleted_files > 0
        || ((breakdown.local_only_files + breakdown.local_modified_files > 0)
            && (breakdown.cloud_only_files + breakdown.cloud_modified_files > 0))
    {
        AlbumSyncStatus::Conflict
    } else if breakdown.local_only_files + breakdown.local_modified_files > 0 {
        AlbumSyncStatus::LocalAhead
    } else if breakdown.cloud_only_files + breakdown.cloud_modified_files > 0 {
        AlbumSyncStatus::CloudAhead
    } else {
        AlbumSyncStatus::Synced
    };

    (status, breakdown, items)
}

pub fn summarize_album_sync(
    local_files: &[FileEntryMeta],
    cloud_files: &[FileEntryMeta],
    baseline: Option<&AlbumSyncBaseline>,
) -> (AlbumSyncStatus, AlbumSyncBreakdown) {
    let (status, breakdown, _) =
        classify_album_files(local_files, cloud_files, baseline, &HashMap::new());
    (status, breakdown)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn sha256_file(path: &Path) -> Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn sha256_prefix(input: &str, len: usize) -> String {
    let h = sha256_hex(input.as_bytes());
    h[..len.min(h.len())].to_string()
}

pub async fn compare_album(
    config: &AppConfig,
    album_id: &str,
    verify_checksums: bool,
) -> Result<AlbumSyncComparison> {
    let parsed = validate_album_id(album_id)?;
    let local_dir = resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?;
    let norm_id_local = parsed.normalized_id.clone();
    let root = match_album_root(&config.roots, &norm_id_local)
        .cloned()
        .unwrap_or_else(|| LibraryRoot {
            id: "default".to_string(),
            path: String::new(),
            label: "Archive".to_string(),
            icon: "folder".to_string(),
            publish_by_default: true,
        });
    let year = parsed.year.clone();
    let folder = parsed.folder_name.clone();
    let custom_exts = config.editor.sidecar_extensions.clone();
    let rules = config.folder_rules.clone();

    let local_future = tokio::task::spawn_blocking(move || {
        if local_dir.is_dir() {
            Some(scan_directory_files_with_rules(
                &local_dir,
                &norm_id_local,
                &root,
                year,
                &folder,
                &custom_exts,
                &rules,
            ))
        } else {
            None
        }
    });
    let (local_res, cloud_scan) =
        tokio::join!(local_future, get_cached_cloud_scan(config, verify_checksums));
    let local_scanned = local_res.unwrap_or(None);
    let cloud_scanned = cloud_scan.albums.get(&parsed.normalized_id);

    let local_files_owned: Vec<FileEntryMeta> = local_scanned
        .as_ref()
        .map(|s| s.files.as_slice())
        .unwrap_or(&[])
        .iter()
        .filter(|f| {
            !config.folder_rules.exclude_exports_from_cloud_sync
                || !is_file_in_export_subfolder(&f.name, &config.folder_rules)
        })
        .cloned()
        .collect();
    let cloud_files_owned: Vec<FileEntryMeta> = cloud_scanned
        .map(|s| s.files.as_slice())
        .unwrap_or(&[])
        .iter()
        .filter(|f| {
            !config.folder_rules.exclude_exports_from_cloud_sync
                || !is_file_in_export_subfolder(&f.name, &config.folder_rules)
        })
        .cloned()
        .collect();
    let local_files = local_files_owned.as_slice();
    let cloud_files = cloud_files_owned.as_slice();

    if !cloud_scan.reachable {
        let status = if local_scanned.is_some() {
            AlbumSyncStatus::CloudUnreachable
        } else {
            AlbumSyncStatus::CloudOnly
        };
        return Ok(AlbumSyncComparison {
            album_id: parsed.normalized_id,
            sync_status: status,
            breakdown: AlbumSyncBreakdown::default(),
            baseline_updated_at: None,
            checksums_verified: false,
            cloud_reachable: false,
            groups: Vec::new(),
            files: Vec::new(),
        });
    }

    let baseline = get_album_baseline(config, &parsed.normalized_id);
    let mut checksum_overrides: HashMap<String, bool> = HashMap::new();
    let mut checksums_verified = false;

    if verify_checksums && !local_files.is_empty() && !cloud_files.is_empty() {
        let cloud_map: HashMap<&str, &FileEntryMeta> =
            cloud_files.iter().map(|f| (f.name.as_str(), f)).collect();
        let candidates: Vec<&FileEntryMeta> = local_files
            .iter()
            .filter(|lf| cloud_map.contains_key(lf.name.as_str()))
            .collect();

        if config.cloud_mode == CloudMode::Local {
            let local_root_dir =
                resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?;
            let cloud_root_dir =
                resolve_album_path(Path::new(&config.cloud_local_path), &parsed.normalized_id)?;
            let pairs: Vec<(String, PathBuf, PathBuf, bool)> = candidates
                .into_iter()
                .filter_map(|lf| {
                    let nf = cloud_map.get(lf.name.as_str())?;
                    // Check differing files or same-size files where bytes could match/differ.
                    let lp = resolve_safe_album_file(&local_root_dir, &lf.name).ok()?;
                    let np = resolve_safe_album_file(&cloud_root_dir, &nf.name).ok()?;
                    Some((lf.name.clone(), lp, np, lf.size == nf.size))
                })
                .collect();

            let computed: Vec<(String, bool)> = tokio::task::spawn_blocking(move || {
                pairs
                    .into_par_iter()
                    .map(|(name, lp, np, same_size)| {
                        if !same_size {
                            return (name, false);
                        }
                        let matched = match (sha256_file(&lp), sha256_file(&np)) {
                            (Ok(a), Ok(b)) => a == b,
                            _ => false,
                        };
                        (name, matched)
                    })
                    .collect()
            })
            .await
            .unwrap_or_default();

            for (name, matched) in computed {
                checksum_overrides.insert(name, matched);
            }
            checksums_verified = true;
        } else if config.cloud_mode == CloudMode::Rclone {
            if let Ok(map) =
                crate::rclone::verify_rclone_album_checksums(config, &parsed.normalized_id).await
            {
                checksum_overrides = map;
                checksums_verified = true;
            }
        } else if let Ok(diff) =
            preview_album_sync(config, &parsed.normalized_id, SyncDirection::Push, true).await
        {
            let diff_names: HashSet<String> =
                diff.items.into_iter().map(|i| i.relative_path).collect();
            for lf in candidates {
                let matched = !diff_names.contains(&lf.name);
                checksum_overrides.insert(lf.name.clone(), matched);
            }
            checksums_verified = true;
        }
    }

    let (sync_status, breakdown, files) =
        classify_album_files(local_files, cloud_files, baseline.as_ref(), &checksum_overrides);

    // Map thumbnail URLs from grouped photo units.
    let cloud_readable_locally = config.cloud_mode == CloudMode::Local && cloud_scan.reachable;
    let units =
        group_files_into_photo_units(&parsed.normalized_id, local_files, cloud_files, cloud_readable_locally);
    let thumb_by_id: HashMap<String, Option<String>> = units
        .into_iter()
        .map(|u| (u.id, u.thumbnail_url))
        .collect();

    let mut groups_map: BTreeMap<String, SyncComparePhotoGroup> = BTreeMap::new();
    for item in &files {
        let entry = groups_map
            .entry(item.photo_id.clone())
            .or_insert_with(|| SyncComparePhotoGroup {
                photo_id: item.photo_id.clone(),
                display_name: item.photo_id.clone(),
                has_conflict: false,
                requires_decision: false,
                thumbnail_url: thumb_by_id.get(&item.photo_id).cloned().flatten(),
                files: Vec::new(),
            });
        if matches!(
            item.state,
            FileSyncState::ConflictBothModified | FileSyncState::ConflictModifyDelete
        ) {
            entry.has_conflict = true;
        }
        if item.requires_decision {
            entry.requires_decision = true;
        }
        entry.files.push(item.clone());
    }

    let mut groups: Vec<SyncComparePhotoGroup> = groups_map.into_values().collect();
    groups.sort_by(|a, b| {
        let rank = |g: &SyncComparePhotoGroup| -> u8 {
            if g.has_conflict {
                0
            } else if g.requires_decision {
                1
            } else if g.files.iter().any(|f| f.state != FileSyncState::Identical) {
                2
            } else {
                3
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.display_name.cmp(&b.display_name))
    });

    Ok(AlbumSyncComparison {
        album_id: parsed.normalized_id,
        sync_status,
        breakdown,
        baseline_updated_at: baseline.map(|b| b.updated_at),
        checksums_verified,
        cloud_reachable: true,
        groups,
        files,
    })
}

pub async fn fetch_cloud_file_to_staging(
    config: &AppConfig,
    album_id: &str,
    rel_path: &str,
    cloud_meta: Option<&FileEntryMeta>,
) -> Result<PathBuf> {
    let parsed = validate_album_id(album_id)?;
    if config.cloud_mode == CloudMode::Local {
        let cloud_dir =
            resolve_album_path(Path::new(&config.cloud_local_path), &parsed.normalized_id)?;
        let path = resolve_safe_album_file(&cloud_dir, rel_path)?;
        if !path.is_file() {
            bail!("Cloud file not found: {}", rel_path);
        }
        return Ok(path);
    }

    if config.cloud_mode == CloudMode::Rclone {
        let sig = match cloud_meta {
            Some(m) => format!(
                "rclone|{}|{}|{}|{}",
                parsed.normalized_id,
                rel_path,
                m.size,
                m.mtime_ms.floor() as u64
            ),
            None => format!("rclone|{}|{}", parsed.normalized_id, rel_path),
        };
        let hash = sha256_prefix(&sig, 20);
        let basename = Path::new(rel_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file");
        let stage_dir = get_compare_staging_dir().join("files").join(hash);
        std::fs::create_dir_all(&stage_dir)?;
        let staged_path = stage_dir.join(basename);
        if let (Some(m), Ok(meta)) = (cloud_meta, std::fs::metadata(&staged_path)) {
            if meta.is_file() && meta.len() == m.size {
                return Ok(staged_path);
            }
        }
        crate::rclone::fetch_rclone_file_to_staging(
            config,
            &parsed.normalized_id,
            rel_path,
            &staged_path,
        )
        .await?;
        return Ok(staged_path);
    }

    let sig = match cloud_meta {
        Some(m) => format!(
            "{}|{}|{}|{}",
            parsed.normalized_id,
            rel_path,
            m.size,
            m.mtime_ms.floor() as u64
        ),
        None => format!("{}|{}", parsed.normalized_id, rel_path),
    };
    let hash = sha256_prefix(&sig, 20);
    let basename = Path::new(rel_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let stage_dir = get_compare_staging_dir().join("files").join(hash);
    std::fs::create_dir_all(&stage_dir)?;
    let staged_path = stage_dir.join(basename);

    if let (Some(m), Ok(meta)) = (cloud_meta, std::fs::metadata(&staged_path)) {
        if meta.is_file() && meta.len() == m.size {
            return Ok(staged_path);
        }
    }

    let sub_path = format!(
        "{}/{}",
        parsed.normalized_id,
        rel_path.replace('\\', "/").trim_start_matches('/')
    );
    let remote_spec = build_cloud_remote_spec(config, &sub_path, false);
    let out = tokio::time::timeout(
        Duration::from_secs(60),
        Command::new("rsync")
            .args([
                "-a",
                "-z",
                "-e",
                &build_ssh_rsh_arg(config),
                &remote_spec,
                &staged_path.to_string_lossy(),
            ])
            .output(),
    )
    .await??;
    if !out.status.success() {
        bail!(
            "Failed to fetch cloud file {}: {}",
            rel_path,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(staged_path)
}

pub async fn read_cloud_file_bytes(
    config: &AppConfig,
    album_id: &str,
    rel_path: &str,
    cloud_meta: Option<&FileEntryMeta>,
    max_bytes: u64,
) -> Result<Vec<u8>> {
    if let Some(m) = cloud_meta {
        if m.size > max_bytes {
            bail!("File exceeds inline inspect limit ({} bytes)", max_bytes);
        }
    }
    let staged = fetch_cloud_file_to_staging(config, album_id, rel_path, cloud_meta).await?;
    let meta = std::fs::metadata(&staged)?;
    if meta.len() > max_bytes {
        bail!("File exceeds inline inspect limit ({} bytes)", max_bytes);
    }
    Ok(std::fs::read(&staged)?)
}

fn format_pick_flag(flag: Option<PickFlag>) -> &'static str {
    match flag {
        Some(PickFlag::Pick) => "Pick",
        Some(PickFlag::Reject) => "Reject",
        _ => "None",
    }
}

fn format_rating(rating: Option<i32>) -> String {
    match rating {
        Some(r) if r > 0 => format!("{}★", r),
        _ => "Unrated".to_string(),
    }
}

pub fn diff_xmp_contents(
    rel_path: &str,
    local_bytes: Option<&[u8]>,
    cloud_bytes: Option<&[u8]>,
    prefer_cloud_for_conflict: bool,
) -> XmpConflictDiff {
    let bytes_identical = match (local_bytes, cloud_bytes) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    };
    let local = local_bytes
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(parse_xmp_content);
    let cloud = cloud_bytes
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(parse_xmp_content);

    let l = local.clone().unwrap_or_default();
    let n = cloud.clone().unwrap_or_default();

    let mut fields = Vec::new();
    let l_rating = format_rating(l.rating);
    let n_rating = format_rating(n.rating);
    if l_rating != n_rating {
        fields.push(XmpFieldDiff {
            field: "rating".to_string(),
            label: "Rating".to_string(),
            local_value: l_rating,
            cloud_value: n_rating,
        });
    }

    let l_flag = format_pick_flag(l.pick_flag);
    let n_flag = format_pick_flag(n.pick_flag);
    if l_flag != n_flag {
        fields.push(XmpFieldDiff {
            field: "pickFlag".to_string(),
            label: "Pick / Reject".to_string(),
            local_value: l_flag.to_string(),
            cloud_value: n_flag.to_string(),
        });
    }

    let l_label = l.label.clone().unwrap_or_else(|| "—".to_string());
    let n_label = n.label.clone().unwrap_or_else(|| "—".to_string());
    if l.label != n.label {
        fields.push(XmpFieldDiff {
            field: "label".to_string(),
            label: "Color Label".to_string(),
            local_value: l_label,
            cloud_value: n_label,
        });
    }

    let l_kw_set: HashSet<&str> = l.keywords.iter().map(|s| s.as_str()).collect();
    let n_kw_set: HashSet<&str> = n.keywords.iter().map(|s| s.as_str()).collect();
    let added_keywords_local: Vec<String> = l
        .keywords
        .iter()
        .filter(|k| !n_kw_set.contains(k.as_str()))
        .cloned()
        .collect();
    let added_keywords_cloud: Vec<String> = n
        .keywords
        .iter()
        .filter(|k| !l_kw_set.contains(k.as_str()))
        .cloned()
        .collect();
    if !added_keywords_local.is_empty() || !added_keywords_cloud.is_empty() {
        fields.push(XmpFieldDiff {
            field: "keywords".to_string(),
            label: "Keywords".to_string(),
            local_value: if l.keywords.is_empty() {
                "—".to_string()
            } else {
                l.keywords.join(", ")
            },
            cloud_value: if n.keywords.is_empty() {
                "—".to_string()
            } else {
                n.keywords.join(", ")
            },
        });
    }

    if l.title != n.title {
        fields.push(XmpFieldDiff {
            field: "title".to_string(),
            label: "Title".to_string(),
            local_value: l.title.clone().unwrap_or_else(|| "—".to_string()),
            cloud_value: n.title.clone().unwrap_or_else(|| "—".to_string()),
        });
    }

    if l.caption != n.caption {
        fields.push(XmpFieldDiff {
            field: "caption".to_string(),
            label: "Caption".to_string(),
            local_value: l.caption.clone().unwrap_or_else(|| "—".to_string()),
            cloud_value: n.caption.clone().unwrap_or_else(|| "—".to_string()),
        });
    }

    // Build smart merged preview: union keywords, prefer non-empty strings, prefer newer side on scalar conflict.
    let (primary, secondary) = if prefer_cloud_for_conflict { (&n, &l) } else { (&l, &n) };
    let merged_rating = match (primary.rating, secondary.rating) {
        (Some(r), _) if r > 0 => Some(r),
        (p, s) => s.filter(|v| *v > 0).or(p).or(s),
    };
    let merged_flag = match (
        primary.pick_flag.unwrap_or(PickFlag::None),
        secondary.pick_flag.unwrap_or(PickFlag::None),
    ) {
        (PickFlag::None, other) => other,
        (pf, _) => pf,
    };
    let mut seen_kw = HashSet::new();
    let mut merged_keywords = Vec::new();
    for kw in l.keywords.iter().chain(n.keywords.iter()) {
        if seen_kw.insert(kw.clone()) {
            merged_keywords.push(kw.clone());
        }
    }
    let merged_preview = XmpMetadata {
        rating: merged_rating,
        label: primary.label.clone().or_else(|| secondary.label.clone()),
        pick_flag: Some(merged_flag),
        keywords: merged_keywords,
        title: primary.title.clone().or_else(|| secondary.title.clone()),
        caption: primary.caption.clone().or_else(|| secondary.caption.clone()),
        creator: primary.creator.clone().or_else(|| secondary.creator.clone()),
        copyright: primary
            .copyright
            .clone()
            .or_else(|| secondary.copyright.clone()),
        usage_terms: primary
            .usage_terms
            .clone()
            .or_else(|| secondary.usage_terms.clone()),
        date_created: primary
            .date_created
            .clone()
            .or_else(|| secondary.date_created.clone()),
    };

    XmpConflictDiff {
        relative_path: rel_path.to_string(),
        local,
        cloud,
        fields,
        added_keywords_local,
        added_keywords_cloud,
        merged_preview,
        bytes_identical,
    }
}

fn flatten_json_value(prefix: &str, val: &Value, out: &mut BTreeMap<String, Value>) {
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                let next = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{}.{}", prefix, k)
                };
                flatten_json_value(&next, v, out);
            }
        }
        other => {
            out.insert(prefix.to_string(), other.clone());
        }
    }
}

fn humanize_sidecar_path(path: &str) -> String {
    let trimmed = path.strip_prefix("adjustments.").unwrap_or(path);
    trimmed
        .split('.')
        .map(|segment| {
            let mut spaced = String::new();
            for (idx, ch) in segment.chars().enumerate() {
                if idx == 0 {
                    spaced.extend(ch.to_uppercase());
                } else if ch == '_' {
                    spaced.push(' ');
                } else if ch.is_uppercase() {
                    spaced.push(' ');
                    spaced.push(ch);
                } else {
                    spaced.push(ch);
                }
            }
            spaced
        })
        .collect::<Vec<_>>()
        .join(" › ")
}

fn parse_ini_key_values(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut section = String::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed[1..trimmed.len() - 1].trim().to_string();
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            if key.is_empty() {
                continue;
            }
            let full = if section.is_empty() {
                key.to_string()
            } else {
                format!("{}.{}", section, key)
            };
            map.insert(full, v.trim().to_string());
        }
    }
    map
}

fn parse_darktable_history_ops(xml: &str) -> BTreeMap<String, String> {
    static LI_RE: OnceLock<regex::Regex> = OnceLock::new();
    static OP_RE: OnceLock<regex::Regex> = OnceLock::new();
    static EN_RE: OnceLock<regex::Regex> = OnceLock::new();
    let li_re = LI_RE.get_or_init(|| regex::Regex::new(r"(?is)<rdf:li[^>]*>").unwrap());
    let op_re = OP_RE.get_or_init(|| regex::Regex::new(r#"darktable:operation="([^"]+)""#).unwrap());
    let en_re = EN_RE.get_or_init(|| regex::Regex::new(r#"darktable:enabled="([^"]+)""#).unwrap());

    let mut ops = BTreeMap::new();
    for (idx, m) in li_re.find_iter(xml).enumerate() {
        let tag = m.as_str();
        if let Some(op_cap) = op_re.captures(tag) {
            let op = op_cap[1].to_string();
            let enabled = en_re
                .captures(tag)
                .map(|c| c[1].to_string())
                .unwrap_or_else(|| "1".to_string());
            let state = if enabled == "0" { "disabled" } else { "enabled" };
            ops.insert(format!("{:02}.{}", idx + 1, op), state.to_string());
        }
    }
    ops
}

pub fn diff_sidecar_contents(
    rel_path: &str,
    editor_kind: EditorKind,
    local_bytes: Option<&[u8]>,
    cloud_bytes: Option<&[u8]>,
) -> SidecarConflictDiff {
    let bytes_identical = match (local_bytes, cloud_bytes) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    };

    let lower = rel_path.to_ascii_lowercase();
    let label = editor_label(editor_kind).to_string();

    if lower.ends_with(".pp3") || lower.ends_with(".arp") {
        let local_map = local_bytes
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(parse_ini_key_values)
            .unwrap_or_default();
        let cloud_map = cloud_bytes
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(parse_ini_key_values)
            .unwrap_or_default();
        let mut keys: Vec<String> = local_map
            .keys()
            .chain(cloud_map.keys())
            .cloned()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        keys.sort();
        let mut diffs = Vec::new();
        for key in keys {
            let lv = local_map.get(&key).cloned();
            let cv = cloud_map.get(&key).cloned();
            if lv != cv {
                diffs.push(SidecarFieldDiff {
                    label: humanize_sidecar_path(&key),
                    path: key,
                    local_value: lv.map(Value::String).unwrap_or(Value::Null),
                    cloud_value: cv.map(Value::String).unwrap_or(Value::Null),
                });
            }
        }
        return SidecarConflictDiff {
            relative_path: rel_path.to_string(),
            format: "ini".to_string(),
            editor_label: label,
            diffs,
            local_updated_at: None,
            cloud_updated_at: None,
            bytes_identical,
        };
    }

    if lower.ends_with(".xmp") {
        let local_ops = local_bytes
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(parse_darktable_history_ops)
            .unwrap_or_default();
        let cloud_ops = cloud_bytes
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(parse_darktable_history_ops)
            .unwrap_or_default();
        let mut keys: Vec<String> = local_ops
            .keys()
            .chain(cloud_ops.keys())
            .cloned()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        keys.sort();
        let mut diffs = Vec::new();
        for key in keys {
            let lv = local_ops.get(&key).cloned();
            let cv = cloud_ops.get(&key).cloned();
            if lv != cv {
                diffs.push(SidecarFieldDiff {
                    label: key.clone(),
                    path: key,
                    local_value: lv.map(Value::String).unwrap_or(Value::Null),
                    cloud_value: cv.map(Value::String).unwrap_or(Value::Null),
                });
            }
        }
        return SidecarConflictDiff {
            relative_path: rel_path.to_string(),
            format: "darktable_xmp".to_string(),
            editor_label: "Darktable".to_string(),
            diffs,
            local_updated_at: None,
            cloud_updated_at: None,
            bytes_identical,
        };
    }

    // Default JSON sidecar diff (e.g. RapidRAW .rrdata)
    let local_json: Option<Value> = local_bytes.and_then(|b| serde_json::from_slice(b).ok());
    let cloud_json: Option<Value> = cloud_bytes.and_then(|b| serde_json::from_slice(b).ok());

    let local_updated_at = local_json
        .as_ref()
        .and_then(|v| v.get("updatedAt"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let cloud_updated_at = cloud_json
        .as_ref()
        .and_then(|v| v.get("updatedAt"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let mut local_flat = BTreeMap::new();
    let mut cloud_flat = BTreeMap::new();
    if let Some(ref v) = local_json {
        flatten_json_value("", v, &mut local_flat);
    }
    if let Some(ref v) = cloud_json {
        flatten_json_value("", v, &mut cloud_flat);
    }

    let mut keys: Vec<String> = {
        let mut set: HashSet<String> = HashSet::new();
        set.extend(local_flat.keys().cloned());
        set.extend(cloud_flat.keys().cloned());
        set.into_iter().collect()
    };
    keys.sort();

    let mut diffs = Vec::new();
    for key in keys {
        if key == "updatedAt" || key == "updated_at" {
            continue;
        }
        let lv = local_flat.get(&key).cloned().unwrap_or(Value::Null);
        let nv = cloud_flat.get(&key).cloned().unwrap_or(Value::Null);
        if lv != nv {
            diffs.push(SidecarFieldDiff {
                label: humanize_sidecar_path(&key),
                path: key,
                local_value: lv,
                cloud_value: nv,
            });
        }
    }

    SidecarConflictDiff {
        relative_path: rel_path.to_string(),
        format: "json".to_string(),
        editor_label: label,
        diffs,
        local_updated_at,
        cloud_updated_at,
        bytes_identical,
    }
}

fn preview_rev(meta: Option<&FileEntryMeta>) -> String {
    match meta {
        Some(m) => format!("{}-{}", m.size, m.mtime_ms.floor().max(0.0) as u64),
        None => "0".to_string(),
    }
}

fn make_compare_preview_url(
    album_id: &str,
    side: &str,
    rel_path: &str,
    kind: &str,
    rev: &str,
) -> String {
    format!(
        "/api/sync/compare-preview/{}/{}/{}?kind={}&v={}",
        urlencoding::encode(album_id),
        side,
        urlencoding::encode(rel_path),
        kind,
        rev
    )
}

pub async fn inspect_sync_conflict(
    config: &AppConfig,
    album_id: &str,
    photo_id: &str,
    relative_path: Option<&str>,
) -> Result<SyncConflictInspection> {
    let comparison = compare_album(config, album_id, false).await?;
    let local_album_dir =
        resolve_album_path(Path::new(&config.local_root), &comparison.album_id)?;

    let target_files: Vec<SyncCompareFileItem> = if let Some(rel) = relative_path {
        comparison
            .files
            .iter()
            .filter(|f| f.relative_path == rel)
            .cloned()
            .collect()
    } else {
        comparison
            .files
            .iter()
            .filter(|f| f.photo_id == photo_id)
            .cloned()
            .collect()
    };

    let mut inspected = Vec::new();
    for item in &target_files {
        let local_path = resolve_safe_album_file(&local_album_dir, &item.relative_path).ok();
        let can_read_local = item
            .local
            .as_ref()
            .map(|m| m.size <= MAX_INSPECT_SIDE_BYTES)
            .unwrap_or(false)
            && local_path.as_ref().map(|p| p.is_file()).unwrap_or(false);
        let can_read_cloud = item
            .cloud
            .as_ref()
            .map(|m| m.size <= MAX_INSPECT_SIDE_BYTES)
            .unwrap_or(false);

        let local_bytes = if can_read_local {
            local_path.as_ref().and_then(|p| std::fs::read(p).ok())
        } else {
            None
        };
        let cloud_bytes = if can_read_cloud && item.file_kind != FileKind::Raw {
            read_cloud_file_bytes(
                config,
                &comparison.album_id,
                &item.relative_path,
                item.cloud.as_ref(),
                MAX_INSPECT_SIDE_BYTES,
            )
            .await
            .ok()
        } else {
            None
        };

        let local_sha256 = local_bytes.as_deref().map(sha256_hex);
        let cloud_sha256 = cloud_bytes.as_deref().map(sha256_hex);
        let bytes_identical = match (&local_sha256, &cloud_sha256) {
            (Some(a), Some(b)) => Some(a == b),
            _ => None,
        };

        let prefer_cloud = item.newer_side == Some(NewerSide::Cloud);
        let xmp_diff = if item.file_kind == FileKind::Xmp
            && (local_bytes.is_some() || cloud_bytes.is_some())
        {
            Some(diff_xmp_contents(
                &item.relative_path,
                local_bytes.as_deref(),
                cloud_bytes.as_deref(),
                prefer_cloud,
            ))
        } else {
            None
        };

        let is_darktable_xmp = item.file_kind == FileKind::Xmp
            && (local_bytes
                .as_deref()
                .and_then(|b| std::str::from_utf8(b).ok())
                .map(xmp_has_darktable_edits)
                .unwrap_or(false)
                || cloud_bytes
                    .as_deref()
                    .and_then(|b| std::str::from_utf8(b).ok())
                    .map(xmp_has_darktable_edits)
                    .unwrap_or(false));

        let sidecar_diff = if (item.file_kind == FileKind::EditSidecar || is_darktable_xmp)
            && (local_bytes.is_some() || cloud_bytes.is_some())
        {
            let sc_editor = if is_darktable_xmp {
                EditorKind::Darktable
            } else {
                detect_sidecar_editor_by_ext(&item.relative_path, &config.editor.sidecar_extensions)
                    .unwrap_or(config.editor.kind)
            };
            Some(diff_sidecar_contents(
                &item.relative_path,
                sc_editor,
                local_bytes.as_deref(),
                cloud_bytes.as_deref(),
            ))
        } else {
            None
        };

        inspected.push(InspectedFileDetail {
            relative_path: item.relative_path.clone(),
            file_kind: item.file_kind,
            state: item.state,
            local_size: item.local.as_ref().map(|m| m.size),
            cloud_size: item.cloud.as_ref().map(|m| m.size),
            local_mtime_ms: item.local.as_ref().map(|m| m.mtime_ms),
            cloud_mtime_ms: item.cloud.as_ref().map(|m| m.mtime_ms),
            local_sha256,
            cloud_sha256,
            bytes_identical,
            xmp_diff,
            sidecar_diff,
        });
    }

    // Build visual compare info using all files in this photo group.
    let group_files: Vec<&SyncCompareFileItem> = comparison
        .files
        .iter()
        .filter(|f| f.photo_id == photo_id)
        .collect();
    let sc_item = group_files
        .iter()
        .find(|f| f.file_kind == FileKind::EditSidecar);
    let img_item = group_files
        .iter()
        .find(|f| f.file_kind == FileKind::Jpeg && f.state != FileSyncState::Identical)
        .or_else(|| {
            group_files
                .iter()
                .find(|f| f.file_kind == FileKind::Image && f.state != FileSyncState::Identical)
        })
        .or_else(|| group_files.iter().find(|f| f.file_kind == FileKind::Jpeg))
        .or_else(|| group_files.iter().find(|f| f.file_kind == FileKind::Image))
        .or_else(|| group_files.iter().find(|f| f.file_kind == FileKind::Raw));

    let cli_info = check_editor_cli(&config.editor);
    let cli_available = cli_info.available;
    let sc_differs = sc_item
        .map(|f| f.state != FileSyncState::Identical)
        .unwrap_or(false);

    let visual = if let (true, true, Some(sc)) = (cli_available, sc_differs, sc_item) {
        let local_preview_url = sc.local.as_ref().map(|m| {
            make_compare_preview_url(
                &comparison.album_id,
                "local",
                &sc.relative_path,
                "edited",
                &preview_rev(Some(m)),
            )
        });
        let cloud_preview_url = sc.cloud.as_ref().map(|m| {
            make_compare_preview_url(
                &comparison.album_id,
                "cloud",
                &sc.relative_path,
                "edited",
                &preview_rev(Some(m)),
            )
        });
        VisualCompareInfo {
            preview_kind: "edited_editor".to_string(),
            local_preview_url,
            cloud_preview_url,
            note: None,
        }
    } else if let Some(img) = img_item {
        let local_preview_url = img.local.as_ref().map(|m| {
            make_compare_preview_url(
                &comparison.album_id,
                "local",
                &img.relative_path,
                "image",
                &preview_rev(Some(m)),
            )
        });
        let cloud_preview_url = img.cloud.as_ref().map(|m| {
            make_compare_preview_url(
                &comparison.album_id,
                "cloud",
                &img.relative_path,
                "image",
                &preview_rev(Some(m)),
            )
        });
        let note = if sc_differs && !cli_available {
            Some(format!(
                "{} CLI is not available — showing embedded image previews. Check the sidecar adjustment table above for exact edit differences.",
                config.editor.name
            ))
        } else {
            None
        };
        VisualCompareInfo {
            preview_kind: "image".to_string(),
            local_preview_url,
            cloud_preview_url,
            note,
        }
    } else {
        VisualCompareInfo {
            preview_kind: "unavailable".to_string(),
            local_preview_url: None,
            cloud_preview_url: None,
            note: Some("No visual image preview is available for this item.".to_string()),
        }
    };

    Ok(SyncConflictInspection {
        album_id: comparison.album_id,
        photo_id: photo_id.to_string(),
        files: inspected,
        visual,
    })
}

fn place_source_in_stage(src: &Path, dst: &Path) -> Result<()> {
    if dst.exists() {
        return Ok(());
    }
    if std::fs::hard_link(src, dst).is_ok() {
        return Ok(());
    }
    #[cfg(unix)]
    if std::os::unix::fs::symlink(src, dst).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dst)?;
    Ok(())
}

pub async fn render_compare_preview(
    config: &AppConfig,
    album_id: &str,
    side: &str,
    relative_path: &str,
    kind: &str,
) -> Result<ThumbnailOutput> {
    if side != "local" && side != "cloud" {
        bail!("Invalid compare preview side: {}", side);
    }
    let parsed = validate_album_id(album_id)?;
    let local_album_dir = resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?;
    let rel_clean = relative_path.replace('\\', "/");
    let custom_exts = &config.editor.sidecar_extensions;
    let root = match_album_root(&config.roots, &parsed.normalized_id)
        .cloned()
        .unwrap_or_else(|| LibraryRoot {
            id: "default".to_string(),
            path: String::new(),
            label: "Archive".to_string(),
            icon: "folder".to_string(),
            publish_by_default: true,
        });

    if side == "local" {
        if kind == "edited" {
            let cli = check_editor_cli(&config.editor);
            if !cli.available {
                bail!("{} CLI is not available", config.editor.name);
            }
            let sc_path = resolve_safe_album_file(&local_album_dir, &rel_clean)?;
            if !sc_path.is_file() {
                bail!("Local sidecar file not found");
            }
            let scanned = scan_directory_files_with_rules(
                &local_album_dir,
                &parsed.normalized_id,
                &root,
                parsed.year.clone(),
                &parsed.folder_name,
                custom_exts,
                &config.folder_rules,
            );
            let units = group_files_into_photo_units_with_rules(
                &parsed.normalized_id,
                &scanned.files,
                &[],
                false,
                custom_exts,
                &config.folder_rules,
            );
            let stem = extract_logical_stem_with_custom(&rel_clean, custom_exts);
            let unit = units
                .iter()
                .find(|u| u.id == stem)
                .ok_or_else(|| anyhow::anyhow!("Photo unit not found"))?;
            let src_meta = resolve_edit_source(unit)
                .ok_or_else(|| anyhow::anyhow!("Source image not found for edit sidecar"))?;
            let src_path = resolve_safe_album_file(&local_album_dir, &src_meta.name)?;
            return get_or_create_edited_thumbnail_dedup(
                config.editor.clone(),
                src_path,
                sc_path,
                ThumbnailVariant::Preview,
            )
            .await;
        } else {
            let img_path = resolve_safe_album_file(&local_album_dir, &rel_clean)?;
            if !img_path.is_file() {
                bail!("Local image file not found");
            }
            return get_or_create_thumbnail_dedup(img_path, ThumbnailVariant::Preview).await;
        }
    }

    // side == "cloud"
    let cloud_scan = get_cached_cloud_scan(config, false).await;
    let cloud_meta = cloud_scan
        .albums
        .get(&parsed.normalized_id)
        .and_then(|a| a.files.iter().find(|f| f.name == rel_clean));

    if kind == "edited" {
        let cli = check_editor_cli(&config.editor);
        if !cli.available {
            bail!("{} CLI is not available", config.editor.name);
        }
        let cloud_sc_bytes = read_cloud_file_bytes(
            config,
            &parsed.normalized_id,
            &rel_clean,
            cloud_meta,
            MAX_INSPECT_SIDE_BYTES,
        )
        .await?;
        let sc_hash = sha256_prefix(&sha256_hex(&cloud_sc_bytes), 16);

        let local_files = if local_album_dir.is_dir() {
            scan_directory_files_with_rules(
                &local_album_dir,
                &parsed.normalized_id,
                &root,
                parsed.year.clone(),
                &parsed.folder_name,
                custom_exts,
                &config.folder_rules,
            )
            .files
        } else {
            Vec::new()
        };
        let cloud_files = cloud_scan
            .albums
            .get(&parsed.normalized_id)
            .map(|a| a.files.as_slice())
            .unwrap_or(&[]);
        let units = group_files_into_photo_units_with_rules(
            &parsed.normalized_id,
            &local_files,
            cloud_files,
            config.cloud_mode == CloudMode::Local,
            custom_exts,
            &config.folder_rules,
        );
        let stem = extract_logical_stem_with_custom(&rel_clean, custom_exts);
        let unit = units
            .iter()
            .find(|u| u.id == stem)
            .ok_or_else(|| anyhow::anyhow!("Photo unit not found"))?;
        let src_meta = resolve_edit_source(unit)
            .ok_or_else(|| anyhow::anyhow!("Source image not found for cloud sidecar"))?;

        let local_src_cand = resolve_safe_album_file(&local_album_dir, &src_meta.name).ok();
        let source_path = match local_src_cand {
            Some(p) if p.is_file() => p,
            _ => {
                fetch_cloud_file_to_staging(
                    config,
                    &parsed.normalized_id,
                    &src_meta.name,
                    Some(src_meta),
                )
                .await?
            }
        };

        let stage_key = sha256_prefix(
            &format!("{}|{}|{}", parsed.normalized_id, rel_clean, sc_hash),
            24,
        );
        let stage_dir = get_compare_staging_dir().join(format!("ed-{}", stage_key));
        let staged_src_rel = src_meta.name.replace('\\', "/");
        let staged_src = stage_dir.join(&staged_src_rel);
        let staged_sc = stage_dir.join(&rel_clean);
        if let Some(p) = staged_src.parent() {
            std::fs::create_dir_all(p)?;
        }
        if let Some(p) = staged_sc.parent() {
            std::fs::create_dir_all(p)?;
        }
        place_source_in_stage(&source_path, &staged_src)?;
        if !staged_sc.is_file() {
            std::fs::write(&staged_sc, &cloud_sc_bytes)?;
        }

        get_or_create_edited_thumbnail_dedup(
            config.editor.clone(),
            staged_src,
            staged_sc,
            ThumbnailVariant::Preview,
        )
        .await
    } else {
        let img_path =
            fetch_cloud_file_to_staging(config, &parsed.normalized_id, &rel_clean, cloud_meta).await?;
        get_or_create_thumbnail_dedup(img_path, ThumbnailVariant::Preview).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::SyncBaselineFile;

    fn mk(name: &str, size: u64, mtime_ms: f64, kind: FileKind) -> FileEntryMeta {
        FileEntryMeta {
            name: name.to_string(),
            size,
            mtime_ms,
            kind,
        }
    }

    fn mk_base(size: u64, local_ms: f64, cloud_ms: f64) -> SyncBaselineFile {
        SyncBaselineFile {
            size,
            local_mtime_ms: local_ms,
            cloud_mtime_ms: cloud_ms,
            content_sha256: None,
        }
    }

    #[test]
    fn three_way_classifier_covers_all_cases() {
        let mut base_files = HashMap::new();
        base_files.insert("IDENT.JPG".to_string(), mk_base(100, 1000.0, 1200.0));
        base_files.insert("LMOD.rrdata".to_string(), mk_base(50, 1000.0, 1000.0));
        base_files.insert("NMOD.xmp".to_string(), mk_base(60, 1000.0, 1000.0));
        base_files.insert("BOTH.rrdata".to_string(), mk_base(70, 1000.0, 1000.0));
        base_files.insert("LDEL.JPG".to_string(), mk_base(200, 1000.0, 1000.0));
        base_files.insert("NDEL.JPG".to_string(), mk_base(210, 1000.0, 1000.0));
        base_files.insert("MODDEL.xmp".to_string(), mk_base(80, 1000.0, 1000.0));
        base_files.insert("CSUM.JPG".to_string(), mk_base(300, 1000.0, 1000.0));

        let baseline = AlbumSyncBaseline {
            album_id: "Personal/2026/20260101 Test".to_string(),
            cloud_key: "local|/cloud".to_string(),
            updated_at: "2026-01-01T00:00:00.000Z".to_string(),
            files: base_files,
        };

        let local = vec![
            mk("IDENT.JPG", 100, 1500.0, FileKind::Jpeg),
            mk("LNEW.JPG", 500, 5000.0, FileKind::Jpeg),
            mk("LMOD.rrdata", 55, 5000.0, FileKind::EditSidecar),
            mk("NMOD.xmp", 60, 1000.0, FileKind::Xmp),
            mk("BOTH.rrdata", 75, 6000.0, FileKind::EditSidecar),
            mk("NDEL.JPG", 210, 1000.0, FileKind::Jpeg),
            mk("MODDEL.xmp", 90, 9000.0, FileKind::Xmp),
            mk("CSUM.JPG", 300, 99999.0, FileKind::Jpeg),
        ];

        let cloud = vec![
            mk("IDENT.JPG", 100, 2000.0, FileKind::Jpeg),
            mk("NNEW.JPG", 600, 5000.0, FileKind::Jpeg),
            mk("LMOD.rrdata", 50, 1000.0, FileKind::EditSidecar),
            mk("NMOD.xmp", 66, 7000.0, FileKind::Xmp),
            mk("BOTH.rrdata", 79, 8000.0, FileKind::EditSidecar),
            mk("LDEL.JPG", 200, 1000.0, FileKind::Jpeg),
            mk("CSUM.JPG", 300, 1000.0, FileKind::Jpeg),
        ];

        let mut checksums = HashMap::new();
        checksums.insert("CSUM.JPG".to_string(), true);

        let (status, breakdown, items) =
            classify_album_files(&local, &cloud, Some(&baseline), &checksums);
        assert_eq!(status, AlbumSyncStatus::Conflict);
        assert_eq!(breakdown.identical_files, 2);
        assert_eq!(breakdown.local_only_files, 1);
        assert_eq!(breakdown.cloud_only_files, 1);
        assert_eq!(breakdown.local_modified_files, 1);
        assert_eq!(breakdown.cloud_modified_files, 1);
        assert_eq!(breakdown.local_deleted_files, 1);
        assert_eq!(breakdown.cloud_deleted_files, 1);
        assert_eq!(breakdown.conflict_files, 2);

        let by_name: HashMap<&str, &SyncCompareFileItem> =
            items.iter().map(|i| (i.relative_path.as_str(), i)).collect();
        assert_eq!(by_name["IDENT.JPG"].state, FileSyncState::Identical);
        assert_eq!(by_name["CSUM.JPG"].state, FileSyncState::Identical);
        assert!(by_name["CSUM.JPG"].checksum_verified);
        assert_eq!(by_name["LNEW.JPG"].state, FileSyncState::LocalNew);
        assert_eq!(by_name["NNEW.JPG"].state, FileSyncState::CloudNew);
        assert_eq!(by_name["LMOD.rrdata"].state, FileSyncState::LocalModified);
        assert_eq!(by_name["NMOD.xmp"].state, FileSyncState::CloudModified);
        assert_eq!(by_name["BOTH.rrdata"].state, FileSyncState::ConflictBothModified);
        assert!(by_name["BOTH.rrdata"].requires_decision);
        assert_eq!(by_name["LDEL.JPG"].state, FileSyncState::LocalDeleted);
        assert!(by_name["LDEL.JPG"].requires_decision);
        assert_eq!(by_name["NDEL.JPG"].state, FileSyncState::CloudDeleted);
        assert!(by_name["NDEL.JPG"].requires_decision);
        assert_eq!(by_name["MODDEL.xmp"].state, FileSyncState::ConflictModifyDelete);
        assert!(by_name["MODDEL.xmp"].requires_decision);

        // Unbaselined diff is flagged as conflict with no_baseline = true
        let l2 = vec![mk("A.JPG", 100, 1000.0, FileKind::Jpeg)];
        let n2 = vec![mk("A.JPG", 105, 8000.0, FileKind::Jpeg)];
        let (s2, _, i2) = classify_album_files(&l2, &n2, None, &HashMap::new());
        assert_eq!(s2, AlbumSyncStatus::Conflict);
        assert!(i2[0].no_baseline);
        assert_eq!(i2[0].newer_side, Some(NewerSide::Cloud));
    }

    #[test]
    fn diffs_xmp_and_builds_smart_merge() {
        let local_xml = br#"<rdf:Description xmp:Rating="5" digiKam:PickLabel="3">
          <dc:subject><rdf:Bag><rdf:li>Dolomites</rdf:li><rdf:li>Sunrise</rdf:li></rdf:Bag></dc:subject>
        </rdf:Description>"#;
        let cloud_xml = br#"<rdf:Description xmp:Rating="4" xmp:Label="Green" digiKam:PickLabel="3">
          <dc:subject><rdf:Bag><rdf:li>Dolomites</rdf:li><rdf:li>Fog</rdf:li></rdf:Bag></dc:subject>
        </rdf:Description>"#;

        let diff = diff_xmp_contents("L1006301.DNG.xmp", Some(local_xml), Some(cloud_xml), false);
        assert!(!diff.bytes_identical);
        assert_eq!(diff.added_keywords_local, vec!["Sunrise"]);
        assert_eq!(diff.added_keywords_cloud, vec!["Fog"]);
        assert_eq!(diff.merged_preview.rating, Some(5));
        assert_eq!(diff.merged_preview.label.as_deref(), Some("Green"));
        assert_eq!(diff.merged_preview.keywords, vec!["Dolomites", "Sunrise", "Fog"]);
    }

    #[test]
    fn diffs_rrdata_json_and_pp3_ini_sidecars() {
        let local = br#"{"version":1,"adjustments":{"exposure":0.45,"contrast":18,"temperature":5900},"updatedAt":"2026-12-01T10:00:00Z"}"#;
        let cloud = br#"{"version":1,"adjustments":{"exposure":-0.25,"contrast":18,"temperature":4800},"updatedAt":"2026-12-01T11:00:00Z"}"#;
        let diff = diff_sidecar_contents(
            "L1006301.DNG.rrdata",
            EditorKind::RapidRaw,
            Some(local),
            Some(cloud),
        );
        assert_eq!(diff.format, "json");
        assert_eq!(diff.editor_label, "RapidRAW");
        assert!(!diff.bytes_identical);
        assert_eq!(diff.diffs.len(), 2);
        assert_eq!(diff.diffs[0].path, "adjustments.exposure");
        assert_eq!(diff.diffs[0].label, "Exposure");
        assert_eq!(diff.diffs[1].path, "adjustments.temperature");
        assert_eq!(diff.diffs[1].label, "Temperature");
        assert_eq!(diff.local_updated_at.as_deref(), Some("2026-12-01T10:00:00Z"));
        assert_eq!(diff.cloud_updated_at.as_deref(), Some("2026-12-01T11:00:00Z"));

        let pp3_local = b"[Exposure]\nCompensation=0.50\nContrast=12\n";
        let pp3_cloud = b"[Exposure]\nCompensation=-0.25\nContrast=12\n";
        let pp3_diff = diff_sidecar_contents(
            "DSC01.ARW.pp3",
            EditorKind::RawTherapee,
            Some(pp3_local),
            Some(pp3_cloud),
        );
        assert_eq!(pp3_diff.format, "ini");
        assert_eq!(pp3_diff.editor_label, "RawTherapee");
        assert_eq!(pp3_diff.diffs.len(), 1);
        assert_eq!(pp3_diff.diffs[0].path, "Exposure.Compensation");
        assert_eq!(pp3_diff.diffs[0].local_value, "0.50");
        assert_eq!(pp3_diff.diffs[0].cloud_value, "-0.25");
    }
}
