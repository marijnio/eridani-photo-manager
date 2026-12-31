use crate::config::get_sync_state_db_path;
use crate::models::{AlbumSyncBaseline, AppConfig, CloudMode, FileEntryMeta, SyncBaselineFile};
use chrono::Utc;
use redb::{Database, ReadableTable, TableDefinition};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

const ALBUM_BASELINES_TABLE: TableDefinition<&str, &[u8]> =
    TableDefinition::new("album_baselines");
const MTIME_TOLERANCE_MS: f64 = 2500.0;

fn db_handles() -> &'static Mutex<HashMap<PathBuf, Arc<Database>>> {
    static HANDLES: OnceLock<Mutex<HashMap<PathBuf, Arc<Database>>>> = OnceLock::new();
    HANDLES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn open_sync_state_db() -> Option<Arc<Database>> {
    let db_path = get_sync_state_db_path();
    let mut handles = db_handles().lock().ok()?;
    if let Some(existing) = handles.get(&db_path) {
        return Some(Arc::clone(existing));
    }

    if let Some(parent) = db_path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return None;
        }
    }

    let db = match Database::create(&db_path) {
        Ok(db) => db,
        Err(_) => {
            let _ = std::fs::remove_file(&db_path);
            Database::create(&db_path).ok()?
        }
    };

    if let Ok(write_txn) = db.begin_write() {
        {
            let _ = write_txn.open_table(ALBUM_BASELINES_TABLE);
        }
        let _ = write_txn.commit();
    }

    let arc = Arc::new(db);
    handles.insert(db_path, Arc::clone(&arc));
    Some(arc)
}

pub fn reset_sync_state_handles() {
    if let Ok(mut handles) = db_handles().lock() {
        handles.clear();
    }
}

pub fn build_cloud_endpoint_key(config: &AppConfig) -> String {
    match config.cloud_mode {
        CloudMode::Local => format!("local|{}", config.cloud_local_path.trim_end_matches('/')),
        CloudMode::Rclone => format!(
            "rclone|{}",
            config.cloud_rclone_remote.trim().trim_end_matches('/')
        ),
        CloudMode::Ssh => format!(
            "ssh|{}@{}:{}|{}",
            config.cloud_ssh_user,
            config.cloud_ssh_host,
            config.cloud_ssh_port,
            config.cloud_remote_path.trim_end_matches('/')
        ),
    }
}

fn record_key(cloud_key: &str, album_id: &str) -> String {
    format!("{}::{}", cloud_key, album_id)
}

pub fn get_album_baseline(config: &AppConfig, album_id: &str) -> Option<AlbumSyncBaseline> {
    let db = open_sync_state_db()?;
    let cloud_key = build_cloud_endpoint_key(config);
    let key = record_key(&cloud_key, album_id);
    let read_txn = db.begin_read().ok()?;
    let table = read_txn.open_table(ALBUM_BASELINES_TABLE).ok()?;
    let guard = table.get(key.as_str()).ok()??;
    serde_json::from_slice(guard.value()).ok()
}

pub fn get_all_baselines_for_cloud(config: &AppConfig) -> HashMap<String, AlbumSyncBaseline> {
    let mut out = HashMap::new();
    let Some(db) = open_sync_state_db() else {
        return out;
    };
    let cloud_key = build_cloud_endpoint_key(config);
    let prefix = format!("{}::", cloud_key);
    let Ok(read_txn) = db.begin_read() else {
        return out;
    };
    let Ok(table) = read_txn.open_table(ALBUM_BASELINES_TABLE) else {
        return out;
    };
    let Ok(iter) = table.iter() else {
        return out;
    };
    for entry in iter.flatten() {
        let key = entry.0.value();
        if let Some(album_id) = key.strip_prefix(&prefix) {
            if let Ok(baseline) = serde_json::from_slice::<AlbumSyncBaseline>(entry.1.value()) {
                out.insert(album_id.to_string(), baseline);
            }
        }
    }
    out
}

