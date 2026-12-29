use crate::config::{match_album_root, validate_album_id};
use crate::events::{global_event_hub, JobLogEntry, ServerEvent};
use crate::models::{
    AppConfig, CloudConnectionStatus, CloudMode, FileEntryMeta, FolderRulesConfig, LibraryRoot,
    SyncAction, SyncDiffItem, SyncDiffResult, SyncDirection,
};
use crate::scanner::{
    classify_file_kind_with_custom, split_remote_file_path, CloudScanResult, ScannedAlbumFiles,
};
use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

const RCLONE_EXCLUDES: &[&str] = &[
    "--exclude", ".DS_Store",
    "--exclude", "@eaDir/**",
    "--exclude", "._*",
    "--exclude", "Thumbs.db",
];

pub fn rclone_bin(config: &AppConfig) -> &str {
    let trimmed = config.cloud_rclone_bin.trim();
    if trimmed.is_empty() {
        "rclone"
    } else {
        trimmed
    }
}

pub fn build_rclone_spec(remote_root: &str, sub_path: &str) -> String {
    let base = remote_root.trim().trim_end_matches('/');
    let sub = sub_path.trim().replace('\\', "/");
    let sub = sub.trim_matches('/');
    if sub.is_empty() {
        return base.to_string();
    }
    if base.ends_with(':') {
        format!("{}{}", base, sub)
    } else {
        format!("{}/{}", base, sub)
    }
}

