use crate::config::load_config;
use crate::devices::list_ingest_devices;
use crate::events::{emit_library_changed, global_event_hub, ServerEvent};
use crate::scanner::invalidate_nas_scan_cache;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::{mpsc, Notify};

fn config_reload_notify() -> &'static Arc<Notify> {
    static NOTIFY: OnceLock<Arc<Notify>> = OnceLock::new();
    NOTIFY.get_or_init(|| Arc::new(Notify::new()))
}

pub fn notify_config_reloaded() {
    config_reload_notify().notify_waiters();
}

fn should_ignore_path(path: &Path) -> bool {
    for comp in path.components() {
        let name = comp.as_os_str().to_string_lossy();
        if name == "@eaDir"
            || name == ".DS_Store"
            || name == "Thumbs.db"
            || name == "desktop.ini"
            || name.starts_with("._")
            || name.contains(".tmp.")
        {
            return true;
        }
    }
    false
}

fn infer_album_id_from_path(root: &Path, changed: &Path) -> Option<String> {
    let rel = changed.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .take(3)
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts.len() == 3 && parts[1].len() == 4 && parts[1].chars().all(|c| c.is_ascii_digit()) {
        Some(format!("{}/{}/{}", parts[0], parts[1], parts[2]))
    } else {
        None
    }
}

fn create_fs_watcher(
    local_root: PathBuf,
    mount_dirs: Vec<PathBuf>,
    fs_tx: mpsc::UnboundedSender<PathBuf>,
    dev_tx: mpsc::UnboundedSender<()>,
) -> Option<RecommendedWatcher> {
    let local_for_cb = local_root.clone();
    let mount_for_cb = mount_dirs.clone();
    let mut watcher =
        notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
            let Ok(event) = res else {
                return;
            };
            if matches!(event.kind, notify::EventKind::Access(_)) {
                return;
            }
            for p in event.paths {
                if should_ignore_path(&p) {
                    continue;
                }
                if p.starts_with(&local_for_cb) {
                    let _ = fs_tx.send(p);
                } else if mount_for_cb.iter().any(|m| p.starts_with(m)) {
                    let _ = dev_tx.send(());
                }
            }
        })
        .ok()?;

    if local_root.is_dir() {
        let _ = watcher.watch(&local_root, RecursiveMode::Recursive);
    }
    for m in mount_dirs {
        if m.is_dir() {
            let _ = watcher.watch(&m, RecursiveMode::NonRecursive);
        }
    }
    Some(watcher)
}

fn device_mount_watch_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/Volumes"));
    }
    #[cfg(target_os = "linux")]
    {
        dirs.push(PathBuf::from("/media"));
        dirs.push(PathBuf::from("/run/media"));
        if let Ok(user) = std::env::var("USER") {
            dirs.push(PathBuf::from(format!("/media/{}", user)));
            dirs.push(PathBuf::from(format!("/run/media/{}", user)));
        }
    }
    dirs
}

pub fn start_background_watchers() -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let (fs_tx, mut fs_rx) = mpsc::unbounded_channel::<PathBuf>();
        let (dev_tx, mut dev_rx) = mpsc::unbounded_channel::<()>();
        let reload = Arc::clone(config_reload_notify());

        let mut cfg = load_config();
        let mut local_root = PathBuf::from(&cfg.local_root);
        let mount_dirs = device_mount_watch_dirs();
        let mut _watcher = create_fs_watcher(
            local_root.clone(),
            mount_dirs.clone(),
            fs_tx.clone(),
            dev_tx.clone(),
        );

        let mut last_devices_sig: Vec<(String, String)> = list_ingest_devices(&cfg)
            .into_iter()
            .map(|d| (d.id, d.mount_path))
            .collect();
        last_devices_sig.sort();

        let mut device_tick = tokio::time::interval(Duration::from_secs(3));
        device_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let mut pending_album: Option<Option<String>> = None;
        let debounce = tokio::time::sleep(Duration::from_secs(3600));
        tokio::pin!(debounce);

        loop {
            tokio::select! {
                _ = reload.notified() => {
                    cfg = load_config();
                    local_root = PathBuf::from(&cfg.local_root);
                    _watcher = create_fs_watcher(
                        local_root.clone(),
                        mount_dirs.clone(),
                        fs_tx.clone(),
                        dev_tx.clone(),
                    );
                }
                Some(path) = fs_rx.recv() => {
                    let album_id = infer_album_id_from_path(&local_root, &path);
                    pending_album = match pending_album.take() {
                        None => Some(album_id),
                        Some(existing) if existing == album_id => Some(existing),
                        Some(_) => Some(None),
                    };
                    debounce.as_mut().reset(tokio::time::Instant::now() + Duration::from_millis(350));
                }
                () = &mut debounce, if pending_album.is_some() => {
                    let album_id = pending_album.take().flatten();
                    invalidate_nas_scan_cache();
                    emit_library_changed("fs_change", album_id);
                }
                Some(()) = dev_rx.recv() => {
                    let next_devices = list_ingest_devices(&cfg);
                    let mut next_sig: Vec<(String, String)> = next_devices
                        .iter()
                        .map(|d| (d.id.clone(), d.mount_path.clone()))
                        .collect();
                    next_sig.sort();
                    if next_sig != last_devices_sig {
                        last_devices_sig = next_sig;
                        global_event_hub().publish(ServerEvent::DevicesChanged { devices: next_devices });
                    }
                }
                _ = device_tick.tick() => {
                    let next_devices = list_ingest_devices(&cfg);
                    let mut next_sig: Vec<(String, String)> = next_devices
                        .iter()
                        .map(|d| (d.id.clone(), d.mount_path.clone()))
                        .collect();
                    next_sig.sort();
                    if next_sig != last_devices_sig {
                        last_devices_sig = next_sig;
                        global_event_hub().publish(ServerEvent::DevicesChanged { devices: next_devices });
                    }
                }
            }
        }
    })
}
