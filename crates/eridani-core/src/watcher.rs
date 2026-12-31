use crate::config::{is_single_root_mode, load_config, validate_album_id};
use crate::devices::list_ingest_devices;
use crate::editors::{check_editor_cli, is_edit_sidecar_filename};
use crate::events::{emit_library_changed, global_event_hub, ServerEvent};
use crate::models::{AutoWarmEditsMode, EditorKind, FolderRulesConfig, LibraryRoot};
use crate::scanner::{
    classify_subfolder, extract_logical_stem_with_custom, invalidate_cloud_scan_cache,
    resolve_photo_edit_pair_fast, SubfolderRole,
};
use crate::thumbnails::schedule_sidecar_edit_warm;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashMap;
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
        if name == ".eridani"
            || name == "@eaDir"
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

fn infer_album_id_from_path(
    root: &Path,
    changed: &Path,
    roots: &[LibraryRoot],
    rules: &FolderRulesConfig,
) -> Option<String> {
    let rel = changed.strip_prefix(root).ok()?;
    let mut parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts.is_empty() {
        return None;
    }
    let looks_like_file = changed.is_file()
        || (!changed.is_dir()
            && parts
                .last()
                .map(|p| Path::new(p).extension().is_some())
                .unwrap_or(false));
    if looks_like_file {
        parts.pop();
    }
    if parts.is_empty() {
        return None;
    }

    for seg in &parts {
        if classify_subfolder(seg, rules) == SubfolderRole::Ignored {
            return None;
        }
    }

    let min_album_segments = if is_single_root_mode(roots) { 1 } else { 2 };
    if parts.len() > min_album_segments {
        if let Some(export_idx) = (min_album_segments..parts.len())
            .find(|&i| classify_subfolder(&parts[i], rules) == SubfolderRole::Export)
        {
            parts.truncate(export_idx);
        } else if parts
            .last()
            .map(|p| classify_subfolder(p, rules) == SubfolderRole::Source)
            .unwrap_or(false)
        {
            parts.pop();
        }
    }
    if parts.is_empty() {
        return None;
    }
    let candidate = parts.join("/");
    validate_album_id(&candidate).ok().map(|p| p.normalized_id)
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

        let mut pending_sidecars: HashMap<PathBuf, tokio::time::Instant> = HashMap::new();
        let sidecar_debounce = tokio::time::sleep(Duration::from_secs(3600));
        tokio::pin!(sidecar_debounce);

        loop {
            tokio::select! {
                _ = reload.notified() => {
                    cfg = load_config();
                    local_root = PathBuf::from(&cfg.local_root);
                    pending_sidecars.clear();
                    _watcher = create_fs_watcher(
                        local_root.clone(),
                        mount_dirs.clone(),
                        fs_tx.clone(),
                        dev_tx.clone(),
                    );
                }
                Some(path) = fs_rx.recv() => {
                    let album_id = infer_album_id_from_path(&local_root, &path, &cfg.roots, &cfg.folder_rules);
                    pending_album = match pending_album.take() {
                        None => Some(album_id),
                        Some(existing) if existing == album_id => Some(existing),
                        Some(_) => Some(None),
                    };
                    debounce.as_mut().reset(tokio::time::Instant::now() + Duration::from_millis(350));

                    if cfg.auto_warm_edited_previews != AutoWarmEditsMode::Off {
                        let fname = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("");
                        let is_sidecar = is_edit_sidecar_filename(fname, &cfg.editor.sidecar_extensions)
                            || (cfg.editor.kind == EditorKind::Darktable
                                && fname.to_ascii_lowercase().ends_with(".xmp"));
                        if is_sidecar {
                            let deadline = tokio::time::Instant::now() + Duration::from_millis(1500);
                            pending_sidecars.insert(path, deadline);
                            if let Some(earliest) = pending_sidecars.values().copied().min() {
                                sidecar_debounce.as_mut().reset(earliest);
                            }
                        }
                    }
                }
                () = &mut debounce, if pending_album.is_some() => {
                    let album_id = pending_album.take().flatten();
                    invalidate_cloud_scan_cache();
                    emit_library_changed("fs_change", album_id);
                }
                () = &mut sidecar_debounce, if !pending_sidecars.is_empty() => {
                    let now = tokio::time::Instant::now();
                    let ready: Vec<PathBuf> = pending_sidecars
                        .iter()
                        .filter_map(|(p, &due)| (due <= now).then(|| p.clone()))
                        .collect();
                    for p in &ready {
                        pending_sidecars.remove(p);
                    }
                    if let Some(earliest) = pending_sidecars.values().copied().min() {
                        sidecar_debounce.as_mut().reset(earliest);
                    }
                    let cli = check_editor_cli(&cfg.editor);
                    if cli.supports_headless_render && cli.available && cfg.auto_warm_edited_previews != AutoWarmEditsMode::Off {
                        for sc_path in ready {
                            if !sc_path.is_file() {
                                continue;
                            }
                            let Some(album_id) = infer_album_id_from_path(&local_root, &sc_path, &cfg.roots, &cfg.folder_rules) else {
                                continue;
                            };
                            let fname = sc_path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("");
                            let photo_id = extract_logical_stem_with_custom(fname, &cfg.editor.sidecar_extensions);
                            let cfg_c = cfg.clone();
                            tokio::spawn(async move {
                                let cfg_for_resolve = cfg_c.clone();
                                let alb_for_resolve = album_id.clone();
                                let pid_for_resolve = photo_id.clone();
                                if let Ok(Ok(Some((src_path, sidecar_path)))) =
                                    tokio::task::spawn_blocking(move || {
                                        resolve_photo_edit_pair_fast(
                                            &cfg_for_resolve,
                                            &alb_for_resolve,
                                            &pid_for_resolve,
                                        )
                                    })
                                    .await
                                {
                                    schedule_sidecar_edit_warm(
                                        cfg_c,
                                        album_id,
                                        photo_id,
                                        src_path,
                                        sidecar_path,
                                    );
                                }
                            });
                        }
                    }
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