pub async fn list_rclone_remotes(bin: &str) -> Result<Vec<String>> {
    let effective = if bin.trim().is_empty() { "rclone" } else { bin.trim() };
    let out = tokio::time::timeout(
        Duration::from_secs(6),
        Command::new(effective).arg("listremotes").output(),
    )
    .await??;
    if !out.status.success() {
        bail!(
            "rclone listremotes failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let remotes = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    Ok(remotes)
}

pub async fn test_rclone_connection(config: &AppConfig) -> CloudConnectionStatus {
    let started = Instant::now();
    let checked_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let bin = rclone_bin(config);

    let rclone_version = match tokio::time::timeout(
        Duration::from_secs(5),
        Command::new(bin).arg("version").output(),
    )
    .await
    {
        Ok(Ok(out)) if out.status.success() => String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .map(|s| s.trim().to_string()),
        _ => {
            return CloudConnectionStatus {
                mode: CloudMode::Rclone,
                reachable: false,
                message: format!("rclone binary was not found or failed to execute ({}).", bin),
                latency_ms: None,
                rsync_version: None,
                rclone_version: None,
                checked_at,
            };
        }
    };

    let remote = config.cloud_rclone_remote.trim();
    if remote.is_empty() {
        return CloudConnectionStatus {
            mode: CloudMode::Rclone,
            reachable: false,
            message: "Enter an rclone remote path (e.g. b2:my-bucket/PhotoArchive).".to_string(),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            rsync_version: None,
            rclone_version,
            checked_at,
        };
    }

    match tokio::time::timeout(
        Duration::from_secs(12),
        Command::new(bin).args(["lsd", remote]).output(),
    )
    .await
    {
        Ok(Ok(out)) if out.status.success() => CloudConnectionStatus {
            mode: CloudMode::Rclone,
            reachable: true,
            message: format!("Connected to rclone remote ({})", remote),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            rsync_version: None,
            rclone_version,
            checked_at,
        },
        Ok(Ok(out)) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            CloudConnectionStatus {
                mode: CloudMode::Rclone,
                reachable: false,
                message: format!("rclone connection failed: {}", err),
                latency_ms: Some(started.elapsed().as_millis() as u64),
                rsync_version: None,
                rclone_version,
                checked_at,
            }
        }
        Ok(Err(err)) => CloudConnectionStatus {
            mode: CloudMode::Rclone,
            reachable: false,
            message: format!("rclone connection failed: {}", err),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            rsync_version: None,
            rclone_version,
            checked_at,
        },
        Err(_) => CloudConnectionStatus {
            mode: CloudMode::Rclone,
            reachable: false,
            message: "rclone connection timed out.".to_string(),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            rsync_version: None,
            rclone_version,
            checked_at,
        },
    }
}

#[derive(Deserialize)]
struct RcloneLsJsonEntry {
    #[serde(rename = "Path")]
    path: String,
    #[serde(rename = "Size", default)]
    size: i64,
    #[serde(rename = "ModTime", default)]
    mod_time: String,
    #[serde(rename = "IsDir", default)]
    is_dir: bool,
}

pub fn parse_rclone_lsjson_output_with_rules(
    stdout: &str,
    remote_root: &str,
    roots: &[LibraryRoot],
    custom_exts: &[String],
    rules: &FolderRulesConfig,
) -> Result<HashMap<String, ScannedAlbumFiles>> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Ok(HashMap::new());
    }
    let entries: Vec<RcloneLsJsonEntry> = serde_json::from_str(trimmed)?;
    let mut result: HashMap<String, ScannedAlbumFiles> = HashMap::new();

    for item in entries {
        if item.is_dir {
            continue;
        }
        let rel = item.path.replace('\\', "/");
        let parts: Vec<&str> = rel.trim_start_matches('/').split('/').collect();
        let Some((album_id_raw, file_name)) = split_remote_file_path(&parts, roots, rules) else {
            continue;
        };
        let Ok(parsed) = validate_album_id(&album_id_raw) else {
            continue;
        };
        let Some(root) = match_album_root(roots, &parsed.normalized_id) else {
            continue;
        };

        let dir_path = build_rclone_spec(remote_root, &parsed.normalized_id);
        let entry = result
            .entry(parsed.normalized_id.clone())
            .or_insert_with(|| ScannedAlbumFiles {
                album_id: parsed.normalized_id.clone(),
                root_id: root.id.clone(),
                root_label: root.label.clone(),
                root_publish_by_default: root.publish_by_default,
                year: parsed.year.clone(),
                folder_name: parsed.folder_name.clone(),
                dir_path,
                files: Vec::new(),
                total_bytes: 0,
                latest_mtime_ms: 0.0,
            });

        let size = item.size.max(0) as u64;
        let mtime_ms = DateTime::parse_from_rfc3339(&item.mod_time)
            .map(|dt| dt.timestamp_millis() as f64)
            .unwrap_or(0.0);
        let kind = classify_file_kind_with_custom(&file_name, custom_exts);
        entry.files.push(FileEntryMeta {
            name: file_name,
            size,
            mtime_ms,
            kind,
        });
        entry.total_bytes += size;
        if mtime_ms > entry.latest_mtime_ms {
            entry.latest_mtime_ms = mtime_ms;
        }
    }

    Ok(result)
}

pub fn parse_rclone_lsjson_output(
    stdout: &str,
    remote_root: &str,
    roots: &[LibraryRoot],
    custom_exts: &[String],
) -> Result<HashMap<String, ScannedAlbumFiles>> {
    parse_rclone_lsjson_output_with_rules(
        stdout,
        remote_root,
        roots,
        custom_exts,
        &FolderRulesConfig::default(),
    )
}

