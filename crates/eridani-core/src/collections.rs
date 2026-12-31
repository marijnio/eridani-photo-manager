use crate::config::{validate_album_id, ARCHIVE_META_DIR};
use crate::editors::check_editor_cli;
use crate::models::{
    AppConfig, CollectionDetail, CollectionItemRef, CollectionSummary, PhotoCollection, PhotoUnit,
};
use crate::scanner::{
    build_album_detail_from_scans, get_cached_cloud_scan, scan_local_root_with_rules,
    CloudScanResult, ScannedAlbumFiles,
};
use anyhow::{bail, Result};
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const COLLECTIONS_FILE: &str = "collections.json";

fn collections_path(local_root: &str) -> PathBuf {
    Path::new(local_root)
        .join(ARCHIVE_META_DIR)
        .join(COLLECTIONS_FILE)
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn slugify_name(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    let short: String = trimmed.chars().take(32).collect();
    let short = short.trim_end_matches('-');
    if short.is_empty() {
        "collection".to_string()
    } else {
        short.to_string()
    }
}

pub fn load_collections(local_root: &str) -> Vec<PhotoCollection> {
    if local_root.trim().is_empty() {
        return Vec::new();
    }
    let path = collections_path(local_root);
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<PhotoCollection>>(&raw).ok())
        .unwrap_or_default()
}

pub fn save_collections(local_root: &str, collections: &[PhotoCollection]) -> Result<()> {
    if local_root.trim().is_empty() {
        bail!("Local archive root is not configured.");
    }
    let path = collections_path(local_root);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(collections)? + "\n";
    let tmp = path.with_extension(format!("json.tmp.{}", Uuid::new_v4()));
    std::fs::write(&tmp, json.as_bytes())?;
    if let Err(err) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
}

pub fn create_collection(
    local_root: &str,
    name: &str,
    description: Option<&str>,
) -> Result<PhotoCollection> {
    let trimmed_name = name.trim();
    if trimmed_name.is_empty() {
        bail!("Collection name cannot be empty.");
    }
    let mut list = load_collections(local_root);
    let existing_ids: HashSet<String> = list.iter().map(|c| c.id.clone()).collect();
    let base_slug = slugify_name(trimmed_name);
    let mut id = format!("{}-{}", base_slug, &Uuid::new_v4().simple().to_string()[..6]);
    while existing_ids.contains(&id) {
        id = format!("{}-{}", base_slug, &Uuid::new_v4().simple().to_string()[..8]);
    }
    let now = now_rfc3339();
    let collection = PhotoCollection {
        id,
        name: trimmed_name.to_string(),
        description: description.unwrap_or("").trim().to_string(),
        created_at: now.clone(),
        updated_at: now,
        items: Vec::new(),
    };
    list.push(collection.clone());
    save_collections(local_root, &list)?;
    Ok(collection)
}

pub fn update_collection(
    local_root: &str,
    id: &str,
    name: Option<&str>,
    description: Option<&str>,
) -> Result<PhotoCollection> {
    let mut list = load_collections(local_root);
    let Some(col) = list.iter_mut().find(|c| c.id == id) else {
        bail!("Collection not found: {}", id);
    };
    if let Some(n) = name {
        let trimmed = n.trim();
        if trimmed.is_empty() {
            bail!("Collection name cannot be empty.");
        }
        col.name = trimmed.to_string();
    }
    if let Some(d) = description {
        col.description = d.trim().to_string();
    }
    col.updated_at = now_rfc3339();
    let updated = col.clone();
    save_collections(local_root, &list)?;
    Ok(updated)
}

pub fn delete_collection(local_root: &str, id: &str) -> Result<bool> {
    let mut list = load_collections(local_root);
    let before = list.len();
    list.retain(|c| c.id != id);
    if list.len() == before {
        return Ok(false);
    }
    save_collections(local_root, &list)?;
    Ok(true)
}