pub fn save_album_baseline(
    config: &AppConfig,
    album_id: &str,
    files: HashMap<String, SyncBaselineFile>,
) {
    if files.is_empty() {
        delete_album_baseline(config, album_id);
        return;
    }
    let Some(db) = open_sync_state_db() else {
        return;
    };
    let cloud_key = build_cloud_endpoint_key(config);
    let key = record_key(&cloud_key, album_id);
    let baseline = AlbumSyncBaseline {
        album_id: album_id.to_string(),
        cloud_key,
        updated_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        files,
    };
    let Ok(bytes) = serde_json::to_vec(&baseline) else {
        return;
    };
    if let Ok(write_txn) = db.begin_write() {
        if let Ok(mut table) = write_txn.open_table(ALBUM_BASELINES_TABLE) {
            let _ = table.insert(key.as_str(), bytes.as_slice());
        }
        let _ = write_txn.commit();
    }
}

pub fn delete_album_baseline(config: &AppConfig, album_id: &str) {
    let Some(db) = open_sync_state_db() else {
        return;
    };
    let cloud_key = build_cloud_endpoint_key(config);
    let key = record_key(&cloud_key, album_id);
    if let Ok(write_txn) = db.begin_write() {
        if let Ok(mut table) = write_txn.open_table(ALBUM_BASELINES_TABLE) {
            let _ = table.remove(key.as_str());
        }
        let _ = write_txn.commit();
    }
}

pub fn rename_album_baseline(config: &AppConfig, old_album_id: &str, new_album_id: &str) {
    if old_album_id == new_album_id {
        return;
    }
    let Some(mut baseline) = get_album_baseline(config, old_album_id) else {
        return;
    };
    let Some(db) = open_sync_state_db() else {
        return;
    };
    let cloud_key = build_cloud_endpoint_key(config);
    let old_key = record_key(&cloud_key, old_album_id);
    let new_key = record_key(&cloud_key, new_album_id);
    baseline.album_id = new_album_id.to_string();
    let Ok(bytes) = serde_json::to_vec(&baseline) else {
        return;
    };
    if let Ok(write_txn) = db.begin_write() {
        if let Ok(mut table) = write_txn.open_table(ALBUM_BASELINES_TABLE) {
            let _ = table.remove(old_key.as_str());
            let _ = table.insert(new_key.as_str(), bytes.as_slice());
        }
        let _ = write_txn.commit();
    }
}