pub async fn scan_rclone_root(config: &AppConfig) -> CloudScanResult {
    let remote = config.cloud_rclone_remote.trim();
    if remote.is_empty() {
        return CloudScanResult {
            reachable: false,
            albums: HashMap::new(),
            error: Some("rclone remote path is not configured.".to_string()),
        };
    }

    let bin = rclone_bin(config);
    let out = tokio::time::timeout(
        Duration::from_secs(30),
        Command::new(bin)
            .args(["lsjson", "-R", "--files-only", remote])
            .output(),
    )
    .await;

    match out {
        Ok(Ok(res)) if res.status.success() => {
            let stdout = String::from_utf8_lossy(&res.stdout);
            match parse_rclone_lsjson_output_with_rules(
                &stdout,
                remote,
                &config.roots,
                &config.editor.sidecar_extensions,
                &config.folder_rules,
            ) {
                Ok(albums) => CloudScanResult {
                    reachable: true,
                    albums,
                    error: None,
                },
                Err(err) => CloudScanResult {
                    reachable: false,
                    albums: HashMap::new(),
                    error: Some(format!("Failed to parse rclone lsjson output: {}", err)),
                },
            }
        }
        Ok(Ok(res)) => {
            let msg = String::from_utf8_lossy(&res.stderr).trim().to_string();
            CloudScanResult {
                reachable: false,
                albums: HashMap::new(),
                error: Some(if msg.is_empty() {
                    format!("rclone exited with {}", res.status)
                } else {
                    msg
                }),
            }
        }
        Ok(Err(err)) => CloudScanResult {
            reachable: false,
            albums: HashMap::new(),
            error: Some(err.to_string()),
        },
        Err(_) => CloudScanResult {
            reachable: false,
            albums: HashMap::new(),
            error: Some("Timed out scanning rclone remote.".to_string()),
        },
    }
}

pub fn parse_rclone_check_combined(stdout: &str, direction: SyncDirection) -> Vec<SyncDiffItem> {
    let mut items = Vec::new();
    for raw in stdout.lines() {
        let line = raw.trim_end();
        if line.len() < 3 {
            continue;
        }
        let code = &line[..1];
        if &line[1..2] != " " {
            continue;
        }
        let rel = line[2..].trim().to_string();
        if rel.is_empty() || code == "=" {
            continue;
        }
        let action = match (direction, code) {
            (SyncDirection::Push, "-") | (SyncDirection::Push, "+") => SyncAction::Upload,
            (SyncDirection::Push, "*") | (SyncDirection::Push, "!") => SyncAction::Update,
            (SyncDirection::Pull, _) => SyncAction::Download,
            _ => SyncAction::Update,
        };
        items.push(SyncDiffItem {
            relative_path: rel,
            action,
            itemize_code: format!("rclone:{}", code),
            size_bytes: None,
        });
    }
    items
}

pub fn parse_rclone_dry_run_json(combined: &str, direction: SyncDirection) -> Vec<SyncDiffItem> {
    let mut items = Vec::new();
    for line in combined.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let Some(obj) = val.get("object").and_then(|v| v.as_str()) else {
            continue;
        };
        let msg = val.get("msg").and_then(|v| v.as_str()).unwrap_or("");
        let msg_lower = msg.to_ascii_lowercase();
        if !msg_lower.contains("skipped copy")
            && !msg_lower.contains("skipped update")
            && !msg_lower.contains("copied")
        {
            continue;
        }
        let size_bytes = val.get("size").and_then(|v| v.as_u64());
        let action = match direction {
            SyncDirection::Pull => SyncAction::Download,
            SyncDirection::Push => {
                if msg_lower.contains("update") || msg_lower.contains("replace") {
                    SyncAction::Update
                } else {
                    SyncAction::Upload
                }
            }
        };
        items.push(SyncDiffItem {
            relative_path: obj.to_string(),
            action,
            itemize_code: "rclone".to_string(),
            size_bytes,
        });
    }
    items
}