pub fn add_items_to_collection(
    local_root: &str,
    id: &str,
    items: &[CollectionItemRef],
) -> Result<(PhotoCollection, usize)> {
    let mut list = load_collections(local_root);
    let Some(col) = list.iter_mut().find(|c| c.id == id) else {
        bail!("Collection not found: {}", id);
    };
    let mut seen: HashSet<(String, String)> = col
        .items
        .iter()
        .map(|it| (it.album_id.clone(), it.photo_id.clone()))
        .collect();
    let now = now_rfc3339();
    let mut added = 0usize;
    for item in items {
        let parsed = validate_album_id(item.album_id.trim())?;
        let pid = item.photo_id.trim();
        if pid.is_empty() {
            continue;
        }
        let key = (parsed.normalized_id.clone(), pid.to_string());
        if seen.insert(key) {
            col.items.push(CollectionItemRef {
                album_id: parsed.normalized_id,
                photo_id: pid.to_string(),
                added_at: Some(item.added_at.clone().unwrap_or_else(|| now.clone())),
            });
            added += 1;
        }
    }
    if added > 0 {
        col.updated_at = now;
        save_collections(local_root, &list)?;
    }
    let updated = list
        .into_iter()
        .find(|c| c.id == id)
        .expect("collection must exist");
    Ok((updated, added))
}

pub fn remove_items_from_collection(
    local_root: &str,
    id: &str,
    items: &[CollectionItemRef],
) -> Result<(PhotoCollection, usize)> {
    let mut list = load_collections(local_root);
    let Some(col) = list.iter_mut().find(|c| c.id == id) else {
        bail!("Collection not found: {}", id);
    };
    let to_remove: HashSet<(String, String)> = items
        .iter()
        .filter_map(|it| {
            let norm = validate_album_id(it.album_id.trim())
                .map(|p| p.normalized_id)
                .ok()?;
            let pid = it.photo_id.trim();
            if pid.is_empty() {
                None
            } else {
                Some((norm, pid.to_string()))
            }
        })
        .collect();
    let before = col.items.len();
    col.items
        .retain(|it| !to_remove.contains(&(it.album_id.clone(), it.photo_id.clone())));
    let removed = before.saturating_sub(col.items.len());
    if removed > 0 {
        col.updated_at = now_rfc3339();
        save_collections(local_root, &list)?;
    }
    let updated = list
        .into_iter()
        .find(|c| c.id == id)
        .expect("collection must exist");
    Ok((updated, removed))
}

fn rewrite_collection_items<F>(local_root: &str, mut rewrite: F)
where
    F: FnMut(&mut CollectionItemRef) -> bool,
{
    let mut list = load_collections(local_root);
    let mut changed = false;
    let now = now_rfc3339();
    for col in &mut list {
        let mut col_changed = false;
        let mut seen = HashSet::new();
        let mut next_items = Vec::with_capacity(col.items.len());
        for mut item in col.items.drain(..) {
            if rewrite(&mut item) {
                col_changed = true;
            }
            let key = (item.album_id.clone(), item.photo_id.clone());
            if seen.insert(key) {
                next_items.push(item);
            } else {
                col_changed = true;
            }
        }
        col.items = next_items;
        if col_changed {
            col.updated_at = now.clone();
            changed = true;
        }
    }
    if changed {
        let _ = save_collections(local_root, &list);
    }
}

pub fn rename_album_in_collections(local_root: &str, old_album_id: &str, new_album_id: &str) {
    if old_album_id == new_album_id {
        return;
    }
    rewrite_collection_items(local_root, |item| {
        if item.album_id == old_album_id {
            item.album_id = new_album_id.to_string();
            true
        } else {
            false
        }
    });
}

pub fn move_photos_in_collections(
    local_root: &str,
    src_album_id: &str,
    dst_album_id: &str,
    photo_ids: &[String],
) {
    if src_album_id == dst_album_id || photo_ids.is_empty() {
        return;
    }
    let moved_set: HashSet<&str> = photo_ids.iter().map(|s| s.as_str()).collect();
    rewrite_collection_items(local_root, |item| {
        if item.album_id == src_album_id && moved_set.contains(item.photo_id.as_str()) {
            item.album_id = dst_album_id.to_string();
            true
        } else {
            false
        }
    });
}

