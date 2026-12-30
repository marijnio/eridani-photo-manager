use crate::config::{
    match_album_root, resolve_album_path, resolve_safe_album_file, validate_album_id,
};
use crate::events::{global_event_hub, JobLogEntry, ServerEvent};
use crate::models::{
    AlbumSyncComparison, AlbumSyncStatus, AppConfig, CloudConnectionStatus, CloudMode, SyncAction,
    SyncDiffItem, SyncDiffResult, SyncDirection, SyncJobAction, SyncJobResult, SyncJobStatus,
    SyncResolutionAction, SyncResolveRequest,
};
use crate::scanner::{
    build_cloud_remote_spec, build_ssh_rsh_arg, classify_subfolder, get_cached_cloud_scan,
    invalidate_cloud_scan_cache, is_file_in_export_subfolder, is_ignored_filename,
    scan_directory_files_with_rules, SubfolderRole,
};
use crate::sync_compare::{
    compare_album, diff_xmp_contents, fetch_cloud_file_to_staging, read_cloud_file_bytes,
};
use crate::sync_state::{delete_album_baseline, record_synced_album_baseline};
use crate::xmp::write_xmp_merged_metadata;
use anyhow::Result;
use chrono::Utc;
use regex::Regex;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use uuid::Uuid;

const COMMON_EXCLUDES: &[&str] = &[
    "--exclude=.DS_Store",
    "--exclude=@eaDir",
    "--exclude=._*",
    "--exclude=Thumbs.db",
];

fn jobs_store() -> &'static Mutex<Vec<SyncJobResult>> {
    static STORE: OnceLock<Mutex<Vec<SyncJobResult>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(Vec::new()))
}

fn record_job(job: &SyncJobResult) {
    if let Ok(mut list) = jobs_store().lock() {
        list.insert(0, job.clone());
        list.truncate(50);
    }
}

pub fn list_recent_sync_jobs() -> Vec<SyncJobResult> {
    jobs_store()
        .lock()
        .map(|l| l.clone())
        .unwrap_or_default()
}

pub fn clear_recent_sync_jobs() {
    if let Ok(mut list) = jobs_store().lock() {
        list.clear();
    }
}

pub fn shell_single_quote(input: &str) -> String {
    format!("'{}'", input.replace('\'', "'\\''"))
}

pub async fn test_cloud_connection(config: &AppConfig) -> CloudConnectionStatus {
    if config.cloud_mode == CloudMode::Rclone {
        return crate::rclone::test_rclone_connection(config).await;
    }

    let started = Instant::now();
    let checked_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

    let rsync_ver = match tokio::time::timeout(
        Duration::from_secs(4),
        Command::new("rsync").arg("--version").output(),
    )
    .await
    {
        Ok(Ok(out)) if out.status.success() => String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .map(|s| s.trim().to_string()),
        _ => {
            return CloudConnectionStatus {
                mode: config.cloud_mode,
                reachable: false,
                message: "rsync binary was not found on PATH.".to_string(),
                latency_ms: None,
                rsync_version: None,
                rclone_version: None,
                checked_at,
            };
        }
    };

    if config.cloud_mode == CloudMode::Local {
        if config.cloud_local_path.trim().is_empty() {
            return CloudConnectionStatus {
                mode: CloudMode::Local,
                reachable: false,
                message: "Cloud folder path is not set.".to_string(),
                latency_ms: None,
                rsync_version: rsync_ver,
                rclone_version: None,
                checked_at,
            };
        }
        let p = Path::new(&config.cloud_local_path);
        if !p.exists() {
            return CloudConnectionStatus {
                mode: CloudMode::Local,
                reachable: false,
                message: format!("Path does not exist or is unmounted: {}", config.cloud_local_path),
                latency_ms: None,
                rsync_version: rsync_ver,
                rclone_version: None,
                checked_at,
            };
        }
        if !p.is_dir() {
            return CloudConnectionStatus {
                mode: CloudMode::Local,
                reachable: false,
                message: format!("Path is not a directory: {}", config.cloud_local_path),
                latency_ms: None,
                rsync_version: rsync_ver,
                rclone_version: None,
                checked_at,
            };
        }
        return CloudConnectionStatus {
            mode: CloudMode::Local,
            reachable: true,
            message: format!("Connected to cloud folder ({})", config.cloud_local_path),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            rsync_version: rsync_ver,
            rclone_version: None,
            checked_at,
        };
    }

    if config.cloud_ssh_host.trim().is_empty() || config.cloud_remote_path.trim().is_empty() {
        return CloudConnectionStatus {
            mode: CloudMode::Ssh,
            reachable: false,
            message: "Enter your remote server hostname/IP and cloud archive path.".to_string(),
            latency_ms: None,
            rsync_version: rsync_ver,
            rclone_version: None,
            checked_at,
        };
    }

    let mut args = vec![
        "-p".to_string(),
        config.cloud_ssh_port.to_string(),
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "ConnectTimeout=6".to_string(),
    ];
    if !config.cloud_ssh_key_path.trim().is_empty() {
        args.push("-i".to_string());
        args.push(config.cloud_ssh_key_path.clone());
    }
    let target = if config.cloud_ssh_user.trim().is_empty() {
        config.cloud_ssh_host.clone()
    } else {
        format!("{}@{}", config.cloud_ssh_user, config.cloud_ssh_host)
    };
    let remote_cmd = format!(
        "test -d {} && which rsync",
        shell_single_quote(&config.cloud_remote_path)
    );
    args.push(target.clone());
    args.push(remote_cmd);

    match tokio::time::timeout(
        Duration::from_secs(8),
        Command::new("ssh").args(&args).output(),
    )
    .await
    {
        Ok(Ok(out)) if out.status.success() => CloudConnectionStatus {
            mode: CloudMode::Ssh,
            reachable: true,
            message: format!(
                "Connected to {}:{} over SSH + rsync",
                target, config.cloud_remote_path
            ),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            rsync_version: rsync_ver,
            rclone_version: None,
            checked_at,
        },
        Ok(Ok(out)) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            CloudConnectionStatus {
                mode: CloudMode::Ssh,
                reachable: false,
                message: format!("SSH connection failed: {}", err),
                latency_ms: Some(started.elapsed().as_millis() as u64),
                rsync_version: rsync_ver,
                rclone_version: None,
                checked_at,
            }
        }
        Ok(Err(err)) => CloudConnectionStatus {
            mode: CloudMode::Ssh,
            reachable: false,
            message: format!("SSH connection failed: {}", err),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            rsync_version: rsync_ver,
            rclone_version: None,
            checked_at,
        },
        Err(_) => CloudConnectionStatus {
            mode: CloudMode::Ssh,
            reachable: false,
            message: "SSH connection timed out.".to_string(),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            rsync_version: rsync_ver,
            rclone_version: None,
            checked_at,
        },
    }
}

pub fn parse_rsync_itemized_output(stdout: &str, direction: SyncDirection) -> Vec<SyncDiffItem> {
    static RE_WITH_SIZE: OnceLock<Regex> = OnceLock::new();
    static RE_LEGACY: OnceLock<Regex> = OnceLock::new();
    let re_with_size = RE_WITH_SIZE
        .get_or_init(|| Regex::new(r"^([<>ch.*][fdLDS][.+a-zA-Z?]{7,9})\s+(\d+)\s+(.+)$").unwrap());
    let re_legacy =
        RE_LEGACY.get_or_init(|| Regex::new(r"^([<>ch.*][fdLDS][.+a-zA-Z?]{7,9})\s+(.+)$").unwrap());
    let mut items = Vec::new();

    for raw_line in stdout.lines() {
        let line = raw_line.trim_end();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("*deleting ") {
            let rel = rest.trim();
            if !rel.is_empty() && !rel.ends_with('/') {
                items.push(SyncDiffItem {
                    relative_path: rel.to_string(),
                    action: SyncAction::Delete,
                    itemize_code: "*deleting".to_string(),
                    size_bytes: None,
                });
            }
            continue;
        }
        let (code, size_bytes, rel_path) = if let Some(cap) = re_with_size.captures(line) {
            let size = cap[2].parse::<u64>().ok();
            (cap[1].to_string(), size, cap[3].trim().to_string())
        } else if let Some(cap) = re_legacy.captures(line) {
            (cap[1].to_string(), None, cap[2].trim().to_string())
        } else {
            continue;
        };

        if code.as_bytes().get(1) != Some(&b'f') {
            continue;
        }
        if rel_path.starts_with('.') || rel_path.contains("/.") {
            continue;
        }
        let is_new = code.contains("+++++++");
        let action = match direction {
            SyncDirection::Pull => SyncAction::Download,
            SyncDirection::Push => {
                if is_new {
                    SyncAction::Upload
                } else {
                    SyncAction::Update
                }
            }
        };
        items.push(SyncDiffItem {
            relative_path: rel_path,
            action,
            itemize_code: code,
            size_bytes,
        });
    }

    items
}

fn build_rsync_endpoints(
    config: &AppConfig,
    album_id: &str,
    direction: SyncDirection,
) -> Result<(String, String, Vec<String>)> {
    let parsed = validate_album_id(album_id)?;
    let local_album_dir = resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?;
    let local_str = format!("{}/", local_album_dir.to_string_lossy().trim_end_matches('/'));

    if config.cloud_mode == CloudMode::Local {
        let cloud_album_dir =
            resolve_album_path(Path::new(&config.cloud_local_path), &parsed.normalized_id)?;
        let cloud_str = format!("{}/", cloud_album_dir.to_string_lossy().trim_end_matches('/'));
        return Ok(match direction {
            SyncDirection::Push => (local_str, cloud_str, Vec::new()),
            SyncDirection::Pull => (cloud_str, local_str, Vec::new()),
        });
    }

    let remote_spec = build_cloud_remote_spec(config, &parsed.normalized_id, true);
    let extra = vec!["-z".to_string(), "-e".to_string(), build_ssh_rsh_arg(config)];
    Ok(match direction {
        SyncDirection::Push => (local_str, remote_spec, extra),
        SyncDirection::Pull => (remote_spec, local_str, extra),
    })
}

