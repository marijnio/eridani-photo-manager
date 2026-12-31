use crate::config::{get_cache_dir, get_thumbs_dir};
use crate::devices::get_disk_stats;
use crate::models::{
    AlbumSummary, AlbumSyncStatus, AppConfig, BatchOffloadResult, ReclaimableAlbumEntry,
    StorageOverview, StorageRootBreakdown, SyncJobStatus,
};
use crate::scanner::list_merged_albums_with_refresh;
use crate::sync::offload_album_from_local;
use chrono::Utc;
use std::collections::HashMap;
use std::path::Path;
use walkdir::WalkDir;

fn compute_dir_size_bytes(dir: &Path) -> u64 {
    if !dir.exists() {
        return 0;
    }
    WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok().map(|m| m.len()))
        .sum()
}

pub fn build_storage_overview_from_albums(
    config: &AppConfig,
    albums: &[AlbumSummary],
    cache_bytes: u64,
    thumbs_cache_bytes: u64,
    local_volume_free_bytes: Option<u64>,
    local_volume_total_bytes: Option<u64>,
) -> StorageOverview {
    let now_ms = Utc::now().timestamp_millis() as f64;
    let ms_per_day = 86_400_000.0;

    let mut total_local_bytes = 0u64;
    let mut total_cloud_bytes = 0u64;
    let mut reclaimable_bytes = 0u64;
    let mut local_only_bytes = 0u64;
    let mut offloaded_bytes = 0u64;
    let mut local_album_count = 0usize;
    let mut synced_local_album_count = 0usize;
    let mut offloaded_album_count = 0usize;

    let mut root_map: HashMap<String, StorageRootBreakdown> = HashMap::new();
    for root in &config.roots {
        root_map.insert(
            root.id.clone(),
            StorageRootBreakdown {
                root_id: root.id.clone(),
                root_label: root.label.clone(),
                album_count: 0,
                local_bytes: 0,
                cloud_bytes: 0,
                reclaimable_bytes: 0,
                offloaded_bytes: 0,
            },
        );
    }

    let mut reclaimable_albums = Vec::new();

    for album in albums {
        let entry = root_map
            .entry(album.root_id.clone())
            .or_insert_with(|| StorageRootBreakdown {
                root_id: album.root_id.clone(),
                root_label: album.root_label.clone(),
                album_count: 0,
                local_bytes: 0,
                cloud_bytes: 0,
                reclaimable_bytes: 0,
                offloaded_bytes: 0,
            });
        entry.album_count += 1;

        if album.has_cloud {
            total_cloud_bytes = total_cloud_bytes.saturating_add(album.cloud_bytes);
            entry.cloud_bytes = entry.cloud_bytes.saturating_add(album.cloud_bytes);
        }

        if album.has_local {
            local_album_count += 1;
            total_local_bytes = total_local_bytes.saturating_add(album.local_bytes);
            entry.local_bytes = entry.local_bytes.saturating_add(album.local_bytes);

            let safe_to_offload = album.sync_status == AlbumSyncStatus::Synced && album.has_cloud;
            if safe_to_offload {
                synced_local_album_count += 1;
                reclaimable_bytes = reclaimable_bytes.saturating_add(album.local_bytes);
                entry.reclaimable_bytes =
                    entry.reclaimable_bytes.saturating_add(album.local_bytes);
            } else {
                local_only_bytes = local_only_bytes.saturating_add(album.local_bytes);
            }

            let age_days = if album.latest_mtime_ms > 0.0 && now_ms > album.latest_mtime_ms {
                ((now_ms - album.latest_mtime_ms) / ms_per_day).floor() as u64
            } else {
                0
            };

            reclaimable_albums.push(ReclaimableAlbumEntry {
                album_id: album.id.clone(),
                title: album.title.clone(),
                root_id: album.root_id.clone(),
                root_label: album.root_label.clone(),
                year: album.year.clone(),
                date_prefix: album.date_prefix.clone(),
                local_bytes: album.local_bytes,
                photo_count: album.local_photo_count,
                raw_count: album.raw_count,
                video_count: album.video_count,
                latest_mtime_ms: album.latest_mtime_ms,
                age_days,
                sync_status: album.sync_status,
                safe_to_offload,
                cover_thumbnail: album.cover_thumbnails.first().cloned(),
            });
        } else if album.has_cloud {
            offloaded_album_count += 1;
            offloaded_bytes = offloaded_bytes.saturating_add(album.cloud_bytes);
            entry.offloaded_bytes = entry.offloaded_bytes.saturating_add(album.cloud_bytes);
        }
    }

    reclaimable_albums.sort_by(|a, b| {
        b.local_bytes
            .cmp(&a.local_bytes)
            .then_with(|| a.album_id.cmp(&b.album_id))
    });

    let mut by_root: Vec<StorageRootBreakdown> = root_map.into_values().collect();
    by_root.sort_by(|a, b| {
        b.local_bytes
            .cmp(&a.local_bytes)
            .then_with(|| b.offloaded_bytes.cmp(&a.offloaded_bytes))
            .then_with(|| a.root_label.cmp(&b.root_label))
    });

    StorageOverview {
        total_local_bytes,
        total_cloud_bytes,
        reclaimable_bytes,
        local_only_bytes,
        offloaded_bytes,
        cache_bytes,
        thumbs_cache_bytes,
        local_album_count,
        synced_local_album_count,
        offloaded_album_count,
        local_volume_free_bytes,
        local_volume_total_bytes,
        by_root,
        reclaimable_albums,
    }
}