pub fn remove_deleted_photos_from_collections(
    local_root: &str,
    album_id: &str,
    photo_ids: &[String],
) {
    if photo_ids.is_empty() {
        return;
    }
    let removed_set: HashSet<&str> = photo_ids.iter().map(|s| s.as_str()).collect();
    let mut list = load_collections(local_root);
    let mut changed = false;
    let now = now_rfc3339();
    for col in &mut list {
        let before = col.items.len();
        col.items
            .retain(|it| !(it.album_id == album_id && removed_set.contains(it.photo_id.as_str())));
        if col.items.len() != before {
            col.updated_at = now.clone();
            changed = true;
        }
    }
    if changed {
        let _ = save_collections(local_root, &list);
    }
}

async fn scan_archive_once(
    config: &AppConfig,
) -> (HashMap<String, ScannedAlbumFiles>, CloudScanResult) {
    let local_root = config.local_root.clone();
    let roots = config.roots.clone();
    let custom_exts = config.editor.sidecar_extensions.clone();
    let rules = config.folder_rules.clone();
    let local_future = tokio::task::spawn_blocking(move || {
        scan_local_root_with_rules(&local_root, &roots, &custom_exts, &rules)
    });
    let (local_res, cloud_scan) = tokio::join!(local_future, get_cached_cloud_scan(config, false));
    (local_res.unwrap_or_default(), cloud_scan)
}

pub async fn list_collection_summaries(config: &AppConfig) -> Vec<CollectionSummary> {
    let collections = load_collections(&config.local_root);
    if collections.is_empty() {
        return Vec::new();
    }

    if !collections.iter().any(|c| !c.items.is_empty()) {
        return collections
            .into_iter()
            .map(|col| CollectionSummary {
                id: col.id,
                name: col.name,
                description: col.description,
                created_at: col.created_at,
                updated_at: col.updated_at,
                item_count: 0,
                cover_thumbnails: Vec::new(),
            })
            .collect();
    }

    let (local_albums, cloud_scan) = scan_archive_once(config).await;

    let mut album_cache: HashMap<String, Option<HashMap<String, Option<String>>>> = HashMap::new();
    let mut summaries = Vec::with_capacity(collections.len());

    for col in collections {
        let mut covers = Vec::with_capacity(4);
        for item in &col.items {
            if covers.len() >= 4 {
                break;
            }
            if !album_cache.contains_key(&item.album_id) {
                let loaded =
                    build_album_detail_from_scans(config, &item.album_id, &local_albums, &cloud_scan)
                        .ok()
                        .flatten()
                        .map(|detail| {
                            detail
                                .photos
                                .into_iter()
                                .map(|p| (p.id, p.thumbnail_url))
                                .collect::<HashMap<_, _>>()
                        });
                album_cache.insert(item.album_id.clone(), loaded);
            }
            if let Some(Some(photo_map)) = album_cache.get(&item.album_id) {
                if let Some(Some(thumb)) = photo_map.get(&item.photo_id) {
                    covers.push(thumb.clone());
                }
            }
        }
        summaries.push(CollectionSummary {
            id: col.id,
            name: col.name,
            description: col.description,
            created_at: col.created_at,
            updated_at: col.updated_at,
            item_count: col.items.len(),
            cover_thumbnails: covers,
        });
    }

    summaries
}