pub async fn preview_rclone_sync(
    config: &AppConfig,
    album_id: &str,
    direction: SyncDirection,
    use_checksum: bool,
    cancel_flag: Option<&AtomicBool>,
    timeout: Duration,
) -> Result<SyncDiffResult> {
    let parsed = validate_album_id(album_id)?;
    let bin = rclone_bin(config);
    let local_dir = crate::config::resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?;
    let remote_spec = build_rclone_spec(&config.cloud_rclone_remote, &parsed.normalized_id);

    let (src, dst) = match direction {
        SyncDirection::Push => (local_dir.to_string_lossy().into_owned(), remote_spec),
        SyncDirection::Pull => (remote_spec, local_dir.to_string_lossy().into_owned()),
    };

    let mut args = if use_checksum {
        vec![
            "check".to_string(),
            src,
            dst,
            "--one-way".to_string(),
            "--combined".to_string(),
            "-".to_string(),
        ]
    } else {
        vec![
            "copy".to_string(),
            src,
            dst,
            "--dry-run".to_string(),
            "--use-json-log".to_string(),
        ]
    };
    let dir_excludes = crate::sync::collect_album_sync_excludes(config, &parsed.normalized_id).await;
    for ex in RCLONE_EXCLUDES {
        args.push((*ex).to_string());
    }
    for dir_name in &dir_excludes {
        args.push("--exclude".to_string());
        args.push(format!("/{}/**", dir_name));
    }

    let command_preview = format!("{} {}", bin, args.join(" "));
    let out = if let Some(flag) = cancel_flag {
        let mut child = Command::new(bin)
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdout_h = child.stdout.take();
        let stderr_h = child.stderr.take();
        let st_task = tokio::spawn(async move {
            let mut s = Vec::new();
            if let Some(mut r) = stdout_h {
                let _ = tokio::io::AsyncReadExt::read_to_end(&mut r, &mut s).await;
            }
            s
        });
        let se_task = tokio::spawn(async move {
            let mut s = Vec::new();
            if let Some(mut r) = stderr_h {
                let _ = tokio::io::AsyncReadExt::read_to_end(&mut r, &mut s).await;
            }
            s
        });
        let deadline = Instant::now() + timeout;
        let mut poll = tokio::time::interval(Duration::from_millis(200));
        let status = loop {
            if flag.load(Ordering::SeqCst) {
                let _ = child.kill().await;
                let _ = child.wait().await;
                bail!("Cancelled by user");
            }
            if Instant::now() >= deadline {
                let _ = child.kill().await;
                let _ = child.wait().await;
                bail!("rclone preview timed out after {}s", timeout.as_secs());
            }
            tokio::select! {
                res = child.wait() => break res?,
                _ = poll.tick() => {}
            }
        };
        std::process::Output {
            status,
            stdout: st_task.await.unwrap_or_default(),
            stderr: se_task.await.unwrap_or_default(),
        }
    } else {
        tokio::time::timeout(timeout, Command::new(bin).args(&args).output()).await??
    };

    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let combined = format!("{}\n{}", stdout, stderr);

    let items = if use_checksum {
        let parsed_items = parse_rclone_check_combined(&stdout, direction);
        // `rclone check` returns non-zero when differences are found, which is expected.
        if !out.status.success() && parsed_items.is_empty() && !stderr.trim().is_empty() {
            bail!("rclone check failed: {}", stderr.trim());
        }
        parsed_items
    } else {
        if !out.status.success() {
            bail!(
                "rclone dry-run failed ({}): {}",
                out.status,
                stderr.trim()
            );
        }
        parse_rclone_dry_run_json(&combined, direction)
    };

    let total_changes = items.len();
    let total_bytes: u64 = items.iter().filter_map(|i| i.size_bytes).sum();
    Ok(SyncDiffResult {
        album_id: parsed.normalized_id,
        direction,
        command_preview,
        items,
        total_changes,
        total_bytes,
        raw_output: combined.trim().to_string(),
    })
}

pub struct RcloneTransferResult {
    pub transferred_count: usize,
    pub bytes_transferred: u64,
    pub output: String,
}

pub struct RcloneTransferOptions<'a> {
    pub config: &'a AppConfig,
    pub album_id: &'a str,
    pub direction: SyncDirection,
    pub files_from: Option<&'a Path>,
    pub job_id: &'a str,
    pub kind: &'a str,
    pub cancel_flag: Arc<AtomicBool>,
    pub preflight_files: usize,
    pub preflight_bytes: u64,
    pub percent_range: (u8, u8),
    pub job_started: Instant,
    pub timeout: Duration,
}