pub async fn ensure_ssh_dir(config: &AppConfig, remote_dir: &str) -> Result<()> {
    let mut args = vec![
        "-p".to_string(),
        config.cloud_ssh_port.to_string(),
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "ConnectTimeout=6".to_string(),
    ];
    if !config.cloud_ssh_key_path.trim().is_empty() {
        args.push("-i".to_string());
        args.push(config.cloud_ssh_key_path.clone());
    }
    let target = if config.cloud_ssh_user.trim().is_empty() {
        config.cloud_ssh_host.clone()
    } else {
        format!("{}@{}", config.cloud_ssh_user, config.cloud_ssh_host)
    };
    args.push(target);
    args.push(format!("mkdir -p {}", shell_single_quote(remote_dir)));

    let out = tokio::time::timeout(
        Duration::from_secs(10),
        Command::new("ssh").args(&args).output(),
    )
    .await??;
    if !out.status.success() {
        anyhow::bail!(
            "Failed to create remote directory: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

async fn ensure_destination_directory(
    config: &AppConfig,
    album_id: &str,
    direction: SyncDirection,
) -> Result<()> {
    let parsed = validate_album_id(album_id)?;
    if direction == SyncDirection::Pull {
        let local_dir = resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?;
        std::fs::create_dir_all(local_dir)?;
        return Ok(());
    }
    if config.cloud_mode == CloudMode::Rclone {
        return Ok(());
    }
    if config.cloud_mode == CloudMode::Local {
        let cloud_dir =
            resolve_album_path(Path::new(&config.cloud_local_path), &parsed.normalized_id)?;
        std::fs::create_dir_all(cloud_dir)?;
        return Ok(());
    }
    let remote_dir = format!(
        "{}/{}",
        config.cloud_remote_path.trim_end_matches('/'),
        parsed.normalized_id
    );
    ensure_ssh_dir(config, &remote_dir).await
}

pub const RSYNC_OUT_FORMAT_ARG: &str = "--out-format=%i %l %n";

fn format_bytes_human(bytes: u64) -> String {
    if bytes == 0 {
        return "0 B".to_string();
    }
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if val >= 10.0 || idx == 0 {
        format!("{:.0} {}", val, UNITS[idx])
    } else {
        format!("{:.1} {}", val, UNITS[idx])
    }
}

fn action_to_str(action: SyncAction) -> &'static str {
    match action {
        SyncAction::Upload => "upload",
        SyncAction::Update => "update",
        SyncAction::Delete => "delete",
        SyncAction::Download => "download",
        SyncAction::Unchanged => "info",
    }
}

fn action_verb(action: SyncAction) -> &'static str {
    match action {
        SyncAction::Upload => "Uploaded",
        SyncAction::Update => "Updated",
        SyncAction::Delete => "Deleted",
        SyncAction::Download => "Downloaded",
        SyncAction::Unchanged => "Checked",
    }
}

pub async fn collect_album_sync_excludes(config: &AppConfig, album_id: &str) -> Vec<String> {
    let mut excludes = BTreeSet::new();
    let rules = &config.folder_rules;

    let collect_from_dir = |dir: &Path, out: &mut BTreeSet<String>| {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_ignored_filename(&name) {
                continue;
            }
            match classify_subfolder(&name, rules) {
                SubfolderRole::Unknown | SubfolderRole::Ignored => {
                    out.insert(name);
                }
                SubfolderRole::Export if rules.exclude_exports_from_cloud_sync => {
                    out.insert(name);
                }
                _ => {}
            }
        }
    };

    if let Ok(local_dir) = resolve_album_path(Path::new(&config.local_root), album_id) {
        if local_dir.is_dir() {
            collect_from_dir(&local_dir, &mut excludes);
        }
    }

    if config.cloud_mode == CloudMode::Local && !config.cloud_local_path.trim().is_empty() {
        if let Ok(cloud_dir) = resolve_album_path(Path::new(&config.cloud_local_path), album_id) {
            if cloud_dir.is_dir() {
                collect_from_dir(&cloud_dir, &mut excludes);
            }
        }
    } else if matches!(config.cloud_mode, CloudMode::Ssh | CloudMode::Rclone) {
        let cloud_scan = get_cached_cloud_scan(config, false).await;
        let prefix = format!("{}/", album_id.trim_matches('/'));
        for other_id in cloud_scan.albums.keys() {
            if let Some(rest) = other_id.strip_prefix(&prefix) {
                if let Some(child_seg) = rest.split('/').next() {
                    if !child_seg.is_empty() && !is_ignored_filename(child_seg) {
                        excludes.insert(child_seg.to_string());
                    }
                }
            }
        }
    }

    for ig in &rules.ignored_subfolders {
        let trimmed = ig.trim();
        if !trimmed.is_empty() {
            excludes.insert(trimmed.to_string());
        }
    }

    if rules.exclude_exports_from_cloud_sync {
        for ex in &rules.export_subfolders {
            let trimmed = ex.trim();
            if !trimmed.is_empty() {
                excludes.insert(trimmed.to_string());
            }
        }
    }

    excludes.into_iter().collect()
}

pub async fn preview_album_sync(
    config: &AppConfig,
    album_id: &str,
    direction: SyncDirection,
    use_checksum: bool,
) -> Result<SyncDiffResult> {
    preview_album_sync_cancellable(config, album_id, direction, use_checksum, None, Duration::from_secs(30)).await
}