pub async fn get_storage_overview(config: &AppConfig) -> StorageOverview {
    let merged = list_merged_albums_with_refresh(config, false).await;
    let cache_dir = get_cache_dir();
    let thumbs_dir = get_thumbs_dir();
    let local_root = config.local_root.clone();
    let (cache_bytes, thumbs_cache_bytes, (free_bytes, total_bytes)) =
        tokio::task::spawn_blocking(move || {
            (
                compute_dir_size_bytes(&cache_dir),
                compute_dir_size_bytes(&thumbs_dir),
                get_disk_stats(Path::new(&local_root)),
            )
        })
        .await
        .unwrap_or((0, 0, (None, None)));

    build_storage_overview_from_albums(
        config,
        &merged.albums,
        cache_bytes,
        thumbs_cache_bytes,
        free_bytes,
        total_bytes,
    )
}

pub async fn offload_albums_batch(config: &AppConfig, album_ids: &[String]) -> BatchOffloadResult {
    let mut results = Vec::with_capacity(album_ids.len());
    let mut total_reclaimed_bytes = 0u64;
    let mut succeeded_count = 0usize;
    let mut failed_count = 0usize;

    for id in album_ids {
        let res = offload_album_from_local(config, id).await;
        if res.status == SyncJobStatus::Completed {
            succeeded_count += 1;
            total_reclaimed_bytes = total_reclaimed_bytes.saturating_add(res.bytes_transferred);
        } else {
            failed_count += 1;
        }
        results.push(res);
    }

    BatchOffloadResult {
        results,
        total_reclaimed_bytes,
        succeeded_count,
        failed_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_album(
        id: &str,
        root_id: &str,
        status: AlbumSyncStatus,
        has_local: bool,
        has_cloud: bool,
        local_bytes: u64,
        cloud_bytes: u64,
    ) -> AlbumSummary {
        AlbumSummary {
            id: id.into(),
            root_id: root_id.into(),
            root_label: root_id.into(),
            root_publish_by_default: true,
            parent_segments: Vec::new(),
            year: Some("2026".into()),
            folder_name: id.rsplit('/').next().unwrap_or(id).into(),
            date_prefix: None,
            title: id.rsplit('/').next().unwrap_or(id).into(),
            sync_status: status,
            has_local,
            has_cloud,
            local_photo_count: 5,
            local_file_count: 10,
            local_bytes,
            cloud_file_count: 10,
            cloud_bytes,
            raw_count: 5,
            jpeg_count: 5,
            video_count: 1,
            edited_count: 0,
            export_count: 0,
            export_subfolders: Vec::new(),
            latest_mtime_ms: (Utc::now().timestamp_millis() - 5 * 86_400_000) as f64,
            cover_thumbnails: Vec::new(),
            cover_photo_id: None,
            has_pending_changes: false,
            sync_breakdown: None,
            local_path: None,
            cloud_path: None,
        }
    }

    #[test]
    fn aggregates_storage_overview_and_reclaimable_bytes() {
        let cfg = crate::config::default_config();
        let albums = vec![
            mk_album("a/1", "personal", AlbumSyncStatus::Synced, true, true, 1000, 1000),
            mk_album("a/2", "personal", AlbumSyncStatus::LocalOnly, true, false, 400, 0),
            mk_album("b/3", "work", AlbumSyncStatus::CloudOnly, false, true, 0, 2500),
        ];

        let overview =
            build_storage_overview_from_albums(&cfg, &albums, 123, 45, Some(5000), Some(10000));
        assert_eq!(overview.total_local_bytes, 1400);
        assert_eq!(overview.total_cloud_bytes, 3500);
        assert_eq!(overview.reclaimable_bytes, 1000);
        assert_eq!(overview.local_only_bytes, 400);
        assert_eq!(overview.offloaded_bytes, 2500);
        assert_eq!(overview.cache_bytes, 123);
        assert_eq!(overview.thumbs_cache_bytes, 45);
        assert_eq!(overview.local_album_count, 2);
        assert_eq!(overview.synced_local_album_count, 1);
        assert_eq!(overview.offloaded_album_count, 1);
        assert_eq!(overview.reclaimable_albums.len(), 2);
        assert!(overview.reclaimable_albums[0].safe_to_offload);
        assert_eq!(overview.reclaimable_albums[0].local_bytes, 1000);
        assert!(!overview.reclaimable_albums[1].safe_to_offload);
    }
}