pub async fn get_collection_detail(
    config: &AppConfig,
    id: &str,
) -> Result<Option<CollectionDetail>> {
    let collections = load_collections(&config.local_root);
    let Some(col) = collections.into_iter().find(|c| c.id == id) else {
        return Ok(None);
    };

    if col.items.is_empty() {
        return Ok(Some(CollectionDetail {
            summary: CollectionSummary {
                id: col.id,
                name: col.name,
                description: col.description,
                created_at: col.created_at,
                updated_at: col.updated_at,
                item_count: 0,
                cover_thumbnails: Vec::new(),
            },
            photos: Vec::new(),
            missing_items: Vec::new(),
            editor_cli: check_editor_cli(&config.editor),
        }));
    }

    let (local_albums, cloud_scan) = scan_archive_once(config).await;

    let mut album_cache: HashMap<String, Option<HashMap<String, PhotoUnit>>> = HashMap::new();
    for item in &col.items {
        if !album_cache.contains_key(&item.album_id) {
            let loaded =
                build_album_detail_from_scans(config, &item.album_id, &local_albums, &cloud_scan)
                    .ok()
                    .flatten()
                    .map(|detail| {
                        detail
                            .photos
                            .into_iter()
                            .map(|p| (p.id.clone(), p))
                            .collect::<HashMap<_, _>>()
                    });
            album_cache.insert(item.album_id.clone(), loaded);
        }
    }

    let mut photos = Vec::new();
    let mut missing_items = Vec::new();
    for item in &col.items {
        if let Some(Some(photo_map)) = album_cache.get(&item.album_id) {
            if let Some(photo) = photo_map.get(&item.photo_id) {
                photos.push(photo.clone());
                continue;
            }
        }
        missing_items.push(item.clone());
    }

    let cover_thumbnails: Vec<String> = photos
        .iter()
        .filter_map(|p| p.thumbnail_url.clone())
        .take(4)
        .collect();

    Ok(Some(CollectionDetail {
        summary: CollectionSummary {
            id: col.id,
            name: col.name,
            description: col.description,
            created_at: col.created_at,
            updated_at: col.updated_at,
            item_count: col.items.len(),
            cover_thumbnails,
        },
        photos,
        missing_items,
        editor_cli: check_editor_cli(&config.editor),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crud_dedup_and_referential_integrity_for_collections() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_string_lossy().into_owned();

        // Create
        let col = create_collection(&root, "Best Landscapes", Some("Portfolio picks")).unwrap();
        assert_eq!(col.name, "Best Landscapes");
        assert_eq!(col.description, "Portfolio picks");
        assert!(col.id.starts_with("best-landscapes-"));
        assert!(collections_path(&root).is_file());

        // Update
        let updated =
            update_collection(&root, &col.id, Some("2026 Portfolio"), Some("Print selection"))
                .unwrap();
        assert_eq!(updated.name, "2026 Portfolio");
        assert_eq!(updated.description, "Print selection");

        // Add with deduplication across albums
        let (after_add, added) = add_items_to_collection(
            &root,
            &col.id,
            &[
                CollectionItemRef {
                    album_id: "2026/20260101 Alps".into(),
                    photo_id: "DSC0001".into(),
                    added_at: None,
                },
                CollectionItemRef {
                    album_id: "2026/20260101 Alps".into(),
                    photo_id: "DSC0001".into(),
                    added_at: None,
                },
                CollectionItemRef {
                    album_id: "2026/20260202 Coast".into(),
                    photo_id: "DSC0002".into(),
                    added_at: None,
                },
            ],
        )
        .unwrap();
        assert_eq!(added, 2);
        assert_eq!(after_add.items.len(), 2);

        // Rename album rewrite
        rename_album_in_collections(&root, "2026/20260101 Alps", "2026/20260101 Dolomites");
        let list = load_collections(&root);
        assert_eq!(list[0].items[0].album_id, "2026/20260101 Dolomites");
        assert_eq!(list[0].items[1].album_id, "2026/20260202 Coast");

        // Move photo rewrite
        move_photos_in_collections(
            &root,
            "2026/20260202 Coast",
            "2026/20260101 Dolomites",
            &["DSC0002".to_string()],
        );
        let list = load_collections(&root);
        assert_eq!(list[0].items[1].album_id, "2026/20260101 Dolomites");

        // Delete photo prune
        remove_deleted_photos_from_collections(
            &root,
            "2026/20260101 Dolomites",
            &["DSC0001".to_string()],
        );
        let list = load_collections(&root);
        assert_eq!(list[0].items.len(), 1);
        assert_eq!(list[0].items[0].photo_id, "DSC0002");

        // Explicit remove
        let (after_remove, removed) = remove_items_from_collection(
            &root,
            &col.id,
            &[CollectionItemRef {
                album_id: "2026/20260101 Dolomites".into(),
                photo_id: "DSC0002".into(),
                added_at: None,
            }],
        )
        .unwrap();
        assert_eq!(removed, 1);
        assert!(after_remove.items.is_empty());

        // Delete collection
        assert!(delete_collection(&root, &col.id).unwrap());
        assert!(!delete_collection(&root, &col.id).unwrap());
        assert!(load_collections(&root).is_empty());
    }
}
