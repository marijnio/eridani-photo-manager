use crate::config::get_cache_dir;
use anyhow::Result;
use redb::{Database, ReadableTable, TableDefinition};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

const EXIF_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("exif_summaries");
const ALBUM_COVERS_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("album_covers");
const PHOTO_PROXIES_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("photo_proxies");
const OFFLINE_PHOTO_META_TABLE: TableDefinition<&str, &[u8]> =
    TableDefinition::new("offline_photo_meta");
const SEARCH_INDEX_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("search_index");
const CONTENT_HASHES_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("content_hashes");
const AF_POINTS_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("af_points");
const SEARCH_META_KEY: &str = "__meta__";

fn db_handles() -> &'static Mutex<HashMap<PathBuf, Arc<Database>>> {
    static HANDLES: OnceLock<Mutex<HashMap<PathBuf, Arc<Database>>>> = OnceLock::new();
    HANDLES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn open_cache_db() -> Option<Arc<Database>> {
    let dir = get_cache_dir();
    let db_path = dir.join("eridani-cache.redb");

    let mut handles = db_handles().lock().ok()?;
    if let Some(existing) = handles.get(&db_path) {
        return Some(Arc::clone(existing));
    }

    if std::fs::create_dir_all(&dir).is_err() {
        return None;
    }

    let db = match Database::create(&db_path) {
        Ok(db) => db,
        Err(_) => {
            // If cache file is corrupted, rebuild cleanly from scratch.
            let _ = std::fs::remove_file(&db_path);
            Database::create(&db_path).ok()?
        }
    };

    // Ensure tables exist so read transactions succeed immediately.
    if let Ok(write_txn) = db.begin_write() {
        {
            let _ = write_txn.open_table(EXIF_TABLE);
            let _ = write_txn.open_table(ALBUM_COVERS_TABLE);
            let _ = write_txn.open_table(PHOTO_PROXIES_TABLE);
            let _ = write_txn.open_table(OFFLINE_PHOTO_META_TABLE);
            let _ = write_txn.open_table(SEARCH_INDEX_TABLE);
            let _ = write_txn.open_table(CONTENT_HASHES_TABLE);
            let _ = write_txn.open_table(AF_POINTS_TABLE);
        }
        let _ = write_txn.commit();
    }

    let arc = Arc::new(db);
    handles.insert(db_path, Arc::clone(&arc));
    Some(arc)
}

pub fn reset_cache_handles() {
    if let Ok(mut handles) = db_handles().lock() {
        handles.clear();
    }
}

pub fn get_exif_entry(path_key: &str) -> Option<Vec<u8>> {
    let db = open_cache_db()?;
    let read_txn = db.begin_read().ok()?;
    let table = read_txn.open_table(EXIF_TABLE).ok()?;
    let guard = table.get(path_key).ok()??;
    Some(guard.value().to_vec())
}

pub fn put_exif_entry(path_key: &str, value: &[u8]) {
    let Some(db) = open_cache_db() else {
        return;
    };
    if let Ok(write_txn) = db.begin_write() {
        if let Ok(mut table) = write_txn.open_table(EXIF_TABLE) {
            let _ = table.insert(path_key, value);
        }
        let _ = write_txn.commit();
    }
}

fn cover_key(album_id: &str, index: usize) -> String {
    format!("{}#{}", album_id, index)
}

pub fn get_album_cover(album_id: &str, index: usize) -> Option<Vec<u8>> {
    let db = open_cache_db()?;
    let read_txn = db.begin_read().ok()?;
    let table = read_txn.open_table(ALBUM_COVERS_TABLE).ok()?;
    let key = cover_key(album_id, index);
    let guard = table.get(key.as_str()).ok()??;
    Some(guard.value().to_vec())
}

pub fn put_album_cover(album_id: &str, index: usize, webp_bytes: &[u8]) {
    let Some(db) = open_cache_db() else {
        return;
    };
    let key = cover_key(album_id, index);
    if let Ok(write_txn) = db.begin_write() {
        if let Ok(mut table) = write_txn.open_table(ALBUM_COVERS_TABLE) {
            let _ = table.insert(key.as_str(), webp_bytes);
        }
        let _ = write_txn.commit();
    }
}

