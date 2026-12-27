use crate::config::get_cache_dir;
use redb::{Database, TableDefinition};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

const EXIF_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("exif_summaries");
const ALBUM_COVERS_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("album_covers");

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
