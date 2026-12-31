use crate::cache_db;
use crate::models::{
    AppConfig, CloudMode, IndexedPhotoDoc, OfflinePhotoMeta, PickFlag, SearchIndexStats,
    SearchQuery, SearchResponse,
};
use crate::scanner::{
    get_album_detail, get_cached_cloud_scan, group_files_into_photo_units_with_rules,
    hydrate_photo_units, parse_album_folder_name_with_context, scan_local_root_with_rules,
};
use crate::config::extract_parent_segments;
use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::sync::{OnceLock, RwLock};
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchMetaRecord {
    last_indexed_at: String,
    indexed_albums: usize,
    indexed_photos: usize,
}

#[derive(Debug, Clone)]
struct CachedSearchSnapshot {
    meta: SearchMetaRecord,
    docs: Vec<IndexedPhotoDoc>,
}

fn search_mem_cache() -> &'static RwLock<Option<CachedSearchSnapshot>> {
    static CACHE: OnceLock<RwLock<Option<CachedSearchSnapshot>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(None))
}

pub fn reset_search_memory_cache() {
    if let Ok(mut guard) = search_mem_cache().write() {
        *guard = None;
    }
}

fn doc_key(album_id: &str, photo_id: &str) -> String {
    format!("{}#{}", album_id, photo_id)
}

fn photo_to_doc(
    album_id: &str,
    album_title: &str,
    root_id: &str,
    root_label: &str,
    year: Option<&str>,
    unit: &crate::models::PhotoUnit,
) -> IndexedPhotoDoc {
    let xmp = unit.xmp.as_ref();
    let exif = unit.exif.as_ref();
    IndexedPhotoDoc {
        album_id: album_id.to_string(),
        album_title: album_title.to_string(),
        root_id: root_id.to_string(),
        root_label: root_label.to_string(),
        year: year.map(|s| s.to_string()),
        photo_id: unit.id.clone(),
        display_name: unit.display_name.clone(),
        location: unit.location,
        has_raw: unit.raw_file.is_some(),
        has_jpeg: unit.jpeg_file.is_some() || unit.other_image_file.is_some(),
        has_video: unit.video_file.is_some(),
        has_edits: unit.has_edits,
        total_bytes: unit.total_bytes,
        captured_at: unit.captured_at.clone(),
        rating: xmp.and_then(|m| m.rating),
        pick_flag: xmp
            .and_then(|m| m.pick_flag)
            .unwrap_or(PickFlag::None),
        label: xmp.and_then(|m| m.label.clone()),
        keywords: xmp.map(|m| m.keywords.clone()).unwrap_or_default(),
        title: xmp.and_then(|m| m.title.clone()),
        caption: xmp.and_then(|m| m.caption.clone()),
        camera_model: exif.and_then(|e| e.camera_model.clone()),
        lens_model: exif.and_then(|e| e.lens_model.clone()),
        thumbnail_url: unit.thumbnail_url.clone(),
        proxy_cached: unit.proxy_cached,
    }
}