pub fn list_album_cover_indices(album_id: &str) -> Vec<usize> {
    let Some(db) = open_cache_db() else {
        return Vec::new();
    };
    let Ok(read_txn) = db.begin_read() else {
        return Vec::new();
    };
    let Ok(table) = read_txn.open_table(ALBUM_COVERS_TABLE) else {
        return Vec::new();
    };
    let mut indices = Vec::new();
    for idx in 0..3 {
        let key = cover_key(album_id, idx);
        if matches!(table.get(key.as_str()), Ok(Some(_))) {
            indices.push(idx);
        }
    }
    indices
}

pub fn photo_proxy_key(album_id: &str, photo_id: &str, variant: &str) -> String {
    format!("{}#{}#{}", album_id, photo_id, variant)
}

pub fn offline_photo_meta_key(album_id: &str, photo_id: &str) -> String {
    format!("{}#{}", album_id, photo_id)
}

pub fn get_photo_proxy(album_id: &str, photo_id: &str, variant: &str) -> Option<Vec<u8>> {
    let db = open_cache_db()?;
    let read_txn = db.begin_read().ok()?;
    let table = read_txn.open_table(PHOTO_PROXIES_TABLE).ok()?;
    let key = photo_proxy_key(album_id, photo_id, variant);
    let guard = table.get(key.as_str()).ok()??;
    Some(guard.value().to_vec())
}

pub fn has_photo_proxy(album_id: &str, photo_id: &str, variant: &str) -> bool {
    let Some(db) = open_cache_db() else {
        return false;
    };
    let Ok(read_txn) = db.begin_read() else {
        return false;
    };
    let Ok(table) = read_txn.open_table(PHOTO_PROXIES_TABLE) else {
        return false;
    };
    let key = photo_proxy_key(album_id, photo_id, variant);
    matches!(table.get(key.as_str()), Ok(Some(_)))
}

pub fn put_photo_proxies_batch(entries: &[(String, Vec<u8>)], metas: &[(String, Vec<u8>)]) {
    if entries.is_empty() && metas.is_empty() {
        return;
    }
    let Some(db) = open_cache_db() else {
        return;
    };
    if let Ok(write_txn) = db.begin_write() {
        if !entries.is_empty() {
            if let Ok(mut table) = write_txn.open_table(PHOTO_PROXIES_TABLE) {
                for (k, v) in entries {
                    let _ = table.insert(k.as_str(), v.as_slice());
                }
            }
        }
        if !metas.is_empty() {
            if let Ok(mut table) = write_txn.open_table(OFFLINE_PHOTO_META_TABLE) {
                for (k, v) in metas {
                    let _ = table.insert(k.as_str(), v.as_slice());
                }
            }
        }
        let _ = write_txn.commit();
    }
}

pub fn get_offline_photo_meta(album_id: &str, photo_id: &str) -> Option<Vec<u8>> {
    let db = open_cache_db()?;
    let read_txn = db.begin_read().ok()?;
    let table = read_txn.open_table(OFFLINE_PHOTO_META_TABLE).ok()?;
    let key = offline_photo_meta_key(album_id, photo_id);
    let guard = table.get(key.as_str()).ok()??;
    Some(guard.value().to_vec())
}

pub fn replace_search_index(entries: &[(String, Vec<u8>)], meta_json: &[u8]) -> Result<()> {
    let Some(db) = open_cache_db() else {
        anyhow::bail!("Could not open cache database");
    };
    let write_txn = db.begin_write()?;
    {
        let _ = write_txn.delete_table(SEARCH_INDEX_TABLE);
        let mut table = write_txn.open_table(SEARCH_INDEX_TABLE)?;
        table.insert(SEARCH_META_KEY, meta_json)?;
        for (k, v) in entries {
            table.insert(k.as_str(), v.as_slice())?;
        }
    }
    write_txn.commit()?;
    Ok(())
}