pub async fn run_rclone_transfer(opts: RcloneTransferOptions<'_>) -> Result<RcloneTransferResult> {
    let parsed = validate_album_id(opts.album_id)?;
    let bin = rclone_bin(opts.config);
    let local_dir = crate::config::resolve_album_path(
        Path::new(&opts.config.local_root),
        &parsed.normalized_id,
    )?;
    let remote_spec = build_rclone_spec(&opts.config.cloud_rclone_remote, &parsed.normalized_id);

    let (src, dst) = match opts.direction {
        SyncDirection::Push => (local_dir.to_string_lossy().into_owned(), remote_spec),
        SyncDirection::Pull => {
            std::fs::create_dir_all(&local_dir)?;
            (remote_spec, local_dir.to_string_lossy().into_owned())
        }
    };

    let mut args = vec![
        "copy".to_string(),
        src,
        dst,
        "--use-json-log".to_string(),
        "--stats".to_string(),
        "1s".to_string(),
    ];
    if let Some(ff) = opts.files_from {
        args.push("--files-from-raw".to_string());
        args.push(ff.to_string_lossy().into_owned());
    } else {
        let dir_excludes =
            crate::sync::collect_album_sync_excludes(opts.config, &parsed.normalized_id).await;
        for ex in RCLONE_EXCLUDES {
            args.push((*ex).to_string());
        }
        for dir_name in &dir_excludes {
            args.push("--exclude".to_string());
            args.push(format!("/{}/**", dir_name));
        }
    }

    let mut child = Command::new(bin)
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let stderr_pipe = child.stderr.take();
    let stdout_pipe = child.stdout.take();
    let hub = global_event_hub();

    let (p_start, p_end) = opts.percent_range;
    let p_span = p_end.saturating_sub(p_start) as f64;
    let job_id_owned = opts.job_id.to_string();
    let kind_owned = opts.kind.to_string();
    let album_owned = parsed.normalized_id.clone();
    let job_started = opts.job_started;
    let preflight_files = opts.preflight_files;
    let preflight_bytes = opts.preflight_bytes;
    let dir_action = match opts.direction {
        SyncDirection::Push => "upload",
        SyncDirection::Pull => "download",
    };

    let parse_stream = async move {
        let mut lines_out = Vec::new();
        let mut transferred_count = 0usize;
        let mut bytes_transferred = 0u64;

        let mut reader_err = stderr_pipe.map(|p| BufReader::new(p).lines());
        let mut reader_out = stdout_pipe.map(|p| BufReader::new(p).lines());

        let handle_line = |line: String,
                           lines_out: &mut Vec<String>,
                           transferred_count: &mut usize,
                           bytes_transferred: &mut u64| {
            lines_out.push(line.clone());
            let trimmed = line.trim();
            if !trimmed.starts_with('{') {
                return;
            }
            let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                return;
            };
            if let Some(stats) = val.get("stats") {
                let bytes = stats.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0);
                let total_b = stats
                    .get("totalBytes")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(preflight_bytes);
                let transfers = stats.get("transfers").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let total_t = stats
                    .get("totalTransfers")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(preflight_files as u64) as usize;
                let speed = stats.get("speed").and_then(|v| v.as_f64()).map(|f| f.round() as u64);
                let eta = stats.get("eta").and_then(|v| v.as_u64());
                *bytes_transferred = (*bytes_transferred).max(bytes);
                *transferred_count = (*transferred_count).max(transfers);

                let ratio = if total_b > 0 {
                    (bytes as f64 / total_b as f64).clamp(0.0, 1.0)
                } else if total_t > 0 {
                    (transfers as f64 / total_t as f64).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let pct = (p_start as f64 + ratio * p_span).round().clamp(0.0, 99.0) as u8;
                hub.publish(ServerEvent::JobProgress {
                    job_id: job_id_owned.clone(),
                    kind: kind_owned.clone(),
                    album_id: Some(album_owned.clone()),
                    status: "running".to_string(),
                    phase: Some("transferring".to_string()),
                    indeterminate: total_b == 0 && total_t == 0,
                    percent: pct,
                    current_file: None,
                    completed: transfers,
                    total: total_t,
                    bytes_transferred: Some(bytes),
                    bytes_total: (total_b > 0).then_some(total_b),
                    speed_bps: speed,
                    eta_seconds: eta,
                    elapsed_seconds: Some(job_started.elapsed().as_secs()),
                    current_file_bytes: None,
                    current_file_total: None,
                    current_file_percent: None,
                    message: format!("rclone transferring {}/{}", transfers, total_t),
                    log_entry: None,
                });
            } else if let Some(obj) = val.get("object").and_then(|v| v.as_str()) {
                let msg = val.get("msg").and_then(|v| v.as_str()).unwrap_or("");
                if msg.to_ascii_lowercase().contains("copied") {
                    *transferred_count += 1;
                    let sz = val.get("size").and_then(|v| v.as_u64());
                    hub.publish(ServerEvent::JobProgress {
                        job_id: job_id_owned.clone(),
                        kind: kind_owned.clone(),
                        album_id: Some(album_owned.clone()),
                        status: "running".to_string(),
                        phase: Some("transferring".to_string()),
                        indeterminate: false,
                        percent: p_start,
                        current_file: Some(obj.to_string()),
                        completed: *transferred_count,
                        total: preflight_files.max(*transferred_count),
                        bytes_transferred: Some(*bytes_transferred),
                        bytes_total: (preflight_bytes > 0).then_some(preflight_bytes),
                        speed_bps: None,
                        eta_seconds: None,
                        elapsed_seconds: Some(job_started.elapsed().as_secs()),
                        current_file_bytes: sz,
                        current_file_total: sz,
                        current_file_percent: Some(100),
                        message: format!("Copied {}", obj),
                        log_entry: Some(JobLogEntry::now(
                            dir_action,
                            Some(obj.to_string()),
                            format!("{} {}", if dir_action == "upload" { "Uploaded" } else { "Downloaded" }, obj),
                            sz,
                            None,
                            "done",
                        )),
                    });
                }
            }
        };

        while reader_err.is_some() || reader_out.is_some() {
            tokio::select! {
                res = async { reader_err.as_mut().unwrap().next_line().await }, if reader_err.is_some() => {
                    match res {
                        Ok(Some(line)) => handle_line(line, &mut lines_out, &mut transferred_count, &mut bytes_transferred),
                        _ => reader_err = None,
                    }
                }
                res = async { reader_out.as_mut().unwrap().next_line().await }, if reader_out.is_some() => {
                    match res {
                        Ok(Some(line)) => handle_line(line, &mut lines_out, &mut transferred_count, &mut bytes_transferred),
                        _ => reader_out = None,
                    }
                }
            }
        }
        (transferred_count, bytes_transferred, lines_out.join("\n"))
    };

    let reader_task = tokio::spawn(parse_stream);
    let deadline = Instant::now() + opts.timeout;
    let mut poll = tokio::time::interval(Duration::from_millis(200));
    let status = loop {
        if opts.cancel_flag.load(Ordering::SeqCst) {
            let _ = child.kill().await;
            let _ = child.wait().await;
            reader_task.abort();
            bail!("Cancelled by user");
        }
        if Instant::now() >= deadline {
            let _ = child.kill().await;
            let _ = child.wait().await;
            reader_task.abort();
            bail!("rclone transfer timed out after {}s", opts.timeout.as_secs());
        }
        tokio::select! {
            res = child.wait() => break res?,
            _ = poll.tick() => {}
        }
    };

    let (transferred_count, bytes_transferred, output) = reader_task.await.unwrap_or_default();
    if !status.success() {
        bail!("rclone exited with {}: {}", status, output.trim());
    }
    Ok(RcloneTransferResult {
        transferred_count,
        bytes_transferred,
        output,
    })
}