/// Updates the 3-way baseline for an album after a sync/resolution pass:
/// - Files matching on both sides update their baseline entry.
/// - Files absent from both sides are pruned from the baseline.
/// - Files still divergent or skipped preserve their prior baseline entry.
pub fn record_synced_album_baseline(
    config: &AppConfig,
    album_id: &str,
    local_files: &[FileEntryMeta],
    cloud_files: &[FileEntryMeta],
) {
    let prev_files = get_album_baseline(config, album_id)
        .map(|b| b.files)
        .unwrap_or_default();

    let local_map: HashMap<&str, &FileEntryMeta> =
        local_files.iter().map(|f| (f.name.as_str(), f)).collect();
    let cloud_map: HashMap<&str, &FileEntryMeta> =
        cloud_files.iter().map(|f| (f.name.as_str(), f)).collect();

    let mut all_names: HashSet<&str> = HashSet::new();
    all_names.extend(prev_files.keys().map(|s| s.as_str()));
    all_names.extend(local_map.keys().copied());
    all_names.extend(cloud_map.keys().copied());

    let mut next_files: HashMap<String, SyncBaselineFile> = HashMap::new();
    for name in all_names {
        match (local_map.get(name), cloud_map.get(name)) {
            (Some(lf), Some(cf))
                if lf.size == cf.size && (lf.mtime_ms - cf.mtime_ms).abs() <= MTIME_TOLERANCE_MS =>
            {
                next_files.insert(
                    name.to_string(),
                    SyncBaselineFile {
                        size: lf.size,
                        local_mtime_ms: lf.mtime_ms,
                        cloud_mtime_ms: cf.mtime_ms,
                        content_sha256: None,
                    },
                );
            }
            (None, None) => {
                // Removed on both sides: drop from baseline.
            }
            _ => {
                // Still divergent or skipped: keep previous baseline if present.
                if let Some(old) = prev_files.get(name) {
                    next_files.insert(name.to_string(), old.clone());
                }
            }
        }
    }

    save_album_baseline(config, album_id, next_files);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_config;
    use crate::models::FileKind;

    fn mk_file(name: &str, size: u64, mtime_ms: f64) -> FileEntryMeta {
        FileEntryMeta {
            name: name.to_string(),
            size,
            mtime_ms,
            kind: FileKind::Jpeg,
        }
    }

    #[test]
    fn isolates_baselines_by_cloud_endpoint_and_updates_incrementally() {
        let _env_guard = crate::config::tests::env_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let prev = std::env::var("ERIDANI_HOME").ok();
        std::env::set_var("ERIDANI_HOME", tmp.path());
        reset_sync_state_handles();

        let mut cfg_local = default_config();
        cfg_local.cloud_mode = CloudMode::Local;
        cfg_local.cloud_local_path = "/tmp/cloud-a".to_string();

        let mut cfg_ssh = default_config();
        cfg_ssh.cloud_mode = CloudMode::Ssh;
        cfg_ssh.cloud_ssh_host = "cloud.local".to_string();
        cfg_ssh.cloud_ssh_user = "user".to_string();
        cfg_ssh.cloud_remote_path = "/srv/PhotoArchive".to_string();

        let album_id = "Personal/2026/20260101 Test";
        let local_v1 = vec![
            mk_file("A.JPG", 100, 1000.0),
            mk_file("B.JPG", 200, 2000.0),
            mk_file("C.JPG", 300, 3000.0),
        ];
        let cloud_v1 = vec![
            mk_file("A.JPG", 100, 1500.0),
            mk_file("B.JPG", 200, 2200.0),
            mk_file("C.JPG", 300, 3100.0),
        ];

        record_synced_album_baseline(&cfg_local, album_id, &local_v1, &cloud_v1);

        // Endpoint isolation
        let loaded_local = get_album_baseline(&cfg_local, album_id).unwrap();
        assert_eq!(loaded_local.files.len(), 3);
        assert!(get_album_baseline(&cfg_ssh, album_id).is_none());

        let all_local = get_all_baselines_for_cloud(&cfg_local);
        assert!(all_local.contains_key(album_id));
        assert!(get_all_baselines_for_cloud(&cfg_ssh).is_empty());

        // B.JPG diverged (skipped), C.JPG removed on both sides, A.JPG updated on both sides identically
        let local_v2 = vec![mk_file("A.JPG", 120, 5000.0), mk_file("B.JPG", 210, 6000.0)];
        let cloud_v2 = vec![mk_file("A.JPG", 120, 5200.0), mk_file("B.JPG", 220, 7000.0)];
        record_synced_album_baseline(&cfg_local, album_id, &local_v2, &cloud_v2);

        let after = get_album_baseline(&cfg_local, album_id).unwrap();
        assert_eq!(after.files.len(), 2);
        assert_eq!(after.files["A.JPG"].size, 120);
        assert_eq!(after.files["A.JPG"].local_mtime_ms, 5000.0);
        assert_eq!(after.files["A.JPG"].cloud_mtime_ms, 5200.0);
        // B.JPG retained its prior baseline
        assert_eq!(after.files["B.JPG"].size, 200);
        assert_eq!(after.files["B.JPG"].local_mtime_ms, 2000.0);
        assert!(!after.files.contains_key("C.JPG"));

        // Verify canonical baseline JSON deserializes cleanly
        let canonical_json = r#"{"albumId":"Personal/2026/20260101 Test","cloudKey":"local|/tmp/cloud-a","updatedAt":"2026-01-01T00:00:00.000Z","files":{"A.JPG":{"size":1,"localMtimeMs":1.0,"cloudMtimeMs":2.0}}}"#;
        let parsed: AlbumSyncBaseline = serde_json::from_str(canonical_json).unwrap();
        assert_eq!(parsed.cloud_key, "local|/tmp/cloud-a");
        assert_eq!(parsed.files["A.JPG"].cloud_mtime_ms, 2.0);

        delete_album_baseline(&cfg_local, album_id);
        assert!(get_album_baseline(&cfg_local, album_id).is_none());

        reset_sync_state_handles();
        if let Some(p) = prev {
            std::env::set_var("ERIDANI_HOME", p);
        } else {
            std::env::remove_var("ERIDANI_HOME");
        }
    }
}