pub async fn preview_album_sync_cancellable(
    config: &AppConfig,
    album_id: &str,
    direction: SyncDirection,
    use_checksum: bool,
    cancel_flag: Option<&AtomicBool>,
    timeout: Duration,
) -> Result<SyncDiffResult> {
    if config.cloud_mode == CloudMode::Rclone {
        return crate::rclone::preview_rclone_sync(
            config,
            album_id,
            direction,
            use_checksum,
            cancel_flag,
            timeout,
        )
        .await;
    }
    let parsed = validate_album_id(album_id)?;
    let (src, dst, extra_args) = build_rsync_endpoints(config, &parsed.normalized_id, direction)?;
    let dir_excludes = collect_album_sync_excludes(config, &parsed.normalized_id).await;

    let mut args = vec![
        "-a".to_string(),
        RSYNC_OUT_FORMAT_ARG.to_string(),
        "--dry-run".to_string(),
    ];
    if use_checksum {
        args.push("--checksum".to_string());
    }
    for ex in COMMON_EXCLUDES {
        args.push((*ex).to_string());
    }
    for dir_name in &dir_excludes {
        args.push(format!("--exclude=/{}/", dir_name));
    }
    args.extend(extra_args);
    args.push(src);
    args.push(dst);

    let command_preview = format!("rsync {}", args.join(" "));
    let out = if let Some(flag) = cancel_flag {
        let mut child = Command::new("rsync")
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdout_handle = child.stdout.take();
        let stderr_handle = child.stderr.take();
        let stdout_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            if let Some(mut r) = stdout_handle {
                let _ = r.read_to_end(&mut buf).await;
            }
            buf
        });
        let stderr_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            if let Some(mut r) = stderr_handle {
                let _ = r.read_to_end(&mut buf).await;
            }
            buf
        });
        let deadline = Instant::now() + timeout;
        let mut poll = tokio::time::interval(Duration::from_millis(200));
        let status = loop {
            if flag.load(Ordering::SeqCst) {
                let _ = child.kill().await;
                let _ = child.wait().await;
                anyhow::bail!("Cancelled by user");
            }
            if Instant::now() >= deadline {
                let _ = child.kill().await;
                let _ = child.wait().await;
                anyhow::bail!("rsync dry-run timed out after {}s", timeout.as_secs());
            }
            tokio::select! {
                res = child.wait() => break res?,
                _ = poll.tick() => {}
            }
        };
        let stdout = stdout_task.await.unwrap_or_default();
        let stderr = stderr_task.await.unwrap_or_default();
        std::process::Output {
            status,
            stdout,
            stderr,
        }
    } else {
        tokio::time::timeout(timeout, Command::new("rsync").args(&args).output()).await??
    };

    if !out.status.success() {
        if config.cloud_mode == CloudMode::Local {
            let local_src_dir = match direction {
                SyncDirection::Push => {
                    resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?
                }
                SyncDirection::Pull => {
                    resolve_album_path(Path::new(&config.cloud_local_path), &parsed.normalized_id)?
                }
            };
            let mut items = Vec::new();
            let root = match_album_root(&config.roots, &parsed.normalized_id)
                .cloned()
                .unwrap_or_else(|| crate::models::LibraryRoot {
                    id: "default".to_string(),
                    path: String::new(),
                    label: "Archive".to_string(),
                    icon: "folder".to_string(),
                    publish_by_default: true,
                });
            let scanned = scan_directory_files_with_rules(
                &local_src_dir,
                &parsed.normalized_id,
                &root,
                parsed.year.clone(),
                &parsed.folder_name,
                &config.editor.sidecar_extensions,
                &config.folder_rules,
            );
            let (action, code) = match direction {
                SyncDirection::Push => (SyncAction::Upload, ">f+++++++++"),
                SyncDirection::Pull => (SyncAction::Download, "<f+++++++++"),
            };
            for f in scanned.files {
                if config.folder_rules.exclude_exports_from_cloud_sync
                    && is_file_in_export_subfolder(&f.name, &config.folder_rules)
                {
                    continue;
                }
                items.push(SyncDiffItem {
                    relative_path: f.name,
                    action,
                    itemize_code: code.to_string(),
                    size_bytes: Some(f.size),
                });
            }
            items.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
            let raw_output = items
                .iter()
                .map(|i| {
                    format!(
                        "{} {} {}",
                        i.itemize_code,
                        i.size_bytes.unwrap_or(0),
                        i.relative_path
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            let total_changes = items.len();
            let total_bytes: u64 = items.iter().filter_map(|i| i.size_bytes).sum();
            return Ok(SyncDiffResult {
                album_id: parsed.normalized_id,
                direction,
                command_preview,
                items,
                total_changes,
                total_bytes,
                raw_output,
            });
        }
        anyhow::bail!(
            "rsync dry-run failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }

    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let items = parse_rsync_itemized_output(&stdout, direction);
    let total_changes = items.len();
    let total_bytes: u64 = items.iter().filter_map(|i| i.size_bytes).sum();
    Ok(SyncDiffResult {
        album_id: parsed.normalized_id,
        direction,
        command_preview,
        items,
        total_changes,
        total_bytes,
        raw_output: stdout.trim().to_string(),
    })
}

pub async fn run_rsync_dry_run_preflight(args_no_dry_run: &[String], direction: SyncDirection) -> (usize, u64) {
    let mut preflight_args = Vec::with_capacity(args_no_dry_run.len() + 1);
    preflight_args.push("--dry-run".to_string());
    for arg in args_no_dry_run {
        if arg == "--progress" || arg == "-P" || arg == "--info=progress2" {
            continue;
        }
        preflight_args.push(arg.clone());
    }
    match tokio::time::timeout(
        Duration::from_secs(30),
        Command::new("rsync").args(&preflight_args).output(),
    )
    .await
    {
        Ok(Ok(out)) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let items = parse_rsync_itemized_output(&stdout, direction);
            let files = items.iter().filter(|i| i.action != SyncAction::Delete).count();
            let bytes: u64 = items
                .iter()
                .filter(|i| i.action != SyncAction::Delete)
                .filter_map(|i| i.size_bytes)
                .sum();
            (files, bytes)
        }
        _ => (0, 0),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RsyncProgressChunk {
    pub bytes_done: u64,
    pub file_percent: u8,
    pub speed_bps: u64,
    pub is_file_complete: bool,
    pub to_check_remaining: Option<usize>,
    pub to_check_total: Option<usize>,
}

pub fn parse_rsync_progress_line(line: &str) -> Option<RsyncProgressChunk> {
    static PROG_RE: OnceLock<Regex> = OnceLock::new();
    static CHECK_RE: OnceLock<Regex> = OnceLock::new();
    let re = PROG_RE.get_or_init(|| {
        Regex::new(r"^\s*([\d,]+)\s+(\d{1,3})%\s+([\d.]+)\s*([kKMGT]?B/s)\s+\d+:\d{2}:\d{2}(.*)$")
            .unwrap()
    });
    let check_re =
        CHECK_RE.get_or_init(|| Regex::new(r"to-ch(?:eck|k)=(\d+)/(\d+)").unwrap());

    let cap = re.captures(line)?;
    let bytes_str = cap[1].replace(',', "");
    let bytes_done = bytes_str.parse::<u64>().ok()?;
    let file_percent = cap[2].parse::<u8>().ok()?.min(100);
    let speed_val = cap[3].parse::<f64>().ok()?;
    let unit = cap[4].to_ascii_lowercase();
    let mult = match unit.as_str() {
        "b/s" => 1.0,
        "kb/s" => 1024.0,
        "mb/s" => 1024.0 * 1024.0,
        "gb/s" => 1024.0 * 1024.0 * 1024.0,
        "tb/s" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => 1.0,
    };
    let speed_bps = (speed_val * mult).round().max(0.0) as u64;
    let trail = &cap[5];
    let is_file_complete = trail.contains("xfer#") || trail.contains("xfr#");
    let (to_check_remaining, to_check_total) = if let Some(cc) = check_re.captures(trail) {
        (cc[1].parse::<usize>().ok(), cc[2].parse::<usize>().ok())
    } else {
        (None, None)
    };

    Some(RsyncProgressChunk {
        bytes_done,
        file_percent,
        speed_bps,
        is_file_complete,
        to_check_remaining,
        to_check_total,
    })
}

pub struct RsyncTransferOptions<'a> {
    pub args: Vec<String>,
    pub direction: SyncDirection,
    pub job_id: &'a str,
    pub kind: &'a str,
    pub album_id: Option<&'a str>,
    pub cancel_flag: Arc<AtomicBool>,
    pub preflight_files: usize,
    pub preflight_bytes: u64,
    pub percent_range: (u8, u8),
    pub job_started: Instant,
    pub timeout: Duration,
}

pub struct RsyncTransferResult {
    pub items: Vec<SyncDiffItem>,
    pub transferred_count: usize,
    pub bytes_transferred: u64,
    pub output: String,
}

struct ActiveRsyncFile {
    path: String,
    action: SyncAction,
    total_bytes: u64,
    transferred_bytes: u64,
    last_speed_bps: u64,
}

pub async fn run_rsync_transfer(opts: RsyncTransferOptions<'_>) -> Result<RsyncTransferResult> {
    let hub = global_event_hub();
    let mut child = Command::new("rsync")
        .args(&opts.args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let stdout_handle = child.stdout.take();
    let stderr_handle = child.stderr.take().map(BufReader::new);

    let stderr_task = tokio::spawn(async move {
        let mut buf = String::new();
        if let Some(mut reader) = stderr_handle {
            let mut line = String::new();
            while let Ok(n) = reader.read_line(&mut line).await {
                if n == 0 {
                    break;
                }
                buf.push_str(&line);
                line.clear();
            }
        }
        buf
    });

    let mut stdout_lines = Vec::new();
    let mut completed_files = 0usize;
    let mut completed_bytes = 0u64;
    let mut active_file: Option<ActiveRsyncFile> = None;
    let mut fallback_total_files = opts.preflight_files;
    let mut ema_speed_bps: Option<f64> = None;
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    let transfer_started = Instant::now();
    let deadline = transfer_started + opts.timeout;
    let mut poll = tokio::time::interval(Duration::from_millis(200));

    let map_percent = |fraction: f64| -> u8 {
        let (lo, hi) = opts.percent_range;
        let span = hi.saturating_sub(lo) as f64;
        let clamped = fraction.clamp(0.0, 1.0);
        (lo as f64 + clamped * span).round().clamp(0.0, 100.0) as u8
    };

    let emit_state = |completed_files: usize,
                      completed_bytes: u64,
                      fallback_total_files: usize,
                      active: &Option<ActiveRsyncFile>,
                      ema_speed_bps: Option<f64>,
                      log_entry: Option<JobLogEntry>| {
        let active_bytes = active.as_ref().map(|f| f.transferred_bytes).unwrap_or(0);
        let aggregate_bytes = completed_bytes + active_bytes;
        let effective_total_bytes = opts.preflight_bytes.max(aggregate_bytes);
        let total_files = fallback_total_files.max(completed_files + usize::from(active.is_some()));

        let elapsed_secs_f = transfer_started.elapsed().as_secs_f64().max(0.001);
        let job_elapsed_secs = opts.job_started.elapsed().as_secs();
        let rolling_speed = aggregate_bytes as f64 / elapsed_secs_f;
        let speed_f = ema_speed_bps.unwrap_or(rolling_speed);
        let speed_bps = if speed_f > 1.0 {
            Some(speed_f.round() as u64)
        } else {
            None
        };

        let indeterminate = effective_total_bytes == 0 && total_files == 0;
        let fraction = if opts.preflight_bytes > 0 {
            aggregate_bytes as f64 / effective_total_bytes.max(1) as f64
        } else if total_files > 0 {
            completed_files as f64 / total_files as f64
        } else {
            0.0
        };
        let percent = if indeterminate {
            opts.percent_range.0
        } else {
            map_percent(fraction)
        };

        let eta_seconds = if opts.preflight_bytes > aggregate_bytes && speed_f > 1024.0 {
            let remaining = (opts.preflight_bytes - aggregate_bytes) as f64;
            Some((remaining / speed_f).ceil() as u64)
        } else {
            None
        };

        let (current_file, cur_bytes, cur_total, cur_pct) = match active {
            Some(f) => {
                let pct = if f.total_bytes > 0 {
                    ((f.transferred_bytes as f64 / f.total_bytes as f64) * 100.0)
                        .round()
                        .clamp(0.0, 100.0) as u8
                } else {
                    0
                };
                (
                    Some(f.path.clone()),
                    Some(f.transferred_bytes),
                    (f.total_bytes > 0).then_some(f.total_bytes),
                    Some(pct),
                )
            }
            None => (None, None, None, None),
        };

        let verb = match opts.direction {
            SyncDirection::Push => "Syncing",
            SyncDirection::Pull => "Pulling",
        };
        let message = if total_files > 0 {
            format!("{} {}/{} file(s)", verb, completed_files, total_files)
        } else {
            format!("{} {} file(s)...", verb, completed_files)
        };

        hub.publish(ServerEvent::JobProgress {
            job_id: opts.job_id.to_string(),
            kind: opts.kind.to_string(),
            album_id: opts.album_id.map(|s| s.to_string()),
            status: "running".to_string(),
            phase: Some("transferring".to_string()),
            indeterminate,
            percent,
            current_file,
            completed: completed_files,
            total: total_files,
            bytes_transferred: Some(aggregate_bytes),
            bytes_total: (effective_total_bytes > 0).then_some(effective_total_bytes),
            speed_bps,
            eta_seconds,
            elapsed_seconds: Some(job_elapsed_secs),
            current_file_bytes: cur_bytes,
            current_file_total: cur_total,
            current_file_percent: cur_pct,
            message,
            log_entry,
        });
    };

    let finalize_active = |active_file: &mut Option<ActiveRsyncFile>,
                           completed_files: &mut usize,
                           completed_bytes: &mut u64,
                           fallback_total_files: usize,
                           ema_speed_bps: Option<f64>,
                           last_emit: &mut Instant| {
        if let Some(f) = active_file.take() {
            let final_size = f.total_bytes.max(f.transferred_bytes);
            *completed_files += 1;
            *completed_bytes += final_size;
            let spd = if f.last_speed_bps > 0 {
                Some(f.last_speed_bps)
            } else {
                ema_speed_bps.map(|v| v.round() as u64)
            };
            let entry = JobLogEntry::now(
                action_to_str(f.action),
                Some(f.path.clone()),
                format!("{} {} ({})", action_verb(f.action), f.path, format_bytes_human(final_size)),
                Some(final_size),
                spd,
                "done",
            );
            *last_emit = Instant::now();
            emit_state(
                *completed_files,
                *completed_bytes,
                fallback_total_files,
                active_file,
                ema_speed_bps,
                Some(entry),
            );
        }
    };

    let cancelled = if let Some(mut reader) = stdout_handle {
        let mut raw_buf = vec![0u8; 4096];
        let mut pending = Vec::<u8>::new();
        let mut was_cancelled = false;

        let process_record = |record: &str,
                              stdout_lines: &mut Vec<String>,
                              active_file: &mut Option<ActiveRsyncFile>,
                              completed_files: &mut usize,
                              completed_bytes: &mut u64,
                              fallback_total_files: &mut usize,
                              ema_speed_bps: &mut Option<f64>,
                              last_emit: &mut Instant| {
            let trimmed = record.trim();
            if trimmed.is_empty() {
                return;
            }
            if let Some(chunk) = parse_rsync_progress_line(trimmed) {
                if let Some(to_check_total) = chunk.to_check_total {
                    if *fallback_total_files == 0 && to_check_total > 0 {
                        *fallback_total_files = to_check_total;
                    }
                }
                if chunk.speed_bps > 0 {
                    *ema_speed_bps = Some(match *ema_speed_bps {
                        Some(prev) => 0.35 * (chunk.speed_bps as f64) + 0.65 * prev,
                        None => chunk.speed_bps as f64,
                    });
                }
                if let Some(ref mut f) = active_file {
                    f.transferred_bytes = chunk.bytes_done;
                    f.last_speed_bps = chunk.speed_bps;
                    if chunk.file_percent == 100 && f.total_bytes == 0 {
                        f.total_bytes = chunk.bytes_done;
                    }
                }
                if chunk.is_file_complete {
                    finalize_active(
                        active_file,
                        completed_files,
                        completed_bytes,
                        *fallback_total_files,
                        *ema_speed_bps,
                        last_emit,
                    );
                } else if last_emit.elapsed() >= Duration::from_millis(150) {
                    *last_emit = Instant::now();
                    emit_state(
                        *completed_files,
                        *completed_bytes,
                        *fallback_total_files,
                        active_file,
                        *ema_speed_bps,
                        None,
                    );
                }
                return;
            }

            stdout_lines.push(trimmed.to_string());
            let parsed = parse_rsync_itemized_output(trimmed, opts.direction);
            if let Some(item) = parsed.into_iter().next() {
                if item.action == SyncAction::Delete {
                    let entry = JobLogEntry::now(
                        "delete",
                        Some(item.relative_path.clone()),
                        format!("Deleted {}", item.relative_path),
                        item.size_bytes,
                        None,
                        "done",
                    );
                    *last_emit = Instant::now();
                    emit_state(
                        *completed_files,
                        *completed_bytes,
                        *fallback_total_files,
                        active_file,
                        *ema_speed_bps,
                        Some(entry),
                    );
                } else {
                    if active_file.is_some() {
                        finalize_active(
                            active_file,
                            completed_files,
                            completed_bytes,
                            *fallback_total_files,
                            *ema_speed_bps,
                            last_emit,
                        );
                    }
                    *active_file = Some(ActiveRsyncFile {
                        path: item.relative_path,
                        action: item.action,
                        total_bytes: item.size_bytes.unwrap_or(0),
                        transferred_bytes: 0,
                        last_speed_bps: 0,
                    });
                    *last_emit = Instant::now();
                    emit_state(
                        *completed_files,
                        *completed_bytes,
                        *fallback_total_files,
                        active_file,
                        *ema_speed_bps,
                        None,
                    );
                }
            }
        };

        loop {
            if opts.cancel_flag.load(Ordering::SeqCst) {
                was_cancelled = true;
                let _ = child.kill().await;
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill().await;
                anyhow::bail!("rsync timed out after {}s", opts.timeout.as_secs());
            }
            tokio::select! {
                read_res = reader.read(&mut raw_buf) => {
                    match read_res {
                        Ok(0) => {
                            if !pending.is_empty() {
                                let rec = String::from_utf8_lossy(&pending).into_owned();
                                pending.clear();
                                process_record(
                                    &rec,
                                    &mut stdout_lines,
                                    &mut active_file,
                                    &mut completed_files,
                                    &mut completed_bytes,
                                    &mut fallback_total_files,
                                    &mut ema_speed_bps,
                                    &mut last_emit,
                                );
                            }
                            break;
                        }
                        Ok(n) => {
                            for &b in &raw_buf[..n] {
                                if b == b'\r' || b == b'\n' {
                                    if !pending.is_empty() {
                                        let rec = String::from_utf8_lossy(&pending).into_owned();
                                        pending.clear();
                                        process_record(
                                            &rec,
                                            &mut stdout_lines,
                                            &mut active_file,
                                            &mut completed_files,
                                            &mut completed_bytes,
                                            &mut fallback_total_files,
                                            &mut ema_speed_bps,
                                            &mut last_emit,
                                        );
                                    }
                                } else {
                                    pending.push(b);
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
                _ = poll.tick() => {}
            }
        }
        if !was_cancelled && active_file.is_some() {
            finalize_active(
                &mut active_file,
                &mut completed_files,
                &mut completed_bytes,
                fallback_total_files,
                ema_speed_bps,
                &mut last_emit,
            );
        }
        was_cancelled
    } else {
        false
    };

    let status = child.wait().await?;
    let stderr = stderr_task.await.unwrap_or_default();

    if cancelled {
        anyhow::bail!("Cancelled by user");
    }
    if !status.success() {
        anyhow::bail!("rsync failed: {}", stderr.trim());
    }

    let stdout = stdout_lines.join("\n");
    let items = parse_rsync_itemized_output(&stdout, opts.direction);
    let transferred_count = items
        .iter()
        .filter(|i| i.action != SyncAction::Delete)
        .count();
    let parsed_bytes: u64 = items
        .iter()
        .filter(|i| i.action != SyncAction::Delete)
        .filter_map(|i| i.size_bytes)
        .sum();
    let bytes_transferred = completed_bytes.max(parsed_bytes);
    let combined = [stdout.trim(), stderr.trim()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");

    Ok(RsyncTransferResult {
        items,
        transferred_count,
        bytes_transferred,
        output: combined,
    })
}

pub async fn run_album_sync(
    config: &AppConfig,
    album_id: &str,
    direction: SyncDirection,
) -> SyncJobResult {
    let normalized = validate_album_id(album_id)
        .map(|p| p.normalized_id)
        .unwrap_or_else(|_| album_id.to_string());
    let job_id = Uuid::new_v4().to_string()[..8].to_string();
    let started_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let job_started = Instant::now();
    let hub = global_event_hub();
    let cancel_flag = hub.register_job(&job_id);
    let kind_str = match direction {
        SyncDirection::Push => "sync_push",
        SyncDirection::Pull => "sync_pull",
    };

    let mut job = SyncJobResult {
        job_id: job_id.clone(),
        album_id: normalized.clone(),
        action: match direction {
            SyncDirection::Push => SyncJobAction::Push,
            SyncDirection::Pull => SyncJobAction::Pull,
        },
        status: SyncJobStatus::Running,
        started_at,
        finished_at: None,
        transferred_count: 0,
        bytes_transferred: 0,
        duration_ms: None,
        average_speed_bps: None,
        message: "Calculating transfer plan...".to_string(),
        output: String::new(),
    };

    hub.publish(ServerEvent::JobProgress {
        job_id: job_id.clone(),
        kind: kind_str.to_string(),
        album_id: Some(normalized.clone()),
        status: "running".to_string(),
        phase: Some("scanning".to_string()),
        indeterminate: true,
        percent: 0,
        current_file: None,
        completed: 0,
        total: 0,
        bytes_transferred: Some(0),
        bytes_total: None,
        speed_bps: None,
        eta_seconds: None,
        elapsed_seconds: Some(0),
        current_file_bytes: None,
        current_file_total: None,
        current_file_percent: None,
        message: "Calculating transfer plan...".to_string(),
        log_entry: Some(JobLogEntry::now(
            "info",
            None,
            format!(
                "Preparing {} for {}...",
                match direction {
                    SyncDirection::Push => "upload to cloud",
                    SyncDirection::Pull => "download to local",
                },
                normalized
            ),
            None,
            None,
            "info",
        )),
    });

    let result: Result<RsyncTransferResult> = async {
        ensure_destination_directory(config, &normalized, direction).await?;
        if cancel_flag.load(Ordering::SeqCst) {
            anyhow::bail!("Cancelled by user");
        }

        // Phase 1: Dry-run preflight to discover exact file count & total bytes
        let (preflight_files, preflight_bytes) = match preview_album_sync_cancellable(
            config,
            &normalized,
            direction,
            false,
            Some(&cancel_flag),
            Duration::from_secs(30),
        )
        .await
        {
            Ok(diff) => {
                let files = diff
                    .items
                    .iter()
                    .filter(|i| i.action != SyncAction::Delete)
                    .count();
                (files, diff.total_bytes)
            }
            Err(err) if err.to_string().contains("Cancelled by user") => {
                return Err(err);
            }
            Err(_) => (0, 0),
        };

        let plan_detail = if preflight_files > 0 {
            format!(
                "Transfer plan: {} file{} ({})",
                preflight_files,
                if preflight_files == 1 { "" } else { "s" },
                format_bytes_human(preflight_bytes)
            )
        } else {
            "Transfer plan calculated — starting rsync...".to_string()
        };

        hub.publish(ServerEvent::JobProgress {
            job_id: job_id.clone(),
            kind: kind_str.to_string(),
            album_id: Some(normalized.clone()),
            status: "running".to_string(),
            phase: Some("transferring".to_string()),
            indeterminate: preflight_files == 0 && preflight_bytes == 0,
            percent: 0,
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
            message: if preflight_files > 0 {
                format!(
                    "{} 0/{} file(s)",
                    match direction {
                        SyncDirection::Push => "Syncing",
                        SyncDirection::Pull => "Pulling",
                    },
                    preflight_files
                )
            } else {
                match direction {
                    SyncDirection::Push => "Syncing album to cloud...".to_string(),
                    SyncDirection::Pull => "Pulling album to local...".to_string(),
                }
            },
            log_entry: Some(JobLogEntry::now(
                "info",
                None,
                plan_detail,
                (preflight_bytes > 0).then_some(preflight_bytes),
                None,
                "info",
            )),
        });

        if config.cloud_mode == CloudMode::Rclone {
            let r_res = crate::rclone::run_rclone_transfer(crate::rclone::RcloneTransferOptions {
                config,
                album_id: &normalized,
                direction,
                files_from: None,
                job_id: &job_id,
                kind: kind_str,
                cancel_flag: Arc::clone(&cancel_flag),
                preflight_files,
                preflight_bytes,
                percent_range: (0, 99),
                job_started,
                timeout: Duration::from_secs(600),
            })
            .await?;
            return Ok(RsyncTransferResult {
                transferred_count: r_res.transferred_count,
                bytes_transferred: r_res.bytes_transferred,
                output: r_res.output,
                items: Vec::new(),
            });
        }

        let (src, dst, extra_args) = build_rsync_endpoints(config, &normalized, direction)?;
        let dir_excludes = collect_album_sync_excludes(config, &normalized).await;
        let mut args = vec![
            "-a".to_string(),
            RSYNC_OUT_FORMAT_ARG.to_string(),
            "--progress".to_string(),
        ];
        for ex in COMMON_EXCLUDES {
            args.push((*ex).to_string());
        }
        for dir_name in &dir_excludes {
            args.push(format!("--exclude=/{}/", dir_name));
        }
        args.extend(extra_args);
        args.push(src);
        args.push(dst);

        run_rsync_transfer(RsyncTransferOptions {
            args,
            direction,
            job_id: &job_id,
            kind: kind_str,
            album_id: Some(&normalized),
            cancel_flag: Arc::clone(&cancel_flag),
            preflight_files,
            preflight_bytes,
            percent_range: (0, 99),
            job_started,
            timeout: Duration::from_secs(600),
        })
        .await
    }
    .await;

    hub.unregister_job(&job_id);
    invalidate_cloud_scan_cache();

    let duration_ms = job_started.elapsed().as_millis() as u64;
    job.duration_ms = Some(duration_ms);
    job.finished_at = Some(Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    match result {
        Ok(res) => {
            refresh_and_record_baseline(config, &normalized).await;
            job.status = SyncJobStatus::Completed;
            job.transferred_count = res.transferred_count;
            job.bytes_transferred = res.bytes_transferred;
            job.average_speed_bps = if duration_ms > 0 && res.bytes_transferred > 0 {
                Some(((res.bytes_transferred as f64) / (duration_ms as f64 / 1000.0)).round() as u64)
            } else {
                None
            };
            job.output = res.output;
            job.message = if res.transferred_count == 0 {
                "Already up to date.".to_string()
            } else {
                let s = if res.transferred_count == 1 { "" } else { "s" };
                match direction {
                    SyncDirection::Push => format!(
                        "Synced {} file{} ({}) to cloud.",
                        res.transferred_count,
                        s,
                        format_bytes_human(res.bytes_transferred)
                    ),
                    SyncDirection::Pull => format!(
                        "Pulled {} file{} ({}) to local.",
                        res.transferred_count,
                        s,
                        format_bytes_human(res.bytes_transferred)
                    ),
                }
            };
        }
        Err(err) => {
            job.status = SyncJobStatus::Failed;
            job.message = err.to_string();
            job.output = job.message.clone();
        }
    }
    hub.publish(ServerEvent::JobFinished {
        job_id: job.job_id.clone(),
        kind: kind_str.to_string(),
        album_id: Some(normalized),
        status: match job.status {
            SyncJobStatus::Completed => "completed",
            SyncJobStatus::Failed => "failed",
            SyncJobStatus::Running => "running",
        }
        .to_string(),
        message: job.message.clone(),
        transferred_count: Some(job.transferred_count),
        bytes_transferred: Some(job.bytes_transferred),
        duration_ms: job.duration_ms,
        average_speed_bps: job.average_speed_bps,
    });
    record_job(&job);
    job
}

pub async fn offload_album_from_local(config: &AppConfig, album_id: &str) -> SyncJobResult {
    let parsed_opt = validate_album_id(album_id).ok();
    let normalized = parsed_opt
        .as_ref()
        .map(|p| p.normalized_id.clone())
        .unwrap_or_else(|| album_id.to_string());
    let job_id = Uuid::new_v4().to_string()[..8].to_string();
    let started_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let job_started = Instant::now();
    let hub = global_event_hub();
    let cancel_flag = hub.register_job(&job_id);
    let mut job = SyncJobResult {
        job_id: job_id.clone(),
        album_id: normalized.clone(),
        action: SyncJobAction::Offload,
        status: SyncJobStatus::Running,
        started_at,
        finished_at: None,
        transferred_count: 0,
        bytes_transferred: 0,
        duration_ms: None,
        average_speed_bps: None,
        message: "Verifying checksums against cloud before offloading...".to_string(),
        output: String::new(),
    };

    let result: Result<(usize, u64, String, Option<String>)> = async {
        let local_dir = resolve_album_path(Path::new(&config.local_root), &normalized)?;
        if !local_dir.exists() {
            anyhow::bail!("Local album directory does not exist: {}", local_dir.display());
        }

        let root_for_scan = match_album_root(&config.roots, &normalized)
            .cloned()
            .unwrap_or_else(|| crate::models::LibraryRoot {
                id: "default".to_string(),
                path: String::new(),
                label: "Archive".to_string(),
                icon: "folder".to_string(),
                publish_by_default: true,
            });
        let year_for_scan = parsed_opt.as_ref().and_then(|p| p.year.clone());
        let folder_for_scan = parsed_opt
            .as_ref()
            .map(|p| p.folder_name.clone())
            .unwrap_or_else(|| normalized.rsplit('/').next().unwrap_or(&normalized).to_string());
        let owned_scanned = scan_directory_files_with_rules(
            &local_dir,
            &normalized,
            &root_for_scan,
            year_for_scan,
            &folder_for_scan,
            &config.editor.sidecar_extensions,
            &config.folder_rules,
        );

        if config.folder_rules.exclude_exports_from_cloud_sync {
            let mut export_files_count = 0usize;
            let mut export_dirs = BTreeSet::new();
            for f in &owned_scanned.files {
                if is_file_in_export_subfolder(&f.name, &config.folder_rules) {
                    export_files_count += 1;
                    if let Some((top_dir, _)) = f.name.replace('\\', "/").split_once('/') {
                        export_dirs.insert(format!("{}/", top_dir));
                    }
                }
            }
            if export_files_count > 0 {
                let dirs_list = export_dirs.into_iter().collect::<Vec<_>>().join(", ");
                return Ok((
                    0,
                    0,
                    String::new(),
                    Some(format!(
                        "Cannot offload: {} local export file(s) in {} are excluded from cloud sync and not backed up in cloud.",
                        export_files_count, dirs_list
                    )),
                ));
            }
        }

        let mut local_files: Vec<(PathBuf, String, u64)> = Vec::new();
        let mut total_bytes = 0u64;
        for f in &owned_scanned.files {
            if let Ok(p) = resolve_safe_album_file(&local_dir, &f.name) {
                if p.is_file() {
                    total_bytes += f.size;
                    local_files.push((p, f.name.clone(), f.size));
                }
            }
        }
        let total_files = local_files.len();

        hub.publish(ServerEvent::JobProgress {
            job_id: job_id.clone(),
            kind: "sync_offload".to_string(),
            album_id: Some(normalized.clone()),
            status: "running".to_string(),
            phase: Some("verifying".to_string()),
            indeterminate: true,
            percent: 0,
            current_file: None,
            completed: 0,
            total: total_files,
            bytes_transferred: Some(0),
            bytes_total: (total_bytes > 0).then_some(total_bytes),
            speed_bps: None,
            eta_seconds: None,
            elapsed_seconds: Some(job_started.elapsed().as_secs()),
            current_file_bytes: None,
            current_file_total: None,
            current_file_percent: None,
            message: format!(
                "Verifying checksums against cloud ({} files, {})...",
                total_files,
                format_bytes_human(total_bytes)
            ),
            log_entry: Some(JobLogEntry::now(
                "verify",
                None,
                format!(
                    "Checking {} file(s) ({}) against cloud with rsync --checksum",
                    total_files,
                    format_bytes_human(total_bytes)
                ),
                (total_bytes > 0).then_some(total_bytes),
                None,
                "info",
            )),
        });

        let verify = preview_album_sync_cancellable(
            config,
            &normalized,
            SyncDirection::Push,
            true,
            Some(&cancel_flag),
            Duration::from_secs(300),
        )
        .await?;
        if verify.total_changes > 0 {
            return Ok((
                0,
                0,
                verify.raw_output,
                Some(format!(
                    "Cannot offload: {} file(s) are not yet synced identically to cloud. Sync to cloud first.",
                    verify.total_changes
                )),
            ));
        }

        hub.publish(ServerEvent::JobProgress {
            job_id: job_id.clone(),
            kind: "sync_offload".to_string(),
            album_id: Some(normalized.clone()),
            status: "running".to_string(),
            phase: Some("finalizing".to_string()),
            indeterminate: true,
            percent: 0,
            current_file: None,
            completed: 0,
            total: total_files,
            bytes_transferred: Some(0),
            bytes_total: (total_bytes > 0).then_some(total_bytes),
            speed_bps: None,
            eta_seconds: None,
            elapsed_seconds: Some(job_started.elapsed().as_secs()),
            current_file_bytes: None,
            current_file_total: None,
            current_file_percent: None,
            message: "Caching offline photo proxies & covers...".to_string(),
            log_entry: Some(JobLogEntry::now(
                "verify",
                None,
                "Checksum verification passed — caching offline photo proxies & covers",
                None,
                None,
                "done",
            )),
        });

        // Persist WebP covers, photo-level offline proxies, and EXIF/XMP metadata in redb
        // before removing the local copy so offloaded albums remain browsable offline.
        if let Some(ref parsed) = parsed_opt {
            let local_dir_for_covers = local_dir.clone();
            let norm_id = parsed.normalized_id.clone();
            let root = match_album_root(&config.roots, &norm_id)
                .cloned()
                .unwrap_or_else(|| crate::models::LibraryRoot {
                    id: "default".to_string(),
                    path: String::new(),
                    label: "Archive".to_string(),
                    icon: "folder".to_string(),
                    publish_by_default: true,
                });
            let year = parsed.year.clone();
            let folder = parsed.folder_name.clone();
            let custom_exts = config.editor.sidecar_extensions.clone();
            let rules_for_covers = config.folder_rules.clone();
            let editor_kind = config.editor.kind;
            let _ = tokio::task::spawn_blocking(move || {
                let scanned = crate::scanner::scan_directory_files_with_rules(
                    &local_dir_for_covers,
                    &norm_id,
                    &root,
                    year,
                    &folder,
                    &custom_exts,
                    &rules_for_covers,
                );
                let units = crate::scanner::group_files_into_photo_units_with_rules(
                    &norm_id,
                    &scanned.files,
                    &[],
                    false,
                    &custom_exts,
                    &rules_for_covers,
                );
                let hydrated =
                    crate::scanner::hydrate_photo_units(&local_dir_for_covers, units, editor_kind);
                let preview_entries: Vec<(String, Option<String>)> = hydrated
                    .iter()
                    .filter_map(|u| {
                        if u.edited_preview_cached {
                            if let (Some(src), Some(sc)) = (
                                crate::editors::resolve_edit_source(u),
                                u.edit_sidecar_file.as_ref(),
                            ) {
                                return Some((src.name.clone(), Some(sc.name.clone())));
                            }
                        }
                        u.jpeg_file
                            .as_ref()
                            .or(u.other_image_file.as_ref())
                            .or(u.raw_file.as_ref())
                            .map(|f| (f.name.clone(), None))
                    })
                    .take(3)
                    .collect();
                crate::thumbnails::warm_album_offline_covers_with_edits(
                    editor_kind,
                    &norm_id,
                    &local_dir_for_covers,
                    &preview_entries,
                );
                crate::thumbnails::warm_album_offline_proxies(
                    editor_kind,
                    &norm_id,
                    &local_dir_for_covers,
                    &hydrated,
                );
            })
            .await;
        }

        // Remove verified album-owned files individually while reporting progress,
        // then remove only empty owned subdirectories (never remove_dir_all, to preserve child albums).
        let mut reclaimed_bytes = 0u64;
        let mut removed_files = 0usize;
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let mut owned_dirs: BTreeSet<PathBuf> = BTreeSet::new();

        for (idx, (path, rel, sz)) in local_files.iter().enumerate() {
            if let Some(parent) = path.parent() {
                let mut cur = parent;
                while cur != local_dir && cur.starts_with(&local_dir) {
                    owned_dirs.insert(cur.to_path_buf());
                    match cur.parent() {
                        Some(p) => cur = p,
                        None => break,
                    }
                }
            }
            if std::fs::remove_file(path).is_ok() {
                reclaimed_bytes += *sz;
                removed_files += 1;
            }
            if last_emit.elapsed() >= Duration::from_millis(100) || idx + 1 == total_files {
                last_emit = Instant::now();
                let pct = if total_files > 0 {
                    (((idx + 1) as f64 / total_files as f64) * 100.0).round() as u8
                } else {
                    100
                };
                hub.publish(ServerEvent::JobProgress {
                    job_id: job_id.clone(),
                    kind: "sync_offload".to_string(),
                    album_id: Some(normalized.clone()),
                    status: "running".to_string(),
                    phase: Some("removing".to_string()),
                    indeterminate: false,
                    percent: pct.min(99),
                    current_file: Some(rel.clone()),
                    completed: removed_files,
                    total: total_files,
                    bytes_transferred: Some(reclaimed_bytes),
                    bytes_total: (total_bytes > 0).then_some(total_bytes),
                    speed_bps: None,
                    eta_seconds: None,
                    elapsed_seconds: Some(job_started.elapsed().as_secs()),
                    current_file_bytes: Some(*sz),
                    current_file_total: Some(*sz),
                    current_file_percent: Some(100),
                    message: format!("Removing local copy ({}/{})", removed_files, total_files),
                    log_entry: Some(JobLogEntry::now(
                        "delete",
                        Some(rel.clone()),
                        format!("Removed {} ({})", rel, format_bytes_human(*sz)),
                        Some(*sz),
                        None,
                        "done",
                    )),
                });
            }
        }

        // Prune empty owned subdirectories deepest-first.
        let mut owned_dirs_sorted: Vec<PathBuf> = owned_dirs.into_iter().collect();
        owned_dirs_sorted.sort_by(|a, b| b.components().count().cmp(&a.components().count()));
        for dir in owned_dirs_sorted {
            let _ = std::fs::remove_dir(&dir);
        }

        // Remove the album folder itself only if completely empty (preserving any child albums).
        let album_dir_removed = std::fs::remove_dir(&local_dir).is_ok();
        if album_dir_removed {
            let abs_local_root = std::path::absolute(Path::new(&config.local_root))
                .unwrap_or_else(|_| PathBuf::from(&config.local_root));
            if let Some(parent_dir) = local_dir.parent() {
                if parent_dir.starts_with(&abs_local_root) && parent_dir != abs_local_root {
                    let is_configured_root = config.roots.iter().any(|r| {
                        let trimmed = r.path.trim();
                        !trimmed.is_empty() && parent_dir == abs_local_root.join(trimmed)
                    });
                    if !is_configured_root {
                        if let Ok(mut rd) = std::fs::read_dir(parent_dir) {
                            if rd.next().is_none() {
                                let _ = std::fs::remove_dir(parent_dir);
                            }
                        }
                    }
                }
            }
        }

        Ok((
            removed_files,
            reclaimed_bytes,
            format!("Removed local copy: {}", local_dir.display()),
            None,
        ))
    }
    .await;

    hub.unregister_job(&job_id);
    invalidate_cloud_scan_cache();
    let duration_ms = job_started.elapsed().as_millis() as u64;
    job.duration_ms = Some(duration_ms);
    job.finished_at = Some(Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    match result {
        Ok((_, _, raw, Some(refusal))) => {
            job.status = SyncJobStatus::Failed;
            job.message = refusal;
            job.output = raw;
        }
        Ok((removed, reclaimed, output, None)) => {
            delete_album_baseline(config, &normalized);
            job.status = SyncJobStatus::Completed;
            job.transferred_count = removed;
            job.bytes_transferred = reclaimed;
            job.message = format!(
                "Verified in cloud and offloaded {} local file(s) ({}).",
                removed,
                format_bytes_human(reclaimed)
            );
            job.output = output;
        }
        Err(err) => {
            job.status = SyncJobStatus::Failed;
            job.message = err.to_string();
            job.output = job.message.clone();
        }
    }
    hub.publish(ServerEvent::JobFinished {
        job_id: job.job_id.clone(),
        kind: "sync_offload".to_string(),
        album_id: Some(normalized),
        status: match job.status {
            SyncJobStatus::Completed => "completed",
            SyncJobStatus::Failed => "failed",
            SyncJobStatus::Running => "running",
        }
        .to_string(),
        message: job.message.clone(),
        transferred_count: Some(job.transferred_count),
        bytes_transferred: Some(job.bytes_transferred),
        duration_ms: job.duration_ms,
        average_speed_bps: job.average_speed_bps,
    });
    record_job(&job);
    job
}

async fn refresh_and_record_baseline(config: &AppConfig, album_id: &str) {
    let Ok(parsed) = validate_album_id(album_id) else {
        return;
    };
    let Ok(local_dir) = resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)
    else {
        return;
    };
    let norm = parsed.normalized_id.clone();
    let root = match_album_root(&config.roots, &norm)
        .cloned()
        .unwrap_or_else(|| crate::models::LibraryRoot {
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
            crate::scanner::scan_directory_files_with_rules(
                &local_dir,
                &norm,
                &root,
                year,
                &folder,
                &custom_exts,
                &rules,
            )
            .files
        } else {
            Vec::new()
        }
    });
    let (local_res, cloud_scan) = tokio::join!(local_future, get_cached_cloud_scan(config, true));
    if !cloud_scan.reachable {
        return;
    }
    let mut local_files = local_res.unwrap_or_default();
    let mut cloud_files = cloud_scan
        .albums
        .get(&parsed.normalized_id)
        .map(|s| s.files.clone())
        .unwrap_or_default();
    if config.folder_rules.exclude_exports_from_cloud_sync {
        local_files.retain(|f| !is_file_in_export_subfolder(&f.name, &config.folder_rules));
        cloud_files.retain(|f| !is_file_in_export_subfolder(&f.name, &config.folder_rules));
    }
    record_synced_album_baseline(config, &parsed.normalized_id, &local_files, &cloud_files);
}

/// Checks whether a blind one-way Push or Pull would risk overwriting changes on the opposite side
/// or clobbering unresolved conflicts/deletions. Returns `Some(comparison)` when blocked.
pub async fn check_safe_one_way_sync(
    config: &AppConfig,
    album_id: &str,
    direction: SyncDirection,
) -> Result<Option<AlbumSyncComparison>> {
    let comparison = compare_album(config, album_id, false).await?;
    let blocked = match (direction, comparison.sync_status) {
        (_, AlbumSyncStatus::Conflict) => true,
        (SyncDirection::Push, AlbumSyncStatus::CloudAhead) => true,
        (SyncDirection::Pull, AlbumSyncStatus::LocalAhead) => true,
        _ => false,
    };
    if blocked {
        Ok(Some(comparison))
    } else {
        Ok(None)
    }
}

pub fn make_conflict_copy_rel_path(rel_path: &str, stamp: &str) -> String {
    let normalized = rel_path.replace('\\', "/");
    let lower = normalized.to_ascii_lowercase();
    for sidecar_ext in [".rrdata", ".pp3", ".arp", ".dop", ".cos", ".xmp"] {
        if lower.ends_with(sidecar_ext) {
            let split = normalized.len() - sidecar_ext.len();
            return format!(
                "{}.cloud-conflict-{}{}",
                &normalized[..split],
                stamp,
                &normalized[split..]
            );
        }
    }
    if let Some((parent, file_name)) = normalized.rsplit_once('/') {
        if let Some((stem, ext)) = file_name.rsplit_once('.') {
            return format!("{}/{}.cloud-conflict-{}.{}", parent, stem, stamp, ext);
        }
        return format!("{}/{}.cloud-conflict-{}", parent, file_name, stamp);
    }
    if let Some((stem, ext)) = normalized.rsplit_once('.') {
        return format!("{}.cloud-conflict-{}.{}", stem, stamp, ext);
    }
    format!("{}.cloud-conflict-{}", normalized, stamp)
}

fn write_files_from_tmp(paths: &[String]) -> Result<PathBuf> {
    let tmp_path = std::env::temp_dir().join(format!("eridani-files-{}.lst", Uuid::new_v4()));
    let mut buf = Vec::new();
    for p in paths {
        buf.extend_from_slice(p.as_bytes());
        buf.push(0);
    }
    std::fs::write(&tmp_path, buf)?;
    Ok(tmp_path)
}

struct TmpPathGuard(PathBuf);
impl Drop for TmpPathGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn delete_remote_ssh_files(
    config: &AppConfig,
    album_id: &str,
    rel_paths: &[String],
) -> Result<()> {
    if rel_paths.is_empty() {
        return Ok(());
    }
    let clean_root = config.cloud_remote_path.trim_end_matches('/');
    let mut quoted_targets = Vec::with_capacity(rel_paths.len());
    for rel in rel_paths {
        let full = format!("{}/{}/{}", clean_root, album_id, rel.trim_start_matches('/'));
        quoted_targets.push(shell_single_quote(&full));
    }

    let mut args = vec![
        "-p".to_string(),
        config.cloud_ssh_port.to_string(),
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "ConnectTimeout=6".to_string(),
    ];
    if !config.cloud_ssh_key_path.trim().is_empty() {
        args.push("-i".to_string());
        args.push(config.cloud_ssh_key_path.clone());
    }
    let target = if config.cloud_ssh_user.trim().is_empty() {
        config.cloud_ssh_host.clone()
    } else {
        format!("{}@{}", config.cloud_ssh_user, config.cloud_ssh_host)
    };
    args.push(target);
    args.push(format!("rm -f -- {}", quoted_targets.join(" ")));

    let out = tokio::time::timeout(
        Duration::from_secs(30),
        Command::new("ssh").args(&args).output(),
    )
    .await??;
    if !out.status.success() {
        anyhow::bail!(
            "Failed to delete remote cloud files: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

pub async fn execute_sync_resolution(
    config: &AppConfig,
    req: SyncResolveRequest,
) -> SyncJobResult {
    let normalized = validate_album_id(&req.album_id)
        .map(|p| p.normalized_id)
        .unwrap_or_else(|_| req.album_id.clone());
    let job_id = Uuid::new_v4().to_string()[..8].to_string();
    let started_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let job_started = Instant::now();
    let hub = global_event_hub();
    let cancel_flag = hub.register_job(&job_id);

    let mut job = SyncJobResult {
        job_id: job_id.clone(),
        album_id: normalized.clone(),
        action: SyncJobAction::Resolve,
        status: SyncJobStatus::Running,
        started_at,
        finished_at: None,
        transferred_count: 0,
        bytes_transferred: 0,
        duration_ms: None,
        average_speed_bps: None,
        message: "Applying conflict resolution plan...".to_string(),
        output: String::new(),
    };

    hub.publish(ServerEvent::JobProgress {
        job_id: job_id.clone(),
        kind: "sync_resolve".to_string(),
        album_id: Some(normalized.clone()),
        status: "running".to_string(),
        phase: Some("transferring".to_string()),
        indeterminate: true,
        percent: 0,
        current_file: None,
        completed: 0,
        total: req.decisions.len(),
        bytes_transferred: Some(0),
        bytes_total: None,
        speed_bps: None,
        eta_seconds: None,
        elapsed_seconds: Some(0),
        current_file_bytes: None,
        current_file_total: None,
        current_file_percent: None,
        message: "Validating resolution plan...".to_string(),
        log_entry: Some(JobLogEntry::now(
            "info",
            None,
            format!("Preparing resolution plan for {}...", normalized),
            None,
            None,
            "info",
        )),
    });

    let result: Result<(usize, u64, String)> = async {
        let parsed = validate_album_id(&normalized)?;
        let local_dir = resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?;
        std::fs::create_dir_all(&local_dir)?;

        let mut keep_both = Vec::new();
        let mut merge_xmp = Vec::new();
        let mut push_paths = Vec::new();
        let mut pull_paths = Vec::new();
        let mut delete_local = Vec::new();
        let mut delete_cloud = Vec::new();

        for d in &req.decisions {
            // Validate every path strictly inside album dir.
            let _ = resolve_safe_album_file(&local_dir, &d.relative_path)?;
            let clean = d.relative_path.replace('\\', "/");
            match d.action {
                SyncResolutionAction::Unresolved => {
                    anyhow::bail!(
                        "Unresolved decision for \"{}\". Choose an action before applying.",
                        clean
                    );
                }
                SyncResolutionAction::Noop | SyncResolutionAction::Skip => {}
                SyncResolutionAction::PushToCloud => push_paths.push(clean),
                SyncResolutionAction::PullToLocal => pull_paths.push(clean),
                SyncResolutionAction::KeepBoth => keep_both.push(clean),
                SyncResolutionAction::MergeXmp => merge_xmp.push((clean, d.merged_xmp.clone())),
                SyncResolutionAction::DeleteLocal => delete_local.push(clean),
                SyncResolutionAction::DeleteCloud => delete_cloud.push(clean),
            }
        }

        let mut total_actions = 0usize;
        let mut total_bytes = 0u64;
        let mut log_lines = Vec::new();

        let cloud_scan = get_cached_cloud_scan(config, false).await;
        let cloud_meta_map: std::collections::HashMap<String, crate::models::FileEntryMeta> =
            cloud_scan
                .albums
                .get(&parsed.normalized_id)
                .map(|a| a.files.iter().map(|f| (f.name.clone(), f.clone())).collect())
                .unwrap_or_default();

        // 1. KeepBoth: preserve cloud version as timestamped conflict copy locally, then push both.
        let stamp = Utc::now().format("%Y%m%d-%H%M%S").to_string();
        for rel in &keep_both {
            if cancel_flag.load(Ordering::SeqCst) {
                anyhow::bail!("Cancelled by user");
            }
            let cloud_meta = cloud_meta_map.get(rel);
            let cloud_staged =
                fetch_cloud_file_to_staging(config, &parsed.normalized_id, rel, cloud_meta).await?;
            let mut copy_rel = make_conflict_copy_rel_path(rel, &stamp);
            let mut copy_abs = resolve_safe_album_file(&local_dir, &copy_rel)?;
            let mut suffix = 1usize;
            while copy_abs.exists() {
                copy_rel =
                    make_conflict_copy_rel_path(rel, &format!("{}-{}", stamp, suffix));
                copy_abs = resolve_safe_album_file(&local_dir, &copy_rel)?;
                suffix += 1;
            }
            if let Some(parent) = copy_abs.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&cloud_staged, &copy_abs)?;
            let msg = format!("Saved cloud copy as {}", copy_rel);
            log_lines.push(msg.clone());
            hub.publish(ServerEvent::JobProgress {
                job_id: job_id.clone(),
                kind: "sync_resolve".to_string(),
                album_id: Some(parsed.normalized_id.clone()),
                status: "running".to_string(),
                phase: Some("transferring".to_string()),
                indeterminate: true,
                percent: 15,
                current_file: Some(copy_rel.clone()),
                completed: total_actions,
                total: req.decisions.len(),
                bytes_transferred: Some(total_bytes),
                bytes_total: None,
                speed_bps: None,
                eta_seconds: None,
                elapsed_seconds: Some(job_started.elapsed().as_secs()),
                current_file_bytes: None,
                current_file_total: None,
                current_file_percent: None,
                message: msg.clone(),
                log_entry: Some(JobLogEntry::now(
                    "info",
                    Some(copy_rel.clone()),
                    msg,
                    None,
                    None,
                    "done",
                )),
            });
            // Push both the original local file and the preserved cloud conflict copy.
            push_paths.push(rel.clone());
            push_paths.push(copy_rel);
        }

        // 2. MergeXmp: write merged metadata locally, then push to cloud.
        for (rel, merged_opt) in &merge_xmp {
            if cancel_flag.load(Ordering::SeqCst) {
                anyhow::bail!("Cancelled by user");
            }
            let local_xmp = resolve_safe_album_file(&local_dir, rel)?;
            let merged = if let Some(m) = merged_opt.clone() {
                m
            } else {
                let local_bytes = std::fs::read(&local_xmp).ok();
                let cloud_bytes = read_cloud_file_bytes(
                    config,
                    &parsed.normalized_id,
                    rel,
                    cloud_meta_map.get(rel),
                    2 * 1024 * 1024,
                )
                .await
                .ok();
                diff_xmp_contents(rel, local_bytes.as_deref(), cloud_bytes.as_deref(), false)
                    .merged_preview
            };
            write_xmp_merged_metadata(&local_xmp, &merged)?;
            let msg = format!("Merged XMP metadata for {}", rel);
            log_lines.push(msg.clone());
            hub.publish(ServerEvent::JobProgress {
                job_id: job_id.clone(),
                kind: "sync_resolve".to_string(),
                album_id: Some(parsed.normalized_id.clone()),
                status: "running".to_string(),
                phase: Some("transferring".to_string()),
                indeterminate: true,
                percent: 25,
                current_file: Some(rel.clone()),
                completed: total_actions,
                total: req.decisions.len(),
                bytes_transferred: Some(total_bytes),
                bytes_total: None,
                speed_bps: None,
                eta_seconds: None,
                elapsed_seconds: Some(job_started.elapsed().as_secs()),
                current_file_bytes: None,
                current_file_total: None,
                current_file_percent: None,
                message: msg.clone(),
                log_entry: Some(JobLogEntry::now(
                    "update",
                    Some(rel.clone()),
                    msg,
                    None,
                    None,
                    "done",
                )),
            });
            push_paths.push(rel.clone());
        }

        // Deduplicate push/pull lists while preserving order.
        let dedup = |list: &mut Vec<String>| {
            let mut seen = std::collections::HashSet::new();
            list.retain(|p| seen.insert(p.clone()));
        };
        dedup(&mut push_paths);
        dedup(&mut pull_paths);

        // 3. Push selected files Local -> Cloud.
        if !push_paths.is_empty() {
            ensure_destination_directory(config, &parsed.normalized_id, SyncDirection::Push)
                .await?;
            if config.cloud_mode == CloudMode::Rclone {
                let raw_list = std::env::temp_dir().join(format!("eridani-rclone-{}.lst", Uuid::new_v4()));
                std::fs::write(&raw_list, push_paths.join("\n") + "\n")?;
                let _guard = TmpPathGuard(raw_list.clone());
                let res = crate::rclone::run_rclone_transfer(crate::rclone::RcloneTransferOptions {
                    config,
                    album_id: &parsed.normalized_id,
                    direction: SyncDirection::Push,
                    files_from: Some(&raw_list),
                    job_id: &job_id,
                    kind: "sync_resolve",
                    cancel_flag: Arc::clone(&cancel_flag),
                    preflight_files: push_paths.len(),
                    preflight_bytes: 0,
                    percent_range: (25, 65),
                    job_started,
                    timeout: Duration::from_secs(600),
                })
                .await?;
                total_actions += res.transferred_count.max(push_paths.len());
                total_bytes += res.bytes_transferred;
                if !res.output.is_empty() {
                    log_lines.push(res.output);
                }
            } else {
                let list_file = write_files_from_tmp(&push_paths)?;
                let _guard = TmpPathGuard(list_file.clone());
                let (src, dst, extra_args) =
                    build_rsync_endpoints(config, &parsed.normalized_id, SyncDirection::Push)?;
                let mut args = vec![
                    "-a".to_string(),
                    "-0".to_string(),
                    "-I".to_string(),
                    format!("--files-from={}", list_file.to_string_lossy()),
                    RSYNC_OUT_FORMAT_ARG.to_string(),
                    "--progress".to_string(),
                ];
                for ex in COMMON_EXCLUDES {
                    args.push((*ex).to_string());
                }
                args.extend(extra_args);
                args.push(src);
                args.push(dst);

                let res = run_rsync_transfer(RsyncTransferOptions {
                    args,
                    direction: SyncDirection::Push,
                    job_id: &job_id,
                    kind: "sync_resolve",
                    album_id: Some(&parsed.normalized_id),
                    cancel_flag: Arc::clone(&cancel_flag),
                    preflight_files: push_paths.len(),
                    preflight_bytes: 0,
                    percent_range: (25, 65),
                    job_started,
                    timeout: Duration::from_secs(600),
                })
                .await?;
                total_actions += res.transferred_count.max(push_paths.len());
                total_bytes += res.bytes_transferred;
                if !res.output.is_empty() {
                    log_lines.push(res.output);
                }
            }
        }

        // 4. Pull selected files Cloud -> Local.
        if !pull_paths.is_empty() {
            ensure_destination_directory(config, &parsed.normalized_id, SyncDirection::Pull)
                .await?;
            if config.cloud_mode == CloudMode::Rclone {
                let raw_list = std::env::temp_dir().join(format!("eridani-rclone-{}.lst", Uuid::new_v4()));
                std::fs::write(&raw_list, pull_paths.join("\n") + "\n")?;
                let _guard = TmpPathGuard(raw_list.clone());
                let res = crate::rclone::run_rclone_transfer(crate::rclone::RcloneTransferOptions {
                    config,
                    album_id: &parsed.normalized_id,
                    direction: SyncDirection::Pull,
                    files_from: Some(&raw_list),
                    job_id: &job_id,
                    kind: "sync_resolve",
                    cancel_flag: Arc::clone(&cancel_flag),
                    preflight_files: pull_paths.len(),
                    preflight_bytes: 0,
                    percent_range: (65, 92),
                    job_started,
                    timeout: Duration::from_secs(600),
                })
                .await?;
                total_actions += res.transferred_count.max(pull_paths.len());
                total_bytes += res.bytes_transferred;
                if !res.output.is_empty() {
                    log_lines.push(res.output);
                }
            } else {
                let list_file = write_files_from_tmp(&pull_paths)?;
                let _guard = TmpPathGuard(list_file.clone());
                let (src, dst, extra_args) =
                    build_rsync_endpoints(config, &parsed.normalized_id, SyncDirection::Pull)?;
                let mut args = vec![
                    "-a".to_string(),
                    "-0".to_string(),
                    "-I".to_string(),
                    format!("--files-from={}", list_file.to_string_lossy()),
                    RSYNC_OUT_FORMAT_ARG.to_string(),
                    "--progress".to_string(),
                ];
                for ex in COMMON_EXCLUDES {
                    args.push((*ex).to_string());
                }
                args.extend(extra_args);
                args.push(src);
                args.push(dst);

                let res = run_rsync_transfer(RsyncTransferOptions {
                    args,
                    direction: SyncDirection::Pull,
                    job_id: &job_id,
                    kind: "sync_resolve",
                    album_id: Some(&parsed.normalized_id),
                    cancel_flag: Arc::clone(&cancel_flag),
                    preflight_files: pull_paths.len(),
                    preflight_bytes: 0,
                    percent_range: (65, 92),
                    job_started,
                    timeout: Duration::from_secs(600),
                })
                .await?;
                total_actions += res.transferred_count.max(pull_paths.len());
                total_bytes += res.bytes_transferred;
                if !res.output.is_empty() {
                    log_lines.push(res.output);
                }
            }
        }

        // 5. Explicitly selected local deletions.
        for rel in &delete_local {
            let p = resolve_safe_album_file(&local_dir, rel)?;
            if p.is_file() {
                std::fs::remove_file(&p)?;
                total_actions += 1;
                let msg = format!("Deleted local file {}", rel);
                log_lines.push(msg.clone());
                hub.publish(ServerEvent::JobProgress {
                    job_id: job_id.clone(),
                    kind: "sync_resolve".to_string(),
                    album_id: Some(parsed.normalized_id.clone()),
                    status: "running".to_string(),
                    phase: Some("removing".to_string()),
                    indeterminate: false,
                    percent: 94,
                    current_file: Some(rel.clone()),
                    completed: total_actions,
                    total: req.decisions.len(),
                    bytes_transferred: Some(total_bytes),
                    bytes_total: None,
                    speed_bps: None,
                    eta_seconds: None,
                    elapsed_seconds: Some(job_started.elapsed().as_secs()),
                    current_file_bytes: None,
                    current_file_total: None,
                    current_file_percent: None,
                    message: msg.clone(),
                    log_entry: Some(JobLogEntry::now(
                        "delete",
                        Some(rel.clone()),
                        msg,
                        None,
                        None,
                        "done",
                    )),
                });
                if let Some(parent) = p.parent() {
                    if parent != local_dir {
                        if let Ok(mut rd) = std::fs::read_dir(parent) {
                            if rd.next().is_none() {
                                let _ = std::fs::remove_dir(parent);
                            }
                        }
                    }
                }
            }
        }

        // 6. Explicitly selected cloud deletions.
        if !delete_cloud.is_empty() {
            if config.cloud_mode == CloudMode::Local {
                let cloud_dir =
                    resolve_album_path(Path::new(&config.cloud_local_path), &parsed.normalized_id)?;
                for rel in &delete_cloud {
                    let p = resolve_safe_album_file(&cloud_dir, rel)?;
                    if p.is_file() {
                        std::fs::remove_file(&p)?;
                        total_actions += 1;
                        let msg = format!("Deleted cloud file {}", rel);
                        log_lines.push(msg.clone());
                        if let Some(parent) = p.parent() {
                            if parent != cloud_dir {
                                if let Ok(mut rd) = std::fs::read_dir(parent) {
                                    if rd.next().is_none() {
                                        let _ = std::fs::remove_dir(parent);
                                    }
                                }
                            }
                        }
                    }
                }
            } else if config.cloud_mode == CloudMode::Rclone {
                crate::rclone::delete_rclone_files(config, &parsed.normalized_id, &delete_cloud)
                    .await?;
                total_actions += delete_cloud.len();
                for rel in &delete_cloud {
                    log_lines.push(format!("Deleted cloud file {}", rel));
                }
            } else {
                delete_remote_ssh_files(config, &parsed.normalized_id, &delete_cloud).await?;
                total_actions += delete_cloud.len();
                for rel in &delete_cloud {
                    log_lines.push(format!("Deleted cloud file {}", rel));
                }
            }
        }

        Ok((total_actions, total_bytes, log_lines.join("\n")))
    }
    .await;

    hub.unregister_job(&job_id);
    invalidate_cloud_scan_cache();
    let duration_ms = job_started.elapsed().as_millis() as u64;
    job.duration_ms = Some(duration_ms);
    job.finished_at = Some(Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    match result {
        Ok((count, bytes, output)) => {
            refresh_and_record_baseline(config, &normalized).await;
            job.status = SyncJobStatus::Completed;
            job.transferred_count = count;
            job.bytes_transferred = bytes;
            job.average_speed_bps = if duration_ms > 0 && bytes > 0 {
                Some(((bytes as f64) / (duration_ms as f64 / 1000.0)).round() as u64)
            } else {
                None
            };
            job.output = output;
            job.message = format!(
                "Resolved sync plan ({} action{}, {}).",
                count,
                if count == 1 { "" } else { "s" },
                format_bytes_human(bytes)
            );
        }
        Err(err) => {
            job.status = SyncJobStatus::Failed;
            job.message = err.to_string();
            job.output = job.message.clone();
        }
    }
    hub.publish(ServerEvent::JobFinished {
        job_id: job.job_id.clone(),
        kind: "sync_resolve".to_string(),
        album_id: Some(normalized),
        status: match job.status {
            SyncJobStatus::Completed => "completed",
            SyncJobStatus::Failed => "failed",
            SyncJobStatus::Running => "running",
        }
        .to_string(),
        message: job.message.clone(),
        transferred_count: Some(job.transferred_count),
        bytes_transferred: Some(job.bytes_transferred),
        duration_ms: job.duration_ms,
        average_speed_bps: job.average_speed_bps,
    });
    record_job(&job);
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rsync_itemized_output() {
        let out = [
            ">f+++++++++ L1004213.DNG",
            ">f+++++++ Raw/R0001323.DNG",
            ">f.st...... L1004210.DNG.rrdata",
            ".d..t...... ./",
        ]
        .join("\n");
        let items = parse_rsync_itemized_output(&out, SyncDirection::Push);
        assert_eq!(
            items,
            vec![
                SyncDiffItem {
                    relative_path: "L1004213.DNG".to_string(),
                    action: SyncAction::Upload,
                    itemize_code: ">f+++++++++".to_string(),
                    size_bytes: None,
                },
                SyncDiffItem {
                    relative_path: "Raw/R0001323.DNG".to_string(),
                    action: SyncAction::Upload,
                    itemize_code: ">f+++++++".to_string(),
                    size_bytes: None,
                },
                SyncDiffItem {
                    relative_path: "L1004210.DNG.rrdata".to_string(),
                    action: SyncAction::Update,
                    itemize_code: ">f.st......".to_string(),
                    size_bytes: None,
                },
            ]
        );
    }

    #[test]
    fn parses_rsync_out_format_with_sizes_spaces_and_deletions() {
        let out = [
            ">f+++++++++ 14500123 Raw/My Photo 01.DNG",
            "<f.st...... 2048 R0000861.JPG",
            "*deleting old/unused.jpg",
            ".d..t...... 64 ./",
        ]
        .join("\n");
        let push_items = parse_rsync_itemized_output(&out, SyncDirection::Push);
        assert_eq!(
            push_items,
            vec![
                SyncDiffItem {
                    relative_path: "Raw/My Photo 01.DNG".to_string(),
                    action: SyncAction::Upload,
                    itemize_code: ">f+++++++++".to_string(),
                    size_bytes: Some(14_500_123),
                },
                SyncDiffItem {
                    relative_path: "R0000861.JPG".to_string(),
                    action: SyncAction::Update,
                    itemize_code: "<f.st......".to_string(),
                    size_bytes: Some(2048),
                },
                SyncDiffItem {
                    relative_path: "old/unused.jpg".to_string(),
                    action: SyncAction::Delete,
                    itemize_code: "*deleting".to_string(),
                    size_bytes: None,
                },
            ]
        );
    }

    #[test]
    fn parses_openrsync_and_gnu_rsync_progress_lines() {
        // macOS openrsync mid-file
        let open_mid = "         655360  44%  638.01KB/s   00:00:01";
        let c1 = parse_rsync_progress_line(open_mid).expect("should parse openrsync mid-file");
        assert_eq!(c1.bytes_done, 655_360);
        assert_eq!(c1.file_percent, 44);
        assert_eq!(c1.speed_bps, (638.01 * 1024.0_f64).round() as u64);
        assert!(!c1.is_file_complete);
        assert_eq!(c1.to_check_remaining, None);

        // macOS openrsync completion
        let open_done = "        3000000 100%    1.43MB/s   00:00:02 (xfer#2, to-check=2/3)";
        let c2 = parse_rsync_progress_line(open_done).expect("should parse openrsync completion");
        assert_eq!(c2.bytes_done, 3_000_000);
        assert_eq!(c2.file_percent, 100);
        assert_eq!(c2.speed_bps, (1.43 * 1024.0 * 1024.0_f64).round() as u64);
        assert!(c2.is_file_complete);
        assert_eq!(c2.to_check_remaining, Some(2));
        assert_eq!(c2.to_check_total, Some(3));

        // GNU rsync 3.x comma-formatted bytes + kB/s + xfr#/to-chk
        let gnu_done = "      1,048,576  78%   12.34MB/s    0:00:01 (xfr#1, to-chk=4/10)";
        let c3 = parse_rsync_progress_line(gnu_done).expect("should parse GNU rsync line");
        assert_eq!(c3.bytes_done, 1_048_576);
        assert_eq!(c3.file_percent, 78);
        assert!(c3.is_file_complete);
        assert_eq!(c3.to_check_remaining, Some(4));
        assert_eq!(c3.to_check_total, Some(10));

        assert!(parse_rsync_progress_line(">f+++++++++ 1024 foo.jpg").is_none());
    }

    #[tokio::test]
    async fn streams_local_rsync_progress_events_with_totals_and_logs() {
        let tmp = tempfile::TempDir::new().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let data_a = vec![42u8; 400_000];
        let data_b = vec![7u8; 600_000];
        std::fs::write(src.join("alpha.bin"), &data_a).unwrap();
        std::fs::write(src.join("beta.bin"), &data_b).unwrap();

        let src_arg = format!("{}/", src.to_string_lossy().trim_end_matches('/'));
        let dst_arg = format!("{}/", dst.to_string_lossy().trim_end_matches('/'));
        let args = vec![
            "-a".to_string(),
            RSYNC_OUT_FORMAT_ARG.to_string(),
            "--progress".to_string(),
            src_arg,
            dst_arg,
        ];

        let (preflight_files, preflight_bytes) =
            run_rsync_dry_run_preflight(&args, SyncDirection::Push).await;
        assert_eq!(preflight_files, 2);
        assert_eq!(preflight_bytes, 1_000_000);

        let hub = global_event_hub();
        let mut rx = hub.subscribe();
        let job_id = format!("test-{}", Uuid::new_v4().to_string()[..8].to_string());
        let cancel_flag = hub.register_job(&job_id);

        let res = run_rsync_transfer(RsyncTransferOptions {
            args,
            direction: SyncDirection::Push,
            job_id: &job_id,
            kind: "sync_push",
            album_id: Some("Personal/2026/Test"),
            cancel_flag,
            preflight_files,
            preflight_bytes,
            percent_range: (0, 99),
            job_started: Instant::now(),
            timeout: Duration::from_secs(30),
        })
        .await
        .expect("rsync transfer should succeed");

        hub.unregister_job(&job_id);
        hub.publish(ServerEvent::JobFinished {
            job_id: job_id.clone(),
            kind: "sync_push".to_string(),
            album_id: Some("Personal/2026/Test".to_string()),
            status: "completed".to_string(),
            message: "done".to_string(),
            transferred_count: Some(res.transferred_count),
            bytes_transferred: Some(res.bytes_transferred),
            duration_ms: Some(10),
            average_speed_bps: None,
        });

        assert_eq!(res.transferred_count, 2);
        assert_eq!(res.bytes_transferred, 1_000_000);

        let mut saw_positive_percent = false;
        let mut done_logs = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let ServerEvent::JobProgress {
                job_id: ev_job,
                percent,
                bytes_total,
                bytes_transferred,
                log_entry,
                ..
            } = ev
            {
                if ev_job != job_id {
                    continue;
                }
                assert_eq!(bytes_total, Some(1_000_000));
                if percent > 0 && bytes_transferred.unwrap_or(0) > 0 {
                    saw_positive_percent = true;
                }
                if let Some(entry) = log_entry {
                    if entry.status == "done" {
                        done_logs.push(entry);
                    }
                }
            }
        }
        assert!(saw_positive_percent, "expected determinate progress event with percent > 0");
        assert_eq!(done_logs.len(), 2, "expected 2 completed file log entries");
    }
}