pub async fn fetch_rclone_file_to_staging(
    config: &AppConfig,
    album_id: &str,
    rel_path: &str,
    staged_path: &Path,
) -> Result<()> {
    let bin = rclone_bin(config);
    let sub = format!(
        "{}/{}",
        album_id.trim_matches('/'),
        rel_path.replace('\\', "/").trim_start_matches('/')
    );
    let remote_file = build_rclone_spec(&config.cloud_rclone_remote, &sub);
    let out = tokio::time::timeout(
        Duration::from_secs(60),
        Command::new(bin)
            .args(["copyto", &remote_file, &staged_path.to_string_lossy()])
            .output(),
    )
    .await??;
    if !out.status.success() {
        bail!(
            "rclone copyto failed for {}: {}",
            rel_path,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

pub async fn delete_rclone_files(
    config: &AppConfig,
    album_id: &str,
    rel_paths: &[String],
) -> Result<()> {
    let bin = rclone_bin(config);
    for rel in rel_paths {
        let sub = format!(
            "{}/{}",
            album_id.trim_matches('/'),
            rel.replace('\\', "/").trim_start_matches('/')
        );
        let remote_file = build_rclone_spec(&config.cloud_rclone_remote, &sub);
        let out = tokio::time::timeout(
            Duration::from_secs(30),
            Command::new(bin).args(["deletefile", &remote_file]).output(),
        )
        .await??;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            if !err.to_ascii_lowercase().contains("not found") {
                bail!("rclone deletefile failed for {}: {}", rel, err);
            }
        }
    }
    Ok(())
}

pub async fn verify_rclone_album_checksums(
    config: &AppConfig,
    album_id: &str,
) -> Result<HashMap<String, bool>> {
    let parsed = validate_album_id(album_id)?;
    let bin = rclone_bin(config);
    let local_dir = crate::config::resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?;
    let remote_spec = build_rclone_spec(&config.cloud_rclone_remote, &parsed.normalized_id);

    let out = tokio::time::timeout(
        Duration::from_secs(120),
        Command::new(bin)
            .args([
                "check",
                &local_dir.to_string_lossy(),
                &remote_spec,
                "--combined",
                "-",
            ])
            .output(),
    )
    .await??;

    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut map = HashMap::new();
    for raw in stdout.lines() {
        let line = raw.trim_end();
        if line.len() < 3 || &line[1..2] != " " {
            continue;
        }
        let code = &line[..1];
        let rel = line[2..].trim().replace('\\', "/");
        if rel.is_empty() {
            continue;
        }
        match code {
            "=" => {
                map.insert(rel, true);
            }
            "*" => {
                map.insert(rel, false);
            }
            _ => {}
        }
    }
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_rclone_remote_specs_cleanly() {
        assert_eq!(build_rclone_spec("b2:", "Personal/2026"), "b2:Personal/2026");
        assert_eq!(
            build_rclone_spec("b2:my-bucket/archive/", "/Personal/2026/Trip/"),
            "b2:my-bucket/archive/Personal/2026/Trip"
        );
        assert_eq!(build_rclone_spec("r2:photos", ""), "r2:photos");
    }

    #[test]
    fn parses_rclone_lsjson_at_arbitrary_depths() {
        let sample = r#"[
            {"Path":"Personal/2026/20260821 Ridge/IMG_01.JPG","Size":1234,"ModTime":"2026-08-21T10:00:00Z","IsDir":false},
            {"Path":"Personal/2026/20260821 Ridge/Raw/IMG_01.DNG","Size":5678,"ModTime":"2026-08-21T10:00:00Z","IsDir":false},
            {"Path":"Film/Portra/ROLL01.JPG","Size":900,"ModTime":"2026-07-12T12:00:00Z","IsDir":false}
        ]"#;
        let roots = vec![
            LibraryRoot {
                id: "personal".into(),
                path: "Personal".into(),
                label: "Personal".into(),
                icon: "user".into(),
                publish_by_default: true,
            },
            LibraryRoot {
                id: "film".into(),
                path: "Film".into(),
                label: "Film".into(),
                icon: "film".into(),
                publish_by_default: true,
            },
        ];
        let albums = parse_rclone_lsjson_output(sample, "b2:archive", &roots, &[]).unwrap();
        assert_eq!(albums.len(), 2);
        let ridge = &albums["Personal/2026/20260821 Ridge"];
        assert_eq!(ridge.files.len(), 2);
        assert_eq!(ridge.total_bytes, 6912);
        assert!(ridge.files.iter().any(|f| f.name == "Raw/IMG_01.DNG"));
    }

    #[test]
    fn parses_rclone_check_and_dry_run_json() {
        let check_out = "= A.JPG\n* B.JPG\n- C.DNG\n+ D.JPG\n";
        let items = parse_rclone_check_combined(check_out, SyncDirection::Push);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].relative_path, "B.JPG");
        assert_eq!(items[0].action, SyncAction::Update);
        assert_eq!(items[1].relative_path, "C.DNG");
        assert_eq!(items[1].action, SyncAction::Upload);

        let dry = r#"{"level":"notice","msg":"Skipped copy as --dry-run is set (size 1.2Ki)","object":"A.JPG","size":1234}
{"level":"notice","msg":"Skipped update as --dry-run is set","object":"B.DNG.rrdata","size":80}"#;
        let dry_items = parse_rclone_dry_run_json(dry, SyncDirection::Push);
        assert_eq!(dry_items.len(), 2);
        assert_eq!(dry_items[0].action, SyncAction::Upload);
        assert_eq!(dry_items[0].size_bytes, Some(1234));
        assert_eq!(dry_items[1].action, SyncAction::Update);
    }

    #[test]
    fn parses_rclone_nested_exports_source_ignored_and_child_albums() {
        let sample = r#"[
            {"Path":"Personal/2026/Trip/IMG_01.JPG","Size":1000,"ModTime":"2026-08-21T10:00:00Z","IsDir":false},
            {"Path":"Personal/2026/Trip/RAWs/IMG_01.DNG","Size":2000,"ModTime":"2026-08-21T10:00:00Z","IsDir":false},
            {"Path":"Personal/2026/Trip/Exports/Web/IMG_01.jpg","Size":500,"ModTime":"2026-08-21T10:05:00Z","IsDir":false},
            {"Path":"Personal/2026/Trip/CaptureOne/cache.jpg","Size":100,"ModTime":"2026-08-21T10:06:00Z","IsDir":false},
            {"Path":"Personal/2026/Trip/Drone/DJI_01.DNG","Size":3000,"ModTime":"2026-08-21T10:10:00Z","IsDir":false}
        ]"#;
        let roots = vec![LibraryRoot {
            id: "personal".into(),
            path: "Personal".into(),
            label: "Personal".into(),
            icon: "user".into(),
            publish_by_default: true,
        }];
        let albums = parse_rclone_lsjson_output_with_rules(
            sample,
            "b2:archive",
            &roots,
            &[],
            &FolderRulesConfig::default(),
        )
        .unwrap();
        assert_eq!(albums.len(), 2);
        let trip = &albums["Personal/2026/Trip"];
        assert!(trip.files.iter().any(|f| f.name == "RAWs/IMG_01.DNG"));
        assert!(trip.files.iter().any(|f| f.name == "Exports/Web/IMG_01.jpg"));
        assert!(!trip.files.iter().any(|f| f.name.contains("CaptureOne")));
        assert!(albums.contains_key("Personal/2026/Trip/Drone"));
    }
}