pub async fn rebuild_search_index(config: &AppConfig) -> Result<SearchIndexStats> {
    let started = Instant::now();
    let local_root = config.local_root.clone();
    let roots = config.roots.clone();
    let roots_for_index = config.roots.clone();
    let custom_exts = config.editor.sidecar_extensions.clone();
    let rules = config.folder_rules.clone();
    let rules_for_index = config.folder_rules.clone();
    let editor_kind = config.editor.kind;
    let cloud_mode = config.cloud_mode;
    let cloud_local_empty = config.cloud_local_path.trim().is_empty();

    let (local_res, cloud_scan) = tokio::join!(
        tokio::task::spawn_blocking(move || {
            scan_local_root_with_rules(&local_root, &roots, &custom_exts, &rules)
        }),
        get_cached_cloud_scan(config, false)
    );
    let local_albums = local_res.unwrap_or_default();
    let custom_exts = config.editor.sidecar_extensions.clone();
    let cloud_readable_locally =
        cloud_mode == CloudMode::Local && cloud_scan.reachable && !cloud_local_empty;

    let docs: Vec<IndexedPhotoDoc> = tokio::task::spawn_blocking(move || {
        let mut all_ids: HashSet<String> = HashSet::new();
        all_ids.extend(local_albums.keys().cloned());
        all_ids.extend(cloud_scan.albums.keys().cloned());

        let mut collected = Vec::new();
        for album_id in all_ids {
            let local = local_albums.get(&album_id);
            let cloud = cloud_scan.albums.get(&album_id);
            let Some(meta) = local.or(cloud) else {
                continue;
            };
            let parent_segs = extract_parent_segments(&roots_for_index, &album_id);
            let (_, album_title) =
                parse_album_folder_name_with_context(&meta.folder_name, &parent_segs);
            let mut units = group_files_into_photo_units_with_rules(
                &album_id,
                local.map(|l| l.files.as_slice()).unwrap_or(&[]),
                cloud.map(|c| c.files.as_slice()).unwrap_or(&[]),
                cloud_readable_locally,
                &custom_exts,
                &rules_for_index,
            );
            let readable_dir = if let Some(l) = local {
                Some(Path::new(&l.dir_path).to_path_buf())
            } else if cloud_readable_locally {
                cloud.map(|c| Path::new(&c.dir_path).to_path_buf())
            } else {
                None
            };

            if let Some(dir) = readable_dir {
                units = hydrate_photo_units(&dir, units, editor_kind);
            } else {
                let enc_alb = urlencoding::encode(&album_id);
                for unit in &mut units {
                    if unit.thumbnail_url.is_none()
                        && cache_db::has_photo_proxy(&album_id, &unit.id, "grid")
                    {
                        unit.thumbnail_url = Some(format!(
                            "/api/albums/{}/proxies/{}",
                            enc_alb,
                            urlencoding::encode(&unit.id)
                        ));
                        unit.proxy_cached = true;
                    }
                    if let Some(bytes) = cache_db::get_offline_photo_meta(&album_id, &unit.id) {
                        if let Ok(off) = serde_json::from_slice::<OfflinePhotoMeta>(&bytes) {
                            if unit.xmp.is_none() {
                                unit.xmp = off.xmp;
                            }
                            if unit.exif.is_none() {
                                unit.exif = off.exif;
                            }
                            if unit.captured_at.is_none() {
                                unit.captured_at = off.captured_at;
                            }
                        }
                    }
                }
            }

            for unit in &units {
                collected.push(photo_to_doc(
                    &album_id,
                    &album_title,
                    &meta.root_id,
                    &meta.root_label,
                    meta.year.as_deref(),
                    unit,
                ));
            }
        }
        collected
    })
    .await
    .unwrap_or_default();

    let album_count = docs
        .iter()
        .map(|d| d.album_id.as_str())
        .collect::<HashSet<_>>()
        .len();
    let now_iso = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let meta = SearchMetaRecord {
        last_indexed_at: now_iso.clone(),
        indexed_albums: album_count,
        indexed_photos: docs.len(),
    };

    let entries: Vec<(String, Vec<u8>)> = docs
        .iter()
        .filter_map(|doc| {
            serde_json::to_vec(doc)
                .ok()
                .map(|bytes| (doc_key(&doc.album_id, &doc.photo_id), bytes))
        })
        .collect();
    let meta_bytes = serde_json::to_vec(&meta)?;
    let docs_for_cache = docs;
    let meta_for_cache = meta.clone();

    tokio::task::spawn_blocking(move || cache_db::replace_search_index(&entries, &meta_bytes))
        .await??;

    if let Ok(mut guard) = search_mem_cache().write() {
        *guard = Some(CachedSearchSnapshot {
            meta: meta_for_cache,
            docs: docs_for_cache,
        });
    }

    Ok(SearchIndexStats {
        indexed_photos: meta.indexed_photos,
        indexed_albums: meta.indexed_albums,
        last_indexed_at: now_iso,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

pub async fn reindex_album_in_search(config: &AppConfig, album_id: &str) {
    let Ok(Some(detail)) = get_album_detail(config, album_id).await else {
        let alb = album_id.to_string();
        let _ = tokio::task::spawn_blocking(move || {
            cache_db::replace_search_index_album(&alb, &[], None)
        })
        .await;
        reset_search_memory_cache();
        return;
    };

    let entries: Vec<(String, Vec<u8>)> = detail
        .photos
        .iter()
        .filter_map(|unit| {
            let doc = photo_to_doc(
                &detail.summary.id,
                &detail.summary.title,
                &detail.summary.root_id,
                &detail.summary.root_label,
                detail.summary.year.as_deref(),
                unit,
            );
            serde_json::to_vec(&doc)
                .ok()
                .map(|bytes| (doc_key(&doc.album_id, &doc.photo_id), bytes))
        })
        .collect();

    let alb_id = detail.summary.id.clone();
    let _ = tokio::task::spawn_blocking(move || {
        cache_db::replace_search_index_album(&alb_id, &entries, None)
    })
    .await;
    reset_search_memory_cache();
}

fn load_snapshot_from_cache_or_db() -> Option<CachedSearchSnapshot> {
    if let Ok(guard) = search_mem_cache().read() {
        if let Some(ref snap) = *guard {
            return Some(snap.clone());
        }
    }

    let (meta_bytes, doc_bytes_list) = cache_db::load_all_search_index();
    let meta_bytes = meta_bytes?;
    let mut meta: SearchMetaRecord = serde_json::from_slice(&meta_bytes).ok()?;
    let mut docs = Vec::with_capacity(doc_bytes_list.len());
    for raw in doc_bytes_list {
        if let Ok(doc) = serde_json::from_slice::<IndexedPhotoDoc>(&raw) {
            docs.push(doc);
        }
    }
    meta.indexed_photos = docs.len();
    let snap = CachedSearchSnapshot { meta, docs };
    if let Ok(mut guard) = search_mem_cache().write() {
        *guard = Some(snap.clone());
    }
    Some(snap)
}

fn matches_text_query(doc: &IndexedPhotoDoc, terms: &[String]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let haystack = format!(
        "{} {} {} {} {} {} {} {} {} {}",
        doc.display_name,
        doc.album_title,
        doc.album_id,
        doc.keywords.join(" "),
        doc.title.as_deref().unwrap_or(""),
        doc.caption.as_deref().unwrap_or(""),
        doc.camera_model.as_deref().unwrap_or(""),
        doc.lens_model.as_deref().unwrap_or(""),
        doc.label.as_deref().unwrap_or(""),
        doc.root_label
    )
    .to_ascii_lowercase();
    terms.iter().all(|term| haystack.contains(term))
}

pub async fn query_search_index(
    config: &AppConfig,
    query: &SearchQuery,
) -> Result<SearchResponse> {
    let snap = match tokio::task::spawn_blocking(load_snapshot_from_cache_or_db)
        .await
        .ok()
        .flatten()
    {
        Some(existing) => existing,
        None => {
            rebuild_search_index(config).await?;
            tokio::task::spawn_blocking(load_snapshot_from_cache_or_db)
                .await?
                .unwrap_or_else(|| CachedSearchSnapshot {
                    meta: SearchMetaRecord {
                        last_indexed_at: Utc::now().to_rfc3339(),
                        indexed_albums: 0,
                        indexed_photos: 0,
                    },
                    docs: Vec::new(),
                })
        }
    };

    let mut cameras = BTreeSet::new();
    let mut lenses = BTreeSet::new();
    let mut keywords = BTreeSet::new();
    let mut years = BTreeSet::new();
    for doc in &snap.docs {
        if let Some(ref cam) = doc.camera_model {
            if !cam.trim().is_empty() {
                cameras.insert(cam.clone());
            }
        }
        if let Some(ref lens) = doc.lens_model {
            if !lens.trim().is_empty() {
                lenses.insert(lens.clone());
            }
        }
        for kw in &doc.keywords {
            if !kw.trim().is_empty() {
                keywords.insert(kw.clone());
            }
        }
        if let Some(ref yr) = doc.year {
            if !yr.trim().is_empty() {
                years.insert(yr.clone());
            }
        }
    }

    let terms: Vec<String> = query
        .q
        .as_deref()
        .unwrap_or("")
        .split_whitespace()
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let kw_filter = query
        .keyword
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let cam_filter = query
        .camera
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let lens_filter = query
        .lens
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let label_filter = query
        .label
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let root_filter = query
        .root_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let year_filter = query
        .year
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut matched: Vec<IndexedPhotoDoc> = snap
        .docs
        .into_iter()
        .filter(|doc| {
            if let Some(r) = root_filter {
                if doc.root_id != r {
                    return false;
                }
            }
            if let Some(y) = year_filter {
                if doc.year.as_deref() != Some(y) {
                    return false;
                }
            }
            if let Some(min_r) = query.min_rating {
                if doc.rating.unwrap_or(0) < min_r {
                    return false;
                }
            }
            if let Some(pf) = query.pick_flag {
                if doc.pick_flag != pf {
                    return false;
                }
            }
            if let Some(he) = query.has_edits {
                if doc.has_edits != he {
                    return false;
                }
            }
            if let Some(hv) = query.has_video {
                if doc.has_video != hv {
                    return false;
                }
            }
            if let Some(hr) = query.has_raw {
                if doc.has_raw != hr {
                    return false;
                }
            }
            if let Some(loc) = query.location {
                if doc.location != loc {
                    return false;
                }
            }
            if let Some(ref cam) = cam_filter {
                if doc
                    .camera_model
                    .as_deref()
                    .map(|c| c.to_ascii_lowercase())
                    .as_deref()
                    != Some(cam.as_str())
                {
                    return false;
                }
            }
            if let Some(ref lens) = lens_filter {
                if doc
                    .lens_model
                    .as_deref()
                    .map(|l| l.to_ascii_lowercase())
                    .as_deref()
                    != Some(lens.as_str())
                {
                    return false;
                }
            }
            if let Some(ref lbl) = label_filter {
                if doc
                    .label
                    .as_deref()
                    .map(|l| l.to_ascii_lowercase())
                    .as_deref()
                    != Some(lbl.as_str())
                {
                    return false;
                }
            }
            if let Some(ref kw) = kw_filter {
                if !doc
                    .keywords
                    .iter()
                    .any(|k| k.to_ascii_lowercase() == *kw)
                {
                    return false;
                }
            }
            matches_text_query(doc, &terms)
        })
        .collect();

    matched.sort_by(|a, b| {
        b.captured_at
            .as_deref()
            .unwrap_or("")
            .cmp(a.captured_at.as_deref().unwrap_or(""))
            .then_with(|| b.album_id.cmp(&a.album_id))
            .then_with(|| a.display_name.cmp(&b.display_name))
    });

    let total_matched = matched.len();
    let offset = query.offset.unwrap_or(0);
    let limit = query.limit.unwrap_or(200).clamp(1, 1000);
    let items: Vec<IndexedPhotoDoc> = matched.into_iter().skip(offset).take(limit).collect();

    let mut available_years: Vec<String> = years.into_iter().collect();
    available_years.sort_by(|a, b| b.cmp(a));

    Ok(SearchResponse {
        items,
        total_matched,
        indexed_count: snap.meta.indexed_photos,
        last_indexed_at: Some(snap.meta.last_indexed_at),
        available_cameras: cameras.into_iter().collect(),
        available_lenses: lenses.into_iter().collect(),
        available_keywords: keywords.into_iter().collect(),
        available_years,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::LibraryRoot;
    use crate::xmp::write_xmp_merged_metadata;

    #[tokio::test]
    async fn rebuilds_queries_and_reindexes_single_album() {
        let _env_guard = crate::config::tests::env_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let prev = std::env::var_os("ERIDANI_HOME");
        std::env::set_var("ERIDANI_HOME", tmp.path().join("home"));
        cache_db::reset_cache_handles();
        reset_search_memory_cache();

        let local_root = tmp.path().join("local");
        let alb1 = local_root.join("Personal/2026/20260821 Alps");
        std::fs::create_dir_all(&alb1).unwrap();
        std::fs::write(alb1.join("IMG_01.JPG"), b"fakejpg").unwrap();
        std::fs::write(alb1.join("IMG_01.MOV"), b"fakevideo").unwrap();
        write_xmp_merged_metadata(
            &alb1.join("IMG_01.JPG.xmp"),
            &crate::models::XmpMetadata {
                rating: Some(5),
                pick_flag: Some(PickFlag::Pick),
                keywords: vec!["Dolomites".into(), "Sunrise".into()],
                title: Some("First Light".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let alb2 = local_root.join("Personal/2025/20250410 Coast");
        std::fs::create_dir_all(&alb2).unwrap();
        std::fs::write(alb2.join("IMG_02.JPG"), b"fakejpg2").unwrap();
        write_xmp_merged_metadata(
            &alb2.join("IMG_02.JPG.xmp"),
            &crate::models::XmpMetadata {
                rating: Some(2),
                pick_flag: Some(PickFlag::None),
                keywords: vec!["Ocean".into()],
                ..Default::default()
            },
        )
        .unwrap();

        let mut cfg = crate::config::default_config();
        cfg.local_root = local_root.to_string_lossy().into_owned();
        cfg.cloud_mode = CloudMode::Local;
        cfg.cloud_local_path = tmp.path().join("cloud").to_string_lossy().into_owned();
        std::fs::create_dir_all(&cfg.cloud_local_path).unwrap();
        cfg.roots = vec![LibraryRoot {
            id: "personal".into(),
            path: "Personal".into(),
            label: "Personal".into(),
            icon: "user".into(),
            publish_by_default: true,
        }];

        let stats = rebuild_search_index(&cfg).await.unwrap();
        assert_eq!(stats.indexed_albums, 2);
        assert_eq!(stats.indexed_photos, 2);

        let r1 = query_search_index(
            &cfg,
            &SearchQuery {
                q: Some("first dolomites".into()),
                min_rating: Some(5),
                has_video: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(r1.total_matched, 1);
        assert_eq!(r1.items[0].photo_id, "IMG_01");

        // Update IMG_02 keyword and reindex only album 2
        write_xmp_merged_metadata(
            &alb2.join("IMG_02.JPG.xmp"),
            &crate::models::XmpMetadata {
                rating: Some(4),
                pick_flag: Some(PickFlag::Pick),
                keywords: vec!["Ocean".into(), "Cliff".into()],
                ..Default::default()
            },
        )
        .unwrap();
        reindex_album_in_search(&cfg, "Personal/2025/20250410 Coast").await;

        let r2 = query_search_index(
            &cfg,
            &SearchQuery {
                keyword: Some("cliff".into()),
                min_rating: Some(4),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(r2.total_matched, 1);
        assert_eq!(r2.items[0].photo_id, "IMG_02");

        reset_search_memory_cache();
        cache_db::reset_cache_handles();
        if let Some(p) = prev {
            std::env::set_var("ERIDANI_HOME", p);
        } else {
            std::env::remove_var("ERIDANI_HOME");
        }
    }
}