pub fn replace_search_index_album(
    album_id: &str,
    entries: &[(String, Vec<u8>)],
    meta_json: Option<&[u8]>,
) -> Result<()> {
    let Some(db) = open_cache_db() else {
        anyhow::bail!("Could not open cache database");
    };
    let prefix = format!("{}#", album_id);
    let write_txn = db.begin_write()?;
    {
        let mut table = write_txn.open_table(SEARCH_INDEX_TABLE)?;
        let keys_to_remove: Vec<String> = {
            let iter = table.iter()?;
            iter.filter_map(|item| {
                let (k, _) = item.ok()?;
                let s = k.value();
                if s.starts_with(&prefix) {
                    Some(s.to_string())
                } else {
                    None
                }
            })
            .collect()
        };
        for key in keys_to_remove {
            let _ = table.remove(key.as_str());
        }
        for (k, v) in entries {
            table.insert(k.as_str(), v.as_slice())?;
        }
        if let Some(meta) = meta_json {
            table.insert(SEARCH_META_KEY, meta)?;
        }
    }
    write_txn.commit()?;
    Ok(())
}

pub fn load_all_search_index() -> (Option<Vec<u8>>, Vec<Vec<u8>>) {
    let Some(db) = open_cache_db() else {
        return (None, Vec::new());
    };
    let Ok(read_txn) = db.begin_read() else {
        return (None, Vec::new());
    };
    let Ok(table) = read_txn.open_table(SEARCH_INDEX_TABLE) else {
        return (None, Vec::new());
    };
    let mut meta: Option<Vec<u8>> = None;
    let mut docs = Vec::new();
    if let Ok(iter) = table.iter() {
        for item in iter.flatten() {
            let (k, v) = item;
            if k.value() == SEARCH_META_KEY {
                meta = Some(v.value().to_vec());
            } else {
                docs.push(v.value().to_vec());
            }
        }
    }
    (meta, docs)
}

pub fn get_content_hash_album(sig_key: &str) -> Option<String> {
    let db = open_cache_db()?;
    let read_txn = db.begin_read().ok()?;
    let table = read_txn.open_table(CONTENT_HASHES_TABLE).ok()?;
    let guard = table.get(sig_key).ok()??;
    String::from_utf8(guard.value().to_vec()).ok()
}

pub fn put_content_hashes_batch(entries: &[(String, String)]) {
    if entries.is_empty() {
        return;
    }
    let Some(db) = open_cache_db() else {
        return;
    };
    if let Ok(write_txn) = db.begin_write() {
        if let Ok(mut table) = write_txn.open_table(CONTENT_HASHES_TABLE) {
            for (k, v) in entries {
                let _ = table.insert(k.as_str(), v.as_bytes());
            }
        }
        let _ = write_txn.commit();
    }
}

pub fn load_all_content_hashes() -> Vec<(String, String)> {
    let Some(db) = open_cache_db() else {
        return Vec::new();
    };
    let Ok(read_txn) = db.begin_read() else {
        return Vec::new();
    };
    let Ok(table) = read_txn.open_table(CONTENT_HASHES_TABLE) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Ok(iter) = table.iter() {
        for item in iter.flatten() {
            let (k, v) = item;
            if let Ok(val) = std::str::from_utf8(v.value()) {
                out.push((k.value().to_string(), val.to_string()));
            }
        }
    }
    out
}

pub fn get_af_points_entry(path_key: &str) -> Option<Vec<u8>> {
    let db = open_cache_db()?;
    let read_txn = db.begin_read().ok()?;
    let table = read_txn.open_table(AF_POINTS_TABLE).ok()?;
    let guard = table.get(path_key).ok()??;
    Some(guard.value().to_vec())
}

pub fn put_af_points_entry(path_key: &str, value: &[u8]) {
    let Some(db) = open_cache_db() else {
        return;
    };
    if let Ok(write_txn) = db.begin_write() {
        if let Ok(mut table) = write_txn.open_table(AF_POINTS_TABLE) {
            let _ = table.insert(path_key, value);
        }
        let _ = write_txn.commit();
    }
}
